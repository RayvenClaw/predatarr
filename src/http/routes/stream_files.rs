//! The files of a release (docs/specs/streaming.md §22): the list, playing one of its videos, and
//! opening a picture or a book in the page. Same owner-only, cookie-or-key access as the other media
//! routes of `/stream`. Pictures and books are untrusted: the picture goes out with the type its
//! bytes show, the book as plain blocks the page draws itself.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::CONTENT_DISPOSITION;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use bytes::Bytes;

use super::stream::{info_of, limit_error, not_ready, ranged, send_download, session_of, video_name};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::stream::session::{BrowseError, FileDownloadError, PlayError, StreamFiles, StreamInfo, ViewError};
use crate::vfs::detect::Image;
use crate::vfs::epub::{EpubChapter, EpubInfo};

/// A picture is the same for as long as the session lives.
const CACHE: &str = "private, max-age=300";

/// A picture as an answer. A format that is text a browser runs as a document (SVG) goes out as a
/// download: an `<img>` shows it all the same, the address opened by hand does not run it.
fn picture(headers: &HeaderMap, bytes: Vec<u8>, kind: Image) -> Response {
    let mut resp = ranged(headers, Bytes::from(bytes), kind.mime(), CACHE);
    if kind.attachment() {
        resp.headers_mut().insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"image\""));
    }
    resp
}

fn view_error(e: ViewError) -> ApiError {
    match e {
        ViewError::NotReady => not_ready(),
        ViewError::Missing => ApiError::NOT_FOUND,
        ViewError::WrongKind => ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "wrong_kind",
            "This file is not what it was listed as, so it is not opened.",
        ),
        ViewError::TooLarge => {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "This file is too large to open here.")
        }
        ViewError::Incomplete => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "incomplete",
            "This file is incomplete on your Usenet providers. Try another result.",
        ),
        ViewError::Damaged => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "damaged",
            "This file is damaged or built in a way this reader cannot open.",
        ),
        ViewError::Slow => {
            ApiError::new(StatusCode::GATEWAY_TIMEOUT, "slow", "Reading the file took too long. Try again.")
        }
    }
}

/// Videos of one list whose old per-release place is moved over (§43); the rest only get the new key.
const MAX_ADOPTED_FILES: usize = 500;

/// The files of the release, or 409 until it has been read.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files", tag = "streaming",
    params(("id" = String, Path)),
    responses((status = 200, body = StreamFiles), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn list_files(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<Json<StreamFiles>, ApiError> {
    let mut files = session_of(&st, &p, &id).await?.files().ok_or_else(not_ready)?;
    // Each video's own position and mark, from one query. The key is a keyed digest of the file's
    // episode or film, else of its name (the same the player saves under, §43), so nothing named is
    // stored or sent anywhere else.
    let actor = p.actor();
    for (n, e) in files.entries.iter_mut().filter(|e| e.kind == "video").enumerate() {
        let (item, release) = super::stream::resume_keys(&st, &e.name);
        if n < MAX_ADOPTED_FILES {
            super::stream::adopt_once(&st, &actor, &release, &item).await;
        }
        e.resume_key = item;
    }
    let keys: Vec<String> =
        files.entries.iter().filter(|e| !e.resume_key.is_empty()).map(|e| e.resume_key.clone()).collect();
    let marks: std::collections::HashMap<_, _> =
        crate::db::positions::marks(&st.db, &p.actor(), &keys).await?.into_iter().collect();
    for e in files.entries.iter_mut() {
        if let Some(m) = marks.get(&e.resume_key) {
            e.watched = m.watched;
            e.resume_seconds = m.seconds;
        }
    }
    Ok(Json(files))
}

/// Starts playing a video of the list.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/files/{n}/play", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path)),
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "The file is not a video the player opens"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The stream is not showing its files"),
    ),
)]
pub async fn play_file(
    State(st): State<AppState>,
    p: Principal,
    Path((id, n)): Path<(String, usize)>,
) -> Result<Json<StreamInfo>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    sessions.play(&session, n).map_err(|e| match e {
        PlayError::Missing => ApiError::NOT_FOUND,
        PlayError::NotVideo => ApiError::invalid("This file is not a video the player can open."),
        PlayError::NotBrowsing => {
            ApiError::new(StatusCode::CONFLICT, "not_browsing", "The stream is not showing its files.")
        }
    })?;
    Ok(Json(info_of(&st, &session).await?))
}

