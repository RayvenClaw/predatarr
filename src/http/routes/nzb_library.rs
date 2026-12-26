//! `/nzb-library`: NZB files saved from a stream, to watch again without a search and without the
//! indexer (docs/specs/nzb-library.md). Every principal is an admin in v1, so a valid session or API
//! key is the whole authorisation, and the library is shared. The NZB and any key it needs stay sealed
//! in the database and leave only through the download.

use std::sync::Arc;

use crate::hash::Sha256;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::search::file_name;
use super::stream::{begin, begin_saved, info_of, not_ready, session_of};
use super::torznab::served;
use super::valid_id;
use crate::db::auth::audit;
use crate::db::nzb_library::{
    self as db, EntryRow, FolderError, FolderRow, Inserted, NewEntry, SealedRow, StoredImage,
};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::stream::session::{StreamFailure, StreamInfo};
use crate::stream::source::{self, Fetched, Keep, NzbSource, StorePassword};
use crate::usenet::nzb::{self, Password};
use crate::vfs::recall::Recall;

/// Characters of a name, as the table's check counts them.
const NAME_MAX: usize = 255;
pub(super) const UNNAMED: &str = "Unnamed release";
/// A name of the icon library the GUI uses: letters and digits.
const ICON_MAX: usize = 64;
/// What an uploaded image weighs at most. The GUI shrinks a larger one first.
pub const IMAGE_MAX_BYTES: usize = 1024 * 1024;
/// A request carrying that image: it travels as hex in JSON, so the CSRF guard needs no exception.
pub const IMAGE_BODY_MAX_BYTES: usize = 2 * IMAGE_MAX_BYTES + 256;

/// Whether this is a route that takes an image, whose body is larger than the others'.
pub fn is_image_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1/nzb-library/") else { return false };
    let folder = rest.strip_prefix("folders/").and_then(|r| r.strip_suffix("/image"));
    let id = folder.or_else(|| rest.strip_suffix("/poster"));
    id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Serialize, ToSchema)]
pub struct NzbEntry {
    pub id: i64,
    pub name: String,
    /// The indexer it came from, as it was named then.
    pub indexer: Option<String>,
    pub files: i64,
    /// What the release weighs on Usenet.
    pub posted_bytes: i64,
    /// What the NZB file itself weighs.
    pub nzb_bytes: i64,
    pub saved_at: i64,
    pub last_played_at: Option<i64>,
    pub folder_id: i64,
    /// The poster's version, when there is one: pass it as `v` to the poster route.
    pub poster_version: Option<String>,
    /// When the oldest file of the NZB was posted (its own `date`), Unix seconds, when known.
    pub posted_at: Option<i64>,
    /// Days since then.
    pub age_days: Option<i64>,
    /// A provider states how many days it keeps, and this NZB is older: it has probably expired.
    pub beyond_retention: bool,
    /// The last availability check: `ok`, `partial` (some articles gone) or `expired`; absent if never checked.
    pub availability: Option<String>,
    pub checked_at: Option<i64>,
    /// Articles asked about at the last check, and how many of them were gone.
    pub checked_articles: i64,
    pub missing_articles: i64,
    /// The copy on this server, when one was asked for.
    pub offline: Option<OfflineCopy>,
}

/// An entry's download to this server.
#[derive(Serialize, ToSchema)]
pub struct OfflineCopy {
    /// `queued`, `downloading`, `done` or `failed`.
    pub state: String,
    /// Articles of the NZB, how many are handled, and how many no provider had.
    pub total: i64,
    pub done: i64,
    pub missing: i64,
    /// What the copy takes on disk.
    pub bytes: i64,
    /// With `failed`: `disk_full`, `write_failed`, `no_provider`, `providers_unavailable`,
    /// `unreadable` or `files_missing`.
    pub error: Option<String>,
}

impl NzbEntry {
    /// Adds the age hint: `retention` is the longest any enabled provider keeps (0 = none says).
    fn with_age(mut self, retention: i64, now: i64) -> Self {
        self.age_days = self.posted_at.map(|t| now.saturating_sub(t).max(0) / 86_400);
        self.beyond_retention = retention > 0 && self.age_days.is_some_and(|d| d > retention);
        self
    }
}

