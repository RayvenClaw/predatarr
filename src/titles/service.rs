//! The running title service: the swapped-in index, the per-instance switches, and the renaming
//! and counting the proxy does with them (docs/specs/language-titles.md §6, §7).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::Notify;

use super::index::{Ctx, IdKind, MediaKind, TitleIndex, Verdict, Why};
use super::lang::Langs;
use super::normalize::Scratch;
use super::sources::{imdb, wikidata};
use crate::arr::HttpClient;
use crate::db::library as lib_db;
use crate::db::titles as db;
use crate::indexers::params::{Kind, Mode, Query};
use crate::indexers::xml::{AMBIGUOUS_TITLE, ORIGINAL_TITLE, Page, WOULD_TITLE};
use crate::settings::{InstanceSettings, TitleRewrite};

static CHANGED: Notify = Notify::const_new();

/// The library or a setting changed: rebuild the index soon. Cheap, callable from anywhere.
pub fn changed() {
    CHANGED.notify_one();
}

/// Debounce between a change and the rebuild it causes.
const REBUILD_DELAY: Duration = Duration::from_millis(1500);
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// Rename log rows kept per instance.
const LOG_KEEP: i64 = 200;
/// Rename log rows buffered between two flushes.
const LOG_PENDING_MAX: usize = 100;

/// What an instance asked for.
#[derive(Debug, Clone, Copy)]
pub struct InstSettings {
    pub kind: MediaKind,
    pub rewrite: TitleRewrite,
    pub expand: bool,
    pub max_extra: usize,
    pub langs: Langs,
}

/// One immutable snapshot: the index and the switches it was built for.
#[derive(Default)]
pub struct State {
    pub index: TitleIndex,
    pub instances: HashMap<i64, InstSettings>,
    pub generation: u64,
}

#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    expanded: u64,
    extra_queries: u64,
    renamed: u64,
    would_rename: u64,
    ambiguous: u64,
}

struct LogRow {
    instance_id: i64,
    media_id: i64,
    applied: bool,
    original: String,
    renamed: String,
}

#[derive(Default)]
struct Pending {
    counts: HashMap<(i64, i64, i64), Counts>,
    log: Vec<LogRow>,
}

pub struct Titles {
    db: SqlitePool,
    http: HttpClient,
    imdb_base: Mutex<String>,
    running: AtomicBool,
    wd_running: AtomicBool,
    wikidata: Mutex<(String, Duration)>,
    contact: Option<String>,
    state: RwLock<Arc<State>>,
    pending: Mutex<Pending>,
    generation: AtomicU64,
}

fn in_kind_range(kind: MediaKind, categories: &[u32]) -> bool {
    categories.is_empty()
        || categories.iter().any(|c| match kind {
            MediaKind::Movie => (2000..3000).contains(c),
            MediaKind::Series => (5000..6000).contains(c),
        })
}

impl State {
    /// The library item a search is about: by the ids the *arr sent, else by its text.
    pub fn resolve(&self, instance_id: i64, q: &Query, sc: &mut Scratch) -> Option<u32> {
        let id = |s: &Option<String>| s.as_deref().and_then(|s| s.parse::<u64>().ok());
        let by_id = [(IdKind::Tvdb, id(&q.tvdbid)), (IdKind::Tmdb, id(&q.tmdbid)), (IdKind::Imdb, id(&q.imdbid))]
            .into_iter()
            .find_map(|(k, v)| v.and_then(|v| self.index.by_external_id(instance_id, k, v)));
        by_id.or_else(|| q.q.as_deref().and_then(|t| self.index.resolve_text(instance_id, t, sc)))
    }
}