/// Takes the stream back to the list of its files.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/browse", tag = "streaming",
    params(("id" = String, Path)),
    responses(
        (status = 200, body = StreamInfo),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The release has not been read yet, or a file is being opened"),
        (status = 429, body = ErrorBody, description = "The user has another stream running"),
    ),
)]
pub async fn browse_files(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<Json<StreamInfo>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    sessions.browse(&session).map_err(|e| match e {
        BrowseError::NotSettled => {
            ApiError::new(StatusCode::CONFLICT, "not_settled", "The files cannot be listed right now.")
        }
        BrowseError::Limit(c) => limit_error(c),
    })?;
    Ok(Json(info_of(&st, &session).await?))
}

/// A file of the release as it was posted, played or not. Always an attachment: nothing posted
/// runs as a page here.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files/{n}/download", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream"),
        (status = 206, content_type = "application/octet-stream"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The release has not been read yet"),
        (status = 416, description = "The range lies outside the file"),
        (status = 429, body = ErrorBody, description = "The stream already has as many downloads as it allows"),
        (status = 502, body = ErrorBody),
    ),
)]
pub async fn download_file(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, n)): Path<(String, usize)>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    let file = s.download_file(n).await.map_err(|e| match e {
        FileDownloadError::NotReady => not_ready(),
        FileDownloadError::Missing => ApiError::NOT_FOUND,
        FileDownloadError::Unavailable => view_error(ViewError::Incomplete),
        FileDownloadError::Limit => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "download_limit",
            "This stream is already downloading. Wait for that download first.",
        ),
    })?;
    let shown = file.file_name.rsplit('/').next().unwrap_or_default().to_owned();
    let name = video_name(None, &shown, "");
    send_download(st, p, headers, &format!("\"{}-{n}\"", s.id), &name, file)
}

/// A picture of the release.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files/{n}/image", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path)),
    responses(
        (status = 200, content_type = "image/*"),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 415, body = ErrorBody),
        (status = 502, body = ErrorBody),
    ),
)]
pub async fn file_image(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, n)): Path<(String, usize)>,
) -> Result<Response, ApiError> {
    let (bytes, kind) = session_of(&st, &p, &id).await?.image(n).await.map_err(view_error)?;
    Ok(picture(&headers, bytes, kind))
}

/// The title, authors and chapters of a book of the release.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files/{n}/epub", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path)),
    responses((status = 200, body = EpubInfo), (status = 404, body = ErrorBody), (status = 415, body = ErrorBody)),
)]
pub async fn file_epub(
    State(st): State<AppState>,
    p: Principal,
    Path((id, n)): Path<(String, usize)>,
) -> Result<Json<EpubInfo>, ApiError> {
    Ok(Json(session_of(&st, &p, &id).await?.book_info(n).await.map_err(view_error)?))
}

/// One chapter of a book, as blocks of text.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files/{n}/epub/chapters/{c}", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path), ("c" = usize, Path)),
    responses((status = 200, body = EpubChapter), (status = 404, body = ErrorBody), (status = 415, body = ErrorBody)),
)]
pub async fn file_epub_chapter(
    State(st): State<AppState>,
    p: Principal,
    Path((id, n, c)): Path<(String, usize, usize)>,
) -> Result<Json<EpubChapter>, ApiError> {
    Ok(Json(session_of(&st, &p, &id).await?.book_chapter(n, c).await.map_err(view_error)?))
}

/// A picture of a book.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/files/{n}/epub/resources/{r}", tag = "streaming",
    params(("id" = String, Path), ("n" = usize, Path), ("r" = usize, Path)),
    responses((status = 200, content_type = "image/*"), (status = 404, body = ErrorBody), (status = 415, body = ErrorBody)),
)]
pub async fn file_epub_resource(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, n, r)): Path<(String, usize, usize)>,
) -> Result<Response, ApiError> {
    let (bytes, kind) = session_of(&st, &p, &id).await?.book_picture(n, r).await.map_err(view_error)?;
    Ok(picture(&headers, bytes, kind))
}