/// An entry as the list shows it, with its age hint.
pub(super) async fn entry_of(st: &AppState, id: i64) -> Result<NzbEntry, ApiError> {
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let retention = db::max_retention(&st.db).await?;
    Ok(NzbEntry::from(row).with_age(retention, crate::now()))
}

impl From<EntryRow> for NzbEntry {
    fn from(r: EntryRow) -> Self {
        NzbEntry {
            id: r.id,
            name: r.name,
            indexer: r.indexer,
            files: r.files,
            posted_bytes: r.posted_bytes,
            nzb_bytes: r.nzb_bytes,
            saved_at: r.created_at,
            last_played_at: r.last_played_at,
            folder_id: r.folder_id,
            poster_version: r.poster_version,
            posted_at: r.posted_at,
            age_days: None,
            beyond_retention: false,
            availability: r.avail_state,
            checked_at: r.avail_checked_at,
            checked_articles: r.avail_sampled,
            missing_articles: r.avail_missing,
            offline: r.offline_state.map(|state| OfflineCopy {
                state,
                total: r.offline_total.unwrap_or(0),
                done: r.offline_done.unwrap_or(0),
                missing: r.offline_missing.unwrap_or(0),
                bytes: r.offline_bytes.unwrap_or(0),
                error: r.offline_error,
            }),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct NzbFolder {
    pub id: i64,
    /// The folder it sits in; `null` at the top.
    pub parent_id: Option<i64>,
    pub name: String,
    /// A name of the icon library, when one was picked.
    pub icon: Option<String>,
    /// The uploaded image's version, when there is one: pass it as `v` to the image route.
    pub image_version: Option<String>,
    /// This is Unsorted, where a saved NZB lands. It stays at the top and cannot be deleted.
    pub is_default: bool,
}

impl From<FolderRow> for NzbFolder {
    fn from(r: FolderRow) -> Self {
        NzbFolder {
            id: r.id,
            parent_id: r.parent_id,
            name: r.name,
            icon: r.icon,
            image_version: r.image_version,
            is_default: r.id == db::UNSORTED,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbFolderCreate {
    /// 1–255 characters after trimming, no control characters.
    pub name: String,
    /// The folder to create it in; `null` for the top.
    pub parent_id: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbFolderMove {
    /// The folder to move it into; `null` for the top.
    pub parent_id: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbMove {
    pub folder_id: i64,
}

/// A selection of the library, moved in one step.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbMoveMany {
    /// Ids of saved NZBs, 5000 at most.
    pub entries: Vec<i64>,
    /// Ids of folders, 1000 at most. Each goes with all it holds.
    pub folders: Vec<i64>,
    /// The folder they go into; `null` for the top, which takes folders only.
    pub target: Option<i64>,
}

/// A selection of the library, deleted in one step.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbDeleteMany {
    /// Ids of saved NZBs, 5000 at most.
    pub entries: Vec<i64>,
    /// Ids of folders, 1000 at most. The NZBs in them go to Unsorted unless `entries` names them.
    pub folders: Vec<i64>,
}

/// Checks a selection: something in it, no more than the library can hold, and ids only.
fn checked_selection(entries: &[i64], folders: &[i64]) -> Result<(), ApiError> {
    let over = |ids: &[i64], max: i64| i64::try_from(ids.len()).unwrap_or(i64::MAX) > max;
    if entries.is_empty() && folders.is_empty() {
        return Err(ApiError::invalid("Choose at least one NZB or folder."));
    }
    if over(entries, db::MAX_ENTRIES) || over(folders, db::MAX_FOLDERS) {
        return Err(ApiError::invalid("That is more than the library can hold."));
    }
    entries.iter().chain(folders).try_for_each(|&id| valid_id(id).map(|_| ()))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbFolderIcon {
    /// A name of the icon library: up to 64 ASCII letters and digits.
    pub icon: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbImageUpload {
    /// The file, in hex: PNG, JPEG, GIF or WebP, 1 MiB at most.
    pub data: String,
}

#[derive(Deserialize, utoipa::IntoParams)]
pub struct ImageQuery {
    /// The version the URL names; such a URL is cached for good.
    pub v: Option<String>,
}

impl From<FolderError> for ApiError {
    fn from(e: FolderError) -> Self {
        let refused = |code, message| ApiError::new(StatusCode::CONFLICT, code, message);
        match e {
            FolderError::Db(e) => e.into(),
            FolderError::NotFound => ApiError::NOT_FOUND,
            FolderError::TooDeep => refused("folder_too_deep", "Folders go at most four levels deep."),
            FolderError::IntoItself => refused("folder_into_itself", "A folder cannot go inside itself."),
            FolderError::Unsorted => refused("folder_unsorted", "The default folder stays where it is."),
            FolderError::Full => refused("folders_full", "The library holds as many folders as it can."),
        }
    }
}

/// An image as it came in: hex in JSON, told by its bytes, and named by its digest.
fn checked_image(data: &str) -> Result<StoredImage, ApiError> {
    if data.len() > 2 * IMAGE_MAX_BYTES {
        return Err(ApiError::PAYLOAD_TOO_LARGE);
    }
    let image = crate::hex::decode(data).ok_or(ApiError::INVALID_REQUEST)?;
    let image_type = image_type(&image).ok_or(ApiError::invalid("Use a PNG, JPEG, GIF or WebP image."))?;
    let image_version = crate::hex::encode(&Sha256::digest(&image)[..16]);
    Ok(StoredImage { image_type: image_type.to_owned(), image_version, image })
}

/// An image on its way out. A URL naming the current version never changes; any other may.
fn image_answer(image: StoredImage, asked: Option<&str>) -> Response {
    let cache = if asked == Some(image.image_version.as_str()) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    let etag = format!("\"{}\"", image.image_version);
    ([(CONTENT_TYPE, image.image_type), (CACHE_CONTROL, cache.to_owned()), (ETAG, etag)], image.image).into_response()
}

/// The type of an image, from its first bytes. What the client calls it does not count: only these four
/// are ever served back, which leaves out SVG, the one image format that can run a script.
fn image_type(data: &[u8]) -> Option<&'static str> {
    match data {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbRename {
    /// 1–255 characters after trimming, no control characters.
    pub name: String,
}

/// The name a release title gives an entry. A title comes from an indexer, so what would not pass as
/// a typed name is dropped rather than refused.
pub(super) fn name_from_title(title: Option<&str>) -> String {
    let clean: String = title.unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let name: String = clean.trim().chars().take(NAME_MAX).collect();
    let name = name.trim_end();
    if name.is_empty() { UNNAMED.to_owned() } else { name.to_owned() }
}

fn checked_icon(icon: &str) -> Result<&str, ApiError> {
    if icon.is_empty() || icon.len() > ICON_MAX || !icon.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(ApiError::invalid("That is not an icon's name."));
    }
    Ok(icon)
}

fn checked_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("A name has 1 to 255 characters and no control characters."));
    }
    Ok(name)
}

/// A file name for the download. A key from the title goes in it the way downloaders read it,
/// `Name{{key}}.nzb`, unless it holds characters that have no safe place in the header.
pub(super) fn download_name(name: &str, password: Option<&Password>) -> String {
    let plain = file_name(Some(name), "nzb");
    match password.map(Password::as_str) {
        Some(key) if key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) => {
            format!("{}{{{{{key}}}}}.nzb", plain.trim_end_matches(".nzb"))
        }
        _ => plain,
    }
}

fn unreadable(id: i64) -> ApiError {
    tracing::error!(entry = id, "an NZB Library entry cannot be opened");
    ApiError::INTERNAL
}

/// The NZB and the title's key of an entry. Inflating up to 32 MiB is left to the blocking pool.
pub(super) async fn open(st: &AppState, id: i64, row: SealedRow) -> Option<(Zeroizing<Vec<u8>>, Option<Password>)> {
    let key = Arc::clone(&st.key);
    let digest = row.digest;
    let sealed_body = row.body_enc;
    let sealed_password = row.password_enc;
    tokio::task::spawn_blocking(move || {
        let body = source::open_body(&key, &digest, &sealed_body)?;
        let password = match &sealed_password {
            Some(p) => Some(source::open_password(&key, &digest, p)?),
            None => None,
        };
        Some((body, password))
    })
    .await
    .map_err(|_| tracing::error!(entry = id, "opening an NZB Library entry panicked"))
    .ok()?
}

/// What an entry's last start left. One that cannot be used is no reason not to play: it is rewritten.
async fn recall_of(st: &AppState, id: i64, digest: Vec<u8>) -> Option<Recall> {
    let sealed = db::start_facts(&st.db, id).await.ok()??;
    let key = Arc::clone(&st.key);
    let opened = tokio::task::spawn_blocking(move || {
        source::open_start(&key, &digest, &sealed).and_then(|record| Recall::decode(&record))
    })
    .await
    .ok()?;
    if opened.is_none() {
        tracing::warn!(entry = id, "what an NZB Library entry's last start left cannot be used");
    }
    opened
}

/// Seals what a start learned and stores it, if an entry holds this NZB.
pub(super) async fn store_start(st: &AppState, digest: [u8; 32], recall: Arc<Recall>) {
    if !matches!(db::id_of(&st.db, &digest).await, Ok(Some(_))) {
        return;
    }
    let key = Arc::clone(&st.key);
    let sealed = tokio::task::spawn_blocking(move || {
        recall.encode().and_then(|record| source::seal_start(&key, &digest, &record))
    })
    .await;
    match sealed {
        Ok(Some(sealed)) => {
            if let Err(e) = db::set_start_facts(&st.db, &digest, &sealed, crate::now()).await {
                tracing::warn!(error = %e, "what a start learned could not be stored");
            }
        }
        // Too large to keep: the release plays, only without a head start.
        Ok(None) => tracing::info!("what a start learned is too large to store"),
        Err(e) => tracing::error!(error = %e, "sealing what a start learned panicked"),
    }
}

/// The [`Keep`] for the NZB with this digest.
pub(super) fn keeper(st: &AppState, digest: [u8; 32]) -> Keep {
    let st = st.clone();
    Arc::new(move |recall| {
        let st = st.clone();
        Box::pin(async move { store_start(&st, digest, recall).await })
    })
}

/// The [`StorePassword`] for the NZB with this digest: an entry saved before the password was
/// known plays without asking from then on.
pub(super) fn password_store(st: &AppState, digest: [u8; 32]) -> StorePassword {
    let st = st.clone();
    Box::new(move |password| {
        Box::pin(async move {
            let sealed = source::seal_password(&st.key, &digest, &password);
            if let Err(e) = db::set_password(&st.db, &digest, &sealed).await {
                tracing::warn!(error = %e, "a password that worked could not be stored");
            }
        })
    })
}

/// Builds the session's NZB from the row. It runs inside the session, like a grab from the indexer.
pub(super) async fn load(st: AppState, id: i64) -> Result<Fetched, StreamFailure> {
    let failure = |detail: &str| {
        StreamFailure::new("library_unreadable", "This entry of the NZB library cannot be read.").with_detail(detail)
    };
    let row = db::sealed(&st.db, id).await.map_err(|_| failure("the entry could not be read"))?;
    let row = row.ok_or_else(|| failure("the entry was deleted"))?;
    let (name, indexer) = (row.name.clone(), row.indexer.clone());
    let recall = recall_of(&st, id, row.digest.clone()).await;
    let (bytes, password) = open(&st, id, row).await.ok_or_else(|| failure("the sealed NZB does not open"))?;
    let mut parsed = nzb::parse(&bytes).map_err(|e| failure(&e.to_string()))?;
    if let Some(p) = password.clone() {
        parsed.offer_password(p);
    }
    let source = NzbSource::new(bytes.to_vec(), &parsed, Some(name), password, indexer);
    let keep = Some(keeper(&st, source.digest));
    Ok(Fetched { nzb: parsed, source: Some(Arc::new(source)), recall, keep, unlocked: None })
}

#[utoipa::path(get, path = "/api/v1/nzb-library", tag = "nzb-library", responses((status = 200, body = [NzbEntry])))]
pub async fn list_saved_nzbs(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<NzbEntry>>, ApiError> {
    let retention = db::max_retention(&st.db).await?;
    let now = crate::now();
    Ok(Json(db::list(&st.db).await?.into_iter().map(|r| NzbEntry::from(r).with_age(retention, now)).collect()))
}

/// Saves the NZB of a running stream. Saving the same NZB again answers with its entry.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/save", tag = "nzb-library",
    params(("id" = String, Path)),
    responses(
        (status = 201, body = NzbEntry),
        (status = 200, body = NzbEntry, description = "This NZB was already saved"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The NZB has not arrived yet, or the library is full"),
    ),
)]
pub async fn save_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let src = session.source().ok_or_else(not_ready)?;
    if let Some(saved) = db::id_of(&st.db, &src.digest).await? {
        return existing(&st, saved).await;
    }
    let (key, sealing) = (Arc::clone(&st.key), Arc::clone(&src));
    let body_enc = tokio::task::spawn_blocking(move || source::seal_body(&key, &sealing.digest, &sealing.bytes))
        .await?
        .ok_or(ApiError::INTERNAL)?;
    let password_enc = src.title_password.as_ref().map(|pw| source::seal_password(&st.key, &src.digest, pw));
    let name = name_from_title(src.title.as_deref());
    let new = NewEntry {
        name: &name,
        indexer: src.indexer.as_deref(),
        digest: &src.digest,
        files: i64::try_from(src.files).unwrap_or(i64::MAX),
        posted_bytes: i64::try_from(src.posted_bytes).unwrap_or(i64::MAX),
        nzb_bytes: i64::try_from(src.bytes.len()).unwrap_or(i64::MAX),
        password_enc: password_enc.as_deref(),
        body_enc: &body_enc,
    };
    let now = crate::now();
    match db::insert(&st.db, &new, now).await? {
        Inserted::New(entry) => {
            audit(&st.db, now, &p.actor(), "nzb_library.save", Some(&entry.to_string()), json!({})).await?;
            // A stream that got ready before this had no row to write to.
            if let Some(recall) = session.recall() {
                store_start(&st, src.digest, recall).await;
            }
            if let Some(at) = nzb::oldest_post_date(&src.bytes, crate::now()) {
                db::set_posted_at(&st.db, entry, at).await?;
            }
            Ok((StatusCode::CREATED, Json(entry_of(&st, entry).await?)))
        }
        Inserted::Existing(entry) => existing(&st, entry).await,
        Inserted::Full => Err(ApiError::new(
            StatusCode::CONFLICT,
            "library_full",
            "The NZB library is full. Delete some entries first.",
        )),
    }
}

pub(super) async fn existing(st: &AppState, id: i64) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    Ok((StatusCode::OK, Json(entry_of(st, id).await?)))
}

#[utoipa::path(
    patch, path = "/api/v1/nzb-library/{id}", tag = "nzb-library", request_body = NzbRename,
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbEntry), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn rename_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbRename>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    if !db::rename(&st.db, id, checked_name(&req.name)?).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.rename", Some(&id.to_string()), json!({})).await?;
    Ok(Json(entry_of(&st, id).await?))
}

