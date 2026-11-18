//! NZBs the manual search fetched, kept for good (docs/specs/indexer-proxy.md §8.8): Play, Download,
//! Send, Replace, Try another copy and Load images all ask [`manual_grab`], which answers from the
//! kept copy before it asks the indexer. A release is known by its link (`link_key`). The body is
//! sealed like the NZB Library's, and so are its title and the key in it; no log line names the
//! release. The NZB Library's search lists what is kept, plays it and hands it out ("Finding them again").

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Serialize;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::nzb_library::{NzbEntry, UNNAMED, download_name, entry_of, existing, keeper, name_from_title};
use super::search_images::{ReleaseImage, image_of};
use super::stream::{begin, info_of};
use super::torznab::{Grabbed, grab, served};
use crate::db::auth::audit;
use crate::db::indexers::{IndexerRow, RequestAdd};
use crate::db::nzb_library::{self as library, Inserted, NewEntry};
use crate::db::search_images::{self as db, KeptRow, NewInfo};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::indexers::stats;
use crate::indexers::upstream::MAGNET_TYPE;
use crate::secrets::SecretKey;
use crate::stream::session::{StreamFailure, StreamInfo};
use crate::stream::source::{Fetched, NzbSource};
use crate::usenet::nzb::{self, MAX_NZB_BYTES, Password};

/// Kept NZBs one list holds at most, the newest; the NZB Library's own cap.
const LIST_MAX: i64 = 5000;

/// Kept NZBs with pictures described at most per list, the newest first; the rest follow next time.
const UNDESCRIBED_PER_LIST: i64 = 50;

/// The content type a kept NZB is served with.
const NZB_TYPE: &str = "application/x-nzb";

/// The key of the release behind `url` on indexer `indexer_id`: the same link, the same key.
pub fn link_key(indexer_id: i64, url: &str) -> String {
    let mut h = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut h, b"search-nzb");
    sha2::Digest::update(&mut h, indexer_id.to_be_bytes());
    sha2::Digest::update(&mut h, url.as_bytes());
    crate::hex::encode(sha2::Digest::finalize(h))
}

/// Whether `s` has the shape of a [`link_key`].
pub fn valid_key(s: &str) -> bool {
    crate::secrets::is_lower_hex(s, 64)
}

/// What a kept NZB's seal is bound to: its link key (`rekey` moves it).
pub fn aad(key: &str) -> Vec<u8> {
    format!("search_nzb:{key}:body").into_bytes()
}

/// What a kept NZB's title is sealed under.
pub fn name_aad(key: &str) -> Vec<u8> {
    format!("search_nzb:{key}:name").into_bytes()
}

/// What the key from a kept NZB's title is sealed under.
pub fn password_aad(key: &str) -> Vec<u8> {
    format!("search_nzb:{key}:password").into_bytes()
}

fn open_name(secret: &SecretKey, key: &str, sealed: &[u8]) -> Option<String> {
    String::from_utf8(secret.decrypt(sealed, &name_aad(key)).ok()?.to_vec()).ok()
}

fn open_password(secret: &SecretKey, key: &str, sealed: &[u8]) -> Option<Password> {
    let plain = secret.decrypt(sealed, &password_aad(key)).ok()?;
    Password::new(std::str::from_utf8(&plain).ok()?)
}

/// What the library search shows of a kept NZB, sealed where it names the release.
struct Described {
    digest: [u8; 32],
    files: i64,
    posted_bytes: i64,
    name_enc: Vec<u8>,
    password_enc: Option<Vec<u8>>,
}

impl Described {
    fn as_new(&self) -> NewInfo<'_> {
        NewInfo {
            digest: &self.digest,
            files: self.files,
            posted_bytes: self.posted_bytes,
            name_enc: &self.name_enc,
            password_enc: self.password_enc.as_deref(),
        }
    }
}

