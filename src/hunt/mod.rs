//! Per-instance workers: sync → evaluate (SPEC §5). M1 runs full syncs on
//! schedule and on demand; hunting (select/dispatch/track) arrives in M2.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc};
use tracing::Instrument;
use utoipa::ToSchema;

use crate::BoxError;
use crate::arr::{ArrError, HttpClient};
use crate::db::hunts;
use crate::db::library as db;
use crate::notify;
use crate::rules::TargetDef;
use crate::secrets::SecretKey;
use crate::settings::{InstanceSettings, QueueMode};

pub mod chance;
pub mod cycle;
pub mod evaluate;
pub mod forecast;
pub mod loops;
pub mod policy;
pub mod preflight;
pub mod probe;
pub mod release;
pub mod sync;

use sync::{Progress, SyncError, SyncReport};

/// Shared dependencies of the workers.
#[derive(Clone)]
pub struct Deps {
    pub db: SqlitePool,
    pub key: Arc<SecretKey>,
    pub http: HttpClient,
}

/// Which target an item's tags select (SPEC §4.1 assignment).
pub enum Resolved<'a> {
    Target(i64, &'a TargetDef),
    /// A tag maps the item to `exclude`, or the default is `exclude`.
    Excluded,
    /// The instance has no default and no tag matched.
    Unassigned,
}

/// What Sonarr calls a series' type; the target an episode gets may depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SeriesType {
    Standard,
    Daily,
    Anime,
}

impl SeriesType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Daily => "daily",
            Self::Anime => "anime",
        }
    }

    /// Sonarr's spelling (any case); anything else is no type.
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Standard, Self::Daily, Self::Anime].into_iter().find(|t| t.as_str().eq_ignore_ascii_case(s.trim()))
    }

    /// [`parse`](Self::parse) of a stored or announced value that may be missing.
    pub fn of(s: Option<&str>) -> Option<Self> {
        s.and_then(Self::parse)
    }
}

/// One assignment: `tag` None is a default; `series_type` None applies to every type; `target`
/// None means exclude.
struct Rule {
    tag: Option<i64>,
    series_type: Option<SeriesType>,
    target: Option<(i64, Arc<TargetDef>)>,
}

#[derive(Default)]
pub struct Resolver {
    rules: Vec<Rule>,
}

impl Resolver {
    pub async fn load(db: &SqlitePool, instance_id: i64) -> Result<Self, sqlx::Error> {
        let kind = db::get_instance(db, instance_id).await?.and_then(|i| crate::arr::ArrKind::parse(&i.kind));
        let targets: HashMap<i64, Arc<TargetDef>> = db::list_targets(db)
            .await?
            .into_iter()
            .filter_map(|t| match serde_json::from_str::<TargetDef>(&t.definition_json) {
                Ok(def) => Some((t.id, Arc::new(def.for_kind(kind)))),
                Err(e) => {
                    tracing::error!(target_id = t.id, error = %e, "stored target is unreadable");
                    None
                }
            })
            .collect();
        let rules = db::assignments(db, instance_id)
            .await?
            .into_iter()
            .map(|a| Rule {
                tag: a.arr_tag_id,
                series_type: a.series_type.as_deref().and_then(SeriesType::parse),
                target: a.target_id.and_then(|id| targets.get(&id).map(|t| (id, t.clone()))),
            })
            .collect();
        Ok(Self { rules })
    }

    /// A resolver that assigns `target` to everything (tests, previews).
    pub fn single(target_id: i64, target: TargetDef) -> Self {
        Self { rules: vec![Rule { tag: None, series_type: None, target: Some((target_id, Arc::new(target))) }] }
    }

    /// The first tag override that matches wins (one limited to a series type needs the item to
    /// have it); then the default of the item's series type; then the default for every type.
    pub fn resolve(&self, tags: &[i64], series_type: Option<SeriesType>) -> Resolved<'_> {
        let of_type = |r: &Rule| r.series_type.is_none() || r.series_type == series_type;
        let rule = self
            .rules
            .iter()
            .find(|r| r.tag.is_some_and(|t| tags.contains(&t)) && of_type(r))
            .or_else(|| self.rules.iter().find(|r| r.tag.is_none() && r.series_type.is_some() && of_type(r)))
            .or_else(|| self.rules.iter().find(|r| r.tag.is_none() && r.series_type.is_none()));
        match rule {
            Some(Rule { target: Some((id, def)), .. }) => Resolved::Target(*id, def),
            Some(_) => Resolved::Excluded,
            None => Resolved::Unassigned,
        }
    }

    pub fn targets(&self) -> impl Iterator<Item = &TargetDef> {
        self.rules.iter().filter_map(|r| r.target.as_ref().map(|(_, d)| d.as_ref()))
    }
}

pub enum Control {
    /// Run a full sync now.
    Sync,
    /// Run a hunt cycle now (manual hunt or rescan requests are queued).
    Cycle,
    /// Run the download-queue scan now (a proposal was approved).
    Queue,
    /// Settings changed; recompute the schedule.
    Reload,
    /// Items were ignored or unignored; look up when the ignores run out. Changes nothing at the
    /// *arr, so the worker keeps waiting for its next tick.
    Ignores,
    /// The *arr's webhook reported something: act on the pending `Hint` now.
    Nudge,
}

/// What webhook calls ask the worker to do (docs/specs/arr-webhook.md §5). Calls merge into one
/// pending hint per instance; the worker takes it on its next nudge pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hint {
    /// Read the history now (an import, a grab, a file change).
    pub track: bool,
    /// Run the download-queue scan now.
    pub queue: bool,
    /// Read the *arr's health list again.
    pub health: bool,
    /// Read `system/status` again (the *arr was updated).
    pub status: bool,
    /// Movies (Radarr) and series (Sonarr) to read again: added or deleted.
    pub movies: BTreeSet<i64>,
    pub series: BTreeSet<i64>,
}

impl Hint {
    pub fn merge(&mut self, other: Hint) {
        self.track |= other.track;
        self.queue |= other.queue;
        self.health |= other.health;
        self.status |= other.status;
        self.movies.extend(other.movies);
        self.series.extend(other.series);
    }

    fn ids(&self) -> usize {
        self.movies.len() + self.series.len()
    }
}