#[utoipa::path(
    delete, path = "/api/v1/nzb-library/{id}", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    let digest = db::digest(&st.db, id).await?;
    if !db::delete(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    if let Some(digest) = digest {
        super::nzb_offline::delete_files(&st, &digest).await?;
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.delete", Some(&id.to_string()), json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The NZB as the indexer delivered it.
#[utoipa::path(
    get, path = "/api/v1/nzb-library/{id}/download", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 200, content_type = "application/x-nzb"), (status = 404, body = ErrorBody)),
)]
pub async fn download_saved_nzb(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = valid_id(id)?;
    let row = db::sealed(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let name = row.name.clone();
    let (bytes, password) = open(&st, id, row).await.ok_or_else(|| unreadable(id))?;
    Ok(served(bytes.to_vec(), "application/x-nzb", &download_name(&name, password.as_ref())))
}

/// Moves an entry to a folder.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/move", tag = "nzb-library", request_body = NzbMove,
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbEntry), (status = 404, body = ErrorBody)),
)]
pub async fn move_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbMove>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    db::move_entry(&st.db, id, valid_id(req.folder_id)?).await?;
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.move", Some(&id.to_string()), json!({})).await?;
    Ok(Json(entry_of(&st, id).await?))
}

/// Moves NZBs and folders into one folder: all of them, or none when one of them cannot go there.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/move", tag = "nzb-library", request_body = NzbMoveMany,
    responses(
        (status = 204),
        (status = 400, body = ErrorBody, description = "Nothing chosen, or an NZB for the top"),
        (status = 404, body = ErrorBody, description = "One of them, or the target, is gone"),
        (status = 409, body = ErrorBody, description = "Past four levels, inside itself, or the default folder"),
    ),
)]
pub async fn move_many_nzbs(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(req): ApiJson<NzbMoveMany>,
) -> Result<StatusCode, ApiError> {
    checked_selection(&req.entries, &req.folders)?;
    let target = req.target.map(valid_id).transpose()?;
    if target.is_none() && !req.entries.is_empty() {
        return Err(ApiError::invalid("The top level holds folders only."));
    }
    db::move_many(&st.db, &req.entries, &req.folders, target).await?;
    let counts = json!({ "entries": req.entries.len(), "folders": req.folders.len() });
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.move_many", None, counts).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes NZBs and folders. What is gone already is skipped. The NZBs in a deleted folder go to
/// Unsorted, unless they are named too.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/delete", tag = "nzb-library", request_body = NzbDeleteMany,
    responses(
        (status = 204),
        (status = 400, body = ErrorBody, description = "Nothing chosen"),
        (status = 409, body = ErrorBody, description = "The default folder is among them; nothing was deleted"),
    ),
)]
pub async fn delete_many_nzbs(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(req): ApiJson<NzbDeleteMany>,
) -> Result<StatusCode, ApiError> {
    checked_selection(&req.entries, &req.folders)?;
    let digests = db::delete_many(&st.db, &req.entries, &req.folders).await?;
    let counts = json!({ "entries": digests.len(), "folders": req.folders.len() });
    for digest in &digests {
        super::nzb_offline::delete_files(&st, digest).await?;
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.delete_many", None, counts).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/nzb-library/folders", tag = "nzb-library", responses((status = 200, body = [NzbFolder])))]
pub async fn list_nzb_folders(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<NzbFolder>>, ApiError> {
    Ok(Json(db::folders(&st.db).await?.into_iter().map(NzbFolder::from).collect()))
}

async fn folder_answer(st: &AppState, id: i64) -> Result<Json<NzbFolder>, ApiError> {
    Ok(Json(db::folder(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?.into()))
}

/// Folder changes go to the audit log with the id only: a folder's name can name a film.
async fn audit_folder(st: &AppState, p: &Principal, action: &str, id: i64) -> Result<(), ApiError> {
    audit(&st.db, crate::now(), &p.actor(), action, Some(&id.to_string()), json!({})).await?;
    Ok(())
}

#[utoipa::path(
    post, path = "/api/v1/nzb-library/folders", tag = "nzb-library", request_body = NzbFolderCreate,
    responses(
        (status = 201, body = NzbFolder),
        (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The parent folder is gone"),
        (status = 409, body = ErrorBody, description = "Four levels deep already, or too many folders"),
    ),
)]
pub async fn create_nzb_folder(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(req): ApiJson<NzbFolderCreate>,
) -> Result<(StatusCode, Json<NzbFolder>), ApiError> {
    let parent = req.parent_id.map(valid_id).transpose()?;
    let id = db::create_folder(&st.db, parent, checked_name(&req.name)?, crate::now()).await?;
    audit_folder(&st, &p, "nzb_library.folder_create", id).await?;
    Ok((StatusCode::CREATED, folder_answer(&st, id).await?))
}

#[utoipa::path(
    patch, path = "/api/v1/nzb-library/folders/{id}", tag = "nzb-library", request_body = NzbRename,
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbFolder), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn rename_nzb_folder(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbRename>,
) -> Result<Json<NzbFolder>, ApiError> {
    let id = valid_id(id)?;
    if !db::rename_folder(&st.db, id, checked_name(&req.name)?).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit_folder(&st, &p, "nzb_library.folder_rename", id).await?;
    folder_answer(&st, id).await
}

