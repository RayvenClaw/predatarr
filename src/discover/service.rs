//! The discovery worker (anime-discovery spec §4–§6, §9): one task runs
//! fetch → normalize → map → decide → act on a schedule, on demand, and
//! (act only) after approvals. Sonarr and Radarr writes happen only here, one
//! at a time.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{broadcast, mpsc};
use utoipa::ToSchema;

use super::anilist::AniList;
use super::arm::Arm;
use super::idlists::{self, IdList, ListName};
use super::mapping::{self, Answer, Confidence, Evidence, Mapping, WALK_MAX_HOPS, WALK_MAX_NODES};
use super::model::{Candidate, Catalog};
use super::net::{self, Endpoints, LIST_CAP, LIST_TIMEOUT, SourceError};
use super::plan::{self, Library, Libs, MovieLibrary, Plan, Resolution, State};
use super::radarr;
use super::rules::{self, RuleDef};
use super::settings::DiscoverySettings;
use super::sonarr::{self, ActError, AddOutcome, Lookup, Options};
use super::{tvmaze, wikidata, window};
use crate::BoxError;
use crate::arr::{ArrClient, MainKind, retry};
use crate::date::Date;
use crate::db::auth::audit;
use crate::db::discover::{self as db, DecisionRow, MappingRow};
use crate::db::library::{get_instance, list_instances};
use crate::hunt::Deps;

const DAY: i64 = 86_400;
/// Cached AniList relations are trusted this long.
const RELATION_TTL: i64 = 30 * DAY;
/// The sources [`SourcesHealth`] tracks, by name.
const SOURCES: [&str; 6] = ["anilist", "arm", "kometa", "fribb", "tvmaze", "wikidata"];
/// Seconds before a title approved for an instance that is away, paused or switched off is looked at
/// again.
const AWAY_RETRY: i64 = 300;
/// A failed series or movie source is asked again this soon, alone: a run is a day away.
const LISTED_RETRY: i64 = 3600;
/// Before a film Radarr knows no poster for is asked about again.
const COVER_NONE_WAIT: Duration = Duration::from_secs(3600);
/// Before a poster lookup that failed (no Radarr answered) is tried again.
const COVER_ERROR_WAIT: Duration = Duration::from_secs(120);
/// Films remembered as without a poster; a full list starts over.
const COVER_MISSES_MAX: usize = 10_000;

/// A kept copy of an instance's options answers the rule editor at once this long; an older one
/// is read again behind the answer.
const OPTIONS_FRESH: Duration = Duration::from_secs(60);
/// A copy older than this is not shown any more: the editor waits for the instance.
const OPTIONS_KEEP: Duration = Duration::from_secs(6 * 3600);
/// Instances with a kept copy (the instance cap is 50).
const OPTIONS_MAX: usize = 64;

/// An instance's options as last read, for the rule editor.
struct KeptOptions {
    /// The instance's `updated_at` when they were read.
    stamp: i64,
    at: Instant,
    options: Options,
    /// A read behind an answer is on its way.
    refreshing: bool,
}
/// The id lists' content unchanged this long → freshness warning.
pub const LIST_STALE_AFTER: i64 = 30 * DAY;

pub enum Control {
    /// Fetch, map, decide, act.
    Run,
    /// Decide and act on stored candidates (rules or mappings changed).
    Reevaluate,
    /// Act on approved decisions only.
    Act,
    /// Settings changed: recompute the schedule.
    Wake,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct SourceHealth {
    pub last_ok_at: Option<i64>,
    pub last_error_at: Option<i64>,
    /// Stable error code (no bodies, no URLs).
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct SourcesHealth {
    pub anilist: SourceHealth,
    pub arm: SourceHealth,
    pub kometa: SourceHealth,
    pub fribb: SourceHealth,
    pub tvmaze: SourceHealth,
    pub wikidata: SourceHealth,
    /// AniList has failed every attempt since then.
    pub anilist_failing_since: Option<i64>,
}

impl SourcesHealth {
    fn entry(&mut self, name: &str) -> &mut SourceHealth {
        match name {
            "anilist" => &mut self.anilist,
            "arm" => &mut self.arm,
            "kometa" => &mut self.kometa,
            "fribb" => &mut self.fribb,
            "tvmaze" => &mut self.tvmaze,
            _ => &mut self.wikidata,
        }
    }
}

/// What one run did (stored with the run, shown on the dashboard).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct RunReport {
    /// `anilist`, or none (re-evaluation only).
    pub source: Option<String>,
    /// `ok`, `partial`, `truncated` or `failed`.
    pub outcome: String,
    pub fetched: usize,
    pub skipped: usize,
    pub pages: u32,
    pub mapped: usize,
    pub unmapped: usize,
    pub matched: usize,
    pub proposed: usize,
    pub auto_approved: usize,
    pub added: usize,
    pub season_monitored: usize,
    pub failed: usize,
    /// Approved writes left waiting for the daily cap.
    pub waiting_for_cap: usize,
    /// Error codes met during the run.
    pub errors: Vec<String>,
    pub duration_ms: u64,
}

impl RunReport {
    fn error(&mut self, code: &str) {
        if !self.errors.iter().any(|e| e == code) {
            self.errors.push(code.to_owned());
        }
    }
}

/// A live update for the GUI, sent over SSE as `discovery.updated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveryEvent {
    /// `run_started`, `run_finished`, `decisions` or `settings`.
    pub phase: &'static str,
    /// The run's outcome, for `run_finished`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

/// One rule-trace line: the rule and its outcome (`match` or a miss code).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TraceLine {
    pub rule_id: i64,
    pub rule: String,
    pub result: String,
}

pub struct Discovery {
    deps: Deps,
    data_dir: PathBuf,
    endpoints: RwLock<Endpoints>,
    lists: RwLock<HashMap<ListName, Arc<IdList>>>,
    tx: Mutex<Option<mpsc::UnboundedSender<Control>>>,
    run_lock: tokio::sync::Mutex<()>,
    running: AtomicBool,
    health: Mutex<SourcesHealth>,
    libraries: Mutex<HashMap<i64, Arc<Library>>>,
    movie_libraries: Mutex<HashMap<i64, Arc<MovieLibrary>>>,
    suggest_gate: Mutex<Option<Instant>>,
    /// TMDB id → when to ask for its poster again. Held across a lookup, so they run one at a time.
    cover_misses: tokio::sync::Mutex<HashMap<i64, Instant>>,
    /// What each instance offers a rule, kept for the rule editor ([`Discovery::editor_options`]).
    options: Mutex<HashMap<i64, KeptOptions>>,
    /// Live updates (`GET /api/v1/events`).
    pub events: broadcast::Sender<DiscoveryEvent>,
}

/// A Sonarr or Radarr instance as one run sees it. Only the library of its
/// own kind is filled.
struct Target {
    client: ArrClient,
    kind: MainKind,
    lib: Library,
    movies: MovieLibrary,
    options: Option<Options>,
}

