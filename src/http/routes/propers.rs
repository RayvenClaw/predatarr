//! `/api/v1/instances/{id}/propers`: the *arr's "Propers and Repacks" setting, which keeps a
//! PROPER or REPACK file above every first release (the `file_revision` warning). Fixed by a
//! person after seeing the change; the fix is undoable.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::instances::load;
use crate::arrcfg::{self, Error, Propers};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

#[derive(Serialize, ToSchema)]
pub struct PropersOut {
    /// `preferAndUpgrade`, `doNotUpgrade` or `doNotPrefer`; absent when the *arr does not say.
    pub current: Option<String>,
    /// What the fix would set; absent when nothing needs to change.
    pub proposed: Option<String>,
    /// When predatarr last changed it, while Undo can still put it back.
    pub changed_at: Option<i64>,
    /// Undo left the setting because someone changed it since.
    pub left: bool,
}

fn out(p: Propers, left: bool) -> PropersOut {
    PropersOut { current: p.current, proposed: p.proposed.map(str::to_owned), changed_at: p.changed_at, left }
}

fn error(e: Error) -> ApiError {
    match e {
        Error::PlanChanged => ApiError::new(
            StatusCode::CONFLICT,
            "changed",
            "Someone changed this setting in the *arr meanwhile. Check the new value.",
        ),
        Error::Rejected(_) => ApiError::new(StatusCode::BAD_GATEWAY, "arr_rejected", "The *arr refused the change."),
        Error::Arr(code) => ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written."),
        Error::Internal => ApiError::INTERNAL,
    }
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/propers", tag = "propers", params(("id" = i64, Path)),
    responses((status = 200, body = PropersOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn get_propers(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<PropersOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(out(arrcfg::propers(st.hunt.deps(), &inst).await.map_err(error)?, false)))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PropersFix {
    /// The value the dialog showed as current.
    pub expected: String,
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/propers/fix", tag = "propers", params(("id" = i64, Path)),
    request_body = PropersFix,
    responses((status = 200, body = PropersOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn fix_propers(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<PropersFix>,
) -> Result<Json<PropersOut>, ApiError> {
    let inst = load(&st, id).await?;
    if !arrcfg::propers::valid(&req.expected) {
        return Err(ApiError::invalid("The setting is not one the *arr knows."));
    }
    let lock = st.hunt.lock_for(inst.id);
    let done = {
        let _guard = lock.lock().await;
        arrcfg::propers_fix(st.hunt.deps(), &inst, &req.expected, &principal.actor()).await.map_err(error)?
    };
    st.hunt.notify_items(inst.id);
    Ok(Json(out(done, false)))
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/propers/undo", tag = "propers", params(("id" = i64, Path)),
    responses((status = 200, body = PropersOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn undo_propers(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<PropersOut>, ApiError> {
    let inst = load(&st, id).await?;
    let lock = st.hunt.lock_for(inst.id);
    let (done, left) = {
        let _guard = lock.lock().await;
        arrcfg::propers_undo(st.hunt.deps(), &inst, &principal.actor()).await.map_err(error)?
    };
    st.hunt.notify_items(inst.id);
    Ok(Json(out(done, left)))
}
