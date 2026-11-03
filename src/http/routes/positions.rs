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
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PositionIn {
    /// Seconds into the release; 0 clears it on every device.
    pub seconds: i64,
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
    let (seconds, updated_at) = found.unwrap_or((0, 0));
    Ok(Json(Position { seconds, updated_at }))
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
    if !(0..=MAX_SECONDS).contains(&body.seconds) {
        return Err(ApiError::INVALID_REQUEST);
    }
    db::put(&st.db, &p.actor(), key_of(&key)?, body.seconds, crate::now()).await?;
    Ok(StatusCode::NO_CONTENT)
}
