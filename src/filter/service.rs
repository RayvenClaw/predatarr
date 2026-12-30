//! The filter in the proxy path (docs/specs/release-filter.md §3, §7): a per-instance snapshot of
//! profiles, formats and the library's ids and files, rebuilt after a sync or a settings change,
//! and the counters it keeps.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use serde::Serialize;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::Notify;
use utoipa::ToSchema;

use super::diag::{self, Diag, Scope};
use super::facts::{EpisodeTitles, Facts, Needs, Source};
use super::formats::{Doubts, Formats, Matches, Release};
use super::judge::{self, FileFacts, Rule, Subject, Verdict};
use super::language::{self, Lang, MediaFacts};
use super::limits::{Bounds, Length, Limits, Named, Runtimes, SizeDoubt, SizeRange, WordsAnswer};
use super::quality;
use crate::arr::MainKind;
use crate::arr::models::{ArrIndexer, ArrLimits, CustomFormat, QualityProfile};
use crate::db::library as lib_db;
use crate::indexers::params::{Kind, Query};
use crate::indexers::xml::Page;
use crate::rules::FileEvidence;
use crate::settings::{FilterMode, InstanceSettings};

static CHANGED: Notify = Notify::const_new();
static DIRTY: LazyLock<Mutex<Dirty>> = LazyLock::new(Mutex::default);

/// What changed since the last rebuild.
#[derive(Default)]
struct Dirty {
    /// Every instance: a restore replaced the database.
    all: bool,
    /// Instances to build from scratch: their settings, profiles or whole library changed.
    full: HashSet<i64>,
    /// Movies and series refetched one by one, by instance: only those are read again.
    movies: HashMap<i64, HashSet<i64>>,
    series: HashMap<i64, HashSet<i64>>,
}

fn mark(f: impl FnOnce(&mut Dirty)) {
    f(&mut DIRTY.lock().unwrap_or_else(|e| e.into_inner()));
    CHANGED.notify_one();
}

/// Anything may have changed (a restore): rebuild every instance soon. Cheap, callable anywhere.
pub fn changed() {
    mark(|d| d.all = true);
}

/// An instance's settings, cached profiles or whole library changed (or it was added or
/// deleted): rebuild it soon.
pub fn instance_changed(instance_id: i64) {
    mark(|d| {
        d.full.insert(instance_id);
    });
}

/// Single movies or series of an instance were read again: update just those soon. Reading the
/// whole library for each refetch kept the database busy for seconds, several times a minute.
pub fn items_changed(instance_id: i64, movies: impl IntoIterator<Item = i64>, series: impl IntoIterator<Item = i64>) {
    mark(|d| {
        d.movies.entry(instance_id).or_default().extend(movies);
        d.series.entry(instance_id).or_default().extend(series);
    });
}

const REBUILD_DELAY: Duration = Duration::from_millis(1500);
/// More refetched movies and series than this at once are read with the whole library instead.
const PATCH_MAX: usize = 500;
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// Recent removals kept per instance, in memory only.
pub const RECENT_KEEP: usize = 200;

#[derive(Clone)]
struct Movie {
    profile: Option<i64>,
    file: Option<FileFacts>,
    media: MediaFacts,
    /// Minutes.
    runtime: Option<u32>,
    tags: Arc<[i64]>,
}

#[derive(Clone)]
struct Series {
    profile: Option<i64>,
    episodes: HashMap<(u32, u32), Option<FileFacts>>,
    /// What Sonarr may search an episode by, for each episode where that is not its own number alone.
    renumbered: HashMap<(u32, u32), Vec<(u32, u32)>>,
    /// Episode titles, for the language words they may hold.
    titles: EpisodeTitles,
    runtimes: Runtimes,
    media: MediaFacts,
    tags: Arc<[i64]>,
}

impl Series {
    /// The episode a search for `asked` is about, by its own number. `None` when it may be one of
    /// several: a file picked by the wrong numbering would remove a wanted release.
    fn searched(&self, asked: (u32, u32)) -> Option<(u32, u32)> {
        let own = (!self.renumbered.contains_key(&asked)).then_some(asked);
        let mut others = self.renumbered.iter().filter(|(_, n)| n.contains(&asked)).map(|(e, _)| *e);
        match (own.filter(|e| self.episodes.contains_key(e)), others.next(), others.next()) {
            (None, None, _) => own,
            (Some(one), None, _) | (None, Some(one), None) => Some(one),
            _ => None,
        }
    }

    /// Sonarr's own seasons that `season` of a release or a search may mean, narrowed by the episodes
    /// it names, if any. `true` where Sonarr searches one of its episodes by that season alone.
    fn seasons(&self, season: u32, episodes: &[u32]) -> BTreeMap<u32, bool> {
        let mut out = BTreeMap::new();
        for own in self.episodes.keys() {
            let asked = self.renumbered.get(own).map_or(std::slice::from_ref(own), Vec::as_slice);
            if asked.iter().any(|(s, e)| *s == season && (episodes.is_empty() || episodes.contains(e))) {
                *out.entry(own.0).or_default() |= asked.iter().all(|(s, _)| *s == season);
            }
        }
        out
    }
}

/// The library item a release is judged against, for the facts that need it.
#[derive(Clone, Copy)]
struct Item<'a> {
    media: &'a MediaFacts,
    titles: Option<&'a EpisodeTitles>,
    length: Length<'a>,
    tags: &'a [i64],
}

impl<'a> From<&'a Movie> for Item<'a> {
    fn from(m: &'a Movie) -> Self {
        Self { media: &m.media, titles: None, length: Length::Movie(m.runtime), tags: &m.tags }
    }
}

impl<'a> From<&'a Series> for Item<'a> {
    fn from(s: &'a Series) -> Self {
        Self { media: &s.media, titles: Some(&s.titles), length: Length::Series(&s.runtimes), tags: &s.tags }
    }
}

/// What a release says about dubs (docs/specs/dub-availability.md).
pub struct DubReading {
    /// The season the release names, if any. It may be the scene's ([`Inst::seen_seasons`]).
    pub season: Option<i64>,
    /// The episodes of that season it names; none for a season pack or absolute numbers.
    pub episodes: Vec<u32>,
    /// Its languages, or why they cannot be told.
    pub langs: Result<Vec<crate::lang::Lang>, Option<language::Unsure>>,
}

/// What the proxy knows of the feed it filters.
pub struct Feed<'a> {
    /// The *arr reads the feed as Torznab (else Newznab).
    pub torrent: bool,
    /// The library item a release title names (the title index's media id), for releases of RSS
    /// polls and text searches.
    pub media_of: &'a mut dyn FnMut(&str) -> Option<i64>,
    /// The one library item a text search surely names (the title index's media id): its profile
    /// judges, as in a search by id.
    pub text_item: Option<i64>,
    /// The one library item an RSS release surely names by itself (the title index's media id): see
    /// [`Inst::rss_item`].
    pub sure_item: &'a mut dyn FnMut(&str) -> Option<i64>,
}

/// What one instance filters with.
#[derive(Clone)]
pub struct Inst {
    pub kind: MainKind,
    /// The *arr's version at its last sync.
    version: Option<super::Version>,
    pub mode: FilterMode,
    /// The proxy collects dub evidence for this instance (docs/specs/dub-availability.md).
    pub dubs: bool,
    pub upgrades: bool,
    /// Whether an RSS release that surely names an item is judged by that item's profile; `Log`:
    /// what that adds is only recorded.
    pub rss_items: FilterMode,
    pub formats: Arc<Formats>,
    /// The *arr's custom formats as read, for their names and the rules view.
    pub custom_formats: Arc<[CustomFormat]>,
    pub profiles: HashMap<i64, QualityProfile>,
    /// Profiles used by at least one item, in id order: the judges of RSS and unresolved searches.
    pub in_use: Vec<i64>,
    movies: Vec<Movie>,
    by_tmdb: HashMap<u64, usize>,
    by_imdb: HashMap<u64, usize>,
    series: Vec<Series>,
    by_tvdb: HashMap<u64, usize>,
    /// media_title id → movie or series index.
    by_media: HashMap<i64, usize>,
    /// The *arr's movie or series id → its index. A refetch appends the item again and leaves
    /// its old entry empty; the next full build drops those.
    movie_at: HashMap<i64, usize>,
    series_at: HashMap<i64, usize>,
    /// The multi-language setting of each proxied entry in the *arr.
    multi: HashMap<Proxied, Option<Vec<Lang>>>,
    /// The *arr's ids of its entries for each proxied one.
    entries: HashMap<Proxied, Vec<i64>>,
    /// The *arr's sizes and release profiles.
    pub limits: Arc<Limits>,
    /// As read, for the rules view.
    pub raw_limits: Arc<ArrLimits>,
    /// Whether the *arr holds a PROPER or REPACK above a first release of the same quality
    /// (`MediaManagement::prefers_revisions`); `None`: not known.
    revisions: Option<bool>,
}

