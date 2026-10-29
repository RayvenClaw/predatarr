//! Full library sync (SPEC §5.1). Read-only: only GETs.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;

use super::{Deps, Resolved, Resolver, SeriesType};
use crate::arr::models::{
    ArrIndexer, CustomFormat, Episode, ExtraFile, FileScore, FsListing, LanguageRef, MediaFile, MediaManagement, Movie,
    QualityProfile, Series, SystemStatus, Tag, poster_path, subtitles_for,
};
use crate::arr::{ArrClient, ArrError, ArrKind};
use crate::db::library::{self as db, CacheRow, InstanceRow, ItemRecord};
use crate::lang::{ExternalSub, Lang};
use crate::media::{FileRecord, TitleRecord};
use crate::rules::{self, FileEvidence, Policy, Tri};
use crate::settings::InstanceSettings;
use crate::titles::library::LibraryTitle;

/// External subtitle lists are reused for this long (SPEC §5.1).
const EXTRAS_TTL: i64 = 86_400;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Arr(#[from] ArrError),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("the stored API key cannot be decrypted with this key file")]
    Decrypt,
    #[error("the stored base URL is invalid")]
    BadUrl,
}

impl SyncError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Arr(e) => e.code(),
            Self::Db(_) => "internal",
            Self::Decrypt => "api_key_unreadable",
            Self::BadUrl => "invalid_base_url",
        }
    }
}

