//! `/search/images`: the pictures posted in the NZB of a release found with the manual search
//! (docs/specs/indexer-proxy.md §8.8). Asked for one release or many, they are downloaded in the
//! background (only the pictures, nothing else of the release), kept sealed on disk under a 5 GiB
//! cap, and shown with the release in every later search. No log line names a release or a picture.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::kept_nzb::{link_key, manual_grab, valid_key};
use super::search::SearchRelease;
use super::stream::load_providers;
use super::valid_id;
use crate::db::indexers::{self as indexer_db, IndexerRow};
use crate::db::search_images::{self as db, ImageRow, NewImage};
use crate::http::auth::Principal;
use crate::http::search_images::{
    Assembly, CACHE_CAP, MAX_IMAGE_BYTES, MAX_IMAGES, MAX_SET_BYTES, SearchImages, Work, archive_failure, candidates,
    may_pack_pictures, packed_pictures, picture_kind,
};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::stream::hub::HubError;
use crate::usenet::dialer::TlsDialer;
use crate::usenet::fetch::{FetchError, Fetcher};
use crate::usenet::nzb::{self, NzbFile};
use crate::usenet::pool::Priority;
use crate::vfs::contents::Contents;
use crate::vfs::progress::Progress;
use crate::vfs::recall::Recall;
use crate::vfs::release::{self, Outcome};

/// Releases asked for in one request.
const MAX_RELEASES: usize = 100;
/// Keys asked about in one request.
const MAX_KEYS: usize = 200;
/// Articles of one picture fetched at once.
const ARTICLES_AT_ONCE: usize = 4;
const MAX_TOKEN: usize = 4096;
/// A picture never changes under its id (ids are not given out twice).
const CACHE: &str = "private, max-age=86400, immutable";
/// Most time opening a release's archives: it reads an article of every posted file.
const ARCHIVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);
/// Most time reading one picture out of an archive.
const PICTURE_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
/// Articles read ahead inside an archive: pictures are small, so little.
const ARCHIVE_READAHEAD: u32 = 2;

