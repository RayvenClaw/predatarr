//! `/positions`: where a viewer stopped in a release, so another device can go on from there
//! (docs/specs/streaming.md §24). The key is the opaque `resume_key` of the stream, never a name,
//! and a position belongs to the principal that saved it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::positions as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::secrets::is_lower_hex;

/// Thirty days: no film runs that long.
const MAX_SECONDS: i64 = 2_592_000;

#[derive(Serialize, ToSchema)]
pub struct Position {
    /// Seconds into the release. 0: nothing to resume, it was finished or started over.
    pub seconds: i64,
    /// When it was saved, Unix seconds; 0 if it never was.
    pub updated_at: i64,
    /// The release's length in seconds as the player last reported it; 0 if unknown.
    pub duration: i64,
    /// Marked watched, by hand or by passing nine tenths of it.
    pub watched: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PositionIn {
    /// Seconds into the release; 0 clears it on every device. Absent: keep the saved place (a
    /// watched mark from a list read earlier must not put back a place saved since).
    pub seconds: Option<i64>,
    /// The release's length in seconds. With it, passing nine tenths marks the release watched.
    pub duration: Option<i64>,
    /// Mark it watched or not by hand. Absent: leave the mark as it is.
    pub watched: Option<bool>,
    /// The library entry being watched, to show progress there. Ignored when there is no such entry.
    pub library: Option<i64>,
}

fn key_of(key: &str) -> Result<&str, ApiError> {
    if is_lower_hex(key, 64) { Ok(key) } else { Err(ApiError::NOT_FOUND) }
}

/// Where this principal stopped in a release.
#[utoipa::path(
    get, path = "/api/v1/positions/{key}", tag = "streaming",
    params(("key" = String, Path, description = "The stream's `resume_key`")),
    responses((status = 200, body = Position), (status = 404, body = ErrorBody)),
)]
pub async fn get_position(
    State(st): State<AppState>,
    p: Principal,
    Path(key): Path<String>,
) -> Result<Json<Position>, ApiError> {
    let found = db::get(&st.db, &p.actor(), key_of(&key)?).await?;
    let s = found.unwrap_or(db::Saved { seconds: 0, updated_at: 0, duration: 0, watched: false });
    Ok(Json(Position { seconds: s.seconds, updated_at: s.updated_at, duration: s.duration, watched: s.watched }))
}

/// Saves where this principal is in a release.
#[utoipa::path(
    put, path = "/api/v1/positions/{key}", tag = "streaming",
    params(("key" = String, Path, description = "The stream's `resume_key`")),
    request_body = PositionIn,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_position(
    State(st): State<AppState>,
    p: Principal,
    Path(key): Path<String>,
    ApiJson(body): ApiJson<PositionIn>,
) -> Result<StatusCode, ApiError> {
    if body.seconds.is_some_and(|s| !(0..=MAX_SECONDS).contains(&s)) {
        return Err(ApiError::INVALID_REQUEST);
    }
    if body.duration.is_some_and(|d| !(0..=MAX_SECONDS).contains(&d)) || body.library.is_some_and(|l| l <= 0) {
        return Err(ApiError::INVALID_REQUEST);
    }
    let extra = db::Extra { duration: body.duration, watched: body.watched, library: body.library };
    db::put(&st.db, &p.actor(), key_of(&key)?, body.seconds, crate::now(), extra).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where this principal is in a library entry.
#[derive(Serialize, ToSchema)]
pub struct EntryProgress {
    pub library_id: i64,
    pub seconds: i64,
    pub duration: i64,
    pub watched: bool,
    /// When it was saved, Unix seconds.
    pub updated_at: i64,
}

/// The latest position in each library entry this principal has watched, newest first: the data of
/// the Continue watching row and the watched marks in the library. It names nothing.
#[utoipa::path(
    get, path = "/api/v1/watch/progress", tag = "streaming",
    responses((status = 200, body = [EntryProgress])),
)]
pub async fn library_progress(State(st): State<AppState>, p: Principal) -> Result<Json<Vec<EntryProgress>>, ApiError> {
    let rows = db::library_progress(&st.db, &p.actor()).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| EntryProgress {
                library_id: r.library_id,
                seconds: r.seconds,
                duration: r.duration,
                watched: r.watched,
                updated_at: r.updated_at,
            })
            .collect(),
    ))
}

/// Most entries the Continue watching shelf shows.
const SHELF_MAX: usize = 8;

/// A saved NZB this principal stopped part way through.
#[derive(Serialize, ToSchema)]
pub struct ContinueItem {
    pub library_id: i64,
    pub name: String,
    pub seconds: i64,
    pub duration: i64,
    /// The poster's version, when the entry has one: pass it as `v` to the poster route.
    pub poster_version: Option<String>,
}

/// The saved NZBs this principal stopped part way through, newest first, at most eight: the data of
/// the Continue watching row on the dashboard. Only entries that are on this server. Empty when
/// there is nothing to continue.
#[utoipa::path(
    get, path = "/api/v1/watch/continue", tag = "streaming",
    responses((status = 200, body = [ContinueItem])),
)]
pub async fn continue_watching(State(st): State<AppState>, p: Principal) -> Result<Json<Vec<ContinueItem>>, ApiError> {
    let rows = db::library_progress(&st.db, &p.actor()).await?;
    let mut out = Vec::new();
    for r in rows.into_iter().filter(|r| !r.watched && r.seconds > 0) {
        if out.len() == SHELF_MAX {
            break;
        }
        if let Some(e) = crate::db::nzb_library::get(&st.db, r.library_id).await? {
            // Only what is on this server can be watched.
            if e.offline_state.as_deref() != Some("done") {
                continue;
            }
            out.push(ContinueItem {
                library_id: r.library_id,
                name: e.name,
                seconds: r.seconds,
                duration: r.duration,
                poster_version: e.poster_version,
            });
        }
    }
    Ok(Json(out))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchedIn {
    pub watched: bool,
}

/// Marks a whole library entry watched or not.
#[utoipa::path(
    put, path = "/api/v1/nzb-library/{id}/watched", tag = "nzb-library",
    params(("id" = i64, Path)),
    request_body = WatchedIn,
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn set_entry_watched(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<WatchedIn>,
) -> Result<StatusCode, ApiError> {
    let id = super::valid_id(id)?;
    if crate::db::nzb_library::get(&st.db, id).await?.is_none() {
        return Err(ApiError::NOT_FOUND);
    }
    // A key of its own for an entry nobody played: the table needs one, and it names nothing.
    let key = st.key.tag("library-watched", id.to_string().as_bytes());
    db::set_library_watched(&st.db, &p.actor(), id, &key, body.watched, crate::now()).await?;
    Ok(StatusCode::NO_CONTENT)
}