/// Ids a minute that hints may have read again per instance; more ask for a full sync instead.
const HINT_IDS_PER_MINUTE: usize = 500;
/// A full sync asked for by hints that overflowed, at most this often.
const HINT_FULL_SYNC_GAP: i64 = 3600;
/// Nudge passes per instance are at least this far apart, so a burst of calls is one pass.
const NUDGE_GAP: Duration = Duration::from_secs(2);
/// How long a settings save waits for the re-evaluation it causes ([`Supervisor::evaluate_soon`]).
pub const EVALUATE_WAIT: Duration = Duration::from_secs(10);

/// Live events for the GUI (served over SSE).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    InstanceStatus {
        instance_id: i64,
    },
    SyncProgress {
        instance_id: i64,
        phase: String,
        done: u64,
        total: u64,
    },
    ItemsUpdated {
        instance_id: i64,
    },
    /// The library browser's titles or files changed.
    LibraryUpdated {
        instance_id: i64,
    },
    HuntUpdated {
        instance_id: i64,
        hunt_id: i64,
    },
    /// A queue scan finished, or a person approved or dismissed an action.
    QueueUpdated {
        instance_id: i64,
    },
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RunState {
    pub running: bool,
    pub syncing: bool,
    pub phase: Option<String>,
    pub done: u64,
    pub total: u64,
    /// When the next full sync is due (Unix seconds).
    pub next_sync_at: Option<i64>,
    /// When the next hunt cycle runs (Unix seconds).
    pub next_cycle_at: Option<i64>,
    /// Commands planned for this cycle but not yet sent.
    pub planned: usize,
}

#[derive(Default)]
struct Shared {
    progress: Progress,
    syncing: AtomicBool,
    next_sync_at: AtomicI64,
    next_cycle_at: AtomicI64,
    planned: std::sync::atomic::AtomicUsize,
    /// History events already refetched (see `cycle::track`).
    refetched: Mutex<HashSet<i64>>,
    /// The webhook's pending hint.
    hint: Mutex<Hint>,
    /// `(minute, ids)`: hinted ids in the current minute.
    hint_budget: Mutex<(i64, usize)>,
    hint_full_sync_at: AtomicI64,
}

struct Worker {
    tx: mpsc::Sender<Control>,
}

/// Which item each instance is checking (one at a time, so a slow interactive
/// search is never stacked on another), and the error code of each item's last
/// failed check.
#[derive(Default)]
struct Checks {
    running: HashMap<i64, i64>,
    failed: HashMap<i64, &'static str>,
    /// Items of a batch waiting for their turn, with their instance.
    queued: HashMap<i64, i64>,
    /// The release each item's last check found and the *arr would grab, with the time the *arr forgets it.
    offers: HashMap<i64, (probe::Offer, i64)>,
}

/// How long taking a release waits for a sync or scan of the instance.
const TAKE_WAIT: Duration = Duration::from_secs(8);

/// Held while a release check runs against an instance.
pub struct CheckSlot {
    checks: Arc<Mutex<Checks>>,
    instance_id: i64,
}

impl CheckSlot {
    /// The batch moves on to `item_id`.
    fn advance(&self, item_id: i64) {
        let mut c = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        c.running.insert(self.instance_id, item_id);
        c.queued.remove(&item_id);
        c.failed.remove(&item_id);
    }
}

impl Drop for CheckSlot {
    fn drop(&mut self) {
        let mut c = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        c.running.remove(&self.instance_id);
        let id = self.instance_id;
        c.queued.retain(|_, inst| *inst != id);
    }
}

/// Ends a sync's "syncing" state when dropped: see [`Supervisor::sync_now`].
struct SyncDone<'a> {
    sup: &'a Supervisor,
    shared: &'a Shared,
    id: i64,
    ticker: tokio::task::JoinHandle<()>,
}

impl Drop for SyncDone<'_> {
    fn drop(&mut self) {
        self.ticker.abort();
        self.shared.syncing.store(false, Ordering::Relaxed);
        self.sup.emit(Event::InstanceStatus { instance_id: self.id });
        self.sup.emit(Event::ItemsUpdated { instance_id: self.id });
    }
}

pub struct Supervisor {
    deps: Deps,
    workers: Mutex<HashMap<i64, Worker>>,
    shared: Mutex<HashMap<i64, Arc<Shared>>>,
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    checks: Arc<Mutex<Checks>>,
    pub events: broadcast::Sender<Event>,
}

impl Supervisor {
    pub fn new(deps: Deps) -> Arc<Self> {
        Arc::new(Self {
            deps,
            workers: Mutex::default(),
            shared: Mutex::default(),
            locks: Mutex::default(),
            checks: Arc::default(),
            events: broadcast::channel(256).0,
        })
    }

    pub fn deps(&self) -> &Deps {
        &self.deps
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Tell the GUI if the instance's library browser rows changed since the last call.
    fn announce_library(&self, instance_id: i64) {
        if crate::db::media::take_changed(instance_id) {
            self.emit(Event::LibraryUpdated { instance_id });
        }
    }

    fn shared_for(&self, id: i64) -> Arc<Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
    }

    /// Serializes sync and evaluation per instance.
    pub fn lock_for(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
    }

    /// Reserve the instance for a release check of `item_id`; `None` while it is checking another.
    pub fn begin_check(&self, instance_id: i64, item_id: i64) -> Option<CheckSlot> {
        let mut c = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        if c.running.contains_key(&instance_id) {
            return None;
        }
        c.running.insert(instance_id, item_id);
        c.failed.remove(&item_id);
        Some(CheckSlot { checks: self.checks.clone(), instance_id })
    }

    /// Is a release check of this item running?
    pub fn is_checking(&self, instance_id: i64, item_id: i64) -> bool {
        self.checks.lock().unwrap_or_else(|e| e.into_inner()).running.get(&instance_id) == Some(&item_id)
    }

    /// Is the item's release check waiting behind others of its batch?
    pub fn is_check_queued(&self, item_id: i64) -> bool {
        self.checks.lock().unwrap_or_else(|e| e.into_inner()).queued.contains_key(&item_id)
    }

