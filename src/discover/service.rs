//! The discovery worker (anime-discovery spec §4–§6, §9): one task runs
//! fetch → normalize → map → decide → act on a schedule, on demand, and
//! (act only) after approvals. Sonarr writes happen only here, one at a time.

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
use super::arm::{Arm, IdKind};
use super::idlists::{self, IdList, ListName};
use super::mapping::{self, Answer, Confidence, Evidence, Mapping, WALK_MAX_HOPS, WALK_MAX_NODES};
use super::model::{Candidate, Source};
use super::net::{self, Endpoints, LIST_CAP, LIST_TIMEOUT, SourceError};
use super::plan::{self, Library, Plan, Resolution, State};
use super::rules::{self, RuleDef};
use super::settings::DiscoverySettings;
use super::sonarr::{self, ActError, AddOutcome, Lookup, Options};
use super::{fallback, window};
use crate::BoxError;
use crate::arr::{ArrClient, ArrKind};
use crate::db::auth::audit;
use crate::db::discover::{self as db, DecisionRow, MappingRow};
use crate::db::library::get_instance;
use crate::hunt::Deps;

const DAY: i64 = 86_400;
/// Cached AniList relations are trusted this long.
const RELATION_TTL: i64 = 30 * DAY;
/// The sources [`SourcesHealth`] tracks, by name.
const SOURCES: [&str; 6] = ["anilist", "kitsu", "jikan", "arm", "kometa", "fribb"];
/// The id lists' content unchanged this long → freshness warning.
pub const LIST_STALE_AFTER: i64 = 30 * DAY;

pub enum Control {
    /// Fetch, map, decide, act. `backups` also searches the fallback sources.
    Run { backups: bool },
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
    pub kitsu: SourceHealth,
    pub jikan: SourceHealth,
    pub arm: SourceHealth,
    pub kometa: SourceHealth,
    pub fribb: SourceHealth,
    /// AniList has failed every attempt since then.
    pub anilist_failing_since: Option<i64>,
}

impl SourcesHealth {
    fn entry(&mut self, name: &str) -> &mut SourceHealth {
        match name {
            "anilist" => &mut self.anilist,
            "kitsu" => &mut self.kitsu,
            "jikan" => &mut self.jikan,
            "arm" => &mut self.arm,
            "kometa" => &mut self.kometa,
            _ => &mut self.fribb,
        }
    }
}

/// What one run did (stored with the run, shown on the dashboard).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct RunReport {
    /// `anilist`, `kitsu`, `jikan`, or none (re-evaluation only).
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
    tx: Mutex<Option<mpsc::Sender<Control>>>,
    run_lock: tokio::sync::Mutex<()>,
    running: AtomicBool,
    health: Mutex<SourcesHealth>,
    libraries: Mutex<HashMap<i64, Arc<Library>>>,
    suggest_gate: Mutex<Option<Instant>>,
    /// Live updates (`GET /api/v1/events`).
    pub events: broadcast::Sender<DiscoveryEvent>,
}