/// What the *arr's own settings add to how its library is judged.
#[derive(Default)]
struct Setup {
    version: Option<super::Version>,
    /// The multi-language setting of each proxied entry in the *arr.
    multi: HashMap<Proxied, Option<Vec<Lang>>>,
    /// The *arr's ids of its entries for each proxied one.
    entries: HashMap<Proxied, Vec<i64>>,
    limits: ArrLimits,
    /// `MediaManagement::prefers_revisions`.
    revisions: Option<bool>,
}

/// One release in detail (`Inst::explain`).
pub struct Explained<'a> {
    pub parsed: quality::Parsed,
    pub facts: Facts,
    /// The library item it was judged against, if any.
    pub item: Option<&'a MediaFacts>,
    /// The item's file, when the upgrade rule applied.
    pub file: Option<&'a FileFacts>,
    pub matches: Matches,
    /// The unknown conditions of each unknown format.
    pub doubts: Doubts,
    /// Every judging profile with its score interval and answer (`judge::each`).
    pub profiles: Vec<judge::Answer<'a>>,
    /// The sizes the *arr takes for the release, `Ok(None)` when the rule does not apply or has no limit.
    pub sizes: Result<Option<SizeRange>, SizeDoubt>,
    /// The release profiles for its item and indexer.
    pub words: Vec<WordsAnswer<'a>>,
    pub verdict: Verdict,
    /// The verdict comes from the item an RSS release names, which the instance only records.
    pub recorded: bool,
}

#[derive(Clone, Default)]
pub struct State {
    pub instances: HashMap<i64, Arc<Inst>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub judged: i64,
    pub removed: i64,
    pub kept_unknown: i64,
    pub kept_guard: i64,
    /// In the order of [`Rule::ALL`].
    pub by_rule: [i64; 5],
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

/// What the filter did with one release of a page, in page order (for the request detail, §8.6 of
/// the indexer-proxy spec).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Kept. `unsure`: a rule could not be decided.
    Keep { unsure: bool },
    /// Removed from the page.
    Removed { rule: Rule, profile: i64 },
    /// Would have been removed; the instance only logs (`log` mode).
    Would { rule: Rule, profile: i64 },
    /// Would have been removed, but the RSS guard kept it.
    Guarded { rule: Rule, profile: i64 },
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
    /// Why releases stayed unsure, per instance since the start (spec §7.1).
    diag: Mutex<HashMap<i64, Diag>>,
}

fn rule_index(r: Rule) -> usize {
    match r {
        Rule::QualityNotAllowed => 0,
        Rule::BelowMinFormatScore => 1,
        Rule::NotAnUpgrade => 2,
        Rule::SizeLimit => 3,
        Rule::ReleaseProfile => 4,
    }
}

fn id(n: Option<i64>) -> Option<u64> {
    n.filter(|n| *n > 0).map(|n| n as u64)
}

const ITEM_COLS: &str = "SELECT kind, arr_id, series_arr_id, season, episode, title, episode_title, year,
                               quality_profile_id, original_lang_raw, file_json, search_numbers, tags_json, runtime,
                               renumbered FROM item";
const MEDIA_COLS: &str = "SELECT id, kind, arr_id, tvdb_id, tmdb_id, imdb_id, title, year FROM media_title";

#[derive(sqlx::FromRow)]
struct ItemRow {
    kind: String,
    arr_id: i64,
    series_arr_id: Option<i64>,
    season: Option<i64>,
    episode: Option<i64>,
    /// The movie's or series' title.
    title: String,
    episode_title: Option<String>,
    year: Option<i64>,
    quality_profile_id: Option<i64>,
    /// The *arr's name of the original language.
    original_lang_raw: Option<String>,
    file_json: Option<String>,
    tags_json: String,
    runtime: Option<i64>,
    renumbered: bool,
    search_numbers: Option<String>,
}

#[derive(sqlx::FromRow)]
struct MediaRow {
    id: i64,
    kind: String,
    arr_id: i64,
    tvdb_id: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<i64>,
    title: String,
    year: Option<i64>,
}

/// What an *arr entry of this instance proxies: one predatarr indexer, or every indexer of a
/// protocol (the combined entries, indexer-proxy spec §5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Proxied {
    Indexer(i64),
    Combined { torrent: bool },
}

/// What an *arr entry points at (`…/torznab/{instance}/{indexer|torrent|usenet}`), if the entry is
/// this instance's.
fn proxied(base_url: &str, instance_id: i64) -> Option<Proxied> {
    let path = base_url.split(['?', '#']).next()?.trim_end_matches('/');
    let mut seg = path.rsplit('/');
    let target = match seg.next()? {
        crate::indexers::sync::TORRENT => Proxied::Combined { torrent: true },
        crate::indexers::sync::USENET => Proxied::Combined { torrent: false },
        n => Proxied::Indexer(n.parse().ok()?),
    };
    let instance: i64 = seg.next()?.parse().ok()?;
    (seg.next()? == "torznab" && instance == instance_id).then_some(target)
}

/// The multi-language setting of each of the instance's proxied *arr entries. `None` (unknown)
/// for a target with two entries that disagree, or with a language id predatarr does not know.
fn multi_languages(kind: MainKind, instance_id: i64, indexers_json: &str) -> HashMap<Proxied, Option<Vec<Lang>>> {
    let list: Vec<ArrIndexer> = serde_json::from_str(indexers_json).unwrap_or_default();
    let mut out: HashMap<Proxied, Option<Vec<Lang>>> = HashMap::new();
    for e in list {
        let Some(target) = proxied(&e.base_url, instance_id) else { continue };
        let langs: Option<Vec<Lang>> = e.multi_languages.iter().map(|id| language::by_id(kind, *id)).collect();
        match out.entry(target) {
            Entry::Vacant(v) => {
                v.insert(langs);
            }
            Entry::Occupied(mut o) if *o.get() != langs => *o.get_mut() = None,
            Entry::Occupied(_) => {}
        }
    }
    out
}

/// The *arr's ids of its entries for each proxied one. Unknown ids leave the entry out.
fn entry_ids(instance_id: i64, indexers_json: &str) -> HashMap<Proxied, Vec<i64>> {
    let list: Vec<ArrIndexer> = serde_json::from_str(indexers_json).unwrap_or_default();
    let mut out: HashMap<Proxied, Vec<i64>> = HashMap::new();
    for e in list.iter().filter(|e| e.id > 0) {
        if let Some(target) = proxied(&e.base_url, instance_id) {
            out.entry(target).or_default().push(e.id);
        }
    }
    out
}

fn facts(file_json: Option<&str>, prefers_revisions: Option<bool>) -> Option<FileFacts> {
    let file = serde_json::from_str::<FileEvidence>(file_json?).ok()?;
    FileFacts::of(&file, prefers_revisions)
}

