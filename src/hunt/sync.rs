//! Full library sync (SPEC §5.1). Read-only: only GETs.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa::ToSchema;

use super::{Deps, Resolved, Resolver, SeriesType};
use crate::arr::models::{
    ArrIndexer, ArrLimits, CustomFormat, Episode, ExtraFile, FileScore, FsListing, LanguageRef, MediaFile,
    MediaManagement, Movie, QualityProfile, ReleaseProfile, Series, SizeLimit, SystemStatus, Tag, poster_path,
    subtitles_for,
};
use crate::arr::{ArrClient, ArrError, ArrKind, works};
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
    /// Set when the *arr answered with far fewer items than are stored and the answer was not
    /// applied (SPEC §5.1).
    #[serde(default)]
    pub held: Option<HeldLibrary>,
}

/// A library answer held back by the shrink guard.
#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, ToSchema)]
pub struct HeldLibrary {
    /// Items the *arr returned.
    pub returned: usize,
    /// Items stored before.
    pub stored: usize,
    /// Items that had a file and came back without one, when that is what held the answer
    /// (0: it was held for having far fewer items).
    #[serde(default)]
    pub lost_files: usize,
}

/// A library answer is held back when it has fewer than half of the stored items and at least
/// this many fewer. Smaller libraries can change freely.
pub(crate) const SHRINK_MIN_LOST: usize = 20;

/// Whether an answer of `returned` items against `stored` ones looks like a failed read rather
/// than a cleaned-up library.
pub fn shrunk(stored: usize, returned: usize) -> bool {
    stored.saturating_sub(returned) >= SHRINK_MIN_LOST && returned * 2 < stored
}

/// An answer is also held back when at least this many items lost their file in it...
pub(crate) const FILE_LOSS_MIN: usize = 20;
/// ...and that is 1 in this many of the items with a file, or [`FILE_LOSS_MANY`] or more.
const FILE_LOSS_SHARE: usize = 20;
const FILE_LOSS_MANY: usize = 500;

/// Whether `lost` of `with_files` items losing their file in one answer looks like a missing disk
/// or mount rather than files a person deleted.
pub fn files_lost_many(with_files: usize, lost: usize) -> bool {
    lost >= FILE_LOSS_MIN && (lost.saturating_mul(FILE_LOSS_SHARE) >= with_files || lost >= FILE_LOSS_MANY)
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
    let status: SystemStatus = match client.get("/api/v3/system/status", &[]).await {
        // Nothing there: perhaps an app with the other version of the API was added as the wrong kind.
        Err(ArrError::Status(404)) => {
            let other = client.other_api().get::<SystemStatus>("/api/v3/system/status", &[]).await;
            let name = other.ok().and_then(|s| s.app_name).ok_or(ArrError::Status(404))?;
            let shown: String = name.chars().take(32).collect();
            return Err(ArrError::UnsupportedVersion(format!("{shown}, not {}", client.kind.app_name())));
        }
        r => r?,
    };
    match status_problem(client.kind, &status) {
        None => Ok(status),
        Some(found) => Err(ArrError::UnsupportedVersion(found)),
    }
}

/// What an app that answered is instead of the one it was added as; `None` when it is that one.
fn status_problem(kind: ArrKind, status: &SystemStatus) -> Option<String> {
    let app = kind.app_name();
    let version: String = status.version.chars().take(32).collect();
    if let Some(name) = &status.app_name
        && !name.eq_ignore_ascii_case(app)
    {
        // Readarr itself ended; its forks (Bookshelf, …) keep its API under names of their own.
        let known = ["Radarr", "Sonarr", "Lidarr", "Chaptarr", "Whisparr", "Prowlarr"];
        if kind != ArrKind::Readarr || known.iter().any(|k| name.eq_ignore_ascii_case(k)) {
            let shown: String = name.chars().take(32).collect();
            return Some(format!("{shown}, not {app}"));
        }
    }
    match (kind, status.major()) {
        (_, Some(major)) if kind.majors().contains(&major) => None,
        (ArrKind::Whisparr | ArrKind::WhisparrV3, Some(2 | 3)) => {
            Some(format!("Whisparr {version}, which has a type of its own"))
        }
        _ => Some(format!("{app} {version}")),
    }
}