/// Describes `body` if it is an NZB. It is named by the release's title, or by its first file when the
/// indexer sent none.
fn describe(
    secret: &SecretKey,
    key: &str,
    body: &[u8],
    title: Option<&str>,
    password: Option<&Password>,
) -> Option<Described> {
    let parsed = nzb::parse(body).ok()?;
    let title = title.filter(|t| !t.trim().is_empty());
    let name = name_from_title(title.or_else(|| parsed.files.iter().find_map(|f| f.name_from_subject())));
    Some(Described {
        digest: crate::secrets::sha256(body),
        files: i64::try_from(parsed.files.len()).unwrap_or(i64::MAX),
        posted_bytes: i64::try_from(parsed.files.iter().fold(0u64, |a, f| a.saturating_add(f.encoded_bytes())))
            .unwrap_or(i64::MAX),
        name_enc: secret.encrypt(name.as_bytes(), &name_aad(key)),
        password_enc: password.map(|p| secret.encrypt(p.as_str().as_bytes(), &password_aad(key))),
    })
}

/// `None` only if compressing into memory fails.
pub fn seal(secret: &SecretKey, key: &str, nzb: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(nzb.len() / 4), flate2::Compression::default());
    z.write_all(nzb).ok()?;
    let compressed = Zeroizing::new(z.finish().ok()?);
    Some(secret.encrypt(&compressed, &aad(key)))
}

/// The NZB, or `None` for a blob that does not open (another key, damage) or inflates past the limit.
pub fn open(secret: &SecretKey, key: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let compressed = secret.decrypt(sealed, &aad(key)).ok()?;
    let mut out = Zeroizing::new(Vec::with_capacity(compressed.len().saturating_mul(4)));
    flate2::read::ZlibDecoder::new(compressed.as_slice()).take(MAX_NZB_BYTES as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= MAX_NZB_BYTES).then_some(out)
}

/// The kept NZB of `key`, if there is one that opens. One that does not is dropped.
pub async fn kept(st: &AppState, key: &str) -> Option<Vec<u8>> {
    let sealed = match db::nzb_get(&st.db, key).await {
        Ok(Some(s)) => s,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(error = %e, "reading a kept NZB failed");
            return None;
        }
    };
    let (secret, owned) = (Arc::clone(&st.key), key.to_owned());
    let opened = tokio::task::spawn_blocking(move || open(&secret, &owned, &sealed).map(|b| b.to_vec())).await.ok()?;
    if opened.is_none() {
        tracing::warn!("a kept NZB does not open; the indexer is asked again");
        let _ = db::nzb_forget(&st.db, key).await;
    }
    opened
}

/// Keeps `body` under `key` when it is an NZB. A failure only costs a later download.
async fn keep(st: &AppState, key: &str, indexer_id: i64, body: &[u8], title: Option<&str>, password: Option<Password>) {
    let (secret, owned, bytes) = (Arc::clone(&st.key), key.to_owned(), Zeroizing::new(body.to_vec()));
    let title = title.map(str::to_owned);
    let sealed = tokio::task::spawn_blocking(move || {
        let info = describe(&secret, &owned, &bytes, title.as_deref(), password.as_ref())?;
        Some((seal(&secret, &owned, &bytes)?, info))
    })
    .await
    .ok()
    .flatten();
    let Some((sealed, info)) = sealed else { return };
    if let Err(e) = db::nzb_put(&st.db, key, indexer_id, body.len(), &sealed, &info.as_new(), crate::now()).await {
        tracing::warn!(error = %e, "keeping a fetched NZB failed");
    }
}