impl Titles {
    pub fn new(db: SqlitePool, http: HttpClient, contact: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            db,
            http,
            imdb_base: Mutex::new(imdb::BASE.to_owned()),
            running: AtomicBool::new(false),
            wd_running: AtomicBool::new(false),
            wikidata: Mutex::new((wikidata::BASE.to_owned(), Duration::from_secs(2))),
            contact,
            state: RwLock::new(Arc::new(State::default())),
            pending: Mutex::default(),
            generation: AtomicU64::new(0),
        })
    }

    pub fn snapshot(&self) -> Arc<State> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Build the index from the database and swap it in. Instances without `titles_enabled` are
    /// left out, so a library that did not ask for this costs nothing.
    pub async fn rebuild(&self) -> Result<(), sqlx::Error> {
        let mut instances = HashMap::new();
        for inst in lib_db::list_instances(&self.db).await? {
            let s = InstanceSettings::from_db(&inst.settings_json);
            if !inst.enabled || !s.titles_enabled {
                continue;
            }
            let kind = if inst.kind == "radarr" { MediaKind::Movie } else { MediaKind::Series };
            instances.insert(
                inst.id,
                InstSettings {
                    kind,
                    rewrite: s.titles_rewrite,
                    expand: s.titles_expand,
                    max_extra: s.titles_max_extra_queries as usize,
                    langs: Langs::from_settings(&s),
                },
            );
        }
        let ids: Vec<(i64, Langs)> = instances.iter().map(|(id, s)| (*id, s.langs)).collect();
        let inputs = db::load_inputs(&self.db, &ids).await?;
        let index = tokio::task::spawn_blocking(move || {
            let mut idx = TitleIndex::build(inputs);
            idx = idx.finish();
            idx
        })
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::info!(items = index.len(), keys = index.key_count(), generation, "title index built");
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(State { index, instances, generation });
        Ok(())
    }

    /// Background work: rebuild after changes, write the counters out.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.rebuild().await {
                tracing::warn!(error = %e, "building the title index failed");
            }
            let mut last_schedule = std::time::Instant::now() - SCHEDULE_EVERY;
            // One timer for the whole loop: a sleep made anew each pass started over after every
            // rebuild, so a library that kept changing kept the counters (and the scheduled IMDb
            // and Wikidata checks) from ever running.
            let mut flush = tokio::time::interval(FLUSH_EVERY);
            flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = flush.tick() => {
                        me.flush().await;
                        if last_schedule.elapsed() >= SCHEDULE_EVERY {
                            last_schedule = std::time::Instant::now();
                            if me.imdb_due(crate::now()).await.unwrap_or(false) {
                                let again = me.clone();
                                tokio::spawn(async move { again.refresh_imdb().await });
                            }
                            if me.wikidata_due(crate::now()).await.unwrap_or(false) {
                                let again = me.clone();
                                tokio::spawn(async move { again.refresh_wikidata().await });
                            }
                        }
                    }
                    () = CHANGED.notified() => {
                        tokio::time::sleep(REBUILD_DELAY).await;
                        if let Err(e) = me.rebuild().await {
                            tracing::warn!(error = %e, "rebuilding the title index failed");
                        }
                    }
                }
            }
        });
    }

    fn counts(&self, instance_id: i64, indexer_id: i64, f: impl FnOnce(&mut Counts)) {
        let day = crate::db::indexers::day_of(crate::now());
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        f(p.counts.entry((instance_id, indexer_id, day)).or_default());
    }

    /// An id search was expanded by `extra` text searches.
    pub fn note_expansion(&self, instance_id: i64, indexer_id: i64, extra: usize) {
        self.counts(instance_id, indexer_id, |c| {
            c.expanded += 1;
            c.extra_queries += extra as u64;
        });
    }

    /// Rename the releases of `page` that carry an alias of a library item (spec §6). Returns how
    /// many were renamed (or, in `log` mode, would be).
    /// Rename the releases of `page` that carry a local title of a library item. Each release keeps
    /// what happened in an attribute (`ORIGINAL_TITLE`, `WOULD_TITLE`, `AMBIGUOUS_TITLE`), for the
    /// request detail (indexer-proxy spec §8.6).
    pub fn rewrite_page(
        &self,
        state: &State,
        instance_id: i64,
        indexer_id: i64,
        searched: Option<u32>,
        page: &mut Page,
    ) -> usize {
        let Some(inst) = state.instances.get(&instance_id).filter(|i| i.rewrite != TitleRewrite::Off) else {
            return 0;
        };
        let mut sc = Scratch::default();
        let (mut renamed, mut would, mut ambiguous) = (0u64, 0u64, 0u64);
        let mut logged: Vec<LogRow> = Vec::new();
        for r in &mut page.releases {
            if !in_kind_range(inst.kind, &r.categories) {
                continue;
            }
            match state.index.find(instance_id, &r.title, Ctx { searched }, &mut sc) {
                Verdict::Rename { item, orig_end, .. } => {
                    let new = state.index.renamed(&r.title, item, orig_end);
                    let apply = inst.rewrite == TitleRewrite::On;
                    if logged.len() < 20 {
                        logged.push(LogRow {
                            instance_id,
                            media_id: state.index.item(item).media_id,
                            applied: apply,
                            original: r.title.clone(),
                            renamed: new.clone(),
                        });
                    }
                    if apply {
                        let original = std::mem::replace(&mut r.title, new);
                        r.attrs.push((ORIGINAL_TITLE.into(), original));
                        renamed += 1;
                    } else {
                        r.attrs.push((WOULD_TITLE.into(), new));
                        would += 1;
                    }
                }
                Verdict::Skip { why: Why::Ambiguous, .. } => {
                    r.attrs.push((AMBIGUOUS_TITLE.into(), String::new()));
                    ambiguous += 1;
                }
                _ => {}
            }
        }
        if renamed + would + ambiguous > 0 {
            self.counts(instance_id, indexer_id, |c| {
                c.renamed += renamed;
                c.would_rename += would;
                c.ambiguous += ambiguous;
            });
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            let room = LOG_PENDING_MAX.saturating_sub(p.log.len());
            p.log.extend(logged.into_iter().take(room));
        }
        (renamed + would) as usize
    }

    /// Whether releases answering `query` may be renamed: a search or the *arr's RSS poll, not caps.
    pub fn applies(query: &Query) -> bool {
        matches!(query.mode, Mode::Movie | Mode::TvSearch | Mode::Search)
    }

    /// Whether `query` may also be searched by other titles: it names something, so not RSS.
    pub fn expands(query: &Query) -> bool {
        Self::applies(query) && query.kind() == Kind::Search
    }

    /// Write the counted numbers and the rename log out, in one transaction: a statement per row
    /// took the write lock dozens of times every two seconds. What fails to be written is kept for
    /// the next flush.
    pub async fn flush(&self) {
        let (counts, log) = {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut p.counts), std::mem::take(&mut p.log))
        };
        if counts.is_empty() && log.is_empty() {
            return;
        }
        if let Err(e) = self.write(&counts, &log).await {
            tracing::debug!(error = %e, "writing title counters failed");
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            for (k, c) in counts {
                let e = p.counts.entry(k).or_default();
                e.expanded += c.expanded;
                e.extra_queries += c.extra_queries;
                e.renamed += c.renamed;
                e.would_rename += c.would_rename;
                e.ambiguous += c.ambiguous;
            }
            let room = LOG_PENDING_MAX.saturating_sub(p.log.len());
            let newer = std::mem::take(&mut p.log);
            p.log = log.into_iter().take(room).chain(newer).collect();
        }
    }

    async fn write(&self, counts: &HashMap<(i64, i64, i64), Counts>, log: &[LogRow]) -> Result<(), sqlx::Error> {
        let mut tx = crate::db::begin_write(&self.db).await?;
        for (&(instance, indexer, day), c) in counts {
            sqlx::query(
                "INSERT INTO title_stat (instance_id, indexer_id, day, expanded, extra_queries, renamed, would_rename, ambiguous)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (instance_id, indexer_id, day) DO UPDATE SET
                    expanded = expanded + excluded.expanded, extra_queries = extra_queries + excluded.extra_queries,
                    renamed = renamed + excluded.renamed, would_rename = would_rename + excluded.would_rename,
                    ambiguous = ambiguous + excluded.ambiguous",
            )
            .bind(instance)
            .bind(indexer)
            .bind(day)
            .bind(c.expanded as i64)
            .bind(c.extra_queries as i64)
            .bind(c.renamed as i64)
            .bind(c.would_rename as i64)
            .bind(c.ambiguous as i64)
            .execute(&mut *tx)
            .await?;
        }
        let now = crate::now();
        let mut touched: Vec<i64> = Vec::new();
        for r in log {
            sqlx::query(
                "INSERT INTO title_rename_log (instance_id, media_id, at, applied, original, renamed) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(r.instance_id)
            .bind(r.media_id)
            .bind(now)
            .bind(r.applied)
            .bind(r.original.chars().take(300).collect::<String>())
            .bind(r.renamed.chars().take(300).collect::<String>())
            .execute(&mut *tx)
            .await?;
            if !touched.contains(&r.instance_id) {
                touched.push(r.instance_id);
            }
        }
        // Keep the newest LOG_KEEP rows: everything at or below the first one past them goes. A
        // seek on (instance_id, id), where `NOT IN (… LIMIT)` compared every row of the instance.
        for instance in touched {
            sqlx::query(
                "DELETE FROM title_rename_log WHERE instance_id = ?1 AND id <=
                   (SELECT id FROM title_rename_log WHERE instance_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
            )
            .bind(instance)
            .bind(LOG_KEEP)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }
}

/// How often the background loop looks at the schedule.
const SCHEDULE_EVERY: Duration = Duration::from_secs(15 * 60);
const DAY: i64 = 86_400;
/// An IMDb pass is repeated at most this often when nothing is wrong, and after a failure not sooner.
const IMDB_REFRESH: i64 = 7 * DAY;
const IMDB_MIN_GAP: i64 = DAY;
const IMDB_RETRY: i64 = 6 * 3600;

impl Titles {
    pub(crate) fn db(&self) -> &SqlitePool {
        &self.db
    }

    pub(crate) fn http(&self) -> &HttpClient {
        &self.http
    }

    pub(crate) fn imdb_base(&self) -> String {
        self.imdb_base.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Point the IMDb source somewhere else. For tests; production always uses [`imdb::BASE`].
    #[doc(hidden)]
    pub fn set_imdb_base(&self, base: &str) {
        *self.imdb_base.lock().unwrap_or_else(|e| e.into_inner()) = base.trim_end_matches('/').to_owned();
    }

    /// Instances that want German titles from the IMDb dataset.
    pub(crate) async fn imdb_instances(&self) -> Result<(Vec<i64>, Langs), sqlx::Error> {
        self.instances_where(|s| s.titles_imdb).await
    }

    /// Enabled instances with titles on that pass `filter`, and the languages they ask for together.
    async fn instances_where(
        &self,
        filter: impl Fn(&InstanceSettings) -> bool,
    ) -> Result<(Vec<i64>, Langs), sqlx::Error> {
        let (mut out, mut langs) = (Vec::new(), Langs::NONE);
        for inst in lib_db::list_instances(&self.db).await? {
            let s = InstanceSettings::from_db(&inst.settings_json);
            if inst.enabled && s.titles_enabled && filter(&s) {
                out.push(inst.id);
                langs = langs.union(Langs::from_settings(&s));
            }
        }
        Ok((out, langs))
    }

    /// Whether an IMDb pass should start now: the library gained titles, or the data is a week
    /// old, but never twice within a day and not again soon after a failure.
    pub async fn imdb_due(&self, now: i64) -> Result<bool, sqlx::Error> {
        let (instances, langs) = self.imdb_instances().await?;
        if instances.is_empty() {
            return Ok(false);
        }
        let mut allowed = false;
        for inst in lib_db::list_instances(&self.db).await?.into_iter().filter(|i| instances.contains(&i.id)) {
            allowed |= InstanceSettings::from_db(&inst.settings_json).schedule_allows(now);
        }
        if !allowed {
            return Ok(false);
        }
        let wanted = db::imdb_wanted(&self.db, &instances).await?;
        if wanted.is_empty() {
            return Ok(false);
        }
        let state = db::source_state(&self.db, "imdb").await?;
        let Some(last) = state.last_pass_at else { return Ok(true) };
        if state.status == "error" {
            return Ok(now - last >= IMDB_RETRY);
        }
        if now - last < IMDB_MIN_GAP {
            return Ok(false);
        }
        let new_titles = state.wanted_hash.as_deref() != Some(imdb::wanted_hash(&wanted, langs).as_str());
        Ok(new_titles || state.last_ok_at.is_none_or(|ok| now - ok >= IMDB_REFRESH))
    }

    /// Run an IMDb pass unless one is running, then rebuild the index. Returns false when one was.
    pub async fn refresh_imdb(&self) -> bool {
        if self.running.swap(true, Ordering::AcqRel) {
            return false;
        }
        if let Ok(super::sources::pass::Outcome::Updated { .. }) = super::sources::pass::run(self).await
            && let Err(e) = self.rebuild().await
        {
            tracing::warn!(error = %e, "rebuilding the title index failed");
        }
        self.running.store(false, Ordering::Release);
        true
    }

    pub fn pass_running(&self, wikidata: bool) -> bool {
        if wikidata { self.wd_running.load(Ordering::Acquire) } else { self.running.load(Ordering::Acquire) }
    }
}

/// A Wikidata pass is repeated at most this often; each pass asks about at most 500 items.
const WIKIDATA_GAP: i64 = 3600;

impl Titles {
    pub(crate) fn wikidata_base(&self) -> String {
        self.wikidata.lock().unwrap_or_else(|e| e.into_inner()).0.clone()
    }

    pub(crate) fn wikidata_delay(&self) -> Duration {
        self.wikidata.lock().unwrap_or_else(|e| e.into_inner()).1
    }

    pub(crate) fn user_agent(&self) -> String {
        match &self.contact {
            Some(c) => format!("predatarr/{} ({c})", env!("CARGO_PKG_VERSION")),
            None => format!("predatarr/{}", env!("CARGO_PKG_VERSION")),
        }
    }

    /// Point the Wikidata source somewhere else and shorten the pause between requests. For tests.
    #[doc(hidden)]
    pub fn set_wikidata(&self, base: &str, delay: Duration) {
        *self.wikidata.lock().unwrap_or_else(|e| e.into_inner()) = (base.trim_end_matches('/').to_owned(), delay);
    }

    /// Instances that want Wikidata to fill the gaps.
    pub(crate) async fn wikidata_instances(&self) -> Result<(Vec<i64>, Langs), sqlx::Error> {
        self.instances_where(|s| s.titles_wikidata).await
    }

    /// Whether items are waiting for Wikidata and the last pass is over an hour ago.
    pub async fn wikidata_due(&self, now: i64) -> Result<bool, sqlx::Error> {
        let (instances, _) = self.wikidata_instances().await?;
        if instances.is_empty() {
            return Ok(false);
        }
        let state = db::source_state(&self.db, "wikidata").await?;
        if state.last_pass_at.is_some_and(|last| now - last < WIKIDATA_GAP) {
            return Ok(false);
        }
        Ok(!db::wikidata_candidates(&self.db, &instances, now, 1).await?.is_empty())
    }

    /// Run a Wikidata pass unless one is running, then rebuild the index.
    pub async fn refresh_wikidata(&self) -> bool {
        if self.wd_running.swap(true, Ordering::AcqRel) {
            return false;
        }
        if let Ok(r) = super::sources::pass::run_wikidata(self).await
            && r.hit > 0
            && let Err(e) = self.rebuild().await
        {
            tracing::warn!(error = %e, "rebuilding the title index failed");
        }
        self.wd_running.store(false, Ordering::Release);
        true
    }
}