/// Deletes the folder and the folders inside it. The NZBs they held go to Unsorted.
#[utoipa::path(
    delete, path = "/api/v1/nzb-library/folders/{id}", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses(
        (status = 204),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "This is the default folder"),
    ),
)]
pub async fn delete_nzb_folder(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    db::delete_folder(&st.db, id).await?;
    audit_folder(&st, &p, "nzb_library.folder_delete", id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Moves a folder with all it holds.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/folders/{id}/move", tag = "nzb-library", request_body = NzbFolderMove,
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = NzbFolder),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Past four levels, inside itself, or the default folder"),
    ),
)]
pub async fn move_nzb_folder(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbFolderMove>,
) -> Result<Json<NzbFolder>, ApiError> {
    let id = valid_id(id)?;
    db::move_folder(&st.db, id, req.parent_id.map(valid_id).transpose()?).await?;
    audit_folder(&st, &p, "nzb_library.folder_move", id).await?;
    folder_answer(&st, id).await
}

/// Shows an icon of the library instead of the plain folder or an image.
#[utoipa::path(
    put, path = "/api/v1/nzb-library/folders/{id}/icon", tag = "nzb-library", request_body = NzbFolderIcon,
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbFolder), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn set_nzb_folder_icon(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbFolderIcon>,
) -> Result<Json<NzbFolder>, ApiError> {
    let id = valid_id(id)?;
    if !db::set_icon(&st.db, id, Some(checked_icon(&req.icon)?)).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit_folder(&st, &p, "nzb_library.folder_icon", id).await?;
    folder_answer(&st, id).await
}