/// One release to load the pictures of: what `/search` gave for it.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageRelease {
    pub indexer: i64,
    /// The release's token (the last part of its `download` path).
    pub token: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadImagesIn {
    /// 1 to 100 releases.
    pub releases: Vec<ImageRelease>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageStateIn {
    /// 1 to 200 keys from `ReleaseImages::key`.
    pub keys: Vec<String>,
}

/// One picture of a release.
#[derive(Serialize, ToSchema, Clone, Debug)]
pub struct ReleaseImage {
    pub id: i64,
    /// Path of `/api/v1/search/images/{id}`.
    pub url: String,
    /// What it takes in the cache.
    pub bytes: i64,
}

/// Where the pictures of a release stand.
#[derive(Serialize, ToSchema, Clone, Debug)]
pub struct ReleaseImages {
    /// The release's key, for `/search/images/state`; empty when the release could not be named
    /// (an expired link).
    pub key: String,
    /// `none` (never asked for), `queued`, `loading`, `done` or `failed`.
    pub state: String,
    /// With `loading`: files of the NZB looked at, of `total`.
    pub done: Option<u32>,
    pub total: Option<u32>,
    /// With `failed`: `link_expired`, `not_usenet`, `grab_limit`, `nzb_unreachable`, `bad_nzb`,
    /// `no_provider`, `providers_unavailable` or `internal`; when the archives were all a release had and
    /// they did not open: `needs_password`, `wrong_password`, `archive_unsupported`, `incomplete` or
    /// `too_slow`.
    pub error: Option<String>,
    /// With `done`: the pictures in the NZB's order; none when it holds no picture.
    pub images: Vec<ReleaseImage>,
}

impl ReleaseImages {
    fn of(key: &str, state: &str) -> Self {
        ReleaseImages {
            key: key.to_owned(),
            state: state.to_owned(),
            done: None,
            total: None,
            error: None,
            images: Vec::new(),
        }
    }

    fn failed(key: &str, code: &str) -> Self {
        ReleaseImages { error: Some(code.to_owned()), ..Self::of(key, "failed") }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ImagesOut {
    /// In the order asked for.
    pub releases: Vec<ReleaseImages>,
}

pub(super) fn image_of(row: &ImageRow) -> ReleaseImage {
    ReleaseImage { id: row.id, url: format!("/api/v1/search/images/{}", row.id), bytes: row.bytes }
}

/// Where each of `keys` stands: work in memory first, then the cache. Keys never asked for are left out.
async fn states(st: &AppState, keys: &[String]) -> Result<HashMap<String, ReleaseImages>, ApiError> {
    let sets = db::sets_of(&st.db, keys).await?;
    let mut out = HashMap::new();
    for key in keys {
        let found = match (st.search_images.work(key), sets.get(key)) {
            (Some(Work::Queued), _) => ReleaseImages::of(key, "queued"),
            (Some(Work::Loading { done, total }), _) => {
                ReleaseImages { done: Some(done), total: Some(total), ..ReleaseImages::of(key, "loading") }
            }
            (_, Some(rows)) => {
                ReleaseImages { images: rows.iter().map(image_of).collect(), ..ReleaseImages::of(key, "done") }
            }
            (Some(Work::Failed(code)), None) => ReleaseImages::failed(key, code),
            (None, None) => continue,
        };
        out.insert(key.clone(), found);
    }
    Ok(out)
}

/// The key of a release from its `download` path (`/api/v1/search/download/{indexer}/{token}`).
fn key_of(st: &AppState, indexer_id: i64, download: Option<&str>) -> Option<String> {
    let token = download?.rsplit('/').next()?;
    let link = st.indexers.open_manual_link(indexer_id, token)?;
    Some(link_key(indexer_id, &link.url))
}

/// Sets `images` on the Usenet releases of a page whose pictures are cached or in work: the
/// release's own link first, then its copies on other indexers. One query for the page.
pub async fn with_images(st: &AppState, releases: &mut [SearchRelease]) -> Result<(), ApiError> {
    let per_release: Vec<Vec<String>> = releases
        .iter()
        .map(|r| {
            if r.protocol != "usenet" {
                return Vec::new();
            }
            std::iter::once(key_of(st, r.indexer_id, r.download.as_deref()))
                .chain(r.copies.iter().map(|c| key_of(st, c.indexer_id, c.download.as_deref())))
                .flatten()
                .collect()
        })
        .collect();
    let all: Vec<String> = per_release.iter().flatten().cloned().collect();
    if all.is_empty() {
        return Ok(());
    }
    let found = states(st, &all).await?;
    for (r, keys) in releases.iter_mut().zip(per_release) {
        r.images = keys.iter().find_map(|k| found.get(k)).cloned();
    }
    Ok(())
}

/// Downloads the pictures of releases found with the manual search, in the background. Releases
/// whose pictures are cached or already in work are not fetched again.
#[utoipa::path(
    post, path = "/api/v1/search/images", tag = "indexers", request_body = LoadImagesIn,
    responses((status = 200, body = ImagesOut), (status = 400, body = ErrorBody)),
)]
pub async fn load_images(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(body): ApiJson<LoadImagesIn>,
) -> Result<Json<ImagesOut>, ApiError> {
    if body.releases.is_empty() || body.releases.len() > MAX_RELEASES {
        return Err(ApiError::INVALID_REQUEST);
    }
    let mut asked = Vec::with_capacity(body.releases.len());
    for r in &body.releases {
        let indexer = valid_id(r.indexer).map_err(|_| ApiError::INVALID_REQUEST)?;
        if r.token.is_empty() || r.token.len() > MAX_TOKEN {
            return Err(ApiError::INVALID_REQUEST);
        }
        asked.push((indexer, r.token.as_str()));
    }
    let mut indexers: HashMap<i64, Option<IndexerRow>> = HashMap::new();
    let mut out = Vec::with_capacity(asked.len());
    for (indexer, token) in asked {
        let Some(link) = st.indexers.open_manual_link(indexer, token) else {
            out.push(ReleaseImages::failed("", "link_expired"));
            continue;
        };
        let ix = match indexers.get(&indexer) {
            Some(ix) => ix.clone(),
            None => {
                let ix = indexer_db::get(&st.db, indexer).await?;
                indexers.insert(indexer, ix.clone());
                ix
            }
        };
        let key = link_key(indexer, &link.url);
        let Some(ix) = ix.filter(|ix| ix.protocol == "usenet") else {
            out.push(ReleaseImages::failed(&key, "not_usenet"));
            continue;
        };
        let cached = !db::sets_of(&st.db, std::slice::from_ref(&key)).await?.is_empty();
        if !cached && st.search_images.claim(&key) {
            spawn(st.clone(), key.clone(), ix, link.url, link.title);
        }
        out.push(ReleaseImages::of(&key, "queued"));
    }
    // What each one is now, in the order asked (a release asked twice is one job).
    let keys: Vec<String> =
        out.iter().filter(|r| !r.key.is_empty() && r.state == "queued").map(|r| r.key.clone()).collect();
    let now = states(&st, &keys).await?;
    for r in out.iter_mut().filter(|r| r.state == "queued") {
        if let Some(s) = now.get(&r.key) {
            *r = s.clone();
        }
    }
    Ok(Json(ImagesOut { releases: out }))
}

/// Where the pictures of releases stand, for polling while they load.
#[utoipa::path(
    post, path = "/api/v1/search/images/state", tag = "indexers", request_body = ImageStateIn,
    responses((status = 200, body = ImagesOut), (status = 400, body = ErrorBody)),
)]
pub async fn image_state(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(body): ApiJson<ImageStateIn>,
) -> Result<Json<ImagesOut>, ApiError> {
    if body.keys.is_empty() || body.keys.len() > MAX_KEYS || !body.keys.iter().all(|k| valid_key(k)) {
        return Err(ApiError::INVALID_REQUEST);
    }
    let found = states(&st, &body.keys).await?;
    let releases =
        body.keys.iter().map(|k| found.get(k).cloned().unwrap_or_else(|| ReleaseImages::of(k, "none"))).collect();
    Ok(Json(ImagesOut { releases }))
}