/// Live progress of a running sync, read by the status endpoint.
#[derive(Default)]
pub struct Progress {
    phase: Mutex<&'static str>,
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    pub fn set_phase(&self, phase: &'static str, total: usize) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = phase;
        self.total.store(total as u64, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
    }

    pub fn tick(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> (&'static str, u64, u64) {
        (
            *self.phase.lock().unwrap_or_else(|e| e.into_inner()),
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, ToSchema)]
pub struct SyncReport {
    pub items: usize,
    /// Records that failed validation and were skipped.
    pub skipped: usize,
    pub extras_fetched: usize,
    pub extras_failed: usize,
    /// Sonarr series whose episodes could not be fetched (their items were kept).
    pub failed_series: usize,
    pub duration_ms: u64,
    pub version: String,
}

/// Build a client for a stored instance.
pub fn client_for(deps: &Deps, inst: &InstanceRow) -> Result<ArrClient, SyncError> {
    let kind = ArrKind::parse(&inst.kind).ok_or(SyncError::BadUrl)?;
    let base = crate::arr::validate_base_url(&inst.base_url, inst.allow_http).map_err(|_| SyncError::BadUrl)?;
    let plain = deps.key.decrypt(&inst.api_key_enc, &db::api_key_aad(inst.id)).map_err(|_| SyncError::Decrypt)?;
    let key = String::from_utf8(plain.to_vec()).map_err(|_| SyncError::Decrypt)?;
    Ok(ArrClient::new(&deps.http, kind, base, key.into()))
}

/// `system/status`, checked against the expected app and minimum version.
pub async fn check_status(client: &ArrClient) -> Result<SystemStatus, ArrError> {
    let status: SystemStatus = client.get("/api/v3/system/status", &[]).await?;
    let app = client.kind.app_name();
    if let Some(name) = &status.app_name
        && !name.eq_ignore_ascii_case(app)
    {
        let shown: String = name.chars().take(32).collect();
        return Err(ArrError::UnsupportedVersion(format!("{shown}, not {app}")));
    }
    match status.major() {
        Some(major) if major >= client.kind.min_major() => Ok(status),
        _ => {
            Err(ArrError::UnsupportedVersion(format!("{app} {}", status.version.chars().take(32).collect::<String>())))
        }
    }
}

/// Parse each element on its own so one bad record doesn't sink the sync.
pub(crate) fn parse_each<T: DeserializeOwned>(
    values: Vec<Value>,
    valid: impl Fn(&T) -> bool,
    skipped: &mut usize,
) -> Vec<T> {
    values
        .into_iter()
        .filter_map(|v| match serde_json::from_value::<T>(v) {
            Ok(t) if valid(&t) => Some(t),
            _ => {
                *skipped += 1;
                None
            }
        })
        .collect()
}

pub(crate) async fn fetch_meta(client: &ArrClient, now: i64) -> Result<CacheRow, ArrError> {
    let mut skipped = 0;
    let languages: Vec<LanguageRef> =
        parse_each(client.get("/api/v3/language", &[]).await?, |l: &LanguageRef| l.name.len() <= 64, &mut skipped);
    let profiles: Vec<QualityProfile> =
        parse_each(client.get("/api/v3/qualityprofile", &[]).await?, |p: &QualityProfile| p.id > 0, &mut skipped);
    let formats: Vec<CustomFormat> =
        parse_each(client.get("/api/v3/customformat", &[]).await?, |c: &CustomFormat| c.id > 0, &mut skipped);
    let tags: Vec<Tag> =
        parse_each(client.get("/api/v3/tag", &[]).await?, |t: &Tag| t.id > 0 && t.label.len() <= 256, &mut skipped);
    let media: MediaManagement = client.get("/api/v3/config/mediamanagement", &[]).await?;
    // Only for the release filter's multi-language rule: a failure leaves it unknown, not the sync.
    let indexers = match client.get::<Vec<Value>>("/api/v3/indexer", &[]).await {
        Ok(raw) => ArrIndexer::from_list(&raw),
        Err(e) => {
            tracing::debug!(error = %e, "reading the *arr's indexers failed");
            Vec::new()
        }
    };
    Ok(CacheRow {
        languages_json: to_json(&languages),
        profiles_json: to_json(&profiles),
        custom_formats_json: to_json(&formats),
        tags_json: to_json(&tags),
        media_mgmt_json: to_json(&media),
        indexers_json: to_json(&indexers),
        fetched_at: now,
    })
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

fn parse_time(s: Option<&str>) -> Option<i64> {
    OffsetDateTime::parse(s?, &Rfc3339).ok().map(|t| t.unix_timestamp())
}

fn lang_column(langs: &[Lang]) -> String {
    if langs.is_empty() {
        String::new()
    } else {
        format!(",{},", langs.iter().map(Lang::as_str).collect::<Vec<_>>().join(","))
    }
}

fn original(lang: &Option<LanguageRef>) -> (Option<String>, Option<String>) {
    match lang {
        Some(l) => (Lang::parse(&l.name).map(|l| l.to_string()), Some(l.name.chars().take(64).collect())),
        None => (None, None),
    }
}

/// Fill the denormalized columns from the evidence and serialize it.
pub(crate) fn finish(mut rec: ItemRecord, file: Option<FileEvidence>) -> ItemRecord {
    if let Some(f) = &file {
        rec.audio_langs = lang_column(&f.audio_langs());
        rec.sub_langs = lang_column(&f.sub_langs());
        rec.quality_name = Some(f.quality.name.clone()).filter(|n| !n.is_empty());
        rec.file_json = serde_json::to_string(f).ok();
    }
    rec
}

pub(crate) fn previous_files(rows: Vec<db::ExistingFile>) -> HashMap<i64, FileEvidence> {
    rows.into_iter()
        .filter_map(|r| Some((r.arr_id, serde_json::from_str::<FileEvidence>(r.file_json.as_deref()?).ok()?)))
        .collect()
}

/// Reuse a fresh external-subtitle list if the file is unchanged.
fn reuse_extras(file: &mut FileEvidence, prev: Option<&FileEvidence>, now: i64) {
    if let Some(prev) = prev
        && prev.file_id == file.file_id
        && prev.relative_path == file.relative_path
        && prev.external_fetched_at.is_some_and(|t| now - t < EXTRAS_TTL)
    {
        file.external_subs = prev.external_subs.clone();
        file.external_fetched_at = prev.external_fetched_at;
    }
}

/// What a sync read for the library browser (docs/specs/library-browser.md).
#[derive(Default)]
pub(crate) struct Shelf {
    pub titles: Vec<TitleRecord>,
    pub files: Vec<FileRecord>,
}

impl Shelf {
    pub fn add_movie(&mut self, m: &Movie) {
        let (title, file) = crate::media::movie(m);
        self.titles.push(title);
        self.files.extend(file);
    }

    pub fn add_series(&mut self, s: &Series, episodes: &[Episode], files: &[MediaFile], now: i64) {
        let (title, files) = crate::media::series(s, episodes, files, now);
        self.titles.push(title);
        self.files.extend(files);
    }
}

/// Run a full sync and store the result. Returns the report on success.
pub async fn full(deps: &Deps, inst: &InstanceRow, progress: &Progress) -> Result<SyncReport, SyncError> {
    let started = std::time::Instant::now();
    let now = crate::now();
    let client = client_for(deps, inst)?;
    progress.set_phase("connecting", 0);
    let status = check_status(&client).await?;
    db::set_version(&deps.db, inst.id, &status.version.chars().take(32).collect::<String>()).await?;
    progress.set_phase("metadata", 0);
    let meta = fetch_meta(&client, now).await?;
    let resolver = Resolver::load(&deps.db, inst.id).await?;
    let settings = InstanceSettings::from_db(&inst.settings_json);

    let mut report = SyncReport { version: status.version.clone(), ..SyncReport::default() };
    let mut library: Vec<LibraryTitle> = Vec::new();
    let mut shelf = Shelf::default();
    let (items, keep_series) = match client.kind {
        ArrKind::Radarr => (
            radarr(deps, inst, &client, &resolver, &settings, progress, &mut report, &mut library, &mut shelf, now)
                .await?,
            vec![],
        ),
        ArrKind::Sonarr => {
            sonarr(deps, inst, &client, &resolver, &settings, progress, &mut report, &mut library, &mut shelf, now)
                .await?
        }
    };
    progress.set_phase("saving", items.len());
    report.items = items.len();
    let before = db::get_cache(&deps.db, inst.id).await?;
    db::put_cache(&deps.db, inst.id, &meta).await?;
    let mut changed = db::replace_items(&deps.db, inst.id, &items, &keep_series, now).await?;
    // The title store must never hold a sync back; it is rebuilt from what was just read.
    match crate::db::titles::replace_library(&deps.db, inst.id, &library, now).await {
        Ok(titles) if titles.is_empty() => {}
        Ok(titles) => {
            crate::titles::changed();
            changed.extend(titles);
        }
        Err(e) => tracing::warn!(instance = inst.id, error = %e, "storing the library titles failed"),
    }
    // Nor must the library browser's copy: it only shows what was read.
    if let Err(e) = crate::db::media::replace(&deps.db, inst.id, &shelf.titles, &shelf.files, &keep_series, now).await {
        tracing::warn!(instance = inst.id, error = %e, "storing the library browser's titles failed");
    }
    // The release filter reads profiles and formats from the cache, and items and titles per movie
    // or series: an unchanged library is not read again (the whole of a large one took over a
    // second, every hour).
    if before.is_none_or(|b| !b.same_content(&meta)) {
        crate::filter::instance_changed(inst.id);
    } else if !changed.is_empty() {
        crate::filter::items_changed(inst.id, changed.movies, changed.series);
    }
    report.duration_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

/// Whether the item's target could be satisfied by external subtitle files.
pub(crate) fn wants_extras(resolver: &Resolver, tags: &[i64], series_type: Option<SeriesType>) -> bool {
    matches!(resolver.resolve(tags, series_type), Resolved::Target(_, t) if t.wants_external_subs())
}

/// Movie files asked for per `GET /api/v3/moviefile` call (the ids go into the query string).
const SCORE_BATCH: usize = 100;

/// Fill in the custom-format score and cutoff state of the movies' files. Radarr's movie listing
/// reports neither, so without this every file would count as score 0 with its cutoff met.
/// A failed call leaves the listing's values; only an authentication failure is an error.
pub(crate) async fn movie_file_scores(client: &ArrClient, movies: &mut [Movie]) -> Result<(), ArrError> {
    let ids: Vec<i64> = movies.iter().filter_map(|m| m.movie_file.as_ref().map(|f| f.id)).filter(|&i| i > 0).collect();
    let mut scores: HashMap<i64, FileScore> = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(SCORE_BATCH) {
        let query: Vec<(&str, String)> = chunk.iter().map(|id| ("movieFileIds", id.to_string())).collect();
        match client.get_list::<Vec<Value>>("/api/v3/moviefile", &query).await {
            Ok(values) => {
                for v in values {
                    if let Ok(s) = serde_json::from_value::<FileScore>(v) {
                        scores.insert(s.id, s);
                    }
                }
            }
            Err(e @ ArrError::Auth(_)) => return Err(e),
            Err(e) => {
                tracing::warn!(error = %e, "reading the custom-format scores of movie files failed");
                break;
            }
        }
    }
    for f in movies.iter_mut().filter_map(|m| m.movie_file.as_mut()) {
        if let Some(s) = scores.get(&f.id) {
            f.custom_format_score = s.custom_format_score.or(f.custom_format_score);
            f.quality_cutoff_not_met = s.quality_cutoff_not_met.or(f.quality_cutoff_not_met);
        }
    }
    Ok(())
}

/// A movie's record and file evidence. The third value is `Some(video stem)`
/// when its external subtitles should be fetched: only when a subtitle rule
/// could use them and embedded tracks don't already settle it (SPEC §5.1).
pub(crate) fn movie_record(
    m: Movie,
    prev: Option<&FileEvidence>,
    resolver: &Resolver,
    now: i64,
) -> (ItemRecord, Option<FileEvidence>, Option<Option<String>>) {
    let (original_lang, original_lang_raw) = original(&m.original_language);
    let mut file = m.movie_file.as_ref().map(MediaFile::evidence);
    let mut fetch = None;
    if let Some(f) = &mut file {
        reuse_extras(f, prev, now);
        if f.external_subs.is_none()
            && let Resolved::Target(_, target) = resolver.resolve(&m.tags, None)
            && target.wants_external_subs()
        {
            let facts = rules::Facts {
                monitored: true,
                available: true,
                original: original_lang.as_deref().and_then(Lang::parse),
                file: Some(f),
            };
            let policy = Policy { monitored_only: false, skip_unreleased: false };
            if rules::evaluate(Some(target), &facts, policy).trace.accept != Some(Tri::Pass) {
                fetch = Some(m.movie_file.as_ref().and_then(|mf| mf.video_stem()).map(str::to_owned));
            }
        }
    }
    let rec = ItemRecord {
        kind: "movie",
        arr_id: m.id,
        sort_title: m.sort_title.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| m.title.to_lowercase()),
        title: m.title,
        year: m.year,
        monitored: m.monitored,
        available: m.is_available,
        quality_profile_id: Some(m.quality_profile_id).filter(|&p| p > 0),
        original_lang,
        original_lang_raw,
        tags: m.tags,
        poster_path: poster_path(&m.images),
        added_at: parse_time(m.added.as_deref()),
        ..ItemRecord::default()
    };
    (rec, file, fetch)
}

/// A movie's external subtitles, as parsed from its extra files.
pub(crate) async fn movie_extras(
    client: &ArrClient,
    movie_id: i64,
    file_id: i64,
    stem: Option<&str>,
    skipped: &mut usize,
) -> Result<Vec<ExternalSub>, ArrError> {
    let values: Vec<Value> = client.get("/api/v3/extrafile", &[("movieId", movie_id.to_string())]).await?;
    let extras: Vec<ExtraFile> = parse_each(values, ExtraFile::valid, skipped);
    Ok(extras
        .iter()
        // Subtitles found by a disk scan aren't linked to a file yet (movieFileId 0).
        .filter(|e| e.movie_file_id.is_none_or(|id| id == 0 || id == file_id))
        .filter_map(|e| e.subtitle(stem))
        .take(64)
        .collect())
}

/// Item records for every episode of a series.
pub(crate) fn series_records(
    s: &Series,
    episodes: Vec<Episode>,
    files: &[MediaFile],
    extras: Option<&HashMap<i64, Vec<ExternalSub>>>,
    now: i64,
) -> Vec<ItemRecord> {
    let (original_lang, original_lang_raw) = original(&s.original_language);
    let files: HashMap<i64, &MediaFile> = files.iter().map(|f| (f.id, f)).collect();
    let sort_title = s.sort_title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| s.title.to_lowercase());
    let poster = poster_path(&s.images);
    let added = parse_time(s.added.as_deref());
    let series_type = SeriesType::of(s.info.series_type.as_deref());
    episodes
        .into_iter()
        .map(|ep| {
            let media = (ep.has_file && ep.episode_file_id > 0).then(|| files.get(&ep.episode_file_id)).flatten();
            let file = media.map(|mf| {
                let mut ev = mf.evidence();
                if let Some(extras) = extras {
                    ev.external_subs = Some(extras.get(&mf.id).cloned().unwrap_or_default());
                    ev.external_fetched_at = Some(now);
                }
                ev
            });
            let air = parse_time(ep.air_date_utc.as_deref());
            let rec = ItemRecord {
                kind: "episode",
                arr_id: ep.id,
                series_arr_id: Some(s.id),
                season: Some(ep.season_number),
                episode: Some(ep.episode_number),
                title: s.title.clone(),
                episode_title: ep.title,
                year: s.year,
                sort_title: sort_title.clone(),
                monitored: s.monitored && ep.monitored,
                available: air.is_some_and(|t| t <= now),
                quality_profile_id: Some(s.quality_profile_id).filter(|&p| p > 0),
                original_lang: original_lang.clone(),
                original_lang_raw: original_lang_raw.clone(),
                tags: s.tags.clone(),
                series_type: series_type.map(|t| t.as_str().to_owned()),
                poster_path: poster.clone(),
                added_at: added,
                air_date: air,
                ..ItemRecord::default()
            };
            finish(rec, file)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn radarr(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    resolver: &Resolver,
    settings: &InstanceSettings,
    progress: &Progress,
    report: &mut SyncReport,
    library: &mut Vec<LibraryTitle>,
    shelf: &mut Shelf,
    now: i64,
) -> Result<Vec<ItemRecord>, SyncError> {
    progress.set_phase("movies", 0);
    let raw: Vec<Value> = client.get_list("/api/v3/movie", &[]).await?;
    let mut movies: Vec<Movie> = parse_each(raw, Movie::valid, &mut report.skipped);
    movie_file_scores(client, &mut movies).await?;
    library.extend(movies.iter().filter_map(LibraryTitle::from_movie));
    let prev = previous_files(db::existing_files(&deps.db, inst.id, "movie").await?);

    let mut out: Vec<(ItemRecord, Option<FileEvidence>)> = Vec::with_capacity(movies.len());
    let mut wanted: Vec<(usize, i64, i64, Option<String>)> = Vec::new();
    for m in movies {
        let id = m.id;
        shelf.add_movie(&m);
        let (rec, file, fetch) = movie_record(m, prev.get(&id), resolver, now);
        if let (Some(stem), Some(f)) = (fetch, &file) {
            wanted.push((out.len(), id, f.file_id, stem));
        }
        out.push((rec, file));
    }

    progress.set_phase("subtitles", wanted.len());
    let mut results = stream::iter(wanted)
        .map(|(idx, movie_id, file_id, stem)| async move {
            let mut skipped = 0;
            let res = movie_extras(client, movie_id, file_id, stem.as_deref(), &mut skipped).await;
            (idx, res, skipped)
        })
        .buffer_unordered(settings.http_concurrency as usize);
    while let Some((idx, res, skipped)) = results.next().await {
        progress.tick();
        report.skipped += skipped;
        match res {
            Ok(subs) => {
                if let Some(f) = out[idx].1.as_mut() {
                    f.external_subs = Some(subs);
                    f.external_fetched_at = Some(now);
                }
                report.extras_fetched += 1;
            }
            Err(e @ ArrError::Auth(_)) => return Err(e.into()),
            Err(e) => {
                tracing::warn!(instance = inst.id, error = %e, "fetching external subtitles failed");
                report.extras_failed += 1;
            }
        }
    }
    drop(results);
    Ok(out.into_iter().map(|(rec, file)| finish(rec, file)).collect())
}

/// A series with its episodes, files, and (if wanted) external subtitles per file id.
type SeriesData = (Series, Vec<Episode>, Vec<MediaFile>, Option<HashMap<i64, Vec<ExternalSub>>>);

/// Folders listed per series at most (one per season, usually).
const MAX_DIRS_PER_SERIES: usize = 128;

/// External subtitles of each file, from listings of the files' folders.
async fn series_subtitles(client: &ArrClient, files: &[MediaFile]) -> Result<HashMap<i64, Vec<ExternalSub>>, ArrError> {
    let mut dirs: Vec<&str> = files.iter().filter_map(MediaFile::directory).collect();
    dirs.sort_unstable();
    dirs.dedup();
    let mut names: HashMap<&str, Vec<String>> = HashMap::new();
    for dir in dirs.into_iter().take(MAX_DIRS_PER_SERIES) {
        let q = [("path", format!("{dir}/")), ("includeFiles", "true".to_owned())];
        let listing: FsListing = client.get("/api/v3/filesystem", &q).await?;
        names.insert(dir, listing.subtitle_names());
    }
    Ok(files
        .iter()
        .filter_map(|f| {
            let in_dir = names.get(f.directory()?)?;
            Some((f.id, subtitles_for(in_dir, f.video_stem()?)))
        })
        .collect())
}

pub(crate) async fn fetch_series(
    client: &ArrClient,
    series: Series,
    want_extras: bool,
) -> (i64, Result<SeriesData, ArrError>) {
    let id = series.id;
    let q = [("seriesId", id.to_string())];
    let fut = async {
        let mut skipped = 0;
        let episodes = parse_each(client.get_list("/api/v3/episode", &q).await?, Episode::valid, &mut skipped);
        let files = parse_each(client.get_list("/api/v3/episodefile", &q).await?, MediaFile::valid, &mut skipped);
        let extras = if want_extras {
            match series_subtitles(client, &files).await {
                Ok(subs) => Some(subs),
                Err(e @ ArrError::Auth(_)) => return Err(e),
                Err(e) => {
                    tracing::warn!(series = id, error = %e, "fetching external subtitles failed");
                    None
                }
            }
        } else {
            None
        };
        Ok((series, episodes, files, extras))
    };
    (id, fut.await)
}

#[allow(clippy::too_many_arguments)]
async fn sonarr(
    _deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    resolver: &Resolver,
    settings: &InstanceSettings,
    progress: &Progress,
    report: &mut SyncReport,
    library: &mut Vec<LibraryTitle>,
    shelf: &mut Shelf,
    now: i64,
) -> Result<(Vec<ItemRecord>, Vec<i64>), SyncError> {
    progress.set_phase("series", 0);
    let raw: Vec<Value> = client.get_list("/api/v3/series", &[]).await?;
    let series: Vec<Series> = parse_each(raw, Series::valid, &mut report.skipped);
    library.extend(series.iter().filter_map(LibraryTitle::from_series));
    progress.set_phase("episodes", series.len());

    let jobs = series.into_iter().map(|s| {
        let want = wants_extras(resolver, &s.tags, SeriesType::of(s.info.series_type.as_deref()));
        fetch_series(client, s, want)
    });
    let mut stream = stream::iter(jobs).buffer_unordered(settings.http_concurrency as usize);
    let mut items = Vec::new();
    let mut failed = Vec::new();
    while let Some((series_id, res)) = stream.next().await {
        progress.tick();
        match res {
            Ok((s, episodes, files, extras)) => {
                shelf.add_series(&s, &episodes, &files, now);
                items.extend(series_records(&s, episodes, &files, extras.as_ref(), now));
            }
            Err(e @ ArrError::Auth(_)) => return Err(e.into()),
            Err(e) => {
                tracing::warn!(instance = inst.id, series = series_id, error = %e, "fetching a series failed");
                failed.push(series_id);
            }
        }
    }
    report.failed_series = failed.len();
    Ok((items, failed))
}

/// Parsed metadata cache, for the preflight and the tag list.
pub struct Meta {
    pub languages: Vec<LanguageRef>,
    pub profiles: Vec<QualityProfile>,
    pub custom_formats: Vec<CustomFormat>,
    pub tags: Vec<Tag>,
    pub media: Option<MediaManagement>,
}

impl Meta {
    pub fn from_cache(c: Option<&CacheRow>) -> Self {
        fn parse<T: DeserializeOwned>(s: Option<&str>) -> Vec<T> {
            s.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
        }
        Self {
            languages: parse(c.map(|c| c.languages_json.as_str())),
            profiles: parse(c.map(|c| c.profiles_json.as_str())),
            custom_formats: parse(c.map(|c| c.custom_formats_json.as_str())),
            tags: parse(c.map(|c| c.tags_json.as_str())),
            media: c.and_then(|c| serde_json::from_str(&c.media_mgmt_json).ok()),
        }
    }
}