impl Target {
    fn libs(&self) -> Libs<'_> {
        match self.kind {
            MainKind::Radarr => Libs::Radarr(&self.movies),
            MainKind::Sonarr => Libs::Sonarr(&self.lib),
        }
    }

    /// Reload the snapshot after a write (best effort).
    async fn refresh(&mut self) {
        match self.kind {
            MainKind::Radarr => {
                if let Ok(m) = radarr::library(&self.client).await {
                    self.movies = m;
                }
            }
            MainKind::Sonarr => {
                if let Ok(l) = sonarr::library(&self.client).await {
                    self.lib = l;
                }
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn mapping_from_row(row: Option<&MappingRow>) -> Mapping {
    match row {
        Some(r) => Mapping {
            tvdb_id: r.tvdb_id,
            season: r.tvdb_season,
            tmdb_id: r.tmdb_id,
            via: r.via.clone(),
            confidence: Confidence::parse(&r.confidence),
            evidence: serde_json::from_str(&r.detail_json).unwrap_or_default(),
        },
        None => mapping::combine(Evidence::default()),
    }
}

fn mapping_row(id: i64, m: &Mapping, now: i64) -> MappingRow {
    MappingRow {
        anilist_id: id,
        tvdb_id: m.tvdb_id,
        tvdb_season: m.season,
        tmdb_id: m.tmdb_id,
        via: m.via.clone(),
        confidence: m.confidence.as_str().to_owned(),
        detail_json: serde_json::to_string(&m.evidence).unwrap_or_else(|_| "{}".into()),
        checked_at: now,
    }
}

pub fn parse_rules(rows: Vec<db::RuleRow>) -> Vec<(db::RuleRow, RuleDef)> {
    rows.into_iter()
        .filter_map(|r| match serde_json::from_str::<RuleDef>(&r.definition_json) {
            Ok(def) => Some((r, def)),
            Err(e) => {
                tracing::error!(rule_id = r.id, error = %e, "stored discovery rule is unreadable");
                None
            }
        })
        .collect()
}

fn expired(c: &Candidate, s: &DiscoverySettings, today: Date) -> bool {
    c.start.latest_day().is_some_and(|d| d + i64::from(s.unmapped_give_up_days) < today)
}

impl Discovery {
    pub fn new(deps: Deps, data_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            deps,
            data_dir,
            endpoints: RwLock::new(Endpoints::production()),
            lists: RwLock::default(),
            tx: Mutex::default(),
            run_lock: tokio::sync::Mutex::new(()),
            running: AtomicBool::new(false),
            health: Mutex::default(),
            libraries: Mutex::default(),
            movie_libraries: Mutex::default(),
            suggest_gate: Mutex::default(),
            cover_misses: tokio::sync::Mutex::default(),
            options: Mutex::default(),
            events: broadcast::channel(64).0,
        })
    }

    /// What an instance offers a rule, for the rule editor: the copy kept from the last read when
    /// there is one, else read now. The *arr's root folder list waits up to five seconds on a large
    /// library, and the editor asks every time it opens. A copy older than a minute is read again
    /// behind the answer; `stamp` is the instance's `updated_at`, so an edited instance starts
    /// afresh. Saving a rule and adding a title never use this: they check the live instance.
    pub async fn editor_options(
        self: &Arc<Self>,
        instance_id: i64,
        stamp: i64,
        client: &ArrClient,
    ) -> Result<Options, crate::arr::ArrError> {
        let kept = {
            let mut cache = self.options.lock().unwrap_or_else(|e| e.into_inner());
            cache.get_mut(&instance_id).filter(|c| c.stamp == stamp && c.at.elapsed() < OPTIONS_KEEP).map(|c| {
                let refresh = c.at.elapsed() >= OPTIONS_FRESH && !c.refreshing;
                c.refreshing |= refresh;
                (c.options.clone(), refresh)
            })
        };
        let Some((options, refresh)) = kept else {
            let options = sonarr::options(client).await?;
            self.note_options(instance_id, stamp, &options);
            return Ok(options);
        };
        if refresh {
            let (this, client) = (self.clone(), client.clone());
            tokio::spawn(async move {
                match sonarr::options(&client).await {
                    Ok(fresh) => this.note_options(instance_id, stamp, &fresh),
                    Err(e) => {
                        tracing::debug!(instance = instance_id, error = %e, "reading a rule's options again failed");
                        let mut cache = this.options.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(c) = cache.get_mut(&instance_id) {
                            c.refreshing = false;
                        }
                    }
                }
            });
        }
        Ok(options)
    }

    /// Keep what the instance just answered for the rule editor.
    pub fn note_options(&self, instance_id: i64, stamp: i64, options: &Options) {
        let mut cache = self.options.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= OPTIONS_MAX && !cache.contains_key(&instance_id) {
            cache.clear();
        }
        cache.insert(
            instance_id,
            KeptOptions { stamp, at: Instant::now(), options: options.clone(), refreshing: false },
        );
    }

    /// Point every source elsewhere (integration tests). Not reachable from
    /// the API or the environment.
    /// Who to contact about Wikidata requests, as that service's policy asks.
    pub fn set_contact(&self, contact: Option<&str>) {
        if let Some(c) = contact {
            let mut e = self.endpoints();
            e.agent = format!("predatarr/{} ({c})", crate::version::VERSION);
            self.set_endpoints(e);
        }
    }

    pub fn set_endpoints(&self, e: Endpoints) {
        *self.endpoints.write().unwrap_or_else(|e| e.into_inner()) = e;
    }

    fn endpoints(&self) -> Endpoints {
        self.endpoints.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn http(&self) -> &crate::arr::HttpClient {
        &self.deps.http
    }

    /// Tell open GUIs that discovery state changed. Nobody listening is fine.
    pub fn emit(&self, phase: &'static str, outcome: Option<&str>) {
        let _ = self.events.send(DiscoveryEvent { phase, outcome: outcome.map(str::to_owned) });
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn health(&self) -> SourcesHealth {
        lock(&self.health).clone()
    }

    fn ok(&self, source: &str) {
        let mut h = lock(&self.health);
        h.entry(source).last_ok_at = Some(crate::now());
        if source == "anilist" {
            h.anilist_failing_since = None;
        }
    }

    /// A success known from elsewhere (a stored list's fetch time); never moves a newer one back.
    fn seed_ok(&self, source: &str, at: i64) {
        let mut h = lock(&self.health);
        let entry = h.entry(source);
        entry.last_ok_at = entry.last_ok_at.max(Some(at));
    }

    /// A failure known from elsewhere (the last run's report); never moves a newer one back.
    fn seed_fail(&self, source: &str, code: &str, at: i64) {
        let mut h = lock(&self.health);
        let entry = h.entry(source);
        if entry.last_error_at.is_none_or(|t| t < at) {
            entry.last_error_at = Some(at);
            entry.last_error = Some(code.to_owned());
        }
    }

    /// Health lives in memory, so after a restart every source read "never" until the next run, up
    /// to a day later. Seed it from what the database remembers: the stored lists and the last
    /// run's source and errors.
    pub async fn seed_health(&self) {
        match db::id_lists(&self.deps.db).await {
            Ok(rows) => {
                for r in rows.iter().filter(|r| ListName::ALL.iter().any(|n| n.as_str() == r.name)) {
                    self.seed_ok(&r.name, r.fetched_at);
                }
            }
            Err(e) => tracing::warn!(error = %e, "reading id-list metadata failed"),
        }
        let run = match db::last_run(&self.deps.db).await {
            Ok(Some(run)) => run,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(error = %e, "reading the last discovery run failed");
                return;
            }
        };
        let Some(at) = run.finished_at else { return };
        if let Some(source) = run.source.as_deref().filter(|s| SOURCES.contains(s))
            && run.outcome.as_deref() != Some("failed")
        {
            self.seed_ok(source, at);
        }
        // Only the error codes: a report stored by an older version may lack other fields.
        let report: serde_json::Value = serde_json::from_str(&run.report_json).unwrap_or_default();
        let errors = report["errors"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str);
        for e in errors {
            if let Some((source, code)) = e.split_once(':')
                && SOURCES.contains(&source)
            {
                self.seed_fail(source, code, at);
            }
        }
    }

    fn fail(&self, source: &str, e: &SourceError, report: &mut RunReport) {
        tracing::warn!(source, error = %e, code = e.code(), "discovery source failed");
        let now = crate::now();
        let mut h = lock(&self.health);
        let entry = h.entry(source);
        entry.last_error_at = Some(now);
        entry.last_error = Some(e.code().to_owned());
        if source == "anilist" {
            h.anilist_failing_since.get_or_insert(now);
        }
        report.error(&format!("{source}:{}", e.code()));
    }

    pub fn list_entries(&self) -> HashMap<ListName, usize> {
        self.lists.read().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, v)| (*k, v.entries)).collect()
    }

    fn list_answer(&self, name: ListName, anilist_id: i64) -> Option<Answer> {
        self.lists.read().unwrap_or_else(|e| e.into_inner()).get(&name)?.by_anilist.get(&anilist_id).copied()
    }

    fn list_movie(&self, name: ListName, anilist_id: i64) -> Option<i64> {
        self.lists.read().unwrap_or_else(|e| e.into_inner()).get(&name)?.movie_by_anilist.get(&anilist_id).copied()
    }

    /// The last library snapshot of an instance (rule previews).
    pub fn cached_library(&self, instance_id: i64) -> Option<Arc<Library>> {
        lock(&self.libraries).get(&instance_id).cloned()
    }

    /// The last movie snapshot of a Radarr instance (rule previews).
    pub fn cached_movie_library(&self, instance_id: i64) -> Option<Arc<MovieLibrary>> {
        lock(&self.movie_libraries).get(&instance_id).cloned()
    }

    /// Every Sonarr snapshot held (a movie's franchise may be in any of them).
    pub fn cached_libraries(&self) -> Vec<Arc<Library>> {
        lock(&self.libraries).values().cloned().collect()
    }

    /// At most one TVDB or TMDB suggestion lookup per second (it hits the *arr's metadata proxy).
    pub fn suggest_allowed(&self) -> bool {
        let mut gate = lock(&self.suggest_gate);
        let now = Instant::now();
        if gate.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
            return false;
        }
        *gate = Some(now);
        true
    }

    /// The poster address of a film whose source lists none (Wikidata's images are not posters), asked
    /// of Radarr's metadata, which needs no key, and kept on the candidate. A page of lists asks for
    /// many at once: one lookup runs at a time, and a film without one is left alone for an hour.
    pub async fn movie_cover(&self, c: &Candidate) -> Option<String> {
        let tmdb = c.listed_tmdb.filter(|_| c.catalog == Catalog::Movies)?;
        let mut misses = self.cover_misses.lock().await;
        // A request ahead in the queue may have found it.
        if let Ok(Some(now)) = db::get_candidate(&self.deps.db, c.anilist_id).await
            && let Some(url) = now.cover_url.filter(|u| net::cover_allowed(u))
        {
            return Some(url);
        }
        let now = Instant::now();
        if misses.get(&tmdb).is_some_and(|until| *until > now) {
            return None;
        }
        let instances = list_instances(&self.deps.db).await.ok()?;
        let clients: Vec<ArrClient> = instances
            .iter()
            .filter(|i| MainKind::parse(&i.kind) == Some(MainKind::Radarr) && i.enabled && i.paused_reason.is_none())
            .filter_map(|i| crate::hunt::sync::client_for(&self.deps, i).ok())
            .collect();
        if clients.is_empty() {
            return None;
        }
        let mut wait = COVER_ERROR_WAIT;
        let mut found = None;
        for client in &clients {
            match radarr::poster(client, tmdb).await {
                Ok(poster) => {
                    wait = COVER_NONE_WAIT;
                    found = poster;
                    break;
                }
                Err(e) => tracing::debug!(error = %e, "a poster lookup failed"),
            }
        }
        if let Some(url) = found {
            return match db::set_cover_url(&self.deps.db, c.anilist_id, &url).await {
                Ok(_) => Some(url),
                Err(e) => {
                    tracing::warn!(error = %e, "could not keep a film's poster");
                    None
                }
            };
        }
        if misses.len() >= COVER_MISSES_MAX {
            misses.clear();
        }
        misses.insert(tmdb, now + wait);
        None
    }

    pub async fn settings(&self) -> Result<DiscoverySettings, sqlx::Error> {
        Ok(DiscoverySettings::from_db(db::get_settings(&self.deps.db).await?.as_deref()))
    }

    /// Hand `c` to the worker, or run it as a one-off task if no worker runs.
    pub fn trigger(self: &Arc<Self>, c: Control) {
        let tx = lock(&self.tx).clone().filter(|tx| !tx.is_closed());
        // Unbounded, so an Approve or a Run asked for during a long run is never dropped; the
        // worker merges what piled up (see `Wanted`).
        let c = match tx {
            Some(tx) => match tx.send(c) {
                Ok(()) => return,
                Err(back) => back.0,
            },
            None => c,
        };
        let me = self.clone();
        tokio::spawn(async move {
            let r = match c {
                Control::Run => me.run_once().await,
                Control::Reevaluate => me.reevaluate().await,
                Control::Act => me.act().await,
                Control::Wake => return,
            };
            me.log_outcome(r);
        });
    }

    /// When the next scheduled run is due (None while disabled).
    pub async fn next_run_at(&self, s: &DiscoverySettings) -> Result<Option<i64>, sqlx::Error> {
        if !s.discovery_enabled {
            return Ok(None);
        }
        let last = db::last_run(&self.deps.db).await?.map(|r| r.started_at);
        Ok(Some(last.map_or_else(crate::now, |t| t + i64::from(s.fetch_interval))))
    }

    /// Load stored id lists and start the worker.
    pub fn start(self: &Arc<Self>) {
        let mut tx_slot = lock(&self.tx);
        if tx_slot.as_ref().is_some_and(|tx| !tx.is_closed()) {
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        *tx_slot = Some(tx);
        tokio::spawn(self.clone().worker(rx));
    }

    async fn worker(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<Control>) {
        let me = self.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            for name in ListName::ALL {
                if let Some(list) = idlists::load(&me.data_dir, name) {
                    me.lists.write().unwrap_or_else(|e| e.into_inner()).insert(name, Arc::new(list));
                }
            }
        })
        .await;
        if let Err(e) = loaded {
            tracing::warn!(error = %e, "loading stored id lists failed");
        }
        self.seed_health().await;
        if let Err(e) = db::retry_interrupted(&self.deps.db, crate::now()).await {
            tracing::warn!(error = %e, "scheduling interrupted adds failed");
        }
        loop {
            let s = match self.settings().await {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!(error = %e, "loading discovery settings failed");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };
            let now = crate::now();
            let last = db::last_run(&self.deps.db).await.ok().flatten().map(|r| r.started_at);
            let due = last.map_or(now, |t| t + i64::from(s.fetch_interval));
            if s.discovery_enabled && now >= due {
                self.log_outcome(self.run_once().await);
                continue;
            }
            // Approved titles an *arr could not take: tried again also while discovery is switched off,
            // since a person's approval is acted on then too.
            let act_at = db::next_retry(&self.deps.db).await.ok().flatten();
            if act_at.is_some_and(|at| now >= at) {
                let r = self.act().await;
                if r.is_err() {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
                self.log_outcome(r);
                continue;
            }
            let retry = if s.discovery_enabled { self.listed_retry_at().await.ok().flatten() } else { None };
            if retry.is_some_and(|at| now >= at) {
                let r = self.retry_listed().await;
                if r.is_err() {
                    // Health did not move, so this retry is still due.
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
                self.log_outcome(r);
                continue;
            }
            let next = retry.map_or(due, |at| at.min(due));
            let wait = if s.discovery_enabled { (next - now).clamp(1, 3600) } else { 3600 };
            let wait = act_at.map_or(wait, |at| wait.min((at - now).max(1)));
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait as u64)) => {}
                msg = rx.recv() => {
                    let Some(first) = msg else { break };
                    // Everything asked for since the last turn, done once.
                    let mut wanted = Wanted::default();
                    wanted.add(first);
                    while let Ok(c) = rx.try_recv() {
                        wanted.add(c);
                    }
                    if wanted.run {
                        self.log_outcome(self.run_once().await);
                    } else if wanted.reevaluate {
                        self.log_outcome(self.reevaluate().await);
                    } else if wanted.act {
                        self.log_outcome(self.act().await);
                    }
                }
            }
        }
    }

    fn log_outcome(&self, r: Result<RunReport, BoxError>) {
        match r {
            Ok(r) => tracing::info!(
                outcome = %r.outcome, fetched = r.fetched, proposed = r.proposed, added = r.added,
                monitored = r.season_monitored, failed = r.failed, ms = r.duration_ms, "discovery run finished"
            ),
            Err(e) => tracing::error!(error = %e, "discovery run failed"),
        }
    }

    /// Fetch, map, decide, act. Runs never overlap.
    pub async fn run_once(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        self.running.store(true, Ordering::Relaxed);
        self.emit("run_started", None);
        let started = Instant::now();
        let now = crate::now();
        let run_id = match db::start_run(&self.deps.db, now).await {
            Ok(id) => id,
            Err(e) => {
                self.running.store(false, Ordering::Relaxed);
                self.emit("run_finished", Some("failed"));
                return Err(e.into());
            }
        };
        let waiting_before = self.waiting().await;
        let result = self.run_inner(now).await;
        if let (Some(before), Some(after)) = (waiting_before, self.waiting().await) {
            for _ in before..after.min(before.saturating_add(1000)) {
                crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::DiscoveryProposed));
            }
        }
        let mut report = match result {
            Ok(r) => r,
            Err(e) => {
                self.running.store(false, Ordering::Relaxed);
                self.emit("run_finished", Some("failed"));
                db::finish_run(&self.deps.db, run_id, crate::now(), None, "failed", "{}").await?;
                return Err(e);
            }
        };
        report.duration_ms = started.elapsed().as_millis() as u64;
        let json = serde_json::to_string(&report).unwrap_or_else(|_| "{}".into());
        let finished =
            db::finish_run(&self.deps.db, run_id, crate::now(), report.source.as_deref(), &report.outcome, &json).await;
        self.running.store(false, Ordering::Relaxed);
        self.emit("run_finished", Some(&report.outcome));
        finished?;
        Ok(report)
    }

    /// Titles waiting for approval; `None` when the count cannot be read (then nothing is told).
    async fn waiting(&self) -> Option<i64> {
        let counts = db::state_counts(&self.deps.db).await.ok()?;
        Some(counts.iter().filter(|(s, _)| s == State::Proposed.as_str()).map(|(_, n)| *n).sum())
    }

    async fn run_inner(&self, now: i64) -> Result<RunReport, BoxError> {
        let s = self.settings().await?;
        let e = self.endpoints();
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        let (from, to) = window::window(Date::today(), s.seasons_ahead, s.lookback_days);

        self.refresh_lists(&s, &e, now, &mut report).await;
        let mut anilist = AniList::new(&self.deps.http, &e, s.anilist_rpm);
        let candidates = self.fetch(&s, &mut anilist, from, to, &mut report).await;
        report.fetched = candidates.len();
        for c in &candidates {
            db::upsert_candidate(&self.deps.db, c, now).await?;
        }
        self.map_online(&s, &e, &mut anilist, &candidates, now, &mut report).await?;
        let listed = self.fetch_listed(&e, &[Catalog::Series, Catalog::Movies], from, to, now, &mut report).await?;
        let all: Vec<Candidate> = candidates.into_iter().chain(listed).collect();
        self.decide(&s, &all, now, &mut report).await?;
        self.act_inner(&s, now, false, &mut report).await?;
        Ok(report)
    }

    /// The catalogs whose source failed on its last ask, with when that was.
    fn failed_catalogs(&self) -> Vec<(Catalog, i64)> {
        let h = lock(&self.health);
        [(Catalog::Series, &h.tvmaze), (Catalog::Movies, &h.wikidata)]
            .into_iter()
            .filter_map(|(catalog, source)| {
                let at = source.last_error_at?;
                source.last_ok_at.is_none_or(|ok| ok < at).then_some((catalog, at))
            })
            .collect()
    }

    /// When a failed source of a catalog some enabled rule wants may be asked again. Read from
    /// health, so a restart keeps it: `seed_health` restores the last run's errors.
    pub async fn listed_retry_at(&self) -> Result<Option<i64>, sqlx::Error> {
        let failed = self.failed_catalogs();
        if failed.is_empty() {
            return Ok(None);
        }
        let rules = parse_rules(db::list_rules(&self.deps.db).await?);
        let wanted = |catalog| rules.iter().any(|(_, d)| d.enabled && d.catalog == catalog);
        Ok(failed.into_iter().filter(|(c, _)| wanted(*c)).map(|(_, at)| at + LISTED_RETRY).min())
    }

    /// Ask the failed series and movie sources again, then decide what they listed. Not a run: it
    /// leaves the daily schedule alone, and AniList and the mapping services are not asked.
    pub async fn retry_listed(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        let started = Instant::now();
        let now = crate::now();
        let s = self.settings().await?;
        let e = self.endpoints();
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        let (from, to) = window::window(Date::today(), s.seasons_ahead, s.lookback_days);
        let catalogs: Vec<Catalog> = self.failed_catalogs().into_iter().map(|(c, _)| c).collect();
        self.fetch_listed(&e, &catalogs, from, to, now, &mut report).await?;
        let candidates = db::candidates_since(&self.deps.db, from).await?;
        self.map_offline(&candidates, now).await?;
        self.decide(&s, &candidates, now, &mut report).await?;
        self.act_inner(&s, now, true, &mut report).await?;
        report.duration_ms = started.elapsed().as_millis() as u64;
        self.emit("decisions", None);
        Ok(report)
    }

    /// Series and movies, from their sources, stored and mapped: those sources name the ids. Each
    /// of `catalogs` is asked only while an enabled rule wants it. A failed one costs its own
    /// catalog.
    async fn fetch_listed(
        &self,
        e: &Endpoints,
        catalogs: &[Catalog],
        from: i64,
        to: i64,
        now: i64,
        report: &mut RunReport,
    ) -> Result<Vec<Candidate>, BoxError> {
        let rules = parse_rules(db::list_rules(&self.deps.db).await?);
        let wanted =
            |catalog| catalogs.contains(&catalog) && rules.iter().any(|(_, d)| d.enabled && d.catalog == catalog);
        let mut listed = Vec::new();
        if wanted(Catalog::Series) {
            match tvmaze::fetch(&self.deps.http, e, from, to).await {
                Ok(found) => {
                    self.ok("tvmaze");
                    report.skipped += found.skipped;
                    listed.extend(found.candidates);
                }
                Err(err) => {
                    self.fail("tvmaze", &err, report);
                    report.outcome = "partial".into();
                }
            }
        }
        if wanted(Catalog::Movies) {
            match wikidata::fetch(&self.deps.http, e, from, to).await {
                Ok(found) => {
                    self.ok("wikidata");
                    report.skipped += found.skipped;
                    listed.extend(found.candidates);
                }
                Err(err) => {
                    if matches!(err, SourceError::RateLimited(_)) && !e.agent.contains('(') {
                        tracing::warn!("Wikimedia limits clients it cannot contact: set PREDATARR_CONTACT");
                    }
                    self.fail("wikidata", &err, report);
                    report.outcome = "partial".into();
                }
            }
        }
        report.fetched += listed.len();
        for c in &listed {
            db::upsert_candidate(&self.deps.db, c, now).await?;
        }
        self.map_offline(&listed, now).await?;
        report.mapped += listed.iter().filter(|c| c.listed_tvdb.is_some() || c.listed_tmdb.is_some()).count();
        report.unmapped += listed.iter().filter(|c| c.listed_tvdb.is_none() && c.listed_tmdb.is_none()).count();
        Ok(listed)
    }

    /// Decide and act on the stored candidates of the current window.
    pub async fn reevaluate(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        let started = Instant::now();
        let now = crate::now();
        let s = self.settings().await?;
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        let (from, _) = window::window(Date::today(), s.seasons_ahead, s.lookback_days);
        let candidates = db::candidates_since(&self.deps.db, from).await?;
        self.map_offline(&candidates, now).await?;
        self.decide(&s, &candidates, now, &mut report).await?;
        self.act_inner(&s, now, true, &mut report).await?;
        report.duration_ms = started.elapsed().as_millis() as u64;
        self.emit("decisions", None);
        Ok(report)
    }

    /// Act on approved decisions only; those put off because the *arr was busy wait for their time.
    pub async fn act(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        let started = Instant::now();
        let s = self.settings().await?;
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        self.act_inner(&s, crate::now(), true, &mut report).await?;
        report.duration_ms = started.elapsed().as_millis() as u64;
        self.emit("decisions", None);
        Ok(report)
    }

    // ---- id lists ----------------------------------------------------------

    async fn refresh_lists(&self, s: &DiscoverySettings, e: &Endpoints, now: i64, report: &mut RunReport) {
        let rows: HashMap<String, db::IdListRow> = match db::id_lists(&self.deps.db).await {
            Ok(rows) => rows.into_iter().map(|r| (r.name.clone(), r)).collect(),
            Err(err) => {
                tracing::error!(error = %err, "reading id-list metadata failed");
                return;
            }
        };
        for name in ListName::ALL {
            let row = rows.get(name.as_str());
            let loaded = self.lists.read().unwrap_or_else(|e| e.into_inner()).contains_key(&name);
            if loaded && row.is_some_and(|r| r.fetched_at + i64::from(s.mapping_list_refresh) > now) {
                // Health lives in memory: after a restart a list read from disk would show "never".
                if let Some(r) = row {
                    self.seed_ok(name.as_str(), r.fetched_at);
                }
                continue;
            }
            if let Err(err) = self.refresh_list(name, e, row.filter(|_| loaded), now).await {
                self.fail(name.as_str(), &err, report);
            } else {
                self.ok(name.as_str());
            }
        }
    }

    async fn refresh_list(
        &self,
        name: ListName,
        e: &Endpoints,
        row: Option<&db::IdListRow>,
        now: i64,
    ) -> Result<(), SourceError> {
        let url = match name {
            ListName::Kometa => e.kometa.clone(),
            ListName::Fribb => e.fribb.clone(),
        };
        let etag = row.and_then(|r| r.etag.as_deref());
        let resp = net::with_retries(e.pace, || {
            net::send(&self.deps.http, reqwest::Method::GET, url.clone(), None, etag, LIST_CAP, LIST_TIMEOUT)
        })
        .await?;
        let db_err = |e: sqlx::Error| SourceError::Invalid(format!("storing list metadata: {e}"));
        if resp.status == reqwest::StatusCode::NOT_MODIFIED {
            if let Some(r) = row {
                db::put_id_list(&self.deps.db, &db::IdListRow { fetched_at: now, ..r.clone() })
                    .await
                    .map_err(db_err)?;
            }
            return Ok(());
        }
        let body = resp.body;
        let parsed = tokio::task::spawn_blocking(move || idlists::parse(name, &body).map(|l| (l, body)))
            .await
            .map_err(|e| SourceError::Invalid(e.to_string()))?
            .map_err(SourceError::Invalid)?;
        let (list, body) = parsed;
        let previous = self.list_entries().get(&name).copied().unwrap_or(0);
        if !idlists::accept_replacement(previous, list.entries) {
            return Err(SourceError::Invalid(format!(
                "{} entries after {previous}: refusing a truncated list",
                list.entries
            )));
        }
        let sha = crate::hex::encode(crate::secrets::sha256(&body));
        let data_dir = self.data_dir.clone();
        let stored = tokio::task::spawn_blocking(move || idlists::store(&data_dir, name, &body)).await;
        if let Ok(Err(err)) | Err(err) = stored.map_err(std::io::Error::other) {
            // Still used from memory; it's fetched again after a restart.
            tracing::warn!(list = name.as_str(), error = %err, "storing the id list failed");
        }
        let changed_at = match row {
            Some(r) if r.sha256 == sha => r.changed_at,
            _ => now,
        };
        let meta = db::IdListRow {
            name: name.as_str().into(),
            etag: resp.etag,
            sha256: sha,
            entries: list.entries as i64,
            fetched_at: now,
            changed_at,
        };
        db::put_id_list(&self.deps.db, &meta).await.map_err(db_err)?;
        self.lists.write().unwrap_or_else(|e| e.into_inner()).insert(name, Arc::new(list));
        Ok(())
    }

    // ---- fetch -------------------------------------------------------------

    async fn fetch(
        &self,
        s: &DiscoverySettings,
        anilist: &mut AniList<'_>,
        from: i64,
        to: i64,
        report: &mut RunReport,
    ) -> Vec<Candidate> {
        match anilist.fetch_window(from, to, s.max_pages).await {
            Ok(f) => {
                self.ok("anilist");
                report.source = Some("anilist".into());
                report.skipped = f.skipped;
                report.pages = f.pages;
                if f.partial {
                    report.outcome = "partial".into();
                } else if f.truncated {
                    report.outcome = "truncated".into();
                }
                f.candidates
            }
            Err(err) => {
                self.fail("anilist", &err, report);
                report.outcome = "failed".into();
                vec![]
            }
        }
    }

    // ---- mapping -----------------------------------------------------------

    fn lists_evidence(&self, id: i64, ev: &mut Evidence) {
        let have = self.list_entries();
        if have.contains_key(&ListName::Kometa) {
            ev.kometa = self.list_answer(ListName::Kometa, id);
        }
        if have.contains_key(&ListName::Fribb) {
            ev.fribb = self.list_answer(ListName::Fribb, id);
            ev.movie.fribb = self.list_movie(ListName::Fribb, id);
        }
    }

    /// Recompute mappings from stored evidence + manual overrides (no network).
    async fn map_offline(&self, candidates: &[Candidate], now: i64) -> Result<(), BoxError> {
        let stored = db::mappings(&self.deps.db).await?;
        let manual = db::manual_mappings(&self.deps.db).await?;
        let manual_movies = db::manual_movie_mappings(&self.deps.db).await?;
        for c in candidates {
            let mut ev = mapping_from_row(stored.get(&c.anilist_id)).evidence;
            ev.manual = manual.get(&c.anilist_id).and_then(|&(t, s)| Answer::new(Some(t), s));
            ev.movie.manual = manual_movies.get(&c.anilist_id).copied();
            let m = if c.catalog == Catalog::Anime {
                self.lists_evidence(c.anilist_id, &mut ev);
                mapping::combine_for(c.format, ev)
            } else {
                listed_mapping(c, ev)
            };
            db::put_mapping(&self.deps.db, &mapping_row(c.anilist_id, &m, now)).await?;
        }
        Ok(())
    }

    async fn map_online(
        &self,
        s: &DiscoverySettings,
        e: &Endpoints,
        anilist: &mut AniList<'_>,
        candidates: &[Candidate],
        now: i64,
        report: &mut RunReport,
    ) -> Result<(), BoxError> {
        let stored = db::mappings(&self.deps.db).await?;
        let manual = db::manual_mappings(&self.deps.db).await?;
        let manual_movies = db::manual_movie_mappings(&self.deps.db).await?;
        let today = Date::today();
        let fresh = |id: i64| {
            stored
                .get(&id)
                .is_some_and(|r| r.confidence == "confirmed" && r.checked_at + i64::from(s.mapping_list_refresh) > now)
        };
        let need: Vec<i64> = candidates
            .iter()
            .filter(|c| {
                let manual = manual.contains_key(&c.anilist_id) || manual_movies.contains_key(&c.anilist_id);
                !fresh(c.anilist_id) && !manual && !expired(c, s, today)
            })
            .map(|c| c.anilist_id)
            .collect();
        let arm = Arm::new(&self.deps.http, e);
        let mut arm_cache: HashMap<i64, Option<Answer>> = HashMap::new();
        let mut arm_movies: HashMap<i64, Option<i64>> = HashMap::new();
        let mut arm_ok = true;
        if !need.is_empty() {
            match arm.lookup(&need).await {
                Ok(answers) => {
                    self.ok("arm");
                    for (id, a) in need.iter().zip(answers) {
                        arm_cache.insert(*id, a.and_then(|a| a.tvdb));
                        arm_movies.insert(*id, a.and_then(|a| a.tmdb_movie));
                    }
                }
                Err(err) => {
                    self.fail("arm", &err, report);
                    arm_ok = false;
                }
            }
        }
        let by_id: HashMap<i64, &Candidate> = candidates.iter().map(|c| (c.anilist_id, c)).collect();
        for c in candidates {
            let mut ev = mapping_from_row(stored.get(&c.anilist_id)).evidence;
            if let Some(answer) = arm_cache.get(&c.anilist_id) {
                ev.arm = *answer;
            }
            if let Some(answer) = arm_movies.get(&c.anilist_id) {
                ev.movie.arm = *answer;
            }
            ev.manual = manual.get(&c.anilist_id).and_then(|&(t, s)| Answer::new(Some(t), s));
            ev.movie.manual = manual_movies.get(&c.anilist_id).copied();
            self.lists_evidence(c.anilist_id, &mut ev);
            ev.prequel = None;
            if !ev.has_direct() && !c.prequels.is_empty() && !expired(c, s, today) {
                ev.prequel = self
                    .walk(anilist, &arm, &c.prequels, &by_id, &mut arm_cache, &mut arm_ok, now, report)
                    .await?
                    .map(|(id, a)| mapping::PrequelAnswer { anilist_id: id, tvdb_id: a.tvdb_id, season: a.season });
            }
            let m = mapping::combine_for(c.format, ev);
            if m.tvdb_id.is_some() || m.tmdb_id.is_some() {
                report.mapped += 1;
            } else {
                report.unmapped += 1;
            }
            db::put_mapping(&self.deps.db, &mapping_row(c.anilist_id, &m, now)).await?;
        }
        Ok(())
    }

    /// Breadth-first over prequels (≤ 5 hops, ≤ 32 nodes) until one maps.
    #[allow(clippy::too_many_arguments)]
    async fn walk(
        &self,
        anilist: &mut AniList<'_>,
        arm: &Arm<'_>,
        start: &[i64],
        by_id: &HashMap<i64, &Candidate>,
        arm_cache: &mut HashMap<i64, Option<Answer>>,
        arm_ok: &mut bool,
        now: i64,
        report: &mut RunReport,
    ) -> Result<Option<(i64, Answer)>, BoxError> {
        let mut visited: HashSet<i64> = HashSet::new();
        let mut frontier: Vec<i64> = start.to_vec();
        for _ in 0..WALK_MAX_HOPS {
            frontier.retain(|id| !visited.contains(id));
            frontier.sort_unstable();
            frontier.dedup();
            frontier.truncate(WALK_MAX_NODES.saturating_sub(visited.len()));
            if frontier.is_empty() {
                break;
            }
            visited.extend(&frontier);
            let missing: Vec<i64> = frontier.iter().copied().filter(|id| !arm_cache.contains_key(id)).collect();
            if *arm_ok && !missing.is_empty() {
                match arm.lookup(&missing).await {
                    Ok(answers) => {
                        arm_cache.extend(missing.iter().zip(answers).map(|(id, a)| (*id, a.and_then(|a| a.tvdb))))
                    }
                    Err(err) => {
                        self.fail("arm", &err, report);
                        *arm_ok = false;
                    }
                }
            }
            let mut hits: Vec<(i64, Answer)> = Vec::new();
            for &id in &frontier {
                let mut ev = Evidence { arm: arm_cache.get(&id).copied().flatten(), ..Default::default() };
                self.lists_evidence(id, &mut ev);
                let m = mapping::combine(ev);
                if let (Some(tvdb_id), Confidence::Confirmed | Confidence::Inferred) = (m.tvdb_id, m.confidence) {
                    hits.push((id, Answer { tvdb_id, season: m.season }));
                }
            }
            let distinct: HashSet<i64> = hits.iter().map(|(_, a)| a.tvdb_id).collect();
            match distinct.len() {
                0 => {}
                1 => return Ok(hits.first().copied()),
                // Prequels in different series: too ambiguous to guess.
                _ => return Ok(None),
            }
            let mut relations: HashMap<i64, Vec<i64>> = HashMap::new();
            for &id in &frontier {
                if let Some(c) = by_id.get(&id) {
                    relations.insert(id, c.prequels.clone());
                }
            }
            let unknown: Vec<i64> = frontier.iter().copied().filter(|id| !relations.contains_key(id)).collect();
            relations.extend(db::prequels(&self.deps.db, &unknown, now - RELATION_TTL).await?);
            let unknown: Vec<i64> = frontier.iter().copied().filter(|id| !relations.contains_key(id)).collect();
            if !unknown.is_empty() {
                match anilist.fetch_prequels(&unknown).await {
                    Ok(fetched) => {
                        for id in &unknown {
                            let p = fetched.get(id).cloned().unwrap_or_default();
                            db::put_prequels(&self.deps.db, *id, &p, now).await?;
                            relations.insert(*id, p);
                        }
                    }
                    Err(err) => {
                        self.fail("anilist", &err, report);
                        return Ok(None);
                    }
                }
            }
            frontier = frontier.iter().filter_map(|id| relations.get(id)).flatten().copied().collect();
        }
        Ok(None)
    }

    // ---- decide ------------------------------------------------------------

    /// Load an instance of `kind` (the rule's destination kind): None if it is
    /// missing, of another kind, off, paused or unreachable.
    async fn target(&self, instance_id: i64, kind: MainKind) -> Option<Target> {
        let inst = match get_instance(&self.deps.db, instance_id).await {
            Ok(Some(i)) => i,
            _ => return None,
        };
        if MainKind::parse(&inst.kind) != Some(kind) || !inst.enabled || inst.paused_reason.is_some() {
            return None;
        }
        let client = crate::hunt::sync::client_for(&self.deps, &inst).ok()?;
        let mut target =
            Target { client, kind, lib: Library::default(), movies: MovieLibrary::default(), options: None };
        let loaded = match kind {
            MainKind::Sonarr => sonarr::library(&target.client).await.map(|lib| {
                lock(&self.libraries).insert(instance_id, Arc::new(lib.clone()));
                target.lib = lib;
            }),
            MainKind::Radarr => radarr::library(&target.client).await.map(|movies| {
                lock(&self.movie_libraries).insert(instance_id, Arc::new(movies.clone()));
                target.movies = movies;
            }),
        };
        match loaded {
            Ok(()) => Some(target),
            Err(e) => {
                tracing::warn!(instance = instance_id, kind = kind.as_str(), error = %e, "loading the library failed");
                None
            }
        }
    }

    async fn decide(
        &self,
        s: &DiscoverySettings,
        candidates: &[Candidate],
        now: i64,
        report: &mut RunReport,
    ) -> Result<(), BoxError> {
        let rules: Vec<(db::RuleRow, RuleDef)> =
            parse_rules(db::list_rules(&self.deps.db).await?).into_iter().filter(|(_, d)| d.enabled).collect();
        let existing = db::decisions(&self.deps.db).await?;
        let mappings = db::mappings(&self.deps.db).await?;
        let mut targets: HashMap<i64, Option<Target>> = HashMap::new();
        for (_, def) in &rules {
            let dest = def.dest();
            if let std::collections::hash_map::Entry::Vacant(slot) = targets.entry(dest.instance_id) {
                slot.insert(self.target(dest.instance_id, dest.kind).await);
            }
        }
        // A movie's franchise counts as in the library when any Sonarr has it.
        let mut shows: Vec<Library> = Vec::new();
        if rules.iter().any(|(_, d)| d.is_movie()) {
            for inst in list_instances(&self.deps.db).await? {
                if MainKind::parse(&inst.kind) != Some(MainKind::Sonarr) {
                    continue;
                }
                match targets.get(&inst.id) {
                    Some(Some(t)) => shows.push(t.lib.clone()),
                    Some(None) => {}
                    None => {
                        if let Some(t) = self.target(inst.id, MainKind::Sonarr).await {
                            shows.push(t.lib);
                        }
                    }
                }
            }
        }
        let today = Date::today();
        let mut auto = 0u32;
        for c in candidates {
            let previous = existing.get(&c.anilist_id);
            if previous.and_then(|d| State::parse(&d.state)).is_some_and(State::is_sticky) {
                continue;
            }
            let mapping = mapping_from_row(mappings.get(&c.anilist_id));
            let mut trace = Vec::new();
            let mut owner = None;
            let mut unavailable = None;
            for (row, def) in rules.iter().filter(|(_, d)| d.catalog == c.catalog) {
                let Some(Some(target)) = targets.get(&def.instance_id()) else {
                    trace.push(TraceLine {
                        rule_id: row.id,
                        rule: row.name.clone(),
                        result: unavailable_code(def).into(),
                    });
                    unavailable = Some(unavailable_code(def));
                    break;
                };
                let in_library = in_library(&mapping, target, &shows);
                match rules::evaluate(&def.matcher, c, in_library) {
                    Ok(()) => {
                        trace.push(TraceLine { rule_id: row.id, rule: row.name.clone(), result: "match".into() });
                        owner = Some((row, def, target));
                        break;
                    }
                    Err(miss) => trace.push(TraceLine { rule_id: row.id, rule: row.name.clone(), result: miss.into() }),
                }
            }
            let mut d = DecisionRow {
                anilist_id: c.anilist_id,
                trace_json: serde_json::to_string(&trace).unwrap_or_else(|_| "[]".into()),
                warnings_json: "[]".into(),
                updated_at: now,
                acted_at: previous.and_then(|p| p.acted_at),
                ..Default::default()
            };
            match owner {
                None if unavailable.is_some() => {
                    d.state = State::Pending.as_str().into();
                    d.reason = unavailable.map(str::to_owned);
                }
                None => {
                    d.state = State::FilteredOut.as_str().into();
                    d.reason = Some(trace.first().map_or("no_rules".to_owned(), |t| t.result.clone()));
                }
                Some((row, def, target)) => {
                    report.matched += 1;
                    let out = plan::decide(def.action, &mapping, target.libs(), expired(c, s, today));
                    d.rule_id = Some(row.id);
                    d.instance_id = Some(def.instance_id());
                    d.reason = out.reason.clone();
                    d.plan_json = out.plan.as_ref().and_then(|p| serde_json::to_string(p).ok());
                    d.warnings_json = serde_json::to_string(&out.warnings).unwrap_or_else(|_| "[]".into());
                    d.state = out.state.as_str().into();
                    if out.auto {
                        if auto < s.max_adds_per_run {
                            auto += 1;
                            report.auto_approved += 1;
                            d.state = State::Approved.as_str().into();
                            d.decided_by = Some(format!("discover:{}", row.name));
                        } else {
                            d.reason = Some("cap_reached".into());
                        }
                    }
                    if d.state == State::Proposed.as_str() {
                        report.proposed += 1;
                    }
                }
            }
            if !db::put_decision_if_open(&self.deps.db, &d).await? && d.state == State::Approved.as_str() {
                // A human decided meanwhile; this run's auto-approval didn't happen.
                report.auto_approved -= 1;
            }
        }
        Ok(())
    }

    // ---- act ---------------------------------------------------------------

    /// Settle interrupted adds, then write what is approved. With `due_only` the rows put off until
    /// later are left alone; a full run looks at them all.
    async fn act_inner(
        &self,
        s: &DiscoverySettings,
        now: i64,
        due_only: bool,
        report: &mut RunReport,
    ) -> Result<(), BoxError> {
        let mut targets: HashMap<i64, Option<Target>> = HashMap::new();
        let started = Instant::now();
        let clock = || now + started.elapsed().as_secs() as i64;
        let due = |d: &DecisionRow| !due_only || d.retry_at.is_none_or(|t| t <= now);
        // Instances that could not take a write in this pass: the rest of theirs waits a little.
        let mut busy: HashSet<i64> = HashSet::new();
        // A crash or timeout mid-POST left `adding`: a lookup says whether the *arr has it. Only when
        // it surely does not is the title approved again, and sent once more below.
        for mut d in db::decisions_in_state(&self.deps.db, State::Adding.as_str()).await?.into_iter().filter(due) {
            // A row that is not put off again below must not stay due for ever.
            if d.retry_at.take().is_some() {
                db::put_decision_from(&self.deps.db, &d, &[State::Adding.as_str()]).await?;
            }
            let Some(instance_id) = d.instance_id else { continue };
            let Some(plan) = d.plan_json.as_deref().and_then(|p| serde_json::from_str::<Plan>(p).ok()) else {
                continue;
            };
            let kind = if matches!(plan, Plan::AddMovie { .. }) { MainKind::Radarr } else { MainKind::Sonarr };
            let Some(target) = self.target_cached(&mut targets, instance_id, kind).await else {
                let at = clock() + AWAY_RETRY;
                self.put_off(&mut d, None, at).await?;
                continue;
            };
            let found = match plan {
                Plan::AddMovie { tmdb_id } => radarr::lookup(&target.client, tmdb_id).await.map(|l| match l {
                    radarr::Lookup::Exists(id) => Some(id),
                    radarr::Lookup::New(_) => None,
                }),
                _ => match plan.tvdb_id() {
                    Some(tvdb_id) => sonarr::lookup(&target.client, tvdb_id).await.map(|l| match l {
                        Lookup::Exists(id) => Some(id),
                        Lookup::New(_) => None,
                    }),
                    None => continue,
                },
            };
            match found {
                Ok(Some(id)) => {
                    d.state = State::Added.as_str().into();
                    d.reason = None;
                    d.sonarr_series_id = Some(id);
                    report.added += 1;
                }
                Ok(None) if d.attempts >= retry::MAX_ATTEMPTS => {
                    d.state = State::Failed.as_str().into();
                    d.reason = Some("add_unknown".into());
                    report.failed += 1;
                }
                Ok(None) => d.state = State::Approved.as_str().into(),
                Err(e) => {
                    report.error(e.code());
                    let at = clock() + retry::delay(d.attempts);
                    self.put_off(&mut d, None, at).await?;
                    continue;
                }
            }
            d.updated_at = now;
            db::put_decision_from(&self.deps.db, &d, &[State::Adding.as_str()]).await?;
        }

        let approved = db::decisions_in_state(&self.deps.db, State::Approved.as_str()).await?;
        let rules: HashMap<i64, RuleDef> =
            parse_rules(db::list_rules(&self.deps.db).await?).into_iter().map(|(r, d)| (r.id, d)).collect();
        let mappings = db::mappings(&self.deps.db).await?;
        for d in approved.into_iter().filter(due) {
            // Re-read: a human may have rejected or reset it since the list was loaded.
            let Some(mut d) =
                db::get_decision(&self.deps.db, d.anilist_id).await?.filter(|x| x.state == State::Approved.as_str())
            else {
                continue;
            };
            // Not due for ever: every way on from here settles it, puts it off, or leaves it to the
            // next run.
            if d.retry_at.take().is_some() {
                db::put_decision_from(&self.deps.db, &d, &[State::Approved.as_str()]).await?;
            }
            let others = db::other_writes_since(&self.deps.db, now - DAY, d.anilist_id).await?;
            if others >= i64::from(s.max_adds_per_day) {
                report.waiting_for_cap += 1;
                continue;
            }
            let Some(def) = d.rule_id.and_then(|id| rules.get(&id)) else {
                self.settle(&mut d, State::Failed, Some("rule_deleted"), now, report).await?;
                continue;
            };
            let dest = def.dest();
            let instance_id = dest.instance_id;
            let mapping = mapping_from_row(mappings.get(&d.anilist_id));
            let target_id = if def.is_movie() { mapping.tmdb_id } else { mapping.tvdb_id };
            if target_id.is_none() {
                self.settle(&mut d, State::Failed, Some("unmapped"), now, report).await?;
                continue;
            }
            if busy.contains(&instance_id) {
                let at = clock() + retry::delay(0);
                self.put_off(&mut d, None, at).await?;
                continue;
            }
            let Some(target) = self.target_cached(&mut targets, instance_id, dest.kind).await else {
                // Stays approved and is tried again.
                report.error(unavailable_code(def));
                let at = clock() + AWAY_RETRY;
                self.put_off(&mut d, Some(unavailable_code(def)), at).await?;
                continue;
            };
            let Some((resolution, warnings)) = plan::resolve_in(&mapping, target.libs()) else { continue };
            d.instance_id = Some(instance_id);
            d.warnings_json = serde_json::to_string(&warnings).unwrap_or_else(|_| "[]".into());
            let plan = match resolution {
                Resolution::Skip(reason) => {
                    self.settle(&mut d, State::Skipped, Some(reason), now, report).await?;
                    continue;
                }
                Resolution::Act(p) => p,
            };
            d.plan_json = serde_json::to_string(&plan).ok();
            let actor = d.decided_by.clone().unwrap_or_else(|| "discover".into());
            match self.execute(target, def, &plan, &mut d, now).await {
                Ok(state) => {
                    let (action, reason) = match state {
                        State::Added if def.is_movie() => {
                            report.added += 1;
                            ("discovery_movie_added", None)
                        }
                        State::Added => {
                            report.added += 1;
                            ("discovery_series_added", None)
                        }
                        State::SeasonMonitored => {
                            report.season_monitored += 1;
                            ("discovery_season_monitored", None)
                        }
                        // The POST got no answer: reconciled by lookup on the next run.
                        _ => ("discovery_add_unknown", d.reason.clone()),
                    };
                    audit(
                        &self.deps.db,
                        now,
                        &actor,
                        action,
                        Some(&format!("anilist:{}", d.anilist_id)),
                        audit_detail(&mapping, def, &d, &plan, instance_id, None),
                    )
                    .await?;
                    if state == State::Adding {
                        busy.insert(instance_id);
                        d.state = state.as_str().into();
                        d.attempts += 1;
                        let at = clock() + retry::delay(d.attempts);
                        self.put_off(&mut d, reason.as_deref(), at).await?;
                        continue;
                    }
                    self.settle(&mut d, state, reason.as_deref(), now, report).await?;
                }
                // Rejected or reset by a human while the lookups ran: nothing was written.
                Err(ActError::Precondition(WITHDRAWN)) => {}
                // The *arr is busy or away: it stays approved (or `adding`, once sent) and is tried again.
                Err(ActError::Arr(e)) if e.temporary() && d.attempts + 1 < retry::MAX_ATTEMPTS => {
                    tracing::info!(anilist_id = d.anilist_id, error = %e, "the *arr is busy; adding again later");
                    report.error(e.code());
                    busy.insert(instance_id);
                    d.attempts += 1;
                    let at = clock() + retry::delay(d.attempts);
                    self.put_off(&mut d, Some(e.code()), at).await?;
                }
                Err(e) => {
                    tracing::warn!(anilist_id = d.anilist_id, error = %e, "discovery write failed");
                    audit(
                        &self.deps.db,
                        now,
                        &actor,
                        "discovery_write_failed",
                        Some(&format!("anilist:{}", d.anilist_id)),
                        audit_detail(&mapping, def, &d, &plan, instance_id, Some(e.code())),
                    )
                    .await?;
                    report.error(e.code());
                    let code = e.code().to_owned();
                    self.settle(&mut d, State::Failed, Some(&code), now, report).await?;
                }
            }
        }
        Ok(())
    }

    async fn target_cached<'a>(
        &self,
        targets: &'a mut HashMap<i64, Option<Target>>,
        id: i64,
        kind: MainKind,
    ) -> Option<&'a mut Target> {
        if let std::collections::hash_map::Entry::Vacant(slot) = targets.entry(id) {
            slot.insert(self.target(id, kind).await);
        }
        targets.get_mut(&id).and_then(Option::as_mut).filter(|t| t.kind == kind)
    }

    /// Look at an approved or adding row again `at` that time. `reason` says why; `None` keeps the
    /// stored one.
    async fn put_off(&self, d: &mut DecisionRow, reason: Option<&str>, at: i64) -> Result<(), BoxError> {
        d.retry_at = Some(at);
        if let Some(reason) = reason {
            d.reason = Some(reason.to_owned());
        }
        db::put_decision_from(&self.deps.db, d, &[State::Approved.as_str(), State::Adding.as_str()]).await?;
        self.emit("decisions", None);
        Ok(())
    }

    async fn settle(
        &self,
        d: &mut DecisionRow,
        state: State,
        reason: Option<&str>,
        now: i64,
        report: &mut RunReport,
    ) -> Result<(), BoxError> {
        d.state = state.as_str().into();
        d.reason = reason.map(str::to_owned);
        d.updated_at = now;
        // Only the states this phase owns: a reject or reset made meanwhile stays.
        if !db::put_decision_from(&self.deps.db, d, &[State::Approved.as_str(), State::Adding.as_str()]).await? {
            return Ok(());
        }
        if state == State::Failed {
            report.failed += 1;
        }
        // Each Sonarr write shows up as it happens (the GUI coalesces bursts).
        self.emit("decisions", None);
        Ok(())
    }

    /// Run one plan. Returns the new state; `adding` stays on an unknown outcome.
    async fn execute(
        &self,
        target: &mut Target,
        def: &RuleDef,
        plan: &Plan,
        d: &mut DecisionRow,
        now: i64,
    ) -> Result<State, ActError> {
        match plan {
            Plan::AddSeries { tvdb_id } => {
                let series = match sonarr::lookup(&target.client, *tvdb_id).await? {
                    Lookup::New(series) => series,
                    // Added by hand since the library snapshot: refresh, and
                    // the next run plans against the real series.
                    Lookup::Exists(id) => {
                        d.sonarr_series_id = Some(id);
                        target.refresh().await;
                        // Sent before, with the answer lost: the *arr has carried it out by now.
                        if d.attempts > 0 && d.acted_at.is_some() {
                            return Ok(State::Added);
                        }
                        return Err(ActError::Precondition("series_exists"));
                    }
                };
                if target.options.is_none() {
                    target.options = Some(sonarr::options(&target.client).await?);
                }
                let opts = target.options.as_ref().ok_or(ActError::Precondition("options_missing"))?;
                let dest = def.sonarr.as_ref().ok_or(ActError::Precondition("wrong_plan"))?;
                let body = sonarr::add_body(&target.client, series, dest, def.catalog.series_type(), opts).await?;
                // Recorded before the POST: a crash leaves `adding`, which is
                // reconciled by lookup, never re-sent blind.
                d.state = State::Adding.as_str().into();
                d.acted_at = Some(now);
                d.updated_at = now;
                claim(&self.deps.db, d).await?;
                match sonarr::add(&target.client, &body, *tvdb_id).await? {
                    AddOutcome::Added(id) => {
                        d.sonarr_series_id = Some(id);
                        target.refresh().await;
                        Ok(State::Added)
                    }
                    AddOutcome::Unknown(e) => {
                        d.reason = Some(e.code().to_owned());
                        Ok(State::Adding)
                    }
                }
            }
            Plan::MonitorSeason { series_id, .. } | Plan::EnsureNewItems { series_id, .. } => {
                d.acted_at = Some(now);
                // No `adding` step for a modify: a last check, right before the PUT, that nobody
                // rejected or reset it during the lookups above.
                d.updated_at = now;
                claim(&self.deps.db, d).await?;
                sonarr::modify(&target.client, plan).await?;
                d.sonarr_series_id = Some(*series_id);
                target.refresh().await;
                Ok(State::SeasonMonitored)
            }
            Plan::AddMovie { tmdb_id } => {
                let movie = match radarr::lookup(&target.client, *tmdb_id).await? {
                    radarr::Lookup::New(movie) => movie,
                    // Added by hand since the snapshot: the next run skips it.
                    radarr::Lookup::Exists(id) => {
                        d.sonarr_series_id = Some(id);
                        target.refresh().await;
                        // Sent before, with the answer lost: the *arr has carried it out by now.
                        if d.attempts > 0 && d.acted_at.is_some() {
                            return Ok(State::Added);
                        }
                        return Err(ActError::Precondition("movie_exists"));
                    }
                };
                if target.options.is_none() {
                    // Radarr serves root folders, profiles and tags like Sonarr.
                    target.options = Some(sonarr::options(&target.client).await?);
                }
                let opts = target.options.as_ref().ok_or(ActError::Precondition("options_missing"))?;
                let dest = def.radarr.as_ref().ok_or(ActError::Precondition("wrong_plan"))?;
                let body = radarr::add_body(&target.client, movie, dest, opts).await?;
                // Recorded before the POST, as for series: `adding` is settled by lookup.
                d.state = State::Adding.as_str().into();
                d.acted_at = Some(now);
                d.updated_at = now;
                claim(&self.deps.db, d).await?;
                match radarr::add(&target.client, &body, *tmdb_id).await? {
                    radarr::AddOutcome::Added(id) => {
                        d.sonarr_series_id = Some(id);
                        target.refresh().await;
                        Ok(State::Added)
                    }
                    radarr::AddOutcome::Unknown(e) => {
                        d.reason = Some(e.code().to_owned());
                        Ok(State::Adding)
                    }
                }
            }
        }
    }
}