/// One cached picture, with the type its bytes show.
#[utoipa::path(
    get, path = "/api/v1/search/images/{id}", tag = "indexers", params(("id" = i64, Path)),
    responses(
        (status = 200, content_type = "image/*", description = "The picture"),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn search_image(State(st): State<AppState>, _: Principal, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let row = db::image(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let (images, secret, file) = (Arc::clone(&st.search_images), Arc::clone(&st.key), row.file.clone());
    let bytes = tokio::task::spawn_blocking(move || images.read(&secret, &file)).await?;
    let Some((bytes, kind)) = bytes.and_then(|b| picture_kind(&b).map(|k| (b, k))) else {
        // Gone or no longer opening (a restored snapshot, a new key): the release can be loaded again.
        tracing::warn!("a cached release picture is missing or does not open; its release is dropped");
        let files = db::drop_set(&st.db, &row.link_key).await?;
        st.search_images.remove(&files);
        return Err(ApiError::NOT_FOUND);
    };
    let len = bytes.len();
    let mut resp = Response::new(axum::body::Body::from(bytes));
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(kind.mime()));
    h.insert(CACHE_CONTROL, HeaderValue::from_static(CACHE));
    h.insert(CONTENT_LENGTH, HeaderValue::from(len));
    *resp.status_mut() = StatusCode::OK;
    Ok(resp)
}

/// Marks the work failed if its task ends without saying how (a panic).
struct Unfinished<'a> {
    images: &'a SearchImages,
    key: &'a str,
    finished: bool,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.images.set(self.key, Work::Failed("internal"));
        }
    }
}

fn spawn(st: AppState, key: String, ix: IndexerRow, url: String, title: Option<String>) {
    tokio::spawn(async move {
        let images = Arc::clone(&st.search_images);
        let mut guard = Unfinished { images: &images, key: &key, finished: false };
        let Some(_turn) = images.turn().await else { return };
        images.set(&key, Work::Loading { done: 0, total: 0 });
        match load(&st, &key, &ix, &url, title.as_deref()).await {
            Ok(()) => images.done(&key),
            Err(code) => {
                // The indexer and a code only: the release stays unnamed.
                tracing::info!(indexer = ix.id, error = code, "loading a release's pictures failed");
                images.set(&key, Work::Failed(code));
            }
        }
        guard.finished = true;
    });
}

