//! The filter in the proxy path (docs/specs/release-filter.md §3, §7): a per-instance snapshot of
//! profiles, formats and the library's ids and files, rebuilt after a sync or a settings change,
//! and the counters it keeps.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use utoipa::ToSchema;

use super::formats::Formats;
use super::judge::{self, FileFacts, Rule, Subject, Verdict};
use super::quality;
use crate::arr::ArrKind;
use crate::arr::models::{CustomFormat, QualityProfile};
use crate::db::library as lib_db;
use crate::indexers::params::{Kind, Query};
use crate::indexers::xml::Page;
use crate::rules::FileEvidence;
use crate::settings::{FilterMode, InstanceSettings};

static CHANGED: Notify = Notify::const_new();

/// The library, the *arr's profiles or a setting changed: rebuild soon. Cheap, callable anywhere.
pub fn changed() {
    CHANGED.notify_one();
}

const REBUILD_DELAY: Duration = Duration::from_millis(1500);
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// Recent removals kept per instance, in memory only.
pub const RECENT_KEEP: usize = 200;

struct Series {
    profile: Option<i64>,
    episodes: HashMap<(u32, u32), Option<FileFacts>>,
}

/// What one instance filters with.
pub struct Inst {
    pub kind: ArrKind,
    pub mode: FilterMode,
    pub upgrades: bool,
    pub formats: Formats,
    pub profiles: HashMap<i64, QualityProfile>,
    /// Profiles used by at least one item, in id order: the judges of RSS and unresolved searches.
    pub in_use: Vec<i64>,
    movies: Vec<(Option<i64>, Option<FileFacts>)>,
    by_tmdb: HashMap<u64, usize>,
    by_imdb: HashMap<u64, usize>,
    series: HashMap<u64, Series>,
}

#[derive(Default)]
pub struct State {
    pub instances: HashMap<i64, Arc<Inst>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub judged: i64,
    pub removed: i64,
    pub kept_unknown: i64,
    pub kept_guard: i64,
    pub by_rule: [i64; 3],
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.judged += o.judged;
        self.removed += o.removed;
        self.kept_unknown += o.kept_unknown;
        self.kept_guard += o.kept_guard;
        for (a, b) in self.by_rule.iter_mut().zip(o.by_rule) {
            *a += b;
        }
    }
}

/// One removal, for the report (spec §7). `would`: counted in `log` mode, not removed.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Removal {
    pub at: i64,
    pub indexer_id: i64,
    pub title: String,
    pub rule: String,
    pub profile_id: i64,
    pub would: bool,
}

pub struct Filter {
    db: SqlitePool,
    state: RwLock<Arc<State>>,
    pending: Mutex<HashMap<(i64, i64), Counts>>,
    recent: Mutex<HashMap<i64, VecDeque<Removal>>>,
}

fn rule_index(r: Rule) -> usize {
    match r {
        Rule::QualityNotAllowed => 0,
        Rule::BelowMinFormatScore => 1,
        Rule::NotAnUpgrade => 2,
    }
}

fn id(n: Option<i64>) -> Option<u64> {
    n.filter(|n| *n > 0).map(|n| n as u64)
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    kind: String,
    arr_id: i64,
    series_arr_id: Option<i64>,
    season: Option<i64>,
    episode: Option<i64>,
    quality_profile_id: Option<i64>,
    file_json: Option<String>,
}

#[derive(sqlx::FromRow)]
struct MediaRow {
    kind: String,
    arr_id: i64,
    tvdb_id: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<i64>,
}

fn facts(file_json: Option<&str>) -> Option<FileFacts> {
    serde_json::from_str::<FileEvidence>(file_json?).ok().as_ref().and_then(FileFacts::of)
}