impl Inst {
    fn build(
        kind: MainKind,
        s: &InstanceSettings,
        profiles: Vec<QualityProfile>,
        custom_formats: Vec<CustomFormat>,
        items: Vec<ItemRow>,
        media: Vec<MediaRow>,
        setup: Setup,
    ) -> Self {
        let mut inst = Self {
            kind,
            version: setup.version,
            mode: s.filter_mode,
            dubs: s.dub_mode != crate::settings::DubMode::Off,
            upgrades: s.filter_upgrades,
            rss_items: s.filter_rss_items,
            formats: Arc::new(Formats::build(kind, &custom_formats)),
            custom_formats: custom_formats.into(),
            profiles: profiles.into_iter().map(|p| (p.id, p)).collect(),
            in_use: Vec::new(),
            movies: Vec::new(),
            by_tmdb: HashMap::new(),
            by_imdb: HashMap::new(),
            series: Vec::new(),
            by_tvdb: HashMap::new(),
            by_media: HashMap::new(),
            movie_at: HashMap::new(),
            series_at: HashMap::new(),
            multi: setup.multi,
            entries: setup.entries,
            limits: Arc::new(Limits::build(&setup.limits)),
            raw_limits: Arc::new(setup.limits),
            revisions: setup.revisions,
        };
        inst.add(items, media);
        inst
    }

    /// This snapshot with `movies` and `series` (the *arr's ids) replaced by their current rows
    /// in `items` and `media`; an id without rows was deleted and judges like an unknown item.
    fn patched(&self, movies: &HashSet<i64>, series: &HashSet<i64>, items: Vec<ItemRow>, media: Vec<MediaRow>) -> Self {
        let mut inst = self.clone();
        for id in movies {
            if let Some(at) = inst.movie_at.remove(id) {
                let m = &mut inst.movies[at];
                (m.profile, m.file) = (None, None);
            }
        }
        for id in series {
            if let Some(at) = inst.series_at.remove(id) {
                let s = &mut inst.series[at];
                s.profile = None;
                s.episodes.clear();
                s.renumbered.clear();
                s.titles.clear();
                s.runtimes.clear();
            }
        }
        inst.add(items, media);
        inst
    }

    /// Add library rows (movies or series not yet in the snapshot) and their title-index rows.
    fn add(&mut self, items: Vec<ItemRow>, media: Vec<MediaRow>) {
        let kind = self.kind;
        let revisions = self.revisions;
        let facts = |file_json: Option<&str>| facts(file_json, revisions);
        let original = |raw: Option<&str>| {
            let raw = raw?;
            if raw.eq_ignore_ascii_case(language::UNKNOWN) {
                Some(language::UNKNOWN)
            } else {
                language::by_name(kind, raw)
            }
        };
        let media_facts = |it: &ItemRow| MediaFacts {
            title: it.title.clone(),
            year: it.year.and_then(|y| i32::try_from(y).ok()),
            original: original(it.original_lang_raw.as_deref()),
        };
        let tags =
            |it: &ItemRow| -> Arc<[i64]> { serde_json::from_str::<Vec<i64>>(&it.tags_json).unwrap_or_default().into() };
        for it in items {
            let runtime = it.runtime.and_then(|m| u32::try_from(m).ok());
            match (kind, it.kind.as_str()) {
                (MainKind::Radarr, "movie") => {
                    self.movie_at.insert(it.arr_id, self.movies.len());
                    let media = media_facts(&it);
                    self.movies.push(Movie {
                        profile: it.quality_profile_id,
                        file: facts(it.file_json.as_deref()),
                        media,
                        runtime,
                        tags: tags(&it),
                    });
                }
                (MainKind::Sonarr, "episode") => {
                    let Some(series) = it.series_arr_id else { continue };
                    let at = *self.series_at.entry(series).or_insert_with(|| {
                        self.series.push(Series {
                            profile: None,
                            episodes: HashMap::new(),
                            renumbered: HashMap::new(),
                            titles: EpisodeTitles::default(),
                            runtimes: Runtimes::new(it.renumbered),
                            tags: tags(&it),
                            media: media_facts(&it),
                        });
                        self.series.len() - 1
                    });
                    let s = &mut self.series[at];
                    s.profile = s.profile.or(it.quality_profile_id);
                    if let (Some(se), Some(ep)) = (it.season, it.episode)
                        && let (Ok(se), Ok(ep)) = (u32::try_from(se), u32::try_from(ep))
                    {
                        s.episodes.insert((se, ep), facts(it.file_json.as_deref()));
                        s.runtimes.insert(se, ep, runtime);
                        if let Some(asked) = it.search_numbers {
                            let asked: Vec<(u32, u32)> = serde_json::from_str(&asked).unwrap_or_default();
                            s.titles.renumber((se, ep), &asked);
                            s.renumbered.insert((se, ep), asked);
                        }
                        if let Some(t) = it.episode_title {
                            s.titles.insert(se, ep, t);
                        }
                    }
                }
                _ => {}
            }
        }
        for m in media {
            match m.kind.as_str() {
                "movie" => {
                    let Some(&at) = self.movie_at.get(&m.arr_id) else { continue };
                    self.by_media.insert(m.id, at);
                    if let Some(t) = id(m.tmdb_id) {
                        self.by_tmdb.insert(t, at);
                    }
                    if let Some(i) = id(m.imdb_id) {
                        self.by_imdb.insert(i, at);
                    }
                }
                "series" => {
                    let Some(&at) = self.series_at.get(&m.arr_id) else { continue };
                    self.by_media.insert(m.id, at);
                    // The *arr's title, as the title index has it.
                    self.series[at].media.title = m.title;
                    self.series[at].media.year =
                        m.year.and_then(|y| i32::try_from(y).ok()).or(self.series[at].media.year);
                    if let Some(t) = id(m.tvdb_id) {
                        self.by_tvdb.insert(t, at);
                    }
                }
                _ => {}
            }
        }
        let profiles = self.movies.iter().map(|m| m.profile).chain(self.series.iter().map(|s| s.profile));
        let mut in_use: Vec<i64> = profiles.flatten().filter(|p| self.profiles.contains_key(p)).collect();
        in_use.sort_unstable();
        in_use.dedup();
        self.in_use = in_use;
    }

    /// The multi-language setting a release of `indexer_id` gets in the *arr: that of the entry the
    /// request came through, its own or its protocol's combined one. Unknown when both exist and
    /// differ, as predatarr cannot tell which one asked.
    fn multi_of(&self, indexer_id: i64, torrent: bool) -> Option<&[Lang]> {
        let own = self.multi.get(&Proxied::Indexer(indexer_id));
        let combined = self.multi.get(&Proxied::Combined { torrent });
        match (own, combined) {
            (Some(a), Some(b)) if a != b => None,
            (Some(a), _) | (None, Some(a)) => a.as_deref(),
            (None, None) => None,
        }
    }

    /// The *arr's entries a request for `indexer_id` may have come through: its own and its protocol's
    /// combined one.
    fn entries_of(&self, indexer_id: i64, torrent: bool) -> Vec<i64> {
        let of = |p| self.entries.get(&p).into_iter().flatten().copied();
        of(Proxied::Indexer(indexer_id)).chain(of(Proxied::Combined { torrent })).collect()
    }

    /// What the *arr's sizes and release profiles say about a release (spec §4.4, §4.5).
    fn bounds(&self, item: Option<Item<'_>>, entries: &[i64], release: &Release<'_>) -> Bounds {
        let quality = release.parsed.quality.map(|q| q.name(self.kind));
        let named = Named { title: release.title, tags: item.map(|i| i.tags), entries };
        Bounds {
            size: self.limits.size(release.size, quality, item.map(|i| i.length), self.sized(item, release).as_ref()),
            words: self.limits.words(named),
        }
    }

    /// The episodes whose minutes the size of `release` is measured by.
    fn sized(&self, item: Option<Item<'_>>, release: &Release<'_>) -> Option<super::facts::Episodes> {
        let wanted = self.kind == MainKind::Sonarr
            && item.is_some()
            && self.limits.sized()
            && !super::limits::names_a_special(release.title);
        wanted.then(|| self.formats.episodes(release.title, self.version)).flatten()
    }

    /// What predatarr reads of a release: its quality, group and revision, and the facts its
    /// formats need.
    fn read(
        &self,
        item: Option<Item<'_>>,
        multi: Option<&[Lang]>,
        torrent: bool,
        title: &str,
        attrs: &[(String, String)],
    ) -> (quality::Parsed, Facts) {
        self.formats.read(&Source {
            kind: self.kind,
            version: self.version,
            title,
            attrs,
            torrent,
            media: item.map(|i| i.media),
            episode_titles: item.and_then(|i| i.titles),
            multi,
        })
    }

