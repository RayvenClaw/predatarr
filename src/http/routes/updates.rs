//! `/system/updates`: the optional check for new versions, and what is new in this one
//! (docs/specs/updates.md).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::updates::{self, VersionNotes};

#[derive(Serialize, ToSchema)]
pub struct Updates {
    /// The version that runs.
    pub current: String,
    /// It is a release. Another build has no place among the versions, so nothing counts as newer.
    pub released: bool,
    /// The check runs once a day.
    pub enabled: bool,
    /// The newest version, when it is newer than the one that runs (as of the last check).
    pub available: Option<String>,
    pub last_run_at: Option<i64>,
    /// The last check that got an answer.
    pub last_ok_at: Option<i64>,
    /// Why the last check failed: `unreachable`, `rate_limited` or `unexpected_answer`.
    pub last_error: Option<String>,
    /// predatarr was updated and the signed-in user has not yet seen what changed.
    pub unseen: bool,
}

async fn updates_out(st: &AppState, principal: &Principal) -> Result<Json<Updates>, ApiError> {
    let state = updates::State::load(&st.db).await?;
    let unseen = match principal {
        Principal::User { id, .. } => !st.updates.unseen(*id).await?.is_empty(),
        _ => false,
    };
    let current = st.updates.current();
    Ok(Json(Updates {
        released: current.number.is_some(),
        current: current.version,
        enabled: state.enabled,
        available: st.updates.available(&state).into_iter().next().map(|r| r.version),
        last_run_at: state.last_run_at,
        last_ok_at: state.last_ok_at,
        last_error: state.last_error,
        unseen,
    }))
}

#[utoipa::path(get, path = "/api/v1/system/updates", tag = "system", responses((status = 200, body = Updates)))]
pub async fn get_updates(State(st): State<AppState>, principal: Principal) -> Result<Json<Updates>, ApiError> {
    updates_out(&st, &principal).await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatesIn {
    /// Ask GitHub once a day whether a new version is out. Off, predatarr asks only when told to.
    pub enabled: bool,
}

#[utoipa::path(
    put, path = "/api/v1/system/updates", tag = "system", request_body = UpdatesIn,
    responses((status = 200, body = Updates), (status = 400, body = ErrorBody)),
)]
pub async fn put_updates(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(next): ApiJson<UpdatesIn>,
) -> Result<Json<Updates>, ApiError> {
    updates::set_enabled(&st.db, next.enabled).await?;
    let detail = json!({ "enabled": next.enabled });
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), "update_check_changed", None, detail).await?;
    updates_out(&st, &principal).await
}

/// Ask GitHub now, also while the daily check is off. A check that failed says why in `last_error`.
#[utoipa::path(post, path = "/api/v1/system/updates/check", tag = "system", responses((status = 200, body = Updates)))]
pub async fn check_updates(State(st): State<AppState>, principal: Principal) -> Result<Json<Updates>, ApiError> {
    st.updates.check().await?;
    updates_out(&st, &principal).await
}

#[derive(Serialize, ToSchema)]
pub struct UpdateNotes {
    /// Versions newer than the one that runs, newest first, as of the last check.
    pub available: Vec<VersionNotes>,
    /// What this version changed, newest first: every version since the signed-in user last looked, or
    /// the running one alone.
    pub installed: Vec<VersionNotes>,
}

/// What "What's new" shows. The installed part comes from this build and needs no network.
#[utoipa::path(get, path = "/api/v1/system/updates/notes", tag = "system", responses((status = 200, body = UpdateNotes)))]
pub async fn update_notes(State(st): State<AppState>, principal: Principal) -> Result<Json<UpdateNotes>, ApiError> {
    let state = updates::State::load(&st.db).await?;
    let mut installed = match &principal {
        Principal::User { id, .. } => st.updates.unseen(*id).await?,
        _ => Vec::new(),
    };
    if installed.is_empty() {
        installed.extend(st.updates.installed());
    }
    Ok(Json(UpdateNotes { available: st.updates.available(&state), installed }))
}

/// The signed-in user has seen what is new in this version.
#[utoipa::path(post, path = "/api/v1/system/updates/seen", tag = "system", responses((status = 204)))]
pub async fn updates_seen(State(st): State<AppState>, principal: Principal) -> Result<StatusCode, ApiError> {
    if let Principal::User { id, .. } = principal {
        st.updates.mark_seen(id).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