/// An NZB kept before kept NZBs were described gets its description now that it is used again.
async fn describe_kept(st: &AppState, key: &str, body: &[u8], title: Option<&str>, password: Option<Password>) {
    if !matches!(db::nzb_described(&st.db, key).await, Ok(false)) {
        return;
    }
    let (secret, owned, bytes) = (Arc::clone(&st.key), key.to_owned(), Zeroizing::new(body.to_vec()));
    let title = title.map(str::to_owned);
    let info =
        tokio::task::spawn_blocking(move || describe(&secret, &owned, &bytes, title.as_deref(), password.as_ref()))
            .await
            .ok()
            .flatten();
    let Some(info) = info else { return };
    if let Err(e) = db::nzb_describe(&st.db, key, &info.as_new()).await {
        tracing::warn!(error = %e, "describing a kept NZB failed");
    }
}

/// The release file behind `url` for a manual action on indexer `ix` (routed through its proxy
/// already). A Usenet release comes from its kept copy when there is one: no budget, no request row,
/// the indexer is not asked. Otherwise it is grabbed and logged as a manual grab, and an NZB is kept.
/// `title` is the release's title as the indexer sent it: a `{{key}}` at its end is kept sealed beside
/// the NZB and reaches nothing else.
pub(crate) async fn manual_grab(
    st: &AppState,
    ix: &IndexerRow,
    url: &str,
    title: Option<&str>,
) -> Result<Grabbed, &'static str> {
    let usenet = ix.protocol == "usenet";
    let key = link_key(ix.id, url);
    let password = title.and_then(nzb::password_in_title);
    let title = title.map(nzb::title_without_password);
    if usenet && let Some(body) = kept(st, &key).await {
        describe_kept(st, &key, &body, title, password).await;
        return Ok(Grabbed { body, content_type: NZB_TYPE.to_owned(), origin: "kept" });
    }
    let started = Instant::now();
    let fetched = grab(st, ix, url, None).await;
    st.indexers.log_request(RequestAdd {
        at: crate::now(),
        instance_id: None,
        indexer_id: ix.id,
        kind: "grab",
        source: "manual",
        query: None,
        title: title.map(str::to_owned),
        origin: fetched.as_ref().map_or("error", |f| f.origin),
        error: fetched.as_ref().err().copied(),
        ms: stats::millis(started.elapsed()),
        releases: 0,
        filtered: 0,
        extras: 0,
    });
    if usenet
        && let Ok(file) = &fetched
        && file.content_type != MAGNET_TYPE
    {
        keep(st, &key, ix.id, &file.body, title, password).await;
    }
    fetched
}

/// An NZB a manual search fetched and predatarr kept.
#[derive(Serialize, ToSchema)]
pub struct KeptNzb {
    /// What the release is known by: 64 hex digits.
    pub key: String,
    /// The release's title, without a key at its end.
    pub name: String,
    /// The indexer it came from.
    pub indexer: String,
    pub indexer_id: i64,
    /// Files the NZB lists.
    pub files: i64,
    /// What those files take on Usenet, in bytes.
    pub posted_bytes: i64,
    /// Size of the NZB itself, in bytes.
    pub nzb_bytes: i64,
    /// When it was fetched, Unix seconds.
    pub kept_at: i64,
    /// The NZB Library entry holding the same NZB, when it was saved.
    pub library_id: Option<i64>,
    /// The pictures the manual search loaded from it, in the NZB's order, as the cache holds them.
    pub images: Vec<ReleaseImage>,
}

fn shown(secret: &SecretKey, row: KeptRow, images: Vec<ReleaseImage>) -> KeptNzb {
    KeptNzb {
        name: open_name(secret, &row.link_key, &row.name_enc).unwrap_or_else(|| UNNAMED.to_owned()),
        key: row.link_key,
        indexer: row.indexer,
        indexer_id: row.indexer_id,
        files: row.files,
        posted_bytes: row.posted_bytes,
        nzb_bytes: row.nzb_bytes,
        kept_at: row.created_at,
        library_id: row.library_id,
        images,
    }
}

/// The kept NZB `key`, or 404 for anything that is not the key of one.
async fn row_of(st: &AppState, key: &str) -> Result<KeptRow, ApiError> {
    if !valid_key(key) {
        return Err(ApiError::NOT_FOUND);
    }
    db::kept_one(&st.db, key).await?.ok_or(ApiError::NOT_FOUND)
}