impl Inst {
    fn build(
        kind: ArrKind,
        s: &InstanceSettings,
        profiles: Vec<QualityProfile>,
        formats: &[CustomFormat],
        items: Vec<ItemRow>,
        media: Vec<MediaRow>,
    ) -> Self {
        let profiles: HashMap<i64, QualityProfile> = profiles.into_iter().map(|p| (p.id, p)).collect();
        let mut in_use: Vec<i64> =
            items.iter().filter_map(|i| i.quality_profile_id).filter(|p| profiles.contains_key(p)).collect();
        in_use.sort_unstable();
        in_use.dedup();
        let mut inst = Self {
            kind,
            mode: s.filter_mode,
            upgrades: s.filter_upgrades,
            formats: Formats::build(kind, formats),
            profiles,
            in_use,
            movies: Vec::new(),
            by_tmdb: HashMap::new(),
            by_imdb: HashMap::new(),
            series: HashMap::new(),
        };
        let mut movie_at: HashMap<i64, usize> = HashMap::new();
        let mut series_items: HashMap<i64, Series> = HashMap::new();
        for it in items {
            match (kind, it.kind.as_str()) {
                (ArrKind::Radarr, "movie") => {
                    movie_at.insert(it.arr_id, inst.movies.len());
                    inst.movies.push((it.quality_profile_id, facts(it.file_json.as_deref())));
                }
                (ArrKind::Sonarr, "episode") => {
                    let Some(series) = it.series_arr_id else { continue };
                    let s = series_items.entry(series).or_insert(Series { profile: None, episodes: HashMap::new() });
                    s.profile = s.profile.or(it.quality_profile_id);
                    if let (Some(se), Some(ep)) = (it.season, it.episode)
                        && let (Ok(se), Ok(ep)) = (u32::try_from(se), u32::try_from(ep))
                    {
                        s.episodes.insert((se, ep), facts(it.file_json.as_deref()));
                    }
                }
                _ => {}
            }
        }
        for m in media {
            match m.kind.as_str() {
                "movie" => {
                    let Some(&at) = movie_at.get(&m.arr_id) else { continue };
                    if let Some(t) = id(m.tmdb_id) {
                        inst.by_tmdb.insert(t, at);
                    }
                    if let Some(i) = id(m.imdb_id) {
                        inst.by_imdb.insert(i, at);
                    }
                }
                "series" => {
                    if let (Some(t), Some(s)) = (id(m.tvdb_id), series_items.remove(&m.arr_id)) {
                        inst.series.insert(t, s);
                    }
                }
                _ => {}
            }
        }
        inst
    }

    /// The profiles and file that judge the releases of `q` (spec §3.1).
    fn subject(&self, q: &Query) -> Subject<'_> {
        let num = |s: &Option<String>| s.as_deref().and_then(|v| v.parse::<u64>().ok());
        let all = || self.in_use.iter().filter_map(|p| self.profiles.get(p)).collect::<Vec<_>>();
        let one = |p: Option<i64>| p.and_then(|p| self.profiles.get(&p)).map(|p| vec![p]);
        let whole = Subject { kind: self.kind, profiles: all(), file: None };
        if q.kind() != Kind::Search || q.q.is_some() {
            return whole;
        }
        match self.kind {
            ArrKind::Radarr => {
                let at = num(&q.tmdbid)
                    .and_then(|t| self.by_tmdb.get(&t))
                    .or_else(|| num(&q.imdbid).and_then(|i| self.by_imdb.get(&i)));
                let Some(&(profile, ref file)) = at.map(|&i| &self.movies[i]) else { return whole };
                let Some(profiles) = one(profile) else { return whole };
                Subject { kind: self.kind, profiles, file: file.as_ref().filter(|_| self.upgrades) }
            }
            ArrKind::Sonarr => {
                let Some(series) = num(&q.tvdbid).and_then(|t| self.series.get(&t)) else { return whole };
                let Some(profiles) = one(series.profile) else { return whole };
                let episode = num(&q.season)
                    .zip(num(&q.ep))
                    .and_then(|(s, e)| Some((u32::try_from(s).ok()?, u32::try_from(e).ok()?)));
                let file = episode.and_then(|e| series.episodes.get(&e)).and_then(Option::as_ref);
                Subject { kind: self.kind, profiles, file: file.filter(|_| self.upgrades) }
            }
        }
    }
}

fn day_of(t: i64) -> i64 {
    t.div_euclid(86_400)
}

/// Unix seconds of an RSS `pubDate`, if it parses.
fn pub_time(s: Option<&str>) -> Option<i64> {
    time::OffsetDateTime::parse(s?, &time::format_description::well_known::Rfc2822).ok().map(|t| t.unix_timestamp())
}

impl Filter {
    pub fn new(db: SqlitePool) -> Arc<Self> {
        Arc::new(Self {
            db,
            state: RwLock::new(Arc::new(State::default())),
            pending: Mutex::new(HashMap::new()),
            recent: Mutex::new(HashMap::new()),
        })
    }