/// Back to the plain folder icon, from an icon or an image.
#[utoipa::path(
    delete, path = "/api/v1/nzb-library/folders/{id}/icon", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbFolder), (status = 404, body = ErrorBody)),
)]
pub async fn clear_nzb_folder_icon(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<NzbFolder>, ApiError> {
    let id = valid_id(id)?;
    if !db::set_icon(&st.db, id, None).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit_folder(&st, &p, "nzb_library.folder_icon", id).await?;
    folder_answer(&st, id).await
}

/// Shows an uploaded image instead of an icon.
#[utoipa::path(
    put, path = "/api/v1/nzb-library/folders/{id}/image", tag = "nzb-library", request_body = NzbImageUpload,
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = NzbFolder),
        (status = 400, body = ErrorBody, description = "Not a PNG, JPEG, GIF or WebP file"),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
    ),
)]
pub async fn set_nzb_folder_image(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbImageUpload>,
) -> Result<Json<NzbFolder>, ApiError> {
    let id = valid_id(id)?;
    if !db::set_image(&st.db, id, &checked_image(&req.data)?).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit_folder(&st, &p, "nzb_library.folder_icon", id).await?;
    folder_answer(&st, id).await
}

/// The uploaded image of a folder.
#[utoipa::path(
    get, path = "/api/v1/nzb-library/folders/{id}/image", tag = "nzb-library",
    params(("id" = i64, Path), ImageQuery),
    responses((status = 200, content_type = "image/png"), (status = 404, body = ErrorBody)),
)]
pub async fn get_nzb_folder_image(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ImageQuery>,
) -> Result<Response, ApiError> {
    if q.v.as_ref().is_some_and(|v| v.len() > 32) {
        return Err(ApiError::NOT_FOUND);
    }
    let image = db::image(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(image_answer(image, q.v.as_deref()))
}

/// Sets or replaces the poster the list shows for an entry.
#[utoipa::path(
    put, path = "/api/v1/nzb-library/{id}/poster", tag = "nzb-library", request_body = NzbImageUpload,
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = NzbEntry),
        (status = 400, body = ErrorBody, description = "Not a PNG, JPEG, GIF or WebP file"),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
    ),
)]
pub async fn set_nzb_poster(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbImageUpload>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    if !db::set_poster(&st.db, id, &checked_image(&req.data)?).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.poster", Some(&id.to_string()), json!({})).await?;
    Ok(Json(entry_of(&st, id).await?))
}