    /// The error code of the item's last failed release check, until the next one starts.
    pub fn check_error(&self, item_id: i64) -> Option<&'static str> {
        self.checks.lock().unwrap_or_else(|e| e.into_inner()).failed.get(&item_id).copied()
    }

    /// Until when the release the item's last check found can be taken.
    pub fn offered_until(&self, item_id: i64, now: i64) -> Option<i64> {
        let c = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        c.offers.get(&item_id).map(|(_, until)| *until).filter(|until| *until > now)
    }

    /// Have the *arr grab the release the item's last check found (SPEC §6.4). In a task of its own:
    /// the caller going away must not come between the grab and its record.
    pub async fn take_release(self: &Arc<Self>, inst: db::InstanceRow, item_id: i64) -> Result<i64, probe::TakeError> {
        use probe::TakeError;
        let me = self.clone();
        let task = tokio::spawn(async move {
            let lock = me.lock_for(inst.id);
            let Ok(_guard) = tokio::time::timeout(TAKE_WAIT, lock.lock()).await else {
                return Err(TakeError::InstanceBusy);
            };
            let now = crate::now();
            // Read under the lock: a second press finds the item busy, or the offer gone.
            let offer = {
                let c = me.checks.lock().unwrap_or_else(|e| e.into_inner());
                c.offers.get(&item_id).filter(|(_, until)| *until > now).map(|(o, _)| o.clone())
            };
            let taken = match offer {
                Some(offer) => probe::take(&me.deps, &inst, item_id, &offer, now).await,
                None => Err(TakeError::Gone),
            };
            // Kept only when the *arr surely did not grab it and may yet.
            if !matches!(taken, Err(TakeError::Refused | TakeError::Busy)) {
                me.checks.lock().unwrap_or_else(|e| e.into_inner()).offers.remove(&item_id);
            }
            if let Ok(hunt_id) = taken {
                me.emit(Event::HuntUpdated { instance_id: inst.id, hunt_id });
                me.send(inst.id, Control::Nudge);
            }
            me.emit(Event::ItemsUpdated { instance_id: inst.id });
            taken
        });
        task.await.unwrap_or(Err(TakeError::InstanceBusy))
    }

    /// Run the check in the background (an interactive search can take minutes;
    /// the HTTP request would be cut off), then tell the GUI.
    pub fn spawn_check(self: &Arc<Self>, inst: db::InstanceRow, item: crate::db::items::ItemRow, slot: CheckSlot) {
        self.spawn_checks(inst, vec![item], slot);
    }

    /// Run the checks of a batch one after another under one slot: a slow interactive search is
    /// never stacked on another. The batch ends at once when the caps are spent, no indexer can
    /// answer, or the *arr cannot be reached; the rest then show that error.
    pub fn spawn_checks(
        self: &Arc<Self>,
        inst: db::InstanceRow,
        items: Vec<crate::db::items::ItemRow>,
        slot: CheckSlot,
    ) {
        {
            let mut c = self.checks.lock().unwrap_or_else(|e| e.into_inner());
            for item in items.iter().skip(1) {
                c.queued.insert(item.id, inst.id);
            }
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut stop: Option<&'static str> = None;
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    slot.advance(item.id);
                }
                let now = crate::now();
                if stop.is_none() && n > 0 && db_indexers_down(&me.deps, inst.id, now).await {
                    stop = Some("indexers_unavailable");
                }
                if let Some(code) = stop {
                    me.checks.lock().unwrap_or_else(|e| e.into_inner()).failed.insert(item.id, code);
                    continue;
                }
                let result = probe::check_item(&me.deps, &inst, item, now).await;
                if let Ok(offer) = &result {
                    let mut c = me.checks.lock().unwrap_or_else(|e| e.into_inner());
                    c.offers.retain(|id, (_, until)| *id != item.id && *until > now);
                    if let Some(offer) = offer {
                        // From before the *arr was asked, so never later than it forgets.
                        c.offers.insert(item.id, (offer.clone(), now + probe::OFFER_SECS));
                    }
                }
                if let Err(e) = &result {
                    tracing::warn!(instance = inst.id, error = %e, "release check failed");
                    let code = match e {
                        probe::CheckError::Sync(s) => s.code(),
                        probe::CheckError::CapReached => "search_cap_reached",
                        probe::CheckError::NothingToFix => "nothing_to_fix",
                        probe::CheckError::NoTarget => "no_target",
                        _ => "internal",
                    };
                    me.checks.lock().unwrap_or_else(|e| e.into_inner()).failed.insert(item.id, code);
                    // Another check would meet the same wall.
                    if matches!(code, "search_cap_reached" | "instance_unreachable" | "instance_auth_failed") {
                        stop = Some(code);
                    }
                }
                me.emit(Event::ItemsUpdated { instance_id: inst.id });
            }
            drop(slot);
            me.emit(Event::ItemsUpdated { instance_id: inst.id });
        });
    }

    /// Start a worker for every stored instance.
    pub async fn start_all(self: &Arc<Self>) -> Result<(), sqlx::Error> {
        for inst in db::list_instances(&self.deps.db).await? {
            self.start(inst.id);
        }
        Ok(())
    }

    /// Start the instance's worker if it isn't running.
    pub fn start(self: &Arc<Self>, id: i64) {
        let mut workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        if workers.get(&id).is_some_and(|w| !w.tx.is_closed()) {
            return;
        }
        let (tx, rx) = mpsc::channel(8);
        let shared = self.shared_for(id);
        workers.insert(id, Worker { tx });
        tokio::spawn(self.clone().run(id, rx, shared));
    }

    /// Stop the worker (instance deleted). Dropping the sender ends its loop.
    pub fn stop(&self, id: i64) {
        self.workers.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }

    /// Deliver a control message; false if no worker runs for `id`.
    pub fn send(&self, id: i64, msg: Control) -> bool {
        let workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        workers.get(&id).is_some_and(|w| w.tx.try_send(msg).is_ok())
    }

    /// Ask for a full sync: through the worker if one runs, else as a one-off task.
    pub fn request_sync(self: &Arc<Self>, id: i64) {
        if !self.send(id, Control::Sync) {
            let me = self.clone();
            tokio::spawn(async move {
                if let Ok(Some(inst)) = db::get_instance(&me.deps.db, id).await {
                    let _ = me.sync_now(&inst).await;
                }
            });
        }
    }

    /// Merge a webhook hint and wake the worker. A burst of hints is one pass; ids beyond
    /// `HINT_IDS_PER_MINUTE` are dropped for a full sync (at most hourly).
    pub fn nudge(self: &Arc<Self>, id: i64, mut hint: Hint) {
        let shared = self.shared_for(id);
        let now = crate::now();
        let ids = hint.ids();
        if ids > 0 {
            let mut budget = shared.hint_budget.lock().unwrap_or_else(|e| e.into_inner());
            if budget.0 != now / 60 {
                *budget = (now / 60, 0);
            }
            if budget.1 + ids > HINT_IDS_PER_MINUTE {
                hint.movies.clear();
                hint.series.clear();
                if now - shared.hint_full_sync_at.load(Ordering::Relaxed) >= HINT_FULL_SYNC_GAP {
                    shared.hint_full_sync_at.store(now, Ordering::Relaxed);
                    tracing::info!(instance = id, "webhook named too many items; syncing in full instead");
                    self.request_sync(id);
                }
            } else {
                budget.1 += ids;
            }
        }
        shared.hint.lock().unwrap_or_else(|e| e.into_inner()).merge(hint);
        // A full channel already holds a wake-up; the hint is merged either way.
        let _ = self.send(id, Control::Nudge);
    }

    /// Tell the GUI that the instance's items (findings) changed.
    pub fn notify_items(&self, id: i64) {
        self.emit(Event::ItemsUpdated { instance_id: id });
    }

    /// Take the instance's pending hint.
    fn take_hint(&self, id: i64) -> Hint {
        std::mem::take(&mut *self.shared_for(id).hint.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Read hinted movies or series again and evaluate them; refresh the version if asked.
    pub async fn apply_hint(
        &self,
        inst: &db::InstanceRow,
        settings: &InstanceSettings,
        hint: &Hint,
    ) -> Result<(), SyncError> {
        let lock = self.lock_for(inst.id);
        let _guard = lock.lock().await;
        let client = sync::client_for(&self.deps, inst)?;
        let now = crate::now();
        // Ids of the other kind cannot be this instance's.
        let movies: HashSet<i64> =
            if client.kind.movies() { hint.movies.iter().copied().collect() } else { HashSet::new() };
        let series: HashSet<i64> =
            if !client.kind.movies() { hint.series.iter().copied().collect() } else { HashSet::new() };
        if !movies.is_empty() || !series.is_empty() {
            cycle::refetch(&self.deps, inst, &client, settings, &movies, &series, now).await?;
            cycle::reevaluate(&self.deps, inst, &movies, &series).await?;
            self.emit(Event::ItemsUpdated { instance_id: inst.id });
        }
        if hint.health {
            if let Err(e) = refresh_health(&self.deps, inst, &client).await {
                tracing::warn!(instance = inst.id, code = e.code(), "reading the *arr's health failed");
            }
            self.emit(Event::InstanceStatus { instance_id: inst.id });
        }
        if hint.status {
            let status = sync::check_status(&client).await?;
            sync::note_version(&self.deps.db, inst.id, &status.version).await?;
            self.emit(Event::InstanceStatus { instance_id: inst.id });
        }
        Ok(())
    }

    pub fn run_state(&self, id: i64) -> RunState {
        let running =
            self.workers.lock().unwrap_or_else(|e| e.into_inner()).get(&id).is_some_and(|w| !w.tx.is_closed());
        let shared = self.shared_for(id);
        let syncing = shared.syncing.load(Ordering::Relaxed);
        let (phase, done, total) = shared.progress.snapshot();
        let next = shared.next_sync_at.load(Ordering::Relaxed);
        let cycle = shared.next_cycle_at.load(Ordering::Relaxed);
        RunState {
            running,
            syncing,
            phase: syncing.then(|| phase.to_owned()),
            done,
            total,
            next_sync_at: (next > 0).then_some(next),
            next_cycle_at: (cycle > 0).then_some(cycle),
            planned: shared.planned.load(Ordering::Relaxed),
        }
    }

    /// Re-evaluate an instance's findings (after target, assignment or settings changes).
    pub async fn evaluate(&self, id: i64) -> Result<usize, BoxError> {
        let lock = self.lock_for(id);
        let _guard = lock.lock().await;
        let n = evaluate::reassess(&self.deps, id).await?;
        self.emit(Event::ItemsUpdated { instance_id: id });
        Ok(n)
    }

    /// Re-evaluate these movies and series (their *arr ids) after their dub evidence changed.
    pub async fn evaluate_titles(&self, id: i64, movies: &[i64], series: &[i64]) -> Result<usize, BoxError> {
        let lock = self.lock_for(id);
        let _guard = lock.lock().await;
        let items = crate::db::hunts::item_ids_of_arr(&self.deps.db, id, movies, series).await?;
        let n = evaluate::items(&self.deps, id, &items).await?;
        self.emit(Event::ItemsUpdated { instance_id: id });
        Ok(n)
    }

    /// Re-evaluate `ids` after a settings save, waiting at most [`EVALUATE_WAIT`] for it; past that
    /// it finishes in the background and reaches the GUI as `item.updated`. Awaited inline, a save
    /// waited for the instance lock a full sync holds for minutes, ran into the request timeout
    /// (a 504 although the save was stored), and the timeout cancelled the evaluation.
    pub async fn evaluate_soon(self: &Arc<Self>, ids: Vec<i64>) -> Result<(), BoxError> {
        let me = self.clone();
        let task = tokio::spawn(
            async move {
                for id in ids {
                    if let Err(e) = me.evaluate(id).await {
                        tracing::error!(instance = id, error = %e, "re-evaluating after a change failed");
                        return Err(e);
                    }
                }
                Ok(())
            }
            .in_current_span(),
        );
        match tokio::time::timeout(EVALUATE_WAIT, task).await {
            Ok(Ok(done)) => done,
            Ok(Err(join)) => Err(join.into()),
            Err(_) => {
                tracing::info!("re-evaluation continues in the background");
                Ok(())
            }
        }
    }

    /// Full sync, then evaluation. Records the outcome; pauses on auth failure.
    pub async fn sync_now(&self, inst: &db::InstanceRow) -> Result<SyncReport, SyncError> {
        let lock = self.lock_for(inst.id);
        let _guard = lock.lock().await;
        let shared = self.shared_for(inst.id);
        shared.syncing.store(true, Ordering::Relaxed);
        self.emit(Event::InstanceStatus { instance_id: inst.id });
        let started = crate::now();
        // Publish progress once a second while the sync runs.
        let ticker = {
            let (shared, events, id) = (shared.clone(), self.events.clone(), inst.id);
            tokio::spawn(async move {
                let mut every = tokio::time::interval(Duration::from_secs(1));
                loop {
                    every.tick().await;
                    let (phase, done, total) = shared.progress.snapshot();
                    let _ = events.send(Event::SyncProgress { instance_id: id, phase: phase.to_owned(), done, total });
                }
            })
        };
        // However this ends (a write below failing with `?`, or the caller dropped), the GUI stops
        // showing "syncing" and the progress ticker stops. Reset only on success and failure, the
        // flag stayed set, and the ticker ran, until the next sync.
        let _done = SyncDone { sup: self, shared: &shared, id: inst.id, ticker };
        let result = sync::full(&self.deps, inst, &shared.progress).await;
        self.announce_library(inst.id);
        match result {
            Ok(report) => {
                let json = serde_json::to_string(&report).unwrap_or_default();
                db::record_sync(&self.deps.db, inst.id, Some(started), None, true, None, &json).await?;
                if let Err(e) = evaluate::instance(&self.deps, inst.id).await {
                    tracing::error!(instance = inst.id, error = %e, "evaluation failed");
                }
                // The *arr's own health checks (read-only).
                match sync::client_for(&self.deps, inst) {
                    Ok(client) => {
                        if let Err(e) = refresh_health(&self.deps, inst, &client).await {
                            tracing::warn!(instance = inst.id, code = e.code(), "reading the *arr's health failed");
                        }
                    }
                    Err(e) => tracing::warn!(instance = inst.id, error = %e, "no client for the health check"),
                }
                // Language formats in `auto`: repair and extend them with what this sync read.
                if InstanceSettings::from_db(&inst.settings_json).formats_mode == crate::settings::ArrWriteMode::Auto
                    && let Err(e) = crate::arrcfg::language_formats(
                        &self.deps,
                        inst,
                        crate::arrcfg::Run::Apply { expected: None },
                        "predatarr",
                    )
                    .await
                {
                    tracing::warn!(instance = inst.id, code = e.code(), "applying the language formats failed");
                }
                // Delay profiles in `auto`, after the formats: their bypass score comes from them.
                if InstanceSettings::from_db(&inst.settings_json).delay_mode == crate::settings::ArrWriteMode::Auto
                    && let Err(e) = crate::arrcfg::delay_profiles(
                        &self.deps,
                        inst,
                        crate::arrcfg::Run::Apply { expected: None },
                        "predatarr",
                    )
                    .await
                {
                    tracing::warn!(instance = inst.id, code = e.code(), "applying the delay profile failed");
                }
                tracing::info!(
                    instance = inst.id,
                    items = report.items,
                    skipped = report.skipped,
                    ms = report.duration_ms,
                    "sync finished"
                );
                Ok(report)
            }
            Err(e) => {
                tracing::warn!(instance = inst.id, error = %e, code = e.code(), "sync failed");
                if matches!(e, SyncError::Arr(ArrError::Auth(_))) {
                    self.pause_for_auth(inst.id).await?;
                }
                db::record_sync(&self.deps.db, inst.id, None, None, false, Some(e.code()), "{}").await?;
                Err(e)
            }
        }
    }

    /// One hunt tick: track, (re)plan when a cycle is due, dispatch the next
    /// command. Holds the instance lock throughout. The worker calls it; tests
    /// call it directly to step through cycles deterministically.
    pub async fn tick(
        &self,
        inst: &db::InstanceRow,
        settings: &InstanceSettings,
        plan: &mut VecDeque<cycle::Planned>,
        cycle_due: bool,
    ) -> Result<(), SyncError> {
        let lock = self.lock_for(inst.id);
        let _guard = lock.lock().await;
        let now = crate::now();
        let client = sync::client_for(&self.deps, inst)?;
        let shared = self.shared_for(inst.id);
        let mut refetched = std::mem::take(&mut *shared.refetched.lock().unwrap_or_else(|e| e.into_inner()));
        let tracked = cycle::track(&self.deps, inst, &client, settings, &mut refetched, now).await;
        *shared.refetched.lock().unwrap_or_else(|e| e.into_inner()) = refetched;
        let report = tracked?;
        if report.items_changed || report.grabbed + report.imported + report.failed > 0 {
            self.emit(Event::ItemsUpdated { instance_id: inst.id });
        }
        for h in &report.finished_hunts {
            self.emit(Event::HuntUpdated { instance_id: inst.id, hunt_id: *h });
        }
        if cycle_due {
            // Before planning: the search gate reads it (docs/specs/arr-health.md §4).
            match refresh_health(&self.deps, inst, &client).await {
                Ok(true) => self.emit(Event::InstanceStatus { instance_id: inst.id }),
                Ok(false) => {}
                Err(e) => tracing::warn!(instance = inst.id, code = e.code(), "reading the *arr's health failed"),
            }
            cycle::read_downloading(&self.deps, inst, &client, now).await;
            // The linked download client's own queue: the dispatch gate and the queue view read it.
            if let Err(e) = crate::sendto::queue::refresh(&self.deps, inst.id, now).await {
                tracing::warn!(instance = inst.id, error = %e, "loading the linked download client failed");
            }
            // What aired or came out since the last full sync is missing from now on, not from tomorrow.
            match release::came_out(&self.deps, inst, &client, settings, now).await {
                Ok(true) => self.emit(Event::ItemsUpdated { instance_id: inst.id }),
                Ok(false) => {}
                Err(e) => tracing::warn!(instance = inst.id, code = e.code(), "reading what came out failed"),
            }
            *plan = cycle::plan(&self.deps, inst, settings, now).await?.into();
            hunts::record_cycle(&self.deps.db, inst.id, now, None).await?;
            // Hunts and imports change findings between syncs; keep today's counts current.
            if let Err(e) = crate::db::history::snapshot(&self.deps.db, inst.id, now).await {
                tracing::warn!(instance = inst.id, error = %e, "recording the history snapshot failed");
            }
        }
        // A dispatch announces itself as `hunt.updated`. It changes no finding, so `item.updated`
        // here would only recount the library and warm the image cache for nothing.
        if let Some(Err(gate)) =
            cycle::dispatch_next(&self.deps, inst, &client, settings, plan, now, &self.events).await?
        {
            tracing::debug!(instance = inst.id, ?gate, "dispatch held back");
        }
        // Subtitles Bazarr can fetch (docs/specs/bazarr.md); sends nothing to the *arr.
        crate::bazarr::engine::dispatch(&self.deps, inst, settings, cycle_due, crate::now(), &self.events).await?;
        Ok(())
    }

    /// One download-queue scan: classify, propose or run imports and removals.
    /// Without `decide` only what is approved and due runs. Holds the instance lock, like a hunt tick.
    pub async fn queue_tick(
        &self,
        inst: &db::InstanceRow,
        settings: &InstanceSettings,
        decide: bool,
    ) -> Result<crate::queue::engine::Report, SyncError> {
        use crate::queue::engine;
        let lock = self.lock_for(inst.id);
        let _guard = lock.lock().await;
        let client = sync::client_for(&self.deps, inst)?;
        let now = crate::now();
        let report = if decide {
            engine::run(&self.deps, inst, &client, settings, &self.events, now).await?
        } else {
            engine::resume(&self.deps, inst, &client, settings, &self.events, now).await?
        };
        if report.items_changed {
            self.emit(Event::ItemsUpdated { instance_id: inst.id });
        }
        Ok(report)
    }

    /// When an approved or running queue action of the instance is due, if there is one.
    async fn next_queue_run(&self, id: i64, settings: &InstanceSettings) -> Option<i64> {
        if settings.queue_mode == QueueMode::Off {
            return None;
        }
        crate::db::queue::next_run(&self.deps.db, id, crate::queue::engine::STUCK_EXECUTING + 1).await.ok().flatten()
    }

    /// The *arr refused the key: pause the instance (not one paused by hand) with its next retry,
    /// and tell the channels once.
    async fn pause_for_auth(&self, id: i64) -> Result<(), sqlx::Error> {
        if db::pause_for_auth(&self.deps.db, id, crate::now()).await? {
            tracing::warn!(instance = id, "the instance refused the API key; paused until a retry or a new key");
            notify::raise(notify::Event::new(notify::Kind::InstancePaused).instance(id).detail("auth"));
        }
        self.emit(Event::InstanceStatus { instance_id: id });
        Ok(())
    }

    /// One timed try of a refused key with a cheap read (`system/status`). True when it lifted the
    /// pause. A refusal takes the next step (6 h, then 24 h); no answer at all tries again in 1 h.
    pub async fn retry_auth(&self, inst: &db::InstanceRow, now: i64) -> bool {
        let result = match sync::client_for(&self.deps, inst) {
            Ok(client) => client.get::<serde_json::Value>("/api/v3/system/status", &[]).await.map(|_| ()),
            Err(SyncError::Arr(e)) => Err(e),
            Err(e) => {
                tracing::warn!(instance = inst.id, code = e.code(), "no client for the key retry");
                let _ = db::auth_retry_later(&self.deps.db, inst.id, now).await;
                return false;
            }
        };
        let resumed = match result {
            Ok(()) => db::resume_after_auth_retry(&self.deps.db, inst.id).await.unwrap_or_else(|e| {
                tracing::warn!(instance = inst.id, error = %e, "lifting the key pause failed");
                false
            }),
            Err(ArrError::Auth(_)) => {
                tracing::info!(instance = inst.id, "the instance still refuses the API key");
                let _ = db::pause_for_auth(&self.deps.db, inst.id, now).await;
                false
            }
            Err(e) => {
                tracing::info!(instance = inst.id, code = e.code(), "the key retry got no answer; trying again later");
                let _ = db::auth_retry_later(&self.deps.db, inst.id, now).await;
                false
            }
        };
        if resumed {
            tracing::info!(instance = inst.id, "the instance accepted the API key again; resumed");
            notify::raise(notify::Event::new(notify::Kind::InstanceBack).instance(inst.id).detail("retry"));
        }
        self.emit(Event::InstanceStatus { instance_id: inst.id });
        resumed
    }

    async fn run(self: Arc<Self>, id: i64, mut rx: mpsc::Receiver<Control>, shared: Arc<Shared>) {
        let mut forced_sync = false;
        let mut forced_cycle = false;
        let mut forced_queue = false;
        // After a scan that could not read the queue: no sooner than this for what is approved.
        let mut queue_hold = 0i64;
        let mut retry_at = 0;
        let mut plan: VecDeque<cycle::Planned> = VecDeque::new();
        // When an ignore of an item runs out, its status changes with nothing written, so nothing
        // else would tell the GUI. Looked up again after every control message (an ignore sends
        // `Control::Ignores`) and once the next end passes.
        let mut ignores_checked = crate::now();
        let mut next_ignore_end: Option<i64> = None;
        let mut recheck_ignores = true;
        let mut forced_nudge = false;
        let mut last_nudge: Option<tokio::time::Instant> = None;
        let mut beat = StatusBeat::default();
        // The instance stopped answering and that was told (`instance_paused`, `unreachable`).
        let mut down_told = false;
        // When the key was last tried, so a retry whose time could not be stored does not spin.
        let mut last_auth_try = 0i64;
        'run: loop {
            let now = crate::now();
            let inst = match db::get_instance(&self.deps.db, id).await {
                Ok(Some(inst)) => inst,
                Ok(None) => break,
                Err(e) => {
                    tracing::error!(instance = id, error = %e, "loading the instance failed");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    continue;
                }
            };
            let settings = InstanceSettings::from_db(&inst.settings_json);
            let cycle_secs = i64::from(settings.cycle_interval);
            let active = inst.enabled && inst.paused_reason.is_none();
            let last_full = db::get_checkpoint(&self.deps.db, id).await.ok().and_then(|c| c.last_full_sync_at);
            let sync_due = last_full.map_or(0, |t| t + i64::from(settings.full_sync_interval)).max(retry_at);
            let cp = hunts::hunt_checkpoint(&self.deps.db, id).await.unwrap_or_default();
            let cycle_due_at = cp.last_cycle_at.map_or(0, |t| t + cycle_secs).max(retry_at);

            // Paused because the key was refused: try it again on its timer (1 h, 6 h, 24 h).
            if inst.enabled
                && inst.paused_reason.as_deref() == Some("auth_failed")
                && inst.auth_retry_at.is_none_or(|t| t <= now)
                && now - last_auth_try >= 60
            {
                last_auth_try = now;
                if self.retry_auth(&inst, now).await {
                    forced_sync = true;
                }
                continue;
            }

            if active && (forced_sync || now >= sync_due) {
                forced_sync = false;
                retry_at = match self.sync_now(&inst).await {
                    Ok(_) => 0,
                    Err(_) => crate::now() + cycle_secs,
                };
                continue;
            }

            let mut busy = false;
            if forced_nudge {
                forced_nudge = false;
                // Let a burst of calls land in one pass.
                if let Some(at) = last_nudge
                    && at.elapsed() < NUDGE_GAP
                {
                    tokio::time::sleep(NUDGE_GAP - at.elapsed()).await;
                }
                last_nudge = Some(tokio::time::Instant::now());
                let hint = self.take_hint(id);
                if active {
                    forced_queue |= hint.queue;
                    if let Err(e) = self.apply_hint(&inst, &settings, &hint).await {
                        tracing::warn!(instance = id, error = %e, code = e.code(), "acting on a webhook call failed");
                    }
                }
            }
            if active {
                let cycle_due = forced_cycle || now >= cycle_due_at;
                forced_cycle = false;
                match self.tick(&inst, &settings, &mut plan, cycle_due).await {
                    Ok(()) => {
                        if std::mem::take(&mut down_told) {
                            notify::raise(
                                notify::Event::new(notify::Kind::InstanceBack).instance(id).detail("reachable"),
                            );
                        }
                    }
                    Err(e) => {
                        tracing::warn!(instance = id, error = %e, code = e.code(), "hunt cycle failed");
                        if matches!(e, SyncError::Arr(ArrError::Auth(_))) {
                            let _ = self.pause_for_auth(id).await;
                        }
                        let _ = hunts::record_cycle(&self.deps.db, id, crate::now(), Some(e.code())).await;
                        if matches!(e, SyncError::Arr(ArrError::Unreachable(_) | ArrError::Timeout)) && !down_told {
                            let failures = hunts::hunt_checkpoint(&self.deps.db, id)
                                .await
                                .map(|c| c.consecutive_failures)
                                .unwrap_or(0);
                            if failures >= DOWN_AFTER_FAILURES {
                                down_told = true;
                                notify::raise(
                                    notify::Event::new(notify::Kind::InstancePaused).instance(id).detail("unreachable"),
                                );
                            }
                        }
                        plan.clear();
                        retry_at = crate::now() + cycle_secs.min(300);
                    }
                }
                let decide = cycle_due || forced_queue;
                let now = crate::now();
                let run_due = now >= queue_hold && self.next_queue_run(id, &settings).await.is_some_and(|t| t <= now);
                if settings.queue_mode != QueueMode::Off
                    && (decide || run_due)
                    && let Err(e) = self.queue_tick(&inst, &settings, decide).await
                {
                    queue_hold = crate::now() + QUEUE_HOLD;
                    tracing::warn!(instance = id, error = %e, code = e.code(), "queue scan failed");
                    if matches!(e, SyncError::Arr(ArrError::Auth(_))) {
                        let _ = self.pause_for_auth(id).await;
                    }
                }
                forced_queue = false;
                let outstanding = hunts::open_hunts(&self.deps.db, id).await.map(|h| !h.is_empty()).unwrap_or(false);
                busy = outstanding || !plan.is_empty();
            } else {
                plan.clear();
            }

            let now = crate::now();
            let checkpoint = hunts::hunt_checkpoint(&self.deps.db, id).await.unwrap_or_default();
            let next_cycle = checkpoint.last_cycle_at.map_or(now, |t| t + cycle_secs).max(retry_at);
            shared.next_sync_at.store(if active { sync_due } else { 0 }, Ordering::Relaxed);
            shared.next_cycle_at.store(if active { next_cycle } else { 0 }, Ordering::Relaxed);
            shared.planned.store(plan.len(), Ordering::Relaxed);
            // After the stores above: a client that refetches on this reads the new values.
            let status = TickStatus {
                active,
                planned: plan.len(),
                next_sync: sync_due,
                next_cycle,
                queue_total: checkpoint.queue_total,
                last_cycle_at: checkpoint.last_cycle_at,
                failures: checkpoint.consecutive_failures,
                error: checkpoint.last_cycle_error,
            };
            if beat.due(status, now) {
                self.emit(Event::InstanceStatus { instance_id: id });
            }
            self.announce_library(id);

            let wait = if !active {
                match inst.auth_retry_at {
                    Some(t) if inst.enabled && inst.paused_reason.as_deref() == Some("auth_failed") => {
                        (t - now).clamp(1, 3600)
                    }
                    _ => 3600,
                }
            } else if busy {
                POLL_SECS
            } else {
                (next_cycle.min(sync_due) - now).clamp(1, cycle_secs)
            };
            // Approved imports and removals that wait for the *arr come back on their own time.
            let wait = match self.next_queue_run(id, &settings).await {
                Some(at) if active => wait.min((at.max(queue_hold) - now).max(1)),
                _ => wait,
            };
            // Until the next tick only ignores are looked at: one set, lifted or running out
            // changes nothing at the *arr, so it never brings the tracking, the queue scan or the
            // next planned search forward.
            let tick_at = tokio::time::Instant::now() + Duration::from_secs(wait as u64);
            loop {
                let now = crate::now();
                if recheck_ignores || next_ignore_end.is_some_and(|t| t <= now) {
                    match hunts::ignore_ends(&self.deps.db, id, ignores_checked, now).await {
                        Ok((ended, next)) => {
                            if ended {
                                self.emit(Event::ItemsUpdated { instance_id: id });
                            }
                            (ignores_checked, next_ignore_end, recheck_ignores) = (now, next, false);
                        }
                        Err(e) => tracing::warn!(instance = id, error = %e, "looking up ignore ends failed"),
                    }
                }
                let wake = next_ignore_end.map_or(tick_at, |t| {
                    tick_at.min(tokio::time::Instant::now() + Duration::from_secs((t - now).max(1) as u64))
                });
                tokio::select! {
                    _ = tokio::time::sleep_until(wake) => {
                        if wake == tick_at {
                            break;
                        }
                    }
                    msg = rx.recv() => {
                        recheck_ignores = true;
                        match msg {
                            Some(Control::Sync) => forced_sync = true,
                            Some(Control::Cycle) => forced_cycle = true,
                            Some(Control::Queue) => forced_queue = true,
                            Some(Control::Reload) => {}
                            Some(Control::Ignores) => continue,
                            Some(Control::Nudge) => forced_nudge = true,
                            None => break 'run,
                        }
                        break;
                    }
                }
            }
        }
        tracing::debug!(instance = id, "worker stopped");
    }
}