/// A Sonarr instance as one run sees it.
struct Target {
    client: ArrClient,
    lib: Library,
    options: Option<Options>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn mapping_from_row(row: Option<&MappingRow>) -> Mapping {
    match row {
        Some(r) => Mapping {
            tvdb_id: r.tvdb_id,
            season: r.tvdb_season,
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

fn today() -> time::Date {
    time::OffsetDateTime::now_utc().date()
}

fn expired(c: &Candidate, s: &DiscoverySettings, today: time::Date) -> bool {
    c.start.latest_day().is_some_and(|d| d + time::Duration::days(i64::from(s.unmapped_give_up_days)) < today)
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
            suggest_gate: Mutex::default(),
            events: broadcast::channel(64).0,
        })
    }

    /// Point every source elsewhere (integration tests). Not reachable from
    /// the API or the environment.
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

    /// Backdate the start of an AniList outage (tests; also lets an operator
    /// force the fallback sources through a debugger-free code path).
    pub fn mark_anilist_failing_since(&self, at: i64) {
        lock(&self.health).anilist_failing_since = Some(at);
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

    fn mal_to_anilist(&self, mal_id: i64) -> Option<i64> {
        let lists = self.lists.read().unwrap_or_else(|e| e.into_inner());
        ListName::ALL.iter().find_map(|n| lists.get(n)?.mal_to_anilist.get(&mal_id).copied())
    }

    /// The last library snapshot of an instance (rule previews).
    pub fn cached_library(&self, instance_id: i64) -> Option<Arc<Library>> {
        lock(&self.libraries).get(&instance_id).cloned()
    }

    /// At most one TVDB suggestion lookup per second (it hits Sonarr's metadata proxy).
    pub fn suggest_allowed(&self) -> bool {
        let mut gate = lock(&self.suggest_gate);
        let now = Instant::now();
        if gate.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
            return false;
        }
        *gate = Some(now);
        true
    }

    pub async fn settings(&self) -> Result<DiscoverySettings, sqlx::Error> {
        Ok(DiscoverySettings::from_db(db::get_settings(&self.deps.db).await?.as_deref()))
    }

    /// Hand `c` to the worker, or run it as a one-off task if no worker runs.
    pub fn trigger(self: &Arc<Self>, c: Control) {
        let tx = lock(&self.tx).clone().filter(|tx| !tx.is_closed());
        if let Some(tx) = tx {
            if tx.try_send(c).is_err() {
                tracing::debug!("discovery worker busy; request dropped");
            }
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let r = match c {
                Control::Run { backups } => me.run_once_with(backups).await,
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
        let (tx, rx) = mpsc::channel(8);
        *tx_slot = Some(tx);
        tokio::spawn(self.clone().worker(rx));
    }

    async fn worker(self: Arc<Self>, mut rx: mpsc::Receiver<Control>) {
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
            let wait = if s.discovery_enabled { (due - now).clamp(1, 3600) } else { 3600 };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait as u64)) => {}
                msg = rx.recv() => match msg {
                    Some(Control::Run { backups }) => self.log_outcome(self.run_once_with(backups).await),
                    Some(Control::Reevaluate) => self.log_outcome(self.reevaluate().await),
                    Some(Control::Act) => self.log_outcome(self.act().await),
                    Some(Control::Wake) => {}
                    None => break,
                },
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
        self.run_once_with(false).await
    }

    /// A run that, with `backups`, also searches Kitsu and Jikan whatever AniList
    /// answered and whether or not their fallback settings are on.
    pub async fn run_once_with(&self, backups: bool) -> Result<RunReport, BoxError> {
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
        let result = self.run_inner(now, backups).await;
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

    async fn run_inner(&self, now: i64, backups: bool) -> Result<RunReport, BoxError> {
        let s = self.settings().await?;
        let e = self.endpoints();
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        let (from, to) = window::window(today(), s.seasons_ahead, s.lookback_days);

        self.refresh_lists(&s, &e, now, &mut report).await;
        let mut anilist = AniList::new(&self.deps.http, &e, s.anilist_rpm);
        let candidates = self.fetch(&s, &e, &mut anilist, from, to, now, backups, &mut report).await?;
        report.fetched = candidates.len();
        for c in &candidates {
            db::upsert_candidate(&self.deps.db, c, now).await?;
        }
        self.map_online(&s, &e, &mut anilist, &candidates, now, &mut report).await?;
        self.decide(&s, &candidates, now, &mut report).await?;
        self.act_inner(&s, now, &mut report).await?;
        Ok(report)
    }

    /// Decide and act on the stored candidates of the current window.
    pub async fn reevaluate(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        let started = Instant::now();
        let now = crate::now();
        let s = self.settings().await?;
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        let (from, _) = window::window(today(), s.seasons_ahead, s.lookback_days);
        let candidates = db::candidates_since(&self.deps.db, from).await?;
        self.map_offline(&candidates, now).await?;
        self.decide(&s, &candidates, now, &mut report).await?;
        self.act_inner(&s, now, &mut report).await?;
        report.duration_ms = started.elapsed().as_millis() as u64;
        self.emit("decisions", None);
        Ok(report)
    }

    /// Act on approved decisions only.
    pub async fn act(&self) -> Result<RunReport, BoxError> {
        let _guard = self.run_lock.lock().await;
        let started = Instant::now();
        let s = self.settings().await?;
        let mut report = RunReport { outcome: "ok".into(), ..Default::default() };
        self.act_inner(&s, crate::now(), &mut report).await?;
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

    #[allow(clippy::too_many_arguments)]
    async fn fetch(
        &self,
        s: &DiscoverySettings,
        e: &Endpoints,
        anilist: &mut AniList<'_>,
        from: i64,
        to: i64,
        now: i64,
        backups: bool,
        report: &mut RunReport,
    ) -> Result<Vec<Candidate>, BoxError> {
        let mut found = Vec::new();
        let mut anilist_ok = false;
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
                if !backups {
                    return Ok(f.candidates);
                }
                found = f.candidates;
                anilist_ok = true;
            }
            Err(err) => self.fail("anilist", &err, report),
        }
        if !anilist_ok && !backups {
            let since = self.health().anilist_failing_since.unwrap_or(now);
            if now - since < i64::from(s.source_failover_after) {
                report.outcome = "failed".into();
                return Ok(vec![]);
            }
        }
        let attempts: [(bool, Source); 2] = [(s.kitsu_fallback, Source::Kitsu), (s.jikan_fallback, Source::Jikan)];
        for (enabled, source) in attempts {
            if !enabled && !backups {
                continue;
            }
            let fetched = match source {
                Source::Kitsu => fallback::kitsu(&self.deps.http, e, from, to, s.max_pages).await,
                _ => fallback::jikan(&self.deps.http, e, from, to, s.max_pages).await,
            };
            match fetched {
                Ok(f) => {
                    self.ok(source.as_str());
                    let outcome = if f.partial {
                        "partial"
                    } else if f.truncated {
                        "truncated"
                    } else {
                        "ok"
                    };
                    if !backups {
                        report.source = Some(source.as_str().into());
                        report.skipped = f.skipped;
                        report.outcome = outcome.into();
                        return self.resolve_fallback(e, f.items, report).await;
                    }
                    // A forced search adds to AniList's list: the first source to answer
                    // names the run when AniList did not, and a cut-short backup is told.
                    if !anilist_ok && report.source.is_none() {
                        report.source = Some(source.as_str().into());
                        report.outcome = outcome.into();
                    } else if outcome != "ok" && report.outcome == "ok" {
                        report.outcome = outcome.into();
                    }
                    report.skipped += f.skipped;
                    for c in self.resolve_fallback(e, f.items, report).await? {
                        if !found.iter().any(|x| x.anilist_id == c.anilist_id) {
                            found.push(c);
                        }
                    }
                }
                Err(err) => self.fail(source.as_str(), &err, report),
            }
        }
        if found.is_empty() && !anilist_ok {
            report.outcome = "failed".into();
        }
        Ok(found)
    }

    /// Give fallback records their AniList id (ARM, then the lists); prefer
    /// the richer stored AniList record when there is one.
    async fn resolve_fallback(
        &self,
        e: &Endpoints,
        items: Vec<fallback::Partial>,
        report: &mut RunReport,
    ) -> Result<Vec<Candidate>, BoxError> {
        let arm = Arm::new(&self.deps.http, e);
        let mut out = Vec::new();
        let (kitsu, jikan): (Vec<_>, Vec<_>) = items.into_iter().partition(|p| p.candidate.kitsu_id.is_some());
        let groups = [(IdKind::Kitsu, kitsu), (IdKind::Myanimelist, jikan)];
        for (kind, group) in groups {
            if group.is_empty() {
                continue;
            }
            let ids: Vec<i64> = group
                .iter()
                .map(|p| if kind == IdKind::Kitsu { p.candidate.kitsu_id } else { p.candidate.mal_id }.unwrap_or(0))
                .collect();
            let answers = match arm.lookup(kind, &ids).await {
                Ok(a) => a,
                Err(err) => {
                    self.fail("arm", &err, report);
                    vec![None; ids.len()]
                }
            };
            for (p, answer) in group.into_iter().zip(answers) {
                let mut c = p.candidate;
                let anilist = answer.and_then(|a| a.anilist).or_else(|| c.mal_id.and_then(|m| self.mal_to_anilist(m)));
                let Some(id) = anilist else {
                    report.skipped += 1;
                    continue;
                };
                match db::get_candidate(&self.deps.db, id).await? {
                    Some(stored) if stored.source == Source::Anilist => out.push(stored),
                    _ => {
                        c.anilist_id = id;
                        c.mal_id = c.mal_id.or(answer.and_then(|a| a.myanimelist));
                        c.kitsu_id = c.kitsu_id.or(answer.and_then(|a| a.kitsu));
                        out.push(c);
                    }
                }
            }
        }
        Ok(out)
    }

    // ---- mapping -----------------------------------------------------------

    fn lists_evidence(&self, id: i64, ev: &mut Evidence) {
        let have = self.list_entries();
        if have.contains_key(&ListName::Kometa) {
            ev.kometa = self.list_answer(ListName::Kometa, id);
        }
        if have.contains_key(&ListName::Fribb) {
            ev.fribb = self.list_answer(ListName::Fribb, id);
        }
    }

    /// Recompute mappings from stored evidence + manual overrides (no network).
    async fn map_offline(&self, candidates: &[Candidate], now: i64) -> Result<(), BoxError> {
        let stored = db::mappings(&self.deps.db).await?;
        let manual = db::manual_mappings(&self.deps.db).await?;
        for c in candidates {
            let mut ev = mapping_from_row(stored.get(&c.anilist_id)).evidence;
            ev.manual = manual.get(&c.anilist_id).and_then(|&(t, s)| Answer::new(Some(t), s));
            self.lists_evidence(c.anilist_id, &mut ev);
            let m = mapping::combine(ev);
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
        let today = today();
        let fresh = |id: i64| {
            stored
                .get(&id)
                .is_some_and(|r| r.confidence == "confirmed" && r.checked_at + i64::from(s.mapping_list_refresh) > now)
        };
        let need: Vec<i64> = candidates
            .iter()
            .filter(|c| !fresh(c.anilist_id) && !manual.contains_key(&c.anilist_id) && !expired(c, s, today))
            .map(|c| c.anilist_id)
            .collect();
        let arm = Arm::new(&self.deps.http, e);
        let mut arm_cache: HashMap<i64, Option<Answer>> = HashMap::new();
        let mut arm_ok = true;
        if !need.is_empty() {
            match arm.lookup(IdKind::Anilist, &need).await {
                Ok(answers) => {
                    self.ok("arm");
                    arm_cache.extend(need.iter().zip(answers).map(|(id, a)| (*id, a.and_then(|a| a.tvdb))));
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
            ev.manual = manual.get(&c.anilist_id).and_then(|&(t, s)| Answer::new(Some(t), s));
            self.lists_evidence(c.anilist_id, &mut ev);
            ev.prequel = None;
            if !ev.has_direct() && !c.prequels.is_empty() && !expired(c, s, today) {
                ev.prequel = self
                    .walk(anilist, &arm, &c.prequels, &by_id, &mut arm_cache, &mut arm_ok, now, report)
                    .await?
                    .map(|(id, a)| mapping::PrequelAnswer { anilist_id: id, tvdb_id: a.tvdb_id, season: a.season });
            }
            let m = mapping::combine(ev);
            if m.tvdb_id.is_some() {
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
                match arm.lookup(IdKind::Anilist, &missing).await {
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

    async fn target(&self, instance_id: i64) -> Option<Target> {
        let inst = match get_instance(&self.deps.db, instance_id).await {
            Ok(Some(i)) => i,
            _ => return None,
        };
        if ArrKind::parse(&inst.kind) != Some(ArrKind::Sonarr) || !inst.enabled || inst.paused_reason.is_some() {
            return None;
        }
        let client = crate::hunt::sync::client_for(&self.deps, &inst).ok()?;
        match sonarr::library(&client).await {
            Ok(lib) => {
                lock(&self.libraries).insert(instance_id, Arc::new(lib.clone()));
                Some(Target { client, lib, options: None })
            }
            Err(e) => {
                tracing::warn!(instance = instance_id, error = %e, "loading the Sonarr library failed");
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
            let id = def.sonarr.instance_id;
            if let std::collections::hash_map::Entry::Vacant(slot) = targets.entry(id) {
                slot.insert(self.target(id).await);
            }
        }
        let today = today();
        let mut auto = 0u32;
        for c in candidates {
            let previous = existing.get(&c.anilist_id);
            if previous.and_then(|d| State::parse(&d.state)).is_some_and(State::is_sticky) {
                continue;
            }
            let mapping = mapping_from_row(mappings.get(&c.anilist_id));
            let mut trace = Vec::new();
            let mut owner = None;
            let mut unavailable = false;
            for (row, def) in &rules {
                let Some(Some(target)) = targets.get(&def.sonarr.instance_id) else {
                    trace.push(TraceLine {
                        rule_id: row.id,
                        rule: row.name.clone(),
                        result: "sonarr_unavailable".into(),
                    });
                    unavailable = true;
                    break;
                };
                let in_library = mapping.tvdb_id.is_some_and(|t| target.lib.has(t));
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
                None if unavailable => {
                    d.state = State::Pending.as_str().into();
                    d.reason = Some("sonarr_unavailable".into());
                }
                None => {
                    d.state = State::FilteredOut.as_str().into();
                    d.reason = Some(trace.first().map_or("no_rules".to_owned(), |t| t.result.clone()));
                }
                Some((row, def, target)) => {
                    report.matched += 1;
                    let out = plan::decide(c, def.action, &mapping, &target.lib, expired(c, s, today));
                    d.rule_id = Some(row.id);
                    d.instance_id = Some(def.sonarr.instance_id);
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

    async fn act_inner(&self, s: &DiscoverySettings, now: i64, report: &mut RunReport) -> Result<(), BoxError> {
        let mut targets: HashMap<i64, Option<Target>> = HashMap::new();
        // A crash or timeout mid-POST left `adding`: settle it by lookup, never by re-sending.
        for mut d in db::decisions_in_state(&self.deps.db, State::Adding.as_str()).await? {
            let Some(instance_id) = d.instance_id else { continue };
            let Some(tvdb_id) =
                d.plan_json.as_deref().and_then(|p| serde_json::from_str::<Plan>(p).ok()).map(|p| p.tvdb_id())
            else {
                continue;
            };
            let Some(target) = self.target_cached(&mut targets, instance_id).await else { continue };
            match sonarr::lookup(&target.client, tvdb_id).await {
                Ok(Lookup::Exists(id)) => {
                    d.state = State::Added.as_str().into();
                    d.reason = None;
                    d.sonarr_series_id = Some(id);
                    report.added += 1;
                }
                Ok(Lookup::New(_)) => {
                    d.state = State::Failed.as_str().into();
                    d.reason = Some("add_unknown".into());
                    report.failed += 1;
                }
                Err(e) => {
                    report.error(e.code());
                    continue;
                }
            }
            d.updated_at = now;
            db::put_decision(&self.deps.db, &d).await?;
        }

        let approved = db::decisions_in_state(&self.deps.db, State::Approved.as_str()).await?;
        let rules: HashMap<i64, RuleDef> =
            parse_rules(db::list_rules(&self.deps.db).await?).into_iter().map(|(r, d)| (r.id, d)).collect();
        let mappings = db::mappings(&self.deps.db).await?;
        for d in approved {
            // Re-read: a human may have rejected or reset it since the list was loaded.
            let Some(mut d) =
                db::get_decision(&self.deps.db, d.anilist_id).await?.filter(|x| x.state == State::Approved.as_str())
            else {
                continue;
            };
            if db::writes_since(&self.deps.db, now - DAY).await? >= i64::from(s.max_adds_per_day) {
                report.waiting_for_cap += 1;
                continue;
            }
            let Some(def) = d.rule_id.and_then(|id| rules.get(&id)) else {
                self.settle(&mut d, State::Failed, Some("rule_deleted"), now, report).await?;
                continue;
            };
            let instance_id = def.sonarr.instance_id;
            let mapping = mapping_from_row(mappings.get(&d.anilist_id));
            let Some(tvdb_id) = mapping.tvdb_id else {
                self.settle(&mut d, State::Failed, Some("unmapped"), now, report).await?;
                continue;
            };
            let Some(target) = self.target_cached(&mut targets, instance_id).await else {
                // Stays approved; the next run tries again.
                report.error("sonarr_unavailable");
                continue;
            };
            let (resolution, warnings) = plan::resolve(tvdb_id, mapping.season, &target.lib);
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
                        json!({ "tvdb_id": tvdb_id, "series_id": d.sonarr_series_id, "plan": plan, "instance_id": instance_id }),
                    )
                    .await?;
                    self.settle(&mut d, state, reason.as_deref(), now, report).await?;
                }
                Err(e) => {
                    tracing::warn!(anilist_id = d.anilist_id, error = %e, "discovery write failed");
                    audit(
                        &self.deps.db,
                        now,
                        &actor,
                        "discovery_write_failed",
                        Some(&format!("anilist:{}", d.anilist_id)),
                        json!({ "tvdb_id": tvdb_id, "code": e.code(), "plan": plan, "instance_id": instance_id }),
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
    ) -> Option<&'a mut Target> {
        if let std::collections::hash_map::Entry::Vacant(slot) = targets.entry(id) {
            slot.insert(self.target(id).await);
        }
        targets.get_mut(&id).and_then(Option::as_mut)
    }

    async fn settle(
        &self,
        d: &mut DecisionRow,
        state: State,
        reason: Option<&str>,
        now: i64,
        report: &mut RunReport,
    ) -> Result<(), BoxError> {
        if state == State::Failed {
            report.failed += 1;
        }
        d.state = state.as_str().into();
        d.reason = reason.map(str::to_owned);
        d.updated_at = now;
        db::put_decision(&self.deps.db, d).await?;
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
                        if let Ok(lib) = sonarr::library(&target.client).await {
                            target.lib = lib;
                        }
                        return Err(ActError::Precondition("series_exists"));
                    }
                };
                if target.options.is_none() {
                    target.options = Some(sonarr::options(&target.client).await?);
                }
                let opts = target.options.as_ref().ok_or(ActError::Precondition("options_missing"))?;
                let body = sonarr::add_body(&target.client, series, &def.sonarr, opts).await?;
                // Recorded before the POST: a crash leaves `adding`, which is
                // reconciled by lookup, never re-sent blind.
                d.state = State::Adding.as_str().into();
                d.acted_at = Some(now);
                d.updated_at = now;
                db::put_decision(&self.deps.db, d).await.map_err(|_| ActError::Precondition("storage_failed"))?;
                match sonarr::add(&target.client, &body, *tvdb_id).await? {
                    AddOutcome::Added(id) => {
                        d.sonarr_series_id = Some(id);
                        if let Ok(lib) = sonarr::library(&target.client).await {
                            target.lib = lib;
                        }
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
                sonarr::modify(&target.client, plan).await?;
                d.sonarr_series_id = Some(*series_id);
                if let Ok(lib) = sonarr::library(&target.client).await {
                    target.lib = lib;
                }
                Ok(State::SeasonMonitored)
            }
        }
    }
}