/// Takes an entry's poster away.
#[utoipa::path(
    delete, path = "/api/v1/nzb-library/{id}/poster", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbEntry), (status = 404, body = ErrorBody)),
)]
pub async fn clear_nzb_poster(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    db::clear_poster(&st.db, id).await?;
    let entry = entry_of(&st, id).await?;
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.poster", Some(&id.to_string()), json!({})).await?;
    Ok(Json(entry))
}

/// The poster of an entry.
#[utoipa::path(
    get, path = "/api/v1/nzb-library/{id}/poster", tag = "nzb-library",
    params(("id" = i64, Path), ImageQuery),
    responses((status = 200, content_type = "image/webp"), (status = 404, body = ErrorBody)),
)]
pub async fn get_nzb_poster(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ImageQuery>,
) -> Result<Response, ApiError> {
    if q.v.as_ref().is_some_and(|v| v.len() > 32) {
        return Err(ApiError::NOT_FOUND);
    }
    let image = db::poster(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(image_answer(image, q.v.as_deref()))
}

/// Starts a stream of an entry, or joins the one running. No search, no indexer, no grab.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/stream", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "No usable Usenet provider is set up, and the entry has no copy on this server"),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn stream_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<StreamInfo>, ApiError> {
    let id = valid_id(id)?;
    let digest = db::digest(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    // One stream per entry and user, as for a release from the search. No indexer is involved: 0.
    let key = format!("library:{}", crate::hex::encode(digest));
    let session = if crate::db::nzb_offline::is_done(&st.db, id).await? {
        begin_saved(&st, &p, &key, load(st.clone(), id)).await?
    } else {
        begin(&st, &p, 0, &key, load(st.clone(), id)).await?
    };
    db::mark_played(&st.db, id, crate::now()).await?;
    Ok(Json(info_of(&st, &session).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_name_whatever_the_indexer_sent() {
        assert_eq!(name_from_title(Some("  Some.Release-GRP ")), "Some.Release-GRP");
        assert_eq!(name_from_title(Some("a\u{7}b\nc")), "abc");
        assert_eq!(name_from_title(None), UNNAMED);
        assert_eq!(name_from_title(Some(" \u{1} ")), UNNAMED);
        assert_eq!(name_from_title(Some(&"ä".repeat(400))).chars().count(), NAME_MAX);
    }

    #[test]
    fn a_typed_name_is_trimmed_and_checked() {
        assert_eq!(checked_name("  Film  ").unwrap(), "Film");
        assert_eq!(checked_name(&"ä".repeat(255)).unwrap().chars().count(), 255);
        for bad in ["", "   ", "a\nb", "a\u{7f}b"] {
            assert!(checked_name(bad).is_err(), "{bad:?}");
        }
        assert!(checked_name(&"a".repeat(256)).is_err());
    }

    #[test]
    fn an_image_is_what_its_bytes_say_and_never_svg() {
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_type(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(image_type(b"GIF89a"), Some("image/gif"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        for bad in [&b""[..], b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", b"<html>", b"RIFF\0\0\0\0WAVE"] {
            assert_eq!(image_type(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_image_routes_are_the_only_ones_with_the_larger_body() {
        assert!(is_image_path("/api/v1/nzb-library/folders/12/image"));
        assert!(is_image_path("/api/v1/nzb-library/12/poster"));
        for other in [
            "/api/v1/nzb-library/folders/12",
            "/api/v1/nzb-library/12",
            "/api/v1/nzb-library//poster",
            "/api/v1/nzb-library/folders/12/poster",
            "/api/v1/nzb-library/1/image",
            "/api/v1/stream/12/poster",
            "/api/v1/nzb-library/folders//image",
            "/api/v1/nzb-library/folders/1/2/image",
        ] {
            assert!(!is_image_path(other), "{other}");
        }
    }

    #[test]
    fn an_icon_is_a_plain_name() {
        assert_eq!(checked_icon("ArrowDown01").unwrap(), "ArrowDown01");
        for bad in ["", "a-b", "<svg>", "a b", &"x".repeat(65)] {
            assert!(checked_icon(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_title_key_goes_in_the_file_name_only_when_it_is_safe_there() {
        let key = |s: &str| Password::new(s).unwrap();
        assert_eq!(download_name("Film (2020)", None), "Film_2020.nzb");
        assert_eq!(download_name("Film", Some(&key("ab.C-1_d"))), "Film{{ab.C-1_d}}.nzb");
        assert_eq!(download_name("Film", Some(&key("a\"b; c"))), "Film.nzb");
    }
}