/// Fetches the NZB, then its pictures, and stores them as the release's set.
async fn load(st: &AppState, key: &str, ix: &IndexerRow, url: &str, title: Option<&str>) -> Result<(), &'static str> {
    let providers = load_providers(st).await.map_err(|_| "internal")?;
    let fetcher = st.streams.fetcher(&providers).await.map_err(|e| match e {
        HubError::NoProviders | HubError::Unusable => "no_provider",
    })?;
    let routed = super::proxies::usenet_route(st, ix.clone()).await.map_err(|_| "internal")?;
    // A `{{key}}` at the end of the title opens encrypted archives; `manual_grab` keeps it out of the
    // request log.
    let password = title.and_then(nzb::password_in_title);
    let file = manual_grab(st, &routed, url, title)
        .await
        .map_err(|code| if code == "grab_limit_reached" { "grab_limit" } else { "nzb_unreachable" })?;
    let mut parsed = tokio::task::spawn_blocking(move || nzb::parse(&file.body))
        .await
        .map_err(|_| "internal")?
        .map_err(|_| "bad_nzb")?;
    if let Some(p) = password {
        parsed.offer_password(p);
    }
    let picks = candidates(&parsed);
    let archives = may_pack_pictures(&parsed);
    // Opening the archives counts as one step until it says how many pictures they hold.
    let mut total = u32::try_from(picks.len().saturating_add(usize::from(archives))).unwrap_or(u32::MAX);
    let images = &st.search_images;
    images.set(key, Work::Loading { done: 0, total });
    let mut set = Collected { stored: Vec::new(), taken: 0 };
    let mut done: u32 = 0;
    let mut unavailable = false;
    for pick in &picks {
        if set.full() {
            break;
        }
        let Some(f) = parsed.files.get(pick.index) else { continue };
        match fetch_picture(&fetcher, f).await {
            Ok(Some(bytes)) => set.keep(st, bytes).await,
            Ok(None) | Err(FetchError::Missing) => {}
            Err(FetchError::Unavailable) => unavailable = true,
        }
        done = done.saturating_add(1);
        images.set(key, Work::Loading { done, total });
    }
    let mut archive_error: Option<&'static str> = None;
    if archives && !set.full() {
        let opened = tokio::time::timeout(
            ARCHIVE_LIMIT,
            release::assemble_outcome(&parsed, &fetcher, ARCHIVE_READAHEAD, &Progress::default(), &Recall::default()),
        )
        .await;
        let contents = match opened {
            Ok(Ok(Outcome::Playable(r))) => Some(Arc::clone(&r.contents)),
            Ok(Ok(Outcome::Browse(c))) => Some(c),
            Ok(Err(e)) => {
                archive_error = Some(archive_failure(&e));
                None
            }
            Err(_) => {
                archive_error = Some("too_slow");
                None
            }
        };
        done = done.saturating_add(1);
        if let Some(contents) = contents {
            let ids = packed_pictures(&contents);
            total = total.saturating_add(u32::try_from(ids.len()).unwrap_or(u32::MAX));
            images.set(key, Work::Loading { done, total });
            for id in ids {
                if set.full() {
                    break;
                }
                if let Some(bytes) = read_packed(&contents, id).await {
                    set.keep(st, bytes).await;
                }
                done = done.saturating_add(1);
                images.set(key, Work::Loading { done, total });
            }
        }
    }
    let stored = set.stored;
    if stored.is_empty() {
        if let Some(code) = archive_error {
            return Err(code);
        }
        if unavailable {
            return Err("providers_unavailable");
        }
    } else if let Some(code) = archive_error {
        // With no picture at all the caller logs the code. A code only: the error's own text may
        // carry a name from the archive.
        tracing::info!(indexer = ix.id, error = code, "a release's archives did not open for its pictures");
    }
    let files: Vec<String> = stored.iter().map(|i| i.file.clone()).collect();
    match db::put_set(&st.db, key, ix.id, &stored, crate::now()).await {
        Ok(replaced) => images.remove(&replaced),
        Err(e) => {
            tracing::warn!(error = %e, "storing release pictures failed");
            images.remove(&files);
            return Err("internal");
        }
    }
    match db::evict(&st.db, CACHE_CAP, key).await {
        Ok(gone) => images.remove(&gone),
        Err(e) => tracing::warn!(error = %e, "trimming the release picture cache failed"),
    }
    Ok(())
}