    /// One release judged as `apply` would judge it in an answer to `query` from `indexer_id`
    /// (0: none), with every profile's answer kept (the explain view, spec §8). The feed's
    /// attributes are not known here: none are assumed.
    #[allow(clippy::too_many_arguments)]
    pub fn explain(&self, query: &Query, indexer_id: i64, title: &str, size: u64, feed: Feed<'_>) -> Explained<'_> {
        super::pattern::trial(|| {
            let torrent = feed.torrent;
            let (mut subject, searched, _) = self.subject(query, feed.text_item);
            // The item whose length and tags count: one that is sure.
            let mut known = searched;
            let mut item = searched.or_else(|| (feed.media_of)(title).and_then(|m| self.item_by_media(m)));
            let mut by_all = None;
            if query.kind() == Kind::Rss
                && self.rss_items != FilterMode::Off
                && let Some((own, it)) = (feed.sure_item)(title).and_then(|m| self.rss_item(m, &[]))
            {
                (item, known) = (Some(it), Some(it));
                let all = std::mem::replace(&mut subject, own);
                by_all = (self.rss_items == FilterMode::Log).then_some(all);
            }
            let (parsed, facts) = self.read(item, self.multi_of(indexer_id, torrent), torrent, title, &[]);
            let release = Release { title, size, parsed: &parsed, facts: &facts };
            let matches = self.formats.evaluate(&release);
            let doubts = self.formats.doubts(&release);
            let entries = self.entries_of(indexer_id, torrent);
            let bounds = self.bounds(known, &entries, &release);
            let verdict = judge::judge(&subject, &self.formats, &release, bounds);
            let profiles = judge::each(&subject, &matches, &parsed, bounds);
            // Recorded only, unless every profile in use rejects it too.
            let recorded = by_all.is_some_and(|all| {
                let bounds = self.bounds(None, &entries, &release);
                matches!(judge::judge(&all, &self.formats, &release, bounds), Verdict::Keep { .. })
            });
            let sizes = match parsed.quality.map(|q| q.name(self.kind)).zip(known) {
                Some((quality, i)) => self.limits.range(quality, i.length, self.sized(known, &release).as_ref()),
                None => Ok(None),
            };
            let words = self.limits.explain_words(Named { title, tags: known.map(|i| i.tags), entries: &entries });
            Explained {
                sizes,
                words,
                item: item.map(|i| i.media),
                file: subject.file,
                matches,
                doubts,
                profiles,
                verdict,
                recorded,
                parsed,
                facts,
            }
        })
    }

    /// The languages the *arr will read in a release of the library item `media_id`, and the
    /// season it names. `None` when the item is not in the snapshot.
    pub fn dub_reading(
        &self,
        media_id: i64,
        indexer_id: i64,
        torrent: bool,
        title: &str,
        attrs: &[(String, String)],
    ) -> Option<DubReading> {
        let item = self.item_by_media(media_id)?;
        let facts = super::facts::gather(
            &Source {
                kind: self.kind,
                version: self.version,
                title,
                attrs,
                torrent,
                media: Some(item.media),
                episode_titles: item.titles,
                multi: self.multi_of(indexer_id, torrent),
            },
            Needs { languages: true, ..Needs::default() },
        );
        let named = match self.kind {
            MainKind::Radarr => None,
            MainKind::Sonarr => super::facts::episodes_since(title, self.version),
        };
        let season = named.as_ref().and_then(|e| e.named_season()).map(i64::from);
        // Beside a season Sonarr leaves in the name stands an absolute number.
        let episodes = named.filter(|e| e.season.is_some()).map(|e| e.numbers).unwrap_or_default();
        let langs = match facts.languages {
            Some(mut langs) => {
                // The *arr's parser cannot see it: it reads the original, and the name says English.
                let original = item.media.original;
                if crate::dub::names_a_dub(title)
                    && original != Some("English")
                    && (langs.is_empty() || langs.iter().all(|l| Some(*l) == original))
                {
                    langs.push("English");
                }
                Ok(langs.into_iter().filter_map(crate::lang::Lang::parse).collect())
            }
            None => Err(facts.languages_unknown),
        };
        Some(DubReading { season, episodes, langs })
    }

    /// How the item's own quality profile judges this release, by the rules of §4: the profile,
    /// with the rule that surely rejects the release, or `None` when the *arr may take it or it
    /// cannot be told. `None` without a profile or item (docs/specs/dub-availability.md §4.1). A movie's file decides the upgrade rule; a series'
    /// season has no one file, so only the profile's own rules count there.
    pub fn dub_refusal(
        &self,
        media_id: i64,
        indexer_id: i64,
        torrent: bool,
        release: (&str, u64),
        attrs: &[(String, String)],
    ) -> Option<(i64, Option<Rule>)> {
        let (title, size) = release;
        let &at = self.by_media.get(&media_id)?;
        let (profile, file, item) = match self.kind {
            MainKind::Radarr => {
                let m = self.movies.get(at)?;
                (m.profile?, m.file.as_ref(), Item::from(m))
            }
            MainKind::Sonarr => {
                let s = self.series.get(at)?;
                (s.profile?, None, Item::from(s))
            }
        };
        let id = profile;
        let profile = self.profiles.get(&profile)?;
        let (parsed, facts) = self.read(Some(item), self.multi_of(indexer_id, torrent), torrent, title, attrs);
        let release = Release { title, size, parsed: &parsed, facts: &facts };
        let subject = Subject { kind: self.kind, profiles: vec![profile], file };
        // Sizes and release profiles are no answer of the quality profile: another release passes them.
        match judge::judge(&subject, &self.formats, &release, Bounds::default()) {
            Verdict::Remove { rule, .. } => Some((id, Some(rule))),
            Verdict::Keep { .. } => Some((id, None)),
        }
    }

    fn own_seasons(&self, media_id: i64, season: i64, episodes: &[u32]) -> BTreeMap<u32, bool> {
        let series = match self.kind {
            MainKind::Radarr => None,
            MainKind::Sonarr => self.by_media.get(&media_id).and_then(|&at| self.series.get(at)),
        };
        series.zip(u32::try_from(season).ok()).map(|(s, n)| s.seasons(n, episodes)).unwrap_or_default()
    }

    /// The library's seasons a release that names `season`, and `episodes` of it, may be of: every one,
    /// as a language seen for too many seasons only keeps them in the hunt. None when the library has
    /// no such season: a feed cannot invent scopes (docs/specs/dub-availability.md §3).
    pub fn seen_seasons(&self, media_id: i64, season: i64, episodes: &[u32]) -> Vec<i64> {
        let mut found = self.own_seasons(media_id, season, episodes);
        if found.is_empty() && !episodes.is_empty() {
            found = self.own_seasons(media_id, season, &[]);
        }
        found.into_keys().map(i64::from).collect()
    }

    /// The library's seasons a search for `season`, and `episode` of it, surely asked about: it can
    /// hold their hunt back. One that Sonarr may have asked for by another number counts only when
    /// the search can mean nothing else.
    pub fn searched_seasons(&self, media_id: i64, season: i64, episode: Option<u32>) -> Vec<i64> {
        let found = self.own_seasons(media_id, season, episode.as_slice());
        let only = found.len() == 1;
        found.into_iter().filter(|(_, sure)| *sure || only).map(|(s, _)| i64::from(s)).collect()
    }

    /// The library item of a title-index media id.
    fn item_by_media(&self, media_id: i64) -> Option<Item<'_>> {
        let &at = self.by_media.get(&media_id)?;
        Some(match self.kind {
            MainKind::Radarr => Item::from(&self.movies[at]),
            MainKind::Sonarr => Item::from(&self.series[at]),
        })
    }

