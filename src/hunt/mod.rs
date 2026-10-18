//! Per-instance workers: sync → evaluate (SPEC §5). M1 runs full syncs on
//! schedule and on demand; hunting (select/dispatch/track) arrives in M2.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc};
use utoipa::ToSchema;

use crate::arr::{ArrError, HttpClient};
use crate::db::library as db;
use crate::rules::TargetDef;
use crate::secrets::SecretKey;
use crate::settings::InstanceSettings;

pub mod evaluate;
pub mod preflight;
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

/// `(tag, target)`: `tag` None is the default; `target` None means exclude.
type Rule = (Option<i64>, Option<(i64, Arc<TargetDef>)>);

#[derive(Default)]
pub struct Resolver {
    rules: Vec<Rule>,
}

impl Resolver {
    pub async fn load(db: &SqlitePool, instance_id: i64) -> Result<Self, sqlx::Error> {
        let targets: HashMap<i64, Arc<TargetDef>> = db::list_targets(db)
            .await?
            .into_iter()
            .filter_map(|t| match serde_json::from_str::<TargetDef>(&t.definition_json) {
                Ok(def) => Some((t.id, Arc::new(def))),
                Err(e) => {
                    tracing::error!(target_id = t.id, error = %e, "stored target is unreadable");
                    None
                }
            })
            .collect();
        let rules = db::assignments(db, instance_id)
            .await?
            .into_iter()
            .map(|a| (a.arr_tag_id, a.target_id.and_then(|id| targets.get(&id).map(|t| (id, t.clone())))))
            .collect();
        Ok(Self { rules })
    }

    /// A resolver that assigns `target` to everything (tests, previews).
    pub fn single(target_id: i64, target: TargetDef) -> Self {
        Self { rules: vec![(None, Some((target_id, Arc::new(target))))] }
    }

    /// First matching tag override wins; then the default.
    pub fn resolve(&self, tags: &[i64]) -> Resolved<'_> {
        let rule = self
            .rules
            .iter()
            .find(|(tag, _)| tag.is_some_and(|t| tags.contains(&t)))
            .or_else(|| self.rules.iter().find(|(tag, _)| tag.is_none()));
        match rule {
            Some((_, Some((id, def)))) => Resolved::Target(*id, def),
            Some((_, None)) => Resolved::Excluded,
            None => Resolved::Unassigned,
        }
    }

    pub fn targets(&self) -> impl Iterator<Item = &TargetDef> {
        self.rules.iter().filter_map(|(_, t)| t.as_ref().map(|(_, d)| d.as_ref()))
    }
}

pub enum Control {
    /// Run a full sync now.
    Sync,
    /// Settings changed; recompute the schedule.
    Reload,
}

/// Live events for the GUI (served over SSE).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    InstanceStatus { instance_id: i64 },
    SyncProgress { instance_id: i64, phase: String, done: u64, total: u64 },
    ItemsUpdated { instance_id: i64 },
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
}

#[derive(Default)]
struct Shared {
    progress: Progress,
    syncing: AtomicBool,
    next_sync_at: AtomicI64,
}

struct Worker {
    tx: mpsc::Sender<Control>,
}

pub struct Supervisor {
    deps: Deps,
    workers: Mutex<HashMap<i64, Worker>>,
    shared: Mutex<HashMap<i64, Arc<Shared>>>,
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    pub events: broadcast::Sender<Event>,
}

impl Supervisor {
    pub fn new(deps: Deps) -> Arc<Self> {
        Arc::new(Self {
            deps,
            workers: Mutex::default(),
            shared: Mutex::default(),
            locks: Mutex::default(),
            events: broadcast::channel(256).0,
        })
    }

    pub fn deps(&self) -> &Deps {
        &self.deps
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn shared_for(&self, id: i64) -> Arc<Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
    }

    /// Serializes sync and evaluation per instance.
    pub fn lock_for(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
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

    pub fn run_state(&self, id: i64) -> RunState {
        let running =
            self.workers.lock().unwrap_or_else(|e| e.into_inner()).get(&id).is_some_and(|w| !w.tx.is_closed());
        let shared = self.shared_for(id);
        let syncing = shared.syncing.load(Ordering::Relaxed);
        let (phase, done, total) = shared.progress.snapshot();
        let next = shared.next_sync_at.load(Ordering::Relaxed);
        RunState {
            running,
            syncing,
            phase: syncing.then(|| phase.to_owned()),
            done,
            total,
            next_sync_at: (next > 0).then_some(next),
        }
    }

    /// Re-evaluate an instance's findings (after target, assignment or settings changes).
    pub async fn evaluate(&self, id: i64) -> anyhow::Result<usize> {
        let lock = self.lock_for(id);
        let _guard = lock.lock().await;
        let n = evaluate::instance(&self.deps, id).await?;
        self.emit(Event::ItemsUpdated { instance_id: id });
        Ok(n)
    }

    /// Full sync, then evaluation. Records the outcome; pauses on auth failure.
    pub async fn sync_now(&self, inst: &db::InstanceRow) -> Result<SyncReport, SyncError> {
        let lock = self.lock_for(inst.id);
        let _guard = lock.lock().await;
        let shared = self.shared_for(inst.id);
        shared.syncing.store(true, Ordering::Relaxed);
        self.emit(Event::InstanceStatus { instance_id: inst.id });
        let started = crate::now();
        let result = sync::full(&self.deps, inst, &shared.progress).await;
        let outcome = match result {
            Ok(report) => {
                let json = serde_json::to_string(&report).unwrap_or_default();
                db::record_sync(&self.deps.db, inst.id, Some(started), None, true, None, &json).await?;
                if let Err(e) = evaluate::instance(&self.deps, inst.id).await {
                    tracing::error!(instance = inst.id, error = %e, "evaluation failed");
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
                    db::set_paused(&self.deps.db, inst.id, Some("auth_failed")).await?;
                }
                db::record_sync(&self.deps.db, inst.id, None, None, false, Some(e.code()), "{}").await?;
                Err(e)
            }
        };
        shared.syncing.store(false, Ordering::Relaxed);
        self.emit(Event::InstanceStatus { instance_id: inst.id });
        self.emit(Event::ItemsUpdated { instance_id: inst.id });
        outcome
    }

    async fn run(self: Arc<Self>, id: i64, mut rx: mpsc::Receiver<Control>, shared: Arc<Shared>) {
        let mut forced = false;
        let mut retry_at = 0;
        loop {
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
            let last = db::get_checkpoint(&self.deps.db, id).await.ok().and_then(|c| c.last_full_sync_at);
            let due_at = last.map_or(0, |t| t + i64::from(settings.full_sync_interval)).max(retry_at);
            let active = inst.enabled && inst.paused_reason.is_none();

            if active && (forced || now >= due_at) {
                forced = false;
                if self.sync_now(&inst).await.is_err() {
                    // Failed syncs retry after a cycle, never in a tight loop.
                    retry_at = crate::now() + i64::from(settings.cycle_interval);
                } else {
                    retry_at = 0;
                }
                continue;
            }
            forced = false;
            shared.next_sync_at.store(if active { due_at } else { 0 }, Ordering::Relaxed);
            let wait = if active { (due_at - now).clamp(1, i64::from(settings.cycle_interval)) } else { 3600 };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait as u64)) => {}
                msg = rx.recv() => match msg {
                    Some(Control::Sync) => forced = true,
                    Some(Control::Reload) => {}
                    None => break,
                },
            }
        }
        tracing::debug!(instance = id, "worker stopped");
    }
}