/// Hunt cycles failing in a row because the *arr does not answer before that is told.
const DOWN_AFTER_FAILURES: i64 = 3;
/// After the queue could not be read, seconds before approved actions are tried again.
const QUEUE_HOLD: i64 = 300;
/// How often a busy worker (command outstanding or planned) checks back.
const POLL_SECS: i64 = 5;
/// `instance.status` at least this often while ticks change nothing: `/instances` also shows when
/// the queue was last checked, which moves with every tick.
const STATUS_BEAT_SECS: i64 = 60;

/// What a worker's tick can change in `/instances` without an event of its own.
#[derive(PartialEq, Eq)]
struct TickStatus {
    active: bool,
    planned: usize,
    next_sync: i64,
    next_cycle: i64,
    queue_total: Option<i64>,
    last_cycle_at: Option<i64>,
    failures: i64,
    error: Option<String>,
}

/// Decides which ticks tell the GUI. `/instances` costs about a dozen queries per instance and
/// every page reads it, and a busy worker ticks every [`POLL_SECS`].
#[derive(Default)]
struct StatusBeat {
    last: Option<TickStatus>,
    sent_at: i64,
}

impl StatusBeat {
    fn due(&mut self, status: TickStatus, now: i64) -> bool {
        let due = self.last.as_ref() != Some(&status) || now - self.sent_at >= STATUS_BEAT_SECS;
        if due {
            self.sent_at = now;
        }
        self.last = Some(status);
        due
    }
}