/// The requests the worker found queued, merged: a run decides and acts too, and a reevaluation
/// acts, so each turn does the widest one once. A `Wake` only makes it look at the schedule again.
#[derive(Default)]
struct Wanted {
    run: bool,
    reevaluate: bool,
    act: bool,
}

impl Wanted {
    fn add(&mut self, c: Control) {
        match c {
            Control::Run => self.run = true,
            Control::Reevaluate => self.reevaluate = true,
            Control::Act => self.act = true,
            Control::Wake => {}
        }
    }
}

/// The act phase's code for a decision a human rejected or reset while it ran.
const WITHDRAWN: &str = "withdrawn";

/// Writes the act phase's next step only while the decision is still approved, so the *arr is
/// never written for one a human withdrew during the lookups.
async fn claim(pool: &sqlx::SqlitePool, d: &DecisionRow) -> Result<(), ActError> {
    match db::put_decision_from(pool, d, &[State::Approved.as_str()]).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(ActError::Precondition(WITHDRAWN)),
        Err(_) => Err(ActError::Precondition("storage_failed")),
    }
}

/// The mapping of a series or a film: its source names the id, so there is nothing to look up, and
/// a hand-picked one still wins. Without an id it waits: TVmaze often learns a TVDB id later.
fn listed_mapping(c: &Candidate, evidence: Evidence) -> Mapping {
    if evidence.manual.is_some() || evidence.movie.manual.is_some() {
        return mapping::combine_for(c.format, evidence);
    }
    let found = c.listed_tvdb.is_some() || c.listed_tmdb.is_some();
    Mapping {
        tvdb_id: c.listed_tvdb,
        season: c.listed_season,
        tmdb_id: c.listed_tmdb,
        via: if found { c.source.as_str().to_owned() } else { "none".to_owned() },
        confidence: if found { Confidence::Confirmed } else { Confidence::Unmapped },
        evidence,
    }
}