/// The NZBs the manual search kept, newest first, at most 5000. The names are searched in the browser,
/// so no search word travels in an address.
#[utoipa::path(get, path = "/api/v1/kept-nzbs", tag = "nzb-library", responses((status = 200, body = [KeptNzb])))]
pub async fn list_kept_nzbs(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<KeptNzb>>, ApiError> {
    // A kept NZB with pictures must be listed: describe the ones kept before descriptions existed.
    for key in db::undescribed_with_images(&st.db, UNDESCRIBED_PER_LIST).await? {
        if let Some(body) = kept(&st, &key).await {
            describe_kept(&st, &key, &body, None, None).await;
        }
    }
    let rows = db::kept_list(&st.db, LIST_MAX).await?;
    let keys: Vec<String> = rows.iter().map(|r| r.link_key.clone()).collect();
    let mut sets = db::sets_of(&st.db, &keys).await?;
    let secret = Arc::clone(&st.key);
    let list = tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|r| {
                let images = sets.remove(&r.link_key).unwrap_or_default().iter().map(image_of).collect();
                shown(&secret, r, images)
            })
            .collect()
    })
    .await?;
    Ok(Json(list))
}

/// Builds the session's NZB from the kept copy. It runs inside the session, like a grab from the indexer.
async fn load(st: AppState, row: KeptRow) -> Result<Fetched, StreamFailure> {
    let failure =
        |detail: &str| StreamFailure::new("kept_unreadable", "This kept NZB cannot be read.").with_detail(detail);
    let body = kept(&st, &row.link_key).await.ok_or_else(|| failure("the sealed NZB does not open"))?;
    let name = open_name(&st.key, &row.link_key, &row.name_enc);
    let password = row.password_enc.as_deref().and_then(|p| open_password(&st.key, &row.link_key, p));
    let parsed = tokio::task::spawn_blocking(move || nzb::parse(&body).map(|p| (p, body)))
        .await
        .map_err(|_| failure("the parser stopped"))?;
    let (mut parsed, body) = parsed.map_err(|e| failure(&e.to_string()))?;
    if let Some(p) = password.clone() {
        parsed.offer_password(p);
    }
    let source = NzbSource::new(body, &parsed, name, password, Some(row.indexer));
    let keep = Some(keeper(&st, source.digest));
    Ok(Fetched { nzb: parsed, source: Some(Arc::new(source)), recall: None, keep, unlocked: None })
}

/// Starts a stream of a kept NZB, or joins the one running. No search, no indexer, no grab.
#[utoipa::path(
    post, path = "/api/v1/kept-nzbs/{key}/stream", tag = "nzb-library",
    params(("key" = String, Path)),
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "No usable Usenet provider is set up"),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn stream_kept_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(key): Path<String>,
) -> Result<Json<StreamInfo>, ApiError> {
    let row = row_of(&st, &key).await?;
    // One stream per kept NZB and user.
    let session = begin(&st, &p, row.indexer_id, &format!("kept:{key}"), load(st.clone(), row)).await?;
    Ok(Json(info_of(&st, &session).await?))
}

/// The NZB as the indexer delivered it.
#[utoipa::path(
    get, path = "/api/v1/kept-nzbs/{key}/download", tag = "nzb-library",
    params(("key" = String, Path)),
    responses((status = 200, content_type = "application/x-nzb"), (status = 404, body = ErrorBody)),
)]
pub async fn download_kept_nzb(
    State(st): State<AppState>,
    _: Principal,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let row = row_of(&st, &key).await?;
    // One that no longer opens was dropped by `kept`: it is gone.
    let body = kept(&st, &key).await.ok_or(ApiError::NOT_FOUND)?;
    let name = open_name(&st.key, &key, &row.name_enc).unwrap_or_else(|| UNNAMED.to_owned());
    let password = row.password_enc.as_deref().and_then(|p| open_password(&st.key, &key, p));
    Ok(served(body, NZB_TYPE, &download_name(&name, password.as_ref())))
}