    /// Whom an RSS release is judged for when it surely names the library item `media_id` (spec
    /// §3.1): the item's profile, and a movie's file. A series' release has no file to compare with:
    /// its episode number may be the scene's, which is not always the *arr's. `None`, so that every
    /// profile in use judges, when the item or its profile is not known, and when an id the feed
    /// attaches (`attrs`) is not the item's.
    fn rss_item(&self, media_id: i64, attrs: &[(String, String)]) -> Option<(Subject<'_>, Item<'_>)> {
        let &at = self.by_media.get(&media_id)?;
        let agrees = |names: &[&str], ids: &HashMap<u64, usize>| {
            attrs
                .iter()
                .filter(|(k, _)| names.contains(&k.as_str()))
                .filter_map(|(_, v)| v.trim().trim_start_matches("tt").parse::<u64>().ok())
                .all(|id| id == 0 || ids.get(&id) == Some(&at))
        };
        let (profile, file, same) = match self.kind {
            MainKind::Radarr => {
                let movie = self.movies.get(at)?;
                let same = agrees(&["tmdbid", "tmdb"], &self.by_tmdb) && agrees(&["imdbid", "imdb"], &self.by_imdb);
                (movie.profile?, movie.file.as_ref().filter(|_| self.upgrades), same)
            }
            MainKind::Sonarr => (self.series.get(at)?.profile?, None, agrees(&["tvdbid"], &self.by_tvdb)),
        };
        if !same {
            return None;
        }
        let profile = self.profiles.get(&profile)?;
        Some((Subject { kind: self.kind, profiles: vec![profile], file }, self.item_by_media(media_id)?))
    }

    /// The profiles and file that judge the releases of `q` (spec §3.1), with the library item
    /// the search names. `text_item` is the title index's media id of the one item a text search
    /// surely names, if it does.
    fn subject(&self, q: &Query, text_item: Option<i64>) -> (Subject<'_>, Option<Item<'_>>, Scope) {
        let num = |s: &Option<String>| s.as_deref().and_then(|v| v.parse::<u64>().ok());
        let all = || self.in_use.iter().filter_map(|p| self.profiles.get(p)).collect::<Vec<_>>();
        let one = |p: Option<i64>| p.and_then(|p| self.profiles.get(&p)).map(|p| vec![p]);
        let whole = |scope| (Subject { kind: self.kind, profiles: all(), file: None }, None, scope);
        if q.kind() != Kind::Search {
            return whole(Scope::Rss);
        }
        let text = q.q.is_some();
        // A search with text names its item by the ids beside the text, else by the text itself.
        let named = text_item.filter(|_| text).and_then(|m| self.by_media.get(&m));
        let with_file =
            |file: Option<&FileFacts>| if file.is_some() { Scope::ItemWithFile } else { Scope::ItemWithoutFile };
        let unknown = if text { Scope::TextSearch } else { Scope::IdNotInLibrary };
        match self.kind {
            MainKind::Radarr => {
                let at = num(&q.tmdbid)
                    .and_then(|t| self.by_tmdb.get(&t))
                    .or_else(|| num(&q.imdbid).and_then(|i| self.by_imdb.get(&i)))
                    .or(named);
                let Some(movie) = at.and_then(|&i| self.movies.get(i)) else { return whole(unknown) };
                let Some(profiles) = one(movie.profile) else { return whole(Scope::ItemWithoutProfile) };
                let file = movie.file.as_ref().filter(|_| self.upgrades);
                (Subject { kind: self.kind, profiles, file }, Some(Item::from(movie)), with_file(file))
            }
            MainKind::Sonarr => {
                let at = num(&q.tvdbid).and_then(|t| self.by_tvdb.get(&t)).or(named);
                let Some(series) = at.and_then(|&i| self.series.get(i)) else { return whole(unknown) };
                let Some(profiles) = one(series.profile) else { return whole(Scope::ItemWithoutProfile) };
                // Text beside or instead of season and episode (an anime search's absolute number, a
                // special's title) names no one episode for sure: the series' profile judges, no file.
                let episode = num(&q.season)
                    .zip(num(&q.ep))
                    .filter(|_| !text)
                    .and_then(|(s, e)| Some((u32::try_from(s).ok()?, u32::try_from(e).ok()?)));
                // Sonarr asks by the scene's numbers where a series has them.
                let episode = episode.and_then(|e| series.searched(e));
                let file = episode.and_then(|e| series.episodes.get(&e)).and_then(Option::as_ref);
                let file = file.filter(|_| self.upgrades);
                let scope = if episode.is_some() { with_file(file) } else { Scope::SeasonSearch };
                (Subject { kind: self.kind, profiles, file }, Some(Item::from(series)), scope)
            }
        }
    }
}

fn day_of(t: i64) -> i64 {
    t.div_euclid(86_400)
}

/// Unix seconds of an RSS `pubDate`, if it parses.
fn pub_time(s: Option<&str>) -> Option<i64> {
    crate::date::parse_rfc2822(s?)
}

/// Which releases of `page` go by these verdicts, with the RSS guards (spec §3.2): an RSS answer
/// never becomes empty, and its oldest release stays.
fn removable(verdicts: &[Verdict], rss: bool, page: &Page) -> Vec<bool> {
    let mut remove: Vec<bool> = verdicts.iter().map(|v| matches!(v, Verdict::Remove { .. })).collect();
    if !rss {
        return remove;
    }
    if remove.iter().all(|r| *r) {
        remove.fill(false);
        return remove;
    }
    let oldest = page
        .releases
        .iter()
        .enumerate()
        .min_by_key(|(i, r)| (pub_time(r.pub_date.as_deref()).unwrap_or(i64::MAX), usize::MAX - i))
        .map(|(i, _)| i);
    if let Some(i) = oldest {
        remove[i] = false;
    }
    remove
}