/// The trace and reason code when a rule's instance can't be loaded.
fn unavailable_code(def: &RuleDef) -> &'static str {
    if def.is_movie() { "radarr_unavailable" } else { "sonarr_unavailable" }
}

/// Whether a candidate's franchise is in the library, for `library_only`
/// sequels. A show: its series is in the rule's Sonarr. A movie: the film is in
/// the rule's Radarr, or its franchise's series is in any Sonarr.
fn in_library(mapping: &Mapping, target: &Target, shows: &[Library]) -> bool {
    match target.kind {
        MainKind::Sonarr => mapping.tvdb_id.is_some_and(|t| target.lib.has(t)),
        MainKind::Radarr => {
            mapping.tmdb_id.is_some_and(|t| target.movies.has(t))
                || mapping.franchise_tvdb().is_some_and(|t| shows.iter().any(|l| l.has(t)))
        }
    }
}

/// The audit detail of a discovery write: what it was about and where.
fn audit_detail(
    mapping: &Mapping,
    def: &RuleDef,
    d: &DecisionRow,
    plan: &Plan,
    instance_id: i64,
    code: Option<&str>,
) -> serde_json::Value {
    let mut v = if def.is_movie() {
        json!({ "tmdb_id": mapping.tmdb_id, "movie_id": d.sonarr_series_id })
    } else {
        json!({ "tvdb_id": mapping.tvdb_id, "series_id": d.sonarr_series_id })
    };
    v["plan"] = json!(plan);
    v["instance_id"] = json!(instance_id);
    if let Some(code) = code {
        v["code"] = json!(code);
    }
    v
}