    /// What `instance_id` filters with, unless its filter is off.
    pub fn instance(&self, instance_id: i64) -> Option<Arc<Inst>> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).instances.get(&instance_id).cloned()
    }

    /// Read every instance whose filter is on (or logging) and swap the new snapshot in.
    pub async fn rebuild(&self) -> Result<(), sqlx::Error> {
        let mut instances = HashMap::new();
        for row in lib_db::list_instances(&self.db).await? {
            let s = InstanceSettings::from_db(&row.settings_json);
            let Some(kind) = ArrKind::parse(&row.kind) else { continue };
            if !row.enabled || s.filter_mode == FilterMode::Off {
                continue;
            }
            let cache = lib_db::get_cache(&self.db, row.id).await?.unwrap_or_default();
            let items: Vec<ItemRow> = sqlx::query_as(
                "SELECT kind, arr_id, series_arr_id, season, episode, quality_profile_id, file_json
                 FROM item WHERE instance_id = ?",
            )
            .bind(row.id)
            .fetch_all(&self.db)
            .await?;
            let media: Vec<MediaRow> =
                sqlx::query_as("SELECT kind, arr_id, tvdb_id, tmdb_id, imdb_id FROM media_title WHERE instance_id = ?")
                    .bind(row.id)
                    .fetch_all(&self.db)
                    .await?;
            let built = tokio::task::spawn_blocking(move || {
                let profiles: Vec<QualityProfile> = serde_json::from_str(&cache.profiles_json).unwrap_or_default();
                let formats: Vec<CustomFormat> = serde_json::from_str(&cache.custom_formats_json).unwrap_or_default();
                Inst::build(kind, &s, profiles, &formats, items, media)
            })
            .await
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
            tracing::info!(
                instance = row.id,
                profiles = built.profiles.len(),
                in_use = built.in_use.len(),
                broken_formats = built.formats.broken.len(),
                "release filter built"
            );
            instances.insert(row.id, Arc::new(built));
        }
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(State { instances });
        let cutoff = day_of(crate::now()) - 365;
        sqlx::query("DELETE FROM filter_day WHERE day < ?").bind(cutoff).execute(&self.db).await?;
        Ok(())
    }

    /// Background work: rebuild after changes, write the counters out.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.rebuild().await {
                tracing::warn!(error = %e, "building the release filter failed");
            }
            loop {
                tokio::select! {
                    () = CHANGED.notified() => {
                        tokio::time::sleep(REBUILD_DELAY).await;
                        if let Err(e) = me.rebuild().await {
                            tracing::warn!(error = %e, "rebuilding the release filter failed");
                        }
                    }
                    () = tokio::time::sleep(FLUSH_EVERY) => me.flush().await,
                }
            }
        });
    }

    /// Judge `page` for `instance_id` and, in `on` mode, drop what the instance would reject.
    /// Returns how many releases were removed.
    pub fn apply(&self, inst: &Inst, instance_id: i64, indexer_id: i64, query: &Query, page: &mut Page) -> usize {
        if page.releases.is_empty() {
            return 0;
        }
        let subject = inst.subject(query);
        let verdicts: Vec<Verdict> = page
            .releases
            .iter()
            .map(|r| {
                let parsed = quality::parse(&r.title, inst.kind);
                judge::judge(&subject, &inst.formats, &r.title, r.size, &parsed)
            })
            .collect();
        let mut remove: Vec<bool> = verdicts.iter().map(|v| matches!(v, Verdict::Remove { .. })).collect();
        let mut c = Counts { judged: verdicts.len() as i64, ..Counts::default() };
        // RSS guards (spec §3.2): never empty, and the oldest release stays.
        if query.kind() == Kind::Rss {
            if remove.iter().all(|r| *r) {
                c.kept_guard += remove.len() as i64;
                remove.iter_mut().for_each(|r| *r = false);
            } else {
                let oldest = page
                    .releases
                    .iter()
                    .enumerate()
                    .min_by_key(|(i, r)| (pub_time(r.pub_date.as_deref()).unwrap_or(i64::MAX), usize::MAX - i))
                    .map(|(i, _)| i);
                if let Some(i) = oldest
                    && remove[i]
                {
                    remove[i] = false;
                    c.kept_guard += 1;
                }
            }
        }
        let now = crate::now();
        let would = inst.mode != FilterMode::On;
        let mut removals = Vec::new();
        for ((v, r), rel) in verdicts.iter().zip(&remove).zip(&page.releases) {
            match v {
                Verdict::Remove { rule, profile } if *r => {
                    c.removed += 1;
                    c.by_rule[rule_index(*rule)] += 1;
                    removals.push(Removal {
                        at: now,
                        indexer_id,
                        title: rel.title.clone(),
                        rule: rule.as_str().to_owned(),
                        profile_id: *profile,
                        would,
                    });
                }
                Verdict::Keep { unsure: true } => c.kept_unknown += 1,
                _ => {}
            }
        }
        self.count(instance_id, now, &c, removals);
        if would {
            return 0;
        }
        let mut it = remove.iter();
        page.releases.retain(|_| !it.next().copied().unwrap_or(false));
        c.removed as usize
    }

    fn count(&self, instance_id: i64, now: i64, c: &Counts, removals: Vec<Removal>) {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).entry((instance_id, day_of(now))).or_default().add(c);
        if removals.is_empty() {
            return;
        }
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let list = recent.entry(instance_id).or_default();
        for r in removals {
            if list.len() >= RECENT_KEEP {
                list.pop_front();
            }
            list.push_back(r);
        }
    }

    /// The last removals of an instance, newest first.
    pub fn recent(&self, instance_id: i64) -> Vec<Removal> {
        let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.get(&instance_id).map(|l| l.iter().rev().cloned().collect()).unwrap_or_default()
    }

    /// Write the counters. Called every couple of seconds and before they are read back.
    pub async fn flush(&self) {
        let rows: Vec<((i64, i64), Counts)> =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect();
        for ((instance_id, day), c) in rows {
            let r = sqlx::query(
                "INSERT INTO filter_day (instance_id, day, judged, removed, kept_unknown, kept_guard,
                                         quality_not_allowed, below_min_format_score, not_an_upgrade)
                 SELECT ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM instance WHERE id = ?)
                 ON CONFLICT (instance_id, day) DO UPDATE SET judged = judged + excluded.judged,
                   removed = removed + excluded.removed, kept_unknown = kept_unknown + excluded.kept_unknown,
                   kept_guard = kept_guard + excluded.kept_guard,
                   quality_not_allowed = quality_not_allowed + excluded.quality_not_allowed,
                   below_min_format_score = below_min_format_score + excluded.below_min_format_score,
                   not_an_upgrade = not_an_upgrade + excluded.not_an_upgrade",
            )
            .bind(instance_id)
            .bind(day)
            .bind(c.judged)
            .bind(c.removed)
            .bind(c.kept_unknown)
            .bind(c.kept_guard)
            .bind(c.by_rule[0])
            .bind(c.by_rule[1])
            .bind(c.by_rule[2])
            .bind(instance_id)
            .execute(&self.db)
            .await;
            if let Err(e) = r {
                tracing::warn!(error = %e, "recording release filter counters failed");
            }
        }
    }

    /// Per-day counters of an instance since `from_day`, oldest first.
    pub async fn days(&self, instance_id: i64, from_day: i64) -> Result<Vec<(i64, Counts)>, sqlx::Error> {
        self.flush().await;
        let rows: Vec<DayRow> = sqlx::query_as(
            "SELECT day, judged, removed, kept_unknown, kept_guard, quality_not_allowed, below_min_format_score,
                    not_an_upgrade
             FROM filter_day WHERE instance_id = ? AND day >= ? ORDER BY day",
        )
        .bind(instance_id)
        .bind(from_day)
        .fetch_all(&self.db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let by_rule = [r.quality_not_allowed, r.below_min_format_score, r.not_an_upgrade];
                (
                    r.day,
                    Counts {
                        judged: r.judged,
                        removed: r.removed,
                        kept_unknown: r.kept_unknown,
                        kept_guard: r.kept_guard,
                        by_rule,
                    },
                )
            })
            .collect())
    }
}

#[derive(sqlx::FromRow)]
struct DayRow {
    day: i64,
    judged: i64,
    removed: i64,
    kept_unknown: i64,
    kept_guard: i64,
    quality_not_allowed: i64,
    below_min_format_score: i64,
    not_an_upgrade: i64,
}