impl Filter {
    pub fn new(db: SqlitePool) -> Arc<Self> {
        Arc::new(Self {
            db,
            state: RwLock::new(Arc::new(State::default())),
            pending: Mutex::new(HashMap::new()),
            recent: Mutex::new(HashMap::new()),
            diag: Mutex::new(HashMap::new()),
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
            let id = row.id;
            if let Some(built) = self.build_one(row).await? {
                instances.insert(id, Arc::new(built));
            }
        }
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(State { instances });
        Ok(())
    }

    /// What `row` filters with, read from scratch; none when its filter is off.
    async fn build_one(&self, row: lib_db::InstanceRow) -> Result<Option<Inst>, sqlx::Error> {
        let s = InstanceSettings::from_db(&row.settings_json);
        let Some(kind) = MainKind::parse(&row.kind) else { return Ok(None) };
        if !row.enabled || s.filter_mode == FilterMode::Off {
            return Ok(None);
        }
        let cache = lib_db::get_cache(&self.db, row.id).await?.unwrap_or_default();
        let items: Vec<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{ITEM_COLS} WHERE instance_id = ?")))
            .bind(row.id)
            .fetch_all(&self.db)
            .await?;
        let media: Vec<MediaRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{MEDIA_COLS} WHERE instance_id = ?")))
            .bind(row.id)
            .fetch_all(&self.db)
            .await?;
        let built = tokio::task::spawn_blocking(move || {
            let profiles: Vec<QualityProfile> = serde_json::from_str(&cache.profiles_json).unwrap_or_default();
            let formats: Vec<CustomFormat> = serde_json::from_str(&cache.custom_formats_json).unwrap_or_default();
            let multi = multi_languages(kind, row.id, &cache.indexers_json);
            let revisions = serde_json::from_str::<crate::arr::models::MediaManagement>(&cache.media_mgmt_json)
                .ok()
                .and_then(|m| m.prefers_revisions());
            let version = row.version.as_deref().and_then(super::version);
            let entries = entry_ids(row.id, &cache.indexers_json);
            let limits = serde_json::from_str(&cache.limits_json).unwrap_or_default();
            let setup = Setup { version, multi, entries, limits, revisions };
            Inst::build(kind, &s, profiles, formats, items, media, setup)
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
        Ok(Some(built))
    }

    fn put(&self, instance_id: i64, inst: Option<Inst>) {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        let mut next = State::clone(&state);
        match inst {
            Some(i) => next.instances.insert(instance_id, Arc::new(i)),
            None => next.instances.remove(&instance_id),
        };
        *state = Arc::new(next);
    }

    /// Build one instance from scratch (or drop it: deleted, disabled or filter off).
    async fn rebuild_instance(&self, instance_id: i64) -> Result<(), sqlx::Error> {
        let built = match lib_db::get_instance(&self.db, instance_id).await? {
            Some(row) => self.build_one(row).await?,
            None => None,
        };
        self.put(instance_id, built);
        Ok(())
    }

    /// Read only the refetched movies and series of an instance into its snapshot.
    async fn patch_instance(
        &self,
        instance_id: i64,
        movies: HashSet<i64>,
        series: HashSet<i64>,
    ) -> Result<(), sqlx::Error> {
        let Some(old) = self.instance(instance_id) else { return self.rebuild_instance(instance_id).await };
        if movies.len() + series.len() > PATCH_MAX {
            return self.rebuild_instance(instance_id).await;
        }
        if movies.is_empty() && series.is_empty() {
            return Ok(());
        }
        let ids = |q: &mut QueryBuilder<Sqlite>, kind: &str, col: &str, set: &HashSet<i64>| {
            if set.is_empty() {
                return;
            }
            q.push(format!(" OR (kind = '{kind}' AND {col} IN ("));
            let mut sep = q.separated(", ");
            for id in set {
                sep.push_bind(*id);
            }
            sep.push_unseparated("))");
        };
        let mut q = QueryBuilder::<Sqlite>::new(format!("{ITEM_COLS} WHERE instance_id = "));
        q.push_bind(instance_id).push(" AND (0");
        ids(&mut q, "movie", "arr_id", &movies);
        ids(&mut q, "episode", "series_arr_id", &series);
        q.push(")");
        let items: Vec<ItemRow> = q.build_query_as().fetch_all(&self.db).await?;
        let mut q = QueryBuilder::<Sqlite>::new(format!("{MEDIA_COLS} WHERE instance_id = "));
        q.push_bind(instance_id).push(" AND (0");
        ids(&mut q, "movie", "arr_id", &movies);
        ids(&mut q, "series", "arr_id", &series);
        q.push(")");
        let media: Vec<MediaRow> = q.build_query_as().fetch_all(&self.db).await?;
        let patched = tokio::task::spawn_blocking(move || old.patched(&movies, &series, items, media))
            .await
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        tracing::debug!(instance = instance_id, "release filter updated");
        self.put(instance_id, Some(patched));
        Ok(())
    }

    /// Apply what [`changed`], [`instance_changed`] and [`items_changed`] recorded.
    async fn rebuild_dirty(&self) -> Result<(), sqlx::Error> {
        let d = std::mem::take(&mut *DIRTY.lock().unwrap_or_else(|e| e.into_inner()));
        if d.all {
            return self.rebuild().await;
        }
        for &id in &d.full {
            self.rebuild_instance(id).await?;
        }
        let mut series = d.series;
        for (id, movies) in d.movies {
            if !d.full.contains(&id) {
                self.patch_instance(id, movies, series.remove(&id).unwrap_or_default()).await?;
            }
        }
        for (id, series) in series {
            if !d.full.contains(&id) {
                self.patch_instance(id, HashSet::new(), series).await?;
            }
        }
        Ok(())
    }

    /// Background work: rebuild after changes, write the counters out.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.rebuild().await {
                tracing::warn!(error = %e, "building the release filter failed");
            }
            // One timer for the whole loop: a sleep made anew each pass started over after every
            // rebuild, and refetches that kept marking items changed kept the counts from flushing.
            let mut flush = tokio::time::interval(FLUSH_EVERY);
            flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = flush.tick() => me.flush().await,
                    () = CHANGED.notified() => {
                        tokio::time::sleep(REBUILD_DELAY).await;
                        if let Err(e) = me.rebuild_dirty().await {
                            tracing::warn!(error = %e, "rebuilding the release filter failed");
                        }
                    }
                }
            }
        });
    }

    /// Judge `page` for `instance_id` and, in `on` mode, drop what the instance would reject.
    /// Returns how many releases were removed.
    pub fn apply(
        &self,
        inst: &Inst,
        instance_id: i64,
        indexer_id: i64,
        query: &Query,
        page: &mut Page,
        feed: Feed<'_>,
    ) -> Vec<Mark> {
        if page.releases.is_empty() {
            return Vec::new();
        }
        let (subject, searched, scope) = inst.subject(query, feed.text_item);
        let multi = inst.multi_of(indexer_id, feed.torrent);
        let entries = inst.entries_of(indexer_id, feed.torrent);
        let now = crate::now();
        let rss = query.kind() == Kind::Rss;
        let by_item = if rss { inst.rss_items } else { FilterMode::Off };
        let mut unsure: [Vec<diag::Unsure>; 2] = Default::default();
        // What each release's own item says, where that is only recorded.
        let mut trial: Vec<Option<Verdict>> = Vec::new();
        // Whether a release is judged by its own item.
        let mut own: Vec<bool> = Vec::new();
        let mut verdicts: Vec<Verdict> = Vec::with_capacity(page.releases.len());
        for r in &page.releases {
            let named = (by_item != FilterMode::Off)
                .then(|| (feed.sure_item)(&r.title))
                .flatten()
                .and_then(|m| inst.rss_item(m, &r.attrs));
            // A search names its item; an RSS release names one by its title, if any.
            let item = searched
                .or(named.as_ref().map(|(_, item)| *item))
                .or_else(|| (feed.media_of)(&r.title).and_then(|m| inst.item_by_media(m)));
            let (parsed, facts) = inst.read(item, multi, feed.torrent, &r.title, &r.attrs);
            let release = Release { title: &r.title, size: r.size, parsed: &parsed, facts: &facts };
            // Its length and its tags count only where the item is sure (spec §3.1).
            let (named, own_bounds) =
                named.map(|(subject, item)| (subject, inst.bounds(Some(item), &entries, &release))).unzip();
            trial.push(
                named
                    .as_ref()
                    .filter(|_| by_item == FilterMode::Log)
                    .zip(own_bounds)
                    .map(|(own, bounds)| judge::judge(own, &inst.formats, &release, bounds)),
            );
            let named = named.filter(|_| by_item == FilterMode::On);
            own.push(named.is_some());
            let (subject, scope) = named.as_ref().map_or((&subject, scope), |s| (s, Scope::RssItem));
            let bounds =
                own_bounds.filter(|_| named.is_some()).unwrap_or_else(|| inst.bounds(searched, &entries, &release));
            let verdict = judge::judge(subject, &inst.formats, &release, bounds);
            if verdict == (Verdict::Keep { unsure: true }) {
                let cx = diag::Context { at: now, indexer_id, scope, item: item.map(|i| i.media.title.as_str()) };
                let why = diag::diagnose(subject, &inst.formats, &inst.custom_formats, &release, bounds, &cx);
                unsure[usize::from(named.is_some())].push(why);
            }
            verdicts.push(verdict);
        }
        let remove = removable(&verdicts, rss, page);
        // What judging by the item would remove as well, behind the same guards.
        let as_tried: Vec<Verdict> = verdicts.iter().zip(&trial).map(|(v, t)| t.unwrap_or(*v)).collect();
        let tried = removable(&as_tried, rss, page);
        let would = inst.mode != FilterMode::On;
        let mut removals = Vec::new();
        let mut marks = Vec::with_capacity(verdicts.len());
        // The page's counters, apart for the releases judged by their own item.
        let mut counts = [Counts::default(); 2];
        for (i, (v, rel)) in verdicts.iter().zip(&page.releases).enumerate() {
            let c = &mut counts[usize::from(own[i])];
            c.judged += 1;
            match *v {
                Verdict::Remove { rule, .. } if remove[i] => {
                    c.removed += 1;
                    c.by_rule[rule_index(rule)] += 1;
                }
                Verdict::Remove { .. } => c.kept_guard += 1,
                Verdict::Keep { unsure: true } => c.kept_unknown += 1,
                Verdict::Keep { unsure: false } => {}
            }
            // Recorded only: listed and marked, never counted as removed.
            let recorded = tried[i] && !remove[i];
            let decided = if recorded { as_tried[i] } else { *v };
            marks.push(match decided {
                Verdict::Remove { rule, profile } if recorded || (remove[i] && would) => Mark::Would { rule, profile },
                Verdict::Remove { rule, profile } if remove[i] => Mark::Removed { rule, profile },
                Verdict::Remove { rule, profile } => Mark::Guarded { rule, profile },
                Verdict::Keep { unsure } => Mark::Keep { unsure },
            });
            if let Verdict::Remove { rule, profile } = decided
                && (remove[i] || recorded)
            {
                removals.push(Removal {
                    at: now,
                    indexer_id,
                    title: rel.title.clone(),
                    rule: rule.as_str().to_owned(),
                    profile_id: profile,
                    would: would || recorded,
                });
            }
        }
        let [by_scope, by_own] = counts;
        let mut all = by_scope;
        all.add(&by_own);
        self.count(instance_id, now, &all, removals);
        {
            let mut diag = self.diag.lock().unwrap_or_else(|e| e.into_inner());
            let diag = diag.entry(instance_id).or_insert_with(|| Diag::new(now));
            let [unsure, unsure_own] = unsure;
            if by_scope.judged > 0 {
                diag.page(scope, &by_scope, unsure);
            }
            if by_own.judged > 0 {
                diag.page(Scope::RssItem, &by_own, unsure_own);
            }
        }
        if !would {
            let mut it = remove.iter();
            page.releases.retain(|_| !it.next().copied().unwrap_or(false));
        }
        marks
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

    /// Why releases of an instance stayed unsure, since the start (spec §7.1); `None` before its
    /// first judged page. Format and profile names come from the current snapshot.
    pub fn diagnostics(&self, instance_id: i64, samples: Option<&str>, recent: usize) -> Option<diag::Report> {
        let inst = self.instance(instance_id);
        let names: &[CustomFormat] = inst.as_ref().map_or(&[], |i| &i.custom_formats);
        let profile = |id: i64| inst.as_ref().and_then(|i| i.profiles.get(&id)).map(|p| p.name.clone());
        let diag = self.diag.lock().unwrap_or_else(|e| e.into_inner());
        Some(diag.get(&instance_id)?.report(names, &profile, samples, recent))
    }

    /// Write the counters. Called every couple of seconds and before they are read back.
    pub async fn flush(&self) {
        let rows: Vec<((i64, i64), Counts)> =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect();
        for ((instance_id, day), c) in rows {
            let r = sqlx::query(
                "INSERT INTO filter_day (instance_id, day, judged, removed, kept_unknown, kept_guard,
                                         quality_not_allowed, below_min_format_score, not_an_upgrade, size_limit,
                                         release_profile)
                 SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM instance WHERE id = ?)
                 ON CONFLICT (instance_id, day) DO UPDATE SET judged = judged + excluded.judged,
                   removed = removed + excluded.removed, kept_unknown = kept_unknown + excluded.kept_unknown,
                   kept_guard = kept_guard + excluded.kept_guard,
                   quality_not_allowed = quality_not_allowed + excluded.quality_not_allowed,
                   below_min_format_score = below_min_format_score + excluded.below_min_format_score,
                   not_an_upgrade = not_an_upgrade + excluded.not_an_upgrade,
                   size_limit = size_limit + excluded.size_limit,
                   release_profile = release_profile + excluded.release_profile",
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
            .bind(c.by_rule[3])
            .bind(c.by_rule[4])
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
                    not_an_upgrade, size_limit, release_profile
             FROM filter_day WHERE instance_id = ? AND day >= ? ORDER BY day",
        )
        .bind(instance_id)
        .bind(from_day)
        .fetch_all(&self.db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let by_rule = [
                    r.quality_not_allowed,
                    r.below_min_format_score,
                    r.not_an_upgrade,
                    r.size_limit,
                    r.release_profile,
                ];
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
    size_limit: i64,
    release_profile: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(series: i64, ep: i64, profile: i64) -> ItemRow {
        ItemRow {
            kind: "episode".into(),
            arr_id: series * 100 + ep,
            series_arr_id: Some(series),
            season: Some(1),
            episode: Some(ep),
            title: format!("Show {series}"),
            episode_title: None,
            year: None,
            quality_profile_id: Some(profile),
            original_lang_raw: None,
            file_json: None,
            tags_json: "[]".into(),
            runtime: None,
            renumbered: false,
            search_numbers: None,
        }
    }

    fn series_media(series: i64) -> MediaRow {
        MediaRow {
            id: series,
            kind: "series".into(),
            arr_id: series,
            tvdb_id: Some(1000 + series),
            tmdb_id: None,
            imdb_id: None,
            title: format!("Show {series}"),
            year: None,
        }
    }

    /// The ids of the profiles that judge an episode search of `series`.
    fn judges(inst: &Inst, series: i64) -> Vec<i64> {
        let pairs: Vec<(String, String)> =
            [("t", "tvsearch"), ("tvdbid", &(1000 + series).to_string()), ("season", "1")]
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
        let q = Query::parse(&pairs).unwrap();
        inst.subject(&q, None).0.profiles.iter().map(|p| p.id).collect()
    }

    /// Older versions read fewer languages, so an updated *arr is judged anew, also when nothing of
    /// its library changed.
    #[tokio::test]
    async fn an_updated_arr_rebuilds_its_filter() {
        let db = crate::db::open_memory().await.unwrap();
        // An id no other test marks: the marks are the process's.
        let id = 990_001;
        sqlx::query(
            "INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at)
             VALUES (?, 'sonarr', 's', 'http://s', x'', '{}', 0, 0)",
        )
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
        for (version, marked) in [("4.0.9.2244", true), ("4.0.9.2244", false), ("4.0.15.2941", true)] {
            crate::hunt::sync::note_version(&db, id, version).await.unwrap();
            assert_eq!(DIRTY.lock().unwrap().full.remove(&id), marked, "{version}");
        }
    }

    #[test]
    fn a_patch_reads_only_the_refetched_series_and_matches_a_full_build() {
        let profiles: Vec<QualityProfile> = (1..=3)
            .map(|id| {
                serde_json::from_value(serde_json::json!({ "id": id, "name": format!("P{id}"), "items": [] })).unwrap()
            })
            .collect();
        let s = InstanceSettings { filter_mode: FilterMode::On, ..InstanceSettings::default() };
        let build = |items, media| {
            Inst::build(MainKind::Sonarr, &s, profiles.clone(), Vec::new(), items, media, Setup::default())
        };
        let old = build(
            vec![episode(10, 1, 1), episode(10, 2, 1), episode(11, 1, 2)],
            vec![series_media(10), series_media(11)],
        );
        assert_eq!((judges(&old, 10), judges(&old, 11), old.in_use.clone()), (vec![1], vec![2], vec![1, 2]));

        // Series 10 moved to profile 3, series 11 was deleted, series 12 is new.
        let changed: HashSet<i64> = [10, 11, 12].into();
        let patched = old.patched(
            &HashSet::new(),
            &changed,
            vec![episode(10, 1, 3), episode(12, 1, 1)],
            vec![series_media(10), series_media(12)],
        );
        let fresh = build(vec![episode(10, 1, 3), episode(12, 1, 1)], vec![series_media(10), series_media(12)]);
        for (inst, what) in [(&patched, "patched"), (&fresh, "fresh")] {
            assert_eq!(judges(inst, 10), vec![3], "{what}");
            assert_eq!(judges(inst, 12), vec![1], "{what}");
            // Unknown to the library: every profile in use judges.
            assert_eq!(judges(inst, 11), vec![1, 3], "{what}");
            assert_eq!(inst.in_use, vec![1, 3], "{what}");
            assert_eq!(inst.series_at.len(), 2, "{what}");
        }
        // The snapshot it was made from is left alone.
        assert_eq!(judges(&old, 10), vec![1]);
    }

    #[test]
    fn a_sonarr_search_with_text_is_judged_by_its_series_profile_and_no_file() {
        let profiles: Vec<QualityProfile> = (1..=2)
            .map(|id| {
                serde_json::from_value(serde_json::json!({ "id": id, "name": format!("P{id}"), "items": [] })).unwrap()
            })
            .collect();
        let s = InstanceSettings { filter_mode: FilterMode::On, ..InstanceSettings::default() };
        let inst = Inst::build(
            MainKind::Sonarr,
            &s,
            profiles,
            Vec::new(),
            vec![episode(10, 1, 1), episode(11, 1, 2)],
            vec![series_media(10), series_media(11)],
            Setup::default(),
        );
        let judged = |pairs: &[(&str, &str)], text_item: Option<i64>| {
            let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            let (subject, item, scope) = inst.subject(&Query::parse(&pairs).unwrap(), text_item);
            (subject.profiles.iter().map(|p| p.id).collect::<Vec<_>>(), subject.file.is_some(), item.is_some(), scope)
        };
        // An anime search: the absolute number as text beside the id.
        assert_eq!(
            judged(&[("t", "tvsearch"), ("tvdbid", "1010"), ("q", "05")], None),
            (vec![1], false, true, Scope::SeasonSearch)
        );
        // Text alone that the title index placed (series 11), with or without it.
        let text = [("t", "search"), ("q", "Show 11 05")];
        assert_eq!(judged(&text, Some(11)), (vec![2], false, true, Scope::SeasonSearch));
        assert_eq!(judged(&text, None), (vec![1, 2], false, false, Scope::TextSearch));
        assert_eq!(judged(&text, Some(99)), (vec![1, 2], false, false, Scope::TextSearch), "not in the snapshot");
        // The text item counts for nothing in a search without text.
        assert_eq!(judged(&[("t", "tvsearch"), ("tvdbid", "9")], Some(11)).3, Scope::IdNotInLibrary);
    }

    #[test]
    fn a_search_by_scene_numbers_finds_its_episode_or_none() {
        let s = InstanceSettings { filter_mode: FilterMode::On, ..InstanceSettings::default() };
        let numbered = |id: i64, own: (i64, i64), asked: Option<&str>| ItemRow {
            arr_id: id,
            season: Some(own.0),
            episode: Some(own.1),
            search_numbers: asked.map(str::to_owned),
            ..episode(10, 1, 1)
        };
        let items = vec![
            numbered(1, (1, 1), None),
            numbered(2, (1, 2), None),
            numbered(3, (1, 3), Some("[[2,1]]")),
            numbered(4, (2, 1), Some("[[3,1],[7,1]]")),
            // Two episodes the scene has as one, and one it counts as another's own number.
            numbered(5, (2, 2), Some("[[3,2]]")),
            numbered(6, (2, 3), Some("[[3,2]]")),
            numbered(7, (2, 4), Some("[[1,2]]")),
            // Not readable: sure of nothing.
            numbered(8, (4, 1), Some("[[-1,1]]")),
        ];
        let inst =
            Inst::build(MainKind::Sonarr, &s, Vec::new(), Vec::new(), items, vec![series_media(10)], Setup::default());
        let found = |season, ep| inst.series[0].searched((season, ep));
        assert_eq!(found(1, 1), Some((1, 1)));
        assert_eq!(found(2, 1), Some((1, 3)), "not TVDB's 2x1");
        assert_eq!((found(3, 1), found(7, 1)), (Some((2, 1)), Some((2, 1))));
        assert_eq!((found(3, 2), found(1, 2)), (None, None), "one of two");

        // The dub check asks for seasons: all a release may be of, and those a search surely was for.
        let seen = |season, episodes: &[u32]| inst.seen_seasons(10, season, episodes);
        assert_eq!((seen(2, &[1]), seen(2, &[])), (vec![1], vec![1]));
        assert_eq!((seen(1, &[]), seen(1, &[2]), seen(1, &[9])), (vec![1, 2], vec![1, 2], vec![1, 2]));
        assert_eq!((seen(3, &[2]), seen(4, &[]), seen(-1, &[])), (vec![2], vec![], vec![]));
        let searched = |season, episode| inst.searched_seasons(10, season, episode);
        assert_eq!((searched(2, None), searched(3, Some(1)), searched(7, None)), (vec![1], vec![2], vec![2]));
        assert_eq!((searched(1, Some(1)), searched(1, Some(9))), (vec![1], vec![]));
        assert_eq!((found(1, 3), found(4, 1)), (None, None), "never searched by this");
        assert_eq!(found(9, 9), Some((9, 9)), "not in the library: no file either");
    }

    #[test]
    fn an_rss_release_of_a_series_is_judged_by_its_profile_and_no_file() {
        let profile = serde_json::from_value(serde_json::json!({ "id": 1, "name": "P1", "items": [] })).unwrap();
        let s = InstanceSettings { filter_mode: FilterMode::On, ..InstanceSettings::default() };
        let mut with_file = episode(10, 1, 1);
        let file = FileEvidence { scored: true, ..FileEvidence::default() };
        with_file.file_json = Some(serde_json::to_string(&file).unwrap());
        // Series 11's profile is not among the instance's.
        let inst = Inst::build(
            MainKind::Sonarr,
            &s,
            vec![profile],
            Vec::new(),
            vec![with_file, episode(11, 1, 2)],
            vec![series_media(10), series_media(11)],
            Setup::default(),
        );
        assert!(inst.series[0].episodes[&(1, 1)].is_some());
        let judged = |media: i64, id: Option<&str>| {
            let attrs: Vec<_> = id.map(|v| ("tvdbid".to_owned(), v.to_owned())).into_iter().collect();
            inst.rss_item(media, &attrs).map(|(subject, item)| {
                (subject.profiles.iter().map(|p| p.id).collect::<Vec<_>>(), subject.file.is_some(), &item.media.title)
            })
        };
        let show = "Show 10".to_owned();
        for id in [None, Some("1010"), Some("0")] {
            assert_eq!(judged(10, id), Some((vec![1], false, &show)), "{id:?}");
        }
        assert_eq!(judged(10, Some("1011")), None, "the feed names another series");
        assert_eq!((judged(11, None), judged(99, None)), (None, None), "no known profile, not in the library");
    }

    #[test]
    fn multi_language_settings_by_proxied_entry() {
        use Proxied::{Combined, Indexer};
        assert_eq!(proxied("https://predatarr:9797/torznab/7/3", 7), Some(Indexer(3)));
        assert_eq!(proxied("https://predatarr:9797/base/torznab/7/3/", 7), Some(Indexer(3)));
        assert_eq!(proxied("https://predatarr:9797/torznab/7/torrent", 7), Some(Combined { torrent: true }));
        assert_eq!(proxied("https://predatarr:9797/torznab/7/usenet/", 7), Some(Combined { torrent: false }));
        assert_eq!(proxied("https://predatarr:9797/torznab/8/3", 7), None);
        assert_eq!(proxied("https://predatarr:9797/torznab/7/torrents", 7), None);
        assert_eq!(proxied("https://indexer.example/api", 7), None);
        let json = serde_json::json!([
            { "base_url": "https://p:9797/torznab/7/1", "multi_languages": [4, 2] },
            { "base_url": "https://p:9797/torznab/7/2", "multi_languages": [] },
            // two entries for one indexer that disagree: unknown
            { "base_url": "https://p:9797/torznab/7/3", "multi_languages": [4] },
            { "base_url": "https://p:9797/torznab/7/3/", "multi_languages": [1] },
            // a language id the table lacks: unknown
            { "base_url": "https://p:9797/torznab/7/4", "multi_languages": [999] },
            { "base_url": "https://p:9797/torznab/7/usenet", "multi_languages": [4] },
        ])
        .to_string();
        let m = multi_languages(MainKind::Sonarr, 7, &json);
        assert_eq!(m.get(&Indexer(1)), Some(&Some(vec!["German", "French"])));
        assert_eq!(m.get(&Indexer(2)), Some(&Some(vec![])));
        assert_eq!(m.get(&Indexer(3)), Some(&None));
        assert_eq!(m.get(&Indexer(4)), Some(&None));
        assert_eq!(m.get(&Combined { torrent: false }), Some(&Some(vec!["German"])));
        assert!(!m.contains_key(&Combined { torrent: true }));
    }
}