/// Store the version an *arr reported. The release filter reads some titles as that version does.
pub async fn note_version(db: &sqlx::SqlitePool, instance_id: i64, version: &str) -> Result<(), sqlx::Error> {
    let version: String = version.chars().take(32).collect();
    if db::set_version(db, instance_id, &version).await? {
        crate::filter::instance_changed(instance_id);
    }
    Ok(())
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
    fetch_meta_print(client, now, false).await.map(|(meta, _)| meta)
}

/// The keys of an indexer or download client that decide whether a search can find and grab
/// something. Names, tags and the rest do not.
const SETUP_KEYS: [&str; 7] =
    ["id", "enable", "enableRss", "enableAutomaticSearch", "enableInteractiveSearch", "priority", "protocol"];

/// A fingerprint of the setup a search depends on: the quality profiles and custom formats as read,
/// and which indexers and download clients exist, enabled and in what order. Hex SHA-256.
fn setup_print(meta: &CacheRow, indexers: &[Value], clients: &[Value]) -> String {
    use crate::hash::Sha256;
    fn project(raw: &[Value]) -> Vec<Value> {
        let mut rows: Vec<(i64, Value)> = raw
            .iter()
            .filter_map(|r| {
                let obj = r.as_object()?;
                let kept: serde_json::Map<String, Value> =
                    SETUP_KEYS.iter().filter_map(|k| obj.get(*k).map(|v| ((*k).to_owned(), v.clone()))).collect();
                Some((obj.get("id").and_then(Value::as_i64).unwrap_or(0), Value::Object(kept)))
            })
            .collect();
        rows.sort_by_key(|(id, _)| *id);
        rows.into_iter().map(|(_, v)| v).collect()
    }
    let doc = serde_json::json!({
        "profiles": meta.profiles_json,
        "formats": meta.custom_formats_json,
        "indexers": project(indexers),
        "clients": project(clients),
    });
    let digest = Sha256::digest(doc.to_string().as_bytes());
    digest.iter().fold(String::with_capacity(64), |mut s, b| {
        s.push_str(&format!("{b:02x}"));
        s
    })
}

/// [`fetch_meta`], plus the setup fingerprint: `None` when the indexers or download clients
/// could not be read, so a failed read is never taken for a change.
pub(crate) async fn fetch_meta_print(
    client: &ArrClient,
    now: i64,
    with_print: bool,
) -> Result<(CacheRow, Option<String>), ArrError> {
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
    let raw_indexers = match client.get::<Vec<Value>>("/api/v3/indexer", &[]).await {
        Ok(raw) => Some(raw),
        Err(e) => {
            tracing::debug!(error = %e, "reading the *arr's indexers failed");
            None
        }
    };
    let indexers = raw_indexers.as_deref().map(ArrIndexer::from_list).unwrap_or_default();
    // Only for the release filter too: what could not be read is not judged.
    let limits = ArrLimits {
        sizes: read_or_none::<Vec<Value>>(client, "/api/v3/qualitydefinition").await.map(|r| SizeLimit::from_list(&r)),
        maximum_size: read_or_none::<Value>(client, "/api/v3/config/indexer")
            .await
            .and_then(|r| r.get("maximumSize")?.as_i64())
            .filter(|n| *n >= 0),
        release_profiles: read_or_none::<Vec<Value>>(client, "/api/v3/releaseprofile")
            .await
            .map(|r| ReleaseProfile::from_list(&r)),
    };
    let meta = CacheRow {
        languages_json: to_json(&languages),
        profiles_json: to_json(&profiles),
        custom_formats_json: to_json(&formats),
        tags_json: to_json(&tags),
        media_mgmt_json: to_json(&media),
        indexers_json: to_json(&indexers),
        limits_json: to_json(&limits),
        fetched_at: now,
    };
    // Only for the setup fingerprint (SPEC §5.4).
    if !with_print {
        return Ok((meta, None));
    }
    let clients = match client.get::<Vec<Value>>("/api/v3/downloadclient", &[]).await {
        Ok(raw) => Some(raw),
        Err(e) => {
            tracing::debug!(error = %e, "reading the *arr's download clients failed");
            None
        }
    };
    let print = raw_indexers.zip(clients).map(|(i, c)| setup_print(&meta, &i, &c));
    Ok((meta, print))
}