/// Saves a kept NZB to the NZB Library without starting a stream. Saving the same NZB again answers
/// with its entry.
#[utoipa::path(
    post, path = "/api/v1/kept-nzbs/{key}/save", tag = "nzb-library",
    params(("key" = String, Path)),
    responses(
        (status = 201, body = NzbEntry),
        (status = 200, body = NzbEntry, description = "This NZB was already saved"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The library is full"),
    ),
)]
pub async fn save_kept_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(key): Path<String>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let row = row_of(&st, &key).await?;
    if let Some(saved) = row.library_id {
        return existing(&st, saved).await;
    }
    let body = kept(&st, &key).await.ok_or(ApiError::NOT_FOUND)?;
    let digest = crate::secrets::sha256(&body);
    if let Some(saved) = library::id_of(&st.db, &digest).await? {
        return existing(&st, saved).await;
    }
    let password = row.password_enc.as_deref().and_then(|e| open_password(&st.key, &key, e));
    let name = name_from_title(open_name(&st.key, &key, &row.name_enc).as_deref());
    let (secret, sealing) = (Arc::clone(&st.key), body.clone());
    let body_enc = tokio::task::spawn_blocking(move || crate::stream::source::seal_body(&secret, &digest, &sealing))
        .await?
        .ok_or(ApiError::INTERNAL)?;
    let password_enc = password.as_ref().map(|pw| crate::stream::source::seal_password(&st.key, &digest, pw));
    let new = NewEntry {
        name: &name,
        indexer: Some(&row.indexer),
        digest: &digest,
        files: row.files,
        posted_bytes: row.posted_bytes,
        nzb_bytes: i64::try_from(body.len()).unwrap_or(i64::MAX),
        password_enc: password_enc.as_deref(),
        body_enc: &body_enc,
    };
    let now = crate::now();
    match library::insert(&st.db, &new, now).await? {
        Inserted::New(entry) => {
            audit(&st.db, now, &p.actor(), "nzb_library.save", Some(&entry.to_string()), serde_json::json!({})).await?;
            if let Some(at) = nzb::oldest_post_date(&body, now) {
                library::set_posted_at(&st.db, entry, at).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_has_one_key_and_another_link_or_indexer_another() {
        let a = link_key(1, "https://x/nzb/1");
        assert!(valid_key(&a));
        assert_eq!(a, link_key(1, "https://x/nzb/1"));
        assert_ne!(a, link_key(2, "https://x/nzb/1"));
        assert_ne!(a, link_key(1, "https://x/nzb/2"));
        assert!(!valid_key("ABC") && !valid_key(&"g".repeat(64)) && !valid_key(&a.to_uppercase()));
    }

    #[test]
    fn a_kept_nzb_opens_only_with_its_key_and_its_link() {
        let secret = SecretKey::from_bytes([3; 32]);
        let body = b"<nzb>the same words the same words</nzb>".repeat(40);
        let key = link_key(1, "https://x/a");
        let sealed = seal(&secret, &key, &body).unwrap();
        assert!(sealed.len() < body.len(), "compressed");
        assert!(!sealed.windows(5).any(|w| w == b"<nzb>"));
        assert_eq!(open(&secret, &key, &sealed).unwrap().as_slice(), body.as_slice());
        assert!(open(&SecretKey::from_bytes([4; 32]), &key, &sealed).is_none());
        assert!(open(&secret, &link_key(1, "https://x/b"), &sealed).is_none(), "it cannot move to another link");
        let library = crate::stream::source::seal_body(&secret, &[0; 32], &body).unwrap();
        assert!(open(&secret, &key, &library).is_none(), "nor be taken for a library body");
    }
}
