//! `/api/v1/instances/{id}/extra-files`: Radarr's "Import Extra Files" and its extension list
//! (docs/specs/arr-extra-files.md §5), fixed by a person after seeing the change.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::instances::load;
use crate::arrcfg::extra_files::Fields;
use crate::arrcfg::{self, Error, ExtraFiles};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

#[derive(Serialize, ToSchema)]
pub struct ExtraFilesOut {
    /// False for Sonarr, whose subtitles predatarr reads from the folder listing.
    pub applies: bool,
    /// predatarr sees external subtitles with the current settings.
    pub ok: bool,
    pub current: Fields,
    /// What the fix would set; absent when nothing needs to change.
    pub proposed: Option<Fields>,
    /// When predatarr last changed them, while Undo can still put them back.
    pub changed_at: Option<i64>,
    /// Fields Undo left because someone changed them since.
    pub left: Vec<String>,
}

fn out(e: ExtraFiles, left: Vec<String>) -> ExtraFilesOut {
    ExtraFilesOut {
        applies: e.applies,
        ok: e.current.ok(),
        current: e.current,
        proposed: e.proposed,
        changed_at: e.changed_at,
        left,
    }
}

fn error(e: Error) -> ApiError {
    match e {
        Error::PlanChanged => ApiError::new(
            StatusCode::CONFLICT,
            "changed",
            "Someone changed these settings in the *arr meanwhile. Check the new values.",
        ),
        Error::Rejected(_) => ApiError::new(StatusCode::BAD_GATEWAY, "arr_rejected", "The *arr refused the change."),
        Error::Arr(code) => ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written."),
        Error::Internal => ApiError::INTERNAL,
    }
}

const NOT_RADARR: ApiError = ApiError::new(
    StatusCode::CONFLICT,
    "not_applicable",
    "Only Radarr needs this: predatarr reads Sonarr's subtitles from the folders.",
);

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/extra-files", tag = "extra-files", params(("id" = i64, Path)),
    responses((status = 200, body = ExtraFilesOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn get_extra_files(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ExtraFilesOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(out(arrcfg::extra_files(st.hunt.deps(), &inst).await.map_err(error)?, vec![])))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtraFilesFix {
    /// The values the dialog showed as current.
    pub expected: Fields,
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/extra-files/fix", tag = "extra-files", params(("id" = i64, Path)),
    request_body = ExtraFilesFix,
    responses((status = 200, body = ExtraFilesOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn fix_extra_files(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ExtraFilesFix>,
) -> Result<Json<ExtraFilesOut>, ApiError> {
    let inst = load(&st, id).await?;
    if inst.kind != "radarr" {
        return Err(NOT_RADARR);
    }
    if req.expected.extra_file_extensions.len() > 1000 {
        return Err(ApiError::invalid("The extension list is too long."));
    }
    let lock = st.hunt.lock_for(inst.id);
    let done = {
        let _guard = lock.lock().await;
        arrcfg::extra_files_fix(st.hunt.deps(), &inst, &req.expected, &principal.actor()).await.map_err(error)?
    };
    st.hunt.notify_items(inst.id);
    Ok(Json(out(done, vec![])))
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/extra-files/undo", tag = "extra-files", params(("id" = i64, Path)),
    responses((status = 200, body = ExtraFilesOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn undo_extra_files(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ExtraFilesOut>, ApiError> {
    let inst = load(&st, id).await?;
    if inst.kind != "radarr" {
        return Err(NOT_RADARR);
    }
    let lock = st.hunt.lock_for(inst.id);
    let (done, left) = {
        let _guard = lock.lock().await;
        arrcfg::extra_files_undo(st.hunt.deps(), &inst, &principal.actor()).await.map_err(error)?
    };
    st.hunt.notify_items(inst.id);
    Ok(Json(out(done, left)))
}