async fn read_or_none<T: serde::de::DeserializeOwned>(client: &ArrClient, path: &str) -> Option<T> {
    match client.get(path, &[]).await {
        Ok(read) => Some(read),
        Err(e) => {
            tracing::debug!(error = %e, path, "reading a setting of the *arr failed");
            None
        }
    }
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// A runtime the *arr lists; it has 0 for one it does not know.
fn minutes(listed: Option<i64>) -> Option<i64> {
    listed.filter(|m| (1..=10_000).contains(m))
}

fn parse_time(s: Option<&str>) -> Option<i64> {
    crate::date::parse_rfc3339(s?)
}

pub(crate) fn lang_column(langs: &[Lang]) -> String {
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
    if prev.is_some_and(|p| p.external_fetched_at.is_some_and(|t| now - t < EXTRAS_TTL)) {
        keep_extras(file, prev);
    }
}

/// The external subtitles last known for an unchanged file, however old: for when they could not be
/// read this time. Without them one failed request made a file with its subtitle beside it a file
/// that lacks it, and the hunt went looking for another. They keep their date, so the next sync asks
/// again.
pub(crate) fn keep_extras(file: &mut FileEvidence, prev: Option<&FileEvidence>) {
    if let Some(prev) = prev
        && prev.file_id == file.file_id
        && prev.relative_path == file.relative_path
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
    note_version(&deps.db, inst.id, &status.version).await?;
    progress.set_phase("metadata", 0);
    let (meta, print) = fetch_meta_print(&client, now, true).await?;
    let resolver = Resolver::load(&deps.db, inst.id).await?;
    let settings = InstanceSettings::from_db(&inst.settings_json);

    let mut report = SyncReport { version: status.version.clone(), ..SyncReport::default() };
    let mut library: Vec<LibraryTitle> = Vec::new();
    let mut shelf = Shelf::default();
    let (items, keep_series) = if client.kind.movies() {
        let items =
            movies(deps, inst, &client, &resolver, &settings, progress, &mut report, &mut library, &mut shelf, now)
                .await?;
        (items, vec![])
    } else {
        titles(deps, inst, &client, &resolver, &settings, progress, &mut report, &mut library, &mut shelf, now).await?
    };
    progress.set_phase("saving", items.len());
    report.items = items.len();
    let before = db::get_cache(&deps.db, inst.id).await?;
    db::put_cache(&deps.db, inst.id, &meta).await?;
    // A library that shrank by more than half is more likely a failed read than a clean-up: keep
    // what is stored until the same answer comes twice or a person accepts it.
    // So is an answer in which many files are gone at once (one disk of a pool, a mount): applied,
    // every such item would turn into a `missing` hunt and the *arr would download it all again.
    let stored = usize::try_from(db::item_count(&deps.db, inst.id).await?).unwrap_or(0);
    let (lost, with_files) = db::files_lost(&deps.db, inst.id, &items).await?;
    let lost_many = files_lost_many(with_files, lost);
    if shrunk(stored, items.len()) || lost_many {
        let held = db::get_held(&deps.db, inst.id).await?;
        let returned = i64::try_from(items.len()).unwrap_or(i64::MAX);
        let lost_key = lost_many.then(|| i64::try_from(lost).unwrap_or(i64::MAX));
        // The next sync agrees: the same count, and as many files lost.
        let agrees = held.held_items == Some(returned) && held.held_lost == lost_key;
        if !agrees && !held.held_confirmed {
            let stored_key = i64::try_from(stored).unwrap_or(i64::MAX);
            db::set_held(&deps.db, inst.id, Some((returned, stored_key, lost_key))).await?;
            tracing::warn!(instance = inst.id, returned = items.len(), stored, lost, "library answer held back");
            let what = if lost_many { "files" } else { "items" };
            crate::notify::raise(
                crate::notify::Event::new(crate::notify::Kind::LibraryHeld).instance(inst.id).detail(what),
            );
            let lost_files = if lost_many { lost } else { 0 };
            report.held = Some(HeldLibrary { returned: items.len(), stored, lost_files });
            report.duration_ms = started.elapsed().as_millis() as u64;
            return Ok(report);
        }
    }
    db::set_held(&deps.db, inst.id, None).await?;
    if let Some(print) = print {
        note_setup(deps, inst, &settings, &print, now).await?;
    }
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

/// Remember the *arr's setup fingerprint. When it differs from the last one, release checks made
/// before are stale from now on, and the given-up items are armed again (with
/// `rearm_on_config_change`) or wait for a person to do it from the instance page.
async fn note_setup(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    print: &str,
    now: i64,
) -> Result<(), SyncError> {
    let stored = db::get_config(&deps.db, inst.id).await?;
    match stored.config_print.as_deref() {
        None => db::set_config(&deps.db, inst.id, print, None, false).await?,
        Some(old) if old == print => {}
        Some(_) => {
            let auto = settings.rearm_on_config_change;
            db::set_config(&deps.db, inst.id, print, Some(now), !auto).await?;
            let mut affected = 0;
            if auto {
                affected = crate::db::hunts::reset_exhausted(&deps.db, inst.id, now).await?;
                db::clear_rearm_pending(&deps.db, inst.id).await?;
            }
            tracing::info!(instance = inst.id, affected, automatic = auto, "the *arr's setup changed");
            crate::db::auth::audit(
                &deps.db,
                now,
                "predatarr",
                "instance_setup_changed",
                Some(&inst.id.to_string()),
                serde_json::json!({ "rearmed": affected, "automatic": auto }),
            )
            .await?;
        }
    }
    Ok(())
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
                ..rules::Facts::default()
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
        runtime: minutes(m.info.runtime),
        added_at: parse_time(m.added.as_deref()),
        ext: db::ExtIds::new(m.tmdb_id, None, m.imdb_id.as_deref()),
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

/// Item records for every episode of a series, scene of a site, album of an artist or book of an
/// author. Its external subtitles are read with it every time, so
/// they carry no date: one changed every row of the library with every sync.
pub(crate) fn series_records(
    kind: ArrKind,
    s: &Series,
    episodes: Vec<Episode>,
    files: &[MediaFile],
    extras: &Extras,
    now: i64,
) -> Vec<ItemRecord> {
    let (original_lang, original_lang_raw) = original(&s.original_language);
    let files: HashMap<i64, &MediaFile> = files.iter().map(|f| (f.id, f)).collect();
    let sort_title = s.sort_title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| s.title.to_lowercase());
    let poster = poster_path(&s.images);
    let added = parse_time(s.added.as_deref());
    let series_type = SeriesType::of(s.info.series_type.as_deref());
    let ext = db::ExtIds::new(s.tmdb_id, s.tvdb_id, s.imdb_id.as_deref());
    // Only Sonarr's episodes have the scene's own numbers.
    let renumbered = kind == ArrKind::Sonarr && s.renumbered();
    episodes
        .into_iter()
        .map(|ep| {
            let search_numbers =
                if kind == ArrKind::Sonarr { ep.search_numbers(&s.alternate_titles) } else { Vec::new() };
            let media = (ep.has_file && ep.episode_file_id > 0).then(|| files.get(&ep.episode_file_id)).flatten();
            let file = media.map(|mf| {
                let mut ev = mf.evidence();
                if kind.works() {
                    // Nothing in a song or book is a language track.
                    (ev.audio, ev.embedded_subs) = (None, None);
                }
                match extras {
                    Extras::Unwanted => {}
                    // A file whose folder is not known was not looked for: that is not "none there".
                    Extras::Read(subs) => ev.external_subs = subs.get(&mf.id).cloned(),
                    Extras::Failed(known) => keep_extras(&mut ev, known.get(&ep.id)),
                }
                ev
            });
            let air = crate::media::parse_time(ep.air_date_utc.as_deref());
            let rec = ItemRecord {
                kind: "episode",
                arr_id: ep.id,
                series_arr_id: Some(s.id),
                season: Some(ep.season_number).filter(|_| !kind.works()),
                // Whisparr's scenes have a season, their year, but no number in it.
                episode: Some(ep.episode_number).filter(|_| kind == ArrKind::Sonarr),
                absolute_episode: ep.absolute_episode_number.filter(|n| (1..=100_000).contains(n)),
                search_numbers,
                title: s.title.clone(),
                episode_title: ep.title,
                year: s.year,
                sort_title: sort_title.clone(),
                monitored: s.monitored && ep.monitored,
                available: air.is_some_and(|t| t <= now),
                quality_profile_id: ep.quality_profile_id.or(Some(s.quality_profile_id)).filter(|&p| p > 0),
                original_lang: original_lang.clone(),
                original_lang_raw: original_lang_raw.clone(),
                tags: s.tags.clone(),
                series_type: series_type.map(|t| t.as_str().to_owned()),
                poster_path: poster.clone(),
                added_at: added,
                air_date: air,
                runtime: minutes(ep.runtime).or(minutes(s.info.runtime)),
                renumbered,
                ext: ext.clone(),
                ..ItemRecord::default()
            };
            finish(rec, file)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn movies(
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
    if client.kind.main().is_some() {
        library.extend(movies.iter().filter_map(LibraryTitle::from_movie));
    }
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
                let (rec, file) = &mut out[idx];
                if let Some(f) = file {
                    keep_extras(f, prev.get(&rec.arr_id));
                }
            }
        }
    }
    drop(results);
    Ok(out.into_iter().map(|(rec, file)| finish(rec, file)).collect())
}

/// The external subtitles of a series' files.
pub(crate) enum Extras {
    /// Its target looks for none.
    Unwanted,
    /// Per file id, for every file whose folder was listed.
    Read(HashMap<i64, Vec<ExternalSub>>),
    /// The folders could not be listed; what is stored for its episodes, by episode id.
    Failed(HashMap<i64, FileEvidence>),
}

/// A series with its episodes, files and external subtitles.
type SeriesData = (Series, Vec<Episode>, Vec<MediaFile>, Extras);

/// Folders listed per series at most (one per season, usually).
const MAX_DIRS_PER_SERIES: usize = 128;

/// External subtitles of each file, from listings of the files' folders.
async fn series_subtitles(client: &ArrClient, files: &[MediaFile]) -> Result<HashMap<i64, Vec<ExternalSub>>, ArrError> {
    let mut dirs: Vec<&str> = files.iter().filter_map(MediaFile::directory).collect();
    dirs.sort_unstable();
    dirs.dedup();
    let mut names: HashMap<&str, Vec<String>> = HashMap::new();
    for dir in dirs.into_iter().take(MAX_DIRS_PER_SERIES) {
        let q = [("path", dir.to_owned()), ("includeFiles", "true".to_owned())];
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
    db: &sqlx::SqlitePool,
    instance_id: i64,
    client: &ArrClient,
    series: Series,
    want_extras: bool,
) -> (i64, Result<SeriesData, ArrError>) {
    let id = series.id;
    let fut = async {
        let mut skipped = 0;
        if let Some(names) = works::Names::of(client.kind) {
            let (episodes, files) = fetch_works(client, &names, &series).await?;
            return Ok((series, episodes, files, Extras::Unwanted));
        }
        let q = [("seriesId", id.to_string())];
        let episodes = parse_each(client.get_list("/api/v3/episode", &q).await?, Episode::valid, &mut skipped);
        let files = parse_each(client.get_list("/api/v3/episodefile", &q).await?, MediaFile::valid, &mut skipped);
        let extras = if want_extras {
            match series_subtitles(client, &files).await {
                Ok(subs) => Extras::Read(subs),
                Err(e @ ArrError::Auth(_)) => return Err(e),
                Err(e) => {
                    tracing::warn!(series = id, error = %e, "fetching external subtitles failed");
                    Extras::Failed(known_files(db, instance_id, id).await)
                }
            }
        } else {
            Extras::Unwanted
        };
        Ok((series, episodes, files, extras))
    };
    (id, fut.await)
}

/// The albums of an artist or books of an author, each with the one file its files come down to.
async fn fetch_works(
    client: &ArrClient,
    names: &works::Names,
    title: &Series,
) -> Result<(Vec<Episode>, Vec<MediaFile>), ArrError> {
    let q = [(names.title_id, title.id.to_string())];
    let raw: Vec<Value> = client.get_list(names.parts, &q).await?;
    let mut parts: Vec<Episode> = raw.into_iter().filter_map(|v| works::part(client.kind, title, v)).collect();
    if !parts.iter().any(|p| p.has_file) {
        return Ok((parts, Vec::new()));
    }
    let raw: Vec<Value> = client.get_list(names.files, &q).await?;
    let mut files = works::files(client.kind, title.info.path.as_deref(), raw);
    let mut out = Vec::new();
    for p in parts.iter_mut().filter(|p| p.has_file) {
        // Counted, but not in the list: it came or went in between, and the next read tells.
        let Some(file) = files.remove(&p.id) else { continue };
        p.episode_file_id = file.id;
        out.push(file);
    }
    Ok((parts, out))
}

/// Where the app lists its series, sites, artists or authors.
pub(crate) fn titles_path(kind: ArrKind) -> &'static str {
    works::Names::of(kind).map_or("/api/v3/series", |n| n.titles)
}

/// One entry of [`titles_path`]; `None` when it does not read as one.
pub(crate) fn parse_title(kind: ArrKind, raw: Value) -> Option<Series> {
    if kind.works() {
        return works::title(kind, raw);
    }
    serde_json::from_value(raw).ok().filter(Series::valid)
}

/// The stored evidence of a series' episodes, by episode id; none when that cannot be read either.
async fn known_files(db: &sqlx::SqlitePool, instance_id: i64, series: i64) -> HashMap<i64, FileEvidence> {
    match db::existing_series_files(db, instance_id, series).await {
        Ok(rows) => previous_files(rows),
        Err(e) => {
            tracing::warn!(series, error = %e, "reading the subtitles known before failed");
            HashMap::new()
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn titles(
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
) -> Result<(Vec<ItemRecord>, Vec<i64>), SyncError> {
    let kind = client.kind;
    progress.set_phase("series", 0);
    let raw: Vec<Value> = client.get_list(titles_path(kind), &[]).await?;
    let listed = raw.len();
    let series: Vec<Series> = raw.into_iter().filter_map(|v| parse_title(kind, v)).collect();
    report.skipped += listed - series.len();
    if kind.main().is_some() {
        library.extend(series.iter().filter_map(LibraryTitle::from_series));
    }
    progress.set_phase("episodes", series.len());

    let jobs = series.into_iter().map(|s| {
        let want = wants_extras(resolver, &s.tags, SeriesType::of(s.info.series_type.as_deref()));
        fetch_series(&deps.db, inst.id, client, s, want)
    });
    let mut stream = stream::iter(jobs).buffer_unordered(settings.http_concurrency as usize);
    let mut items = Vec::new();
    let mut failed = Vec::new();
    while let Some((series_id, res)) = stream.next().await {
        progress.tick();
        match res {
            Ok((s, episodes, files, extras)) => {
                shelf.add_series(&s, &episodes, &files, now);
                report.extras_failed += usize::from(matches!(extras, Extras::Failed(_)));
                items.extend(series_records(kind, &s, episodes, &files, &extras, now));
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