/// Read the *arr's health list again; when it starts holding automatic searches back (or for
/// another reason than before), tell the channels (`arr_health_gate`). True if the list changed.
async fn refresh_health(
    deps: &Deps,
    inst: &db::InstanceRow,
    client: &crate::arr::ArrClient,
) -> Result<bool, crate::arrcfg::Error> {
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let before = cycle::health_holds(deps, inst.id, &settings).await.ok().flatten();
    let changed = crate::arrcfg::refresh_health(deps, inst.id, client).await?;
    if changed {
        let after = cycle::health_holds(deps, inst.id, &settings).await.ok().flatten();
        if let Some(reason) = after
            && after != before
        {
            tracing::warn!(instance = inst.id, reason = reason.as_str(), "the *arr's health list holds searches back");
            notify::raise(notify::Event::new(notify::Kind::ArrHealthGate).instance(inst.id).detail(reason.as_str()));
        }
    }
    Ok(changed)
}

/// No indexer linked to the instance can search now (the same test the hunt's dispatch makes).
async fn db_indexers_down(deps: &Deps, instance_id: i64, now: i64) -> bool {
    crate::db::indexers::all_linked_unavailable(&deps.db, instance_id, now).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(planned: usize) -> TickStatus {
        TickStatus {
            active: true,
            planned,
            next_sync: 0,
            next_cycle: 0,
            queue_total: None,
            last_cycle_at: None,
            failures: 0,
            error: None,
        }
    }

    #[test]
    fn a_tick_that_changes_nothing_stays_quiet_but_for_the_slow_beat() {
        let mut beat = StatusBeat::default();
        assert!(beat.due(tick(3), 1000), "the first tick always tells");
        assert!(!beat.due(tick(3), 1005));
        assert!(!beat.due(tick(3), 1059));
        assert!(beat.due(tick(2), 1060), "a change tells at once");
        assert!(!beat.due(tick(2), 1119));
        assert!(beat.due(tick(2), 1120), "and a minute of quiet tells too");
    }

    fn def(name: &str) -> Arc<TargetDef> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "name": name, "accept": [{ "audio": { "any_of": ["deu"] } }]
            }))
            .unwrap(),
        )
    }

    /// `(tag, series type, target id)`; target 0 excludes.
    fn resolver(rules: &[(Option<i64>, Option<SeriesType>, i64)]) -> Resolver {
        let rules = rules
            .iter()
            .map(|&(tag, series_type, id)| Rule {
                tag,
                series_type,
                target: (id != 0).then(|| (id, def(&format!("t{id}")))),
            })
            .collect();
        Resolver { rules }
    }

    fn id(r: &Resolver, tags: &[i64], t: Option<SeriesType>) -> Option<i64> {
        match r.resolve(tags, t) {
            Resolved::Target(id, _) => Some(id),
            Resolved::Excluded => Some(0),
            Resolved::Unassigned => None,
        }
    }

    #[test]
    fn the_series_type_picks_the_default() {
        use SeriesType::{Anime, Daily, Standard};
        let r = resolver(&[(None, Some(Anime), 2), (None, Some(Daily), 0), (None, None, 1)]);
        assert_eq!(id(&r, &[], Some(Anime)), Some(2));
        assert_eq!(id(&r, &[], Some(Daily)), Some(0), "a type can be excluded");
        assert_eq!(id(&r, &[], Some(Standard)), Some(1), "a type without its own target uses the default");
        assert_eq!(id(&r, &[], None), Some(1), "a movie, or an episode not read yet, uses the default");
    }

    #[test]
    fn a_tag_override_beats_the_type_default_and_may_be_limited_to_a_type() {
        use SeriesType::{Anime, Standard};
        let r = resolver(&[(Some(7), Some(Anime), 3), (Some(8), None, 4), (None, Some(Anime), 2), (None, None, 1)]);
        assert_eq!(id(&r, &[7], Some(Anime)), Some(3));
        assert_eq!(id(&r, &[7], Some(Standard)), Some(1), "tag 7 is for anime only");
        assert_eq!(id(&r, &[7], None), Some(1));
        assert_eq!(id(&r, &[8], Some(Anime)), Some(4), "an override for every type wins over the type default");
        assert_eq!(id(&r, &[8], Some(Standard)), Some(4));
        assert_eq!(id(&r, &[9], Some(Anime)), Some(2));
    }

    #[test]
    fn without_a_default_a_type_without_a_rule_is_unassigned() {
        let r = resolver(&[(None, Some(SeriesType::Anime), 2)]);
        assert_eq!(id(&r, &[], Some(SeriesType::Anime)), Some(2));
        assert_eq!(id(&r, &[], Some(SeriesType::Standard)), None);
    }

    #[test]
    fn series_types_are_read_as_sonarr_spells_them() {
        assert_eq!(SeriesType::parse("Anime"), Some(SeriesType::Anime));
        assert_eq!(SeriesType::of(Some(" daily ")), Some(SeriesType::Daily));
        assert_eq!(SeriesType::of(Some("other")), None);
        assert_eq!(SeriesType::of(None), None);
    }
}