/// The pictures of a release written so far.
struct Collected {
    stored: Vec<NewImage>,
    /// What they take on disk.
    taken: u64,
}

impl Collected {
    fn full(&self) -> bool {
        self.stored.len() >= MAX_IMAGES
    }

    /// Re-encodes, seals and writes a picture, unless the set would grow past [`MAX_SET_BYTES`].
    async fn keep(&mut self, st: &AppState, bytes: Vec<u8>) {
        if self.full() {
            return;
        }
        let bytes = st.search_images.shrink(bytes).await;
        let Some(kind) = picture_kind(&bytes) else { return };
        if self.taken.saturating_add(bytes.len() as u64) > MAX_SET_BYTES {
            return;
        }
        let (writer, secret) = (Arc::clone(&st.search_images), Arc::clone(&st.key));
        match tokio::task::spawn_blocking(move || writer.write(&secret, &bytes)).await {
            Ok(Ok((file, size))) => {
                self.taken = self.taken.saturating_add(size);
                self.stored.push(NewImage { mime: kind.mime(), bytes: i64::try_from(size).unwrap_or(i64::MAX), file });
            }
            Ok(Err(e)) => tracing::warn!(error = %e, "writing a release picture failed"),
            Err(_) => {}
        }
    }
}

/// Entry `id` of an opened release, whole, when it is a picture this takes. `None` when it is too
/// large, does not read, is not a picture by its bytes, or has a part no provider had (zeros stand in
/// for those, so a picture with a gap is never kept).
async fn read_packed(contents: &Contents, id: usize) -> Option<Vec<u8>> {
    let opened = tokio::time::timeout(PICTURE_LIMIT, contents.open(id)).await.ok()?.ok()?;
    let len = opened.reader.len();
    if len == 0 || len > MAX_IMAGE_BYTES {
        return None;
    }
    let before = opened.gap_bytes();
    let mut bytes = vec![0u8; usize::try_from(len).ok()?];
    let read = tokio::time::timeout(PICTURE_LIMIT, opened.reader.read_at(0, &mut bytes)).await.ok()?.ok()?;
    if read != bytes.len() || opened.gap_bytes() != before {
        return None;
    }
    picture_kind(&bytes)?;
    Some(bytes)
}

/// A posted file, whole, when it is a picture this takes. `Ok(None)`: not a picture, too large, or
/// incomplete on every provider. `Err`: a provider could not be asked.
async fn fetch_picture(fetcher: &Arc<Fetcher<TlsDialer>>, f: &NzbFile) -> Result<Option<Vec<u8>>, FetchError> {
    let Some(first) = f.segments.first() else { return Ok(None) };
    let head = match fetcher.article(&first.id, Priority::Readahead).await {
        Ok(a) => a,
        Err(FetchError::Missing) => return Ok(None),
        Err(e) => return Err(e),
    };
    // A first article that is not the start of the file means the start was never posted.
    if head.begin != 0 {
        return Ok(None);
    }
    if picture_kind(&head.data).is_none() {
        return Ok(None);
    }
    let Some(mut file) = Assembly::new(head.file_size) else { return Ok(None) };
    if !file.place(head.begin, &head.data) {
        return Ok(None);
    }
    // Owned ids and fetcher per article: the future runs on a spawned task.
    let ids: Vec<String> = f.segments.iter().skip(1).map(|s| s.id.clone()).collect();
    let mut rest = stream::iter(ids)
        .map(|id| {
            let fetcher = Arc::clone(fetcher);
            async move { fetcher.article(&id, Priority::Readahead).await }
        })
        .buffered(ARTICLES_AT_ONCE);
    while let Some(got) = rest.next().await {
        match got {
            Ok(a) if file.place(a.begin, &a.data) => {}
            Ok(_) | Err(FetchError::Missing) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(file.finish())
}
