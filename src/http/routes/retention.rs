//! `/retention`: how long logs, statistics and history are kept (`crate::retention`).

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::retention::{self, Retention};

#[utoipa::path(get, path = "/api/v1/retention", tag = "system", responses((status = 200, body = Retention)))]
pub async fn get_retention(State(st): State<AppState>, _: Principal) -> Result<Json<Retention>, ApiError> {
    Ok(Json(Retention::load(&st.db).await?))
}

#[derive(Serialize, ToSchema)]
pub struct RetentionOut {
    pub settings: Retention,
    /// Records deleted at once because the new settings no longer keep them.
    pub removed: u64,
}

/// Replace the settings (a field left out takes its default) and delete what they no longer keep.
#[utoipa::path(
    put, path = "/api/v1/retention", tag = "system", request_body = Retention,
    responses((status = 200, body = RetentionOut), (status = 400, body = ErrorBody)),
)]
pub async fn put_retention(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(next): ApiJson<Retention>,
) -> Result<Json<RetentionOut>, ApiError> {
    next.validate().map_err(ApiError::invalid)?;
    next.save(&st.db).await?;
    let now = crate::now();
    // The audit entry first: a shorter audit retention must not delete the record of setting it.
    crate::db::auth::audit(&st.db, now, &principal.actor(), "retention_changed", None, json!(next)).await?;
    let removed = retention::apply(&st.db, &next, now).await?;
    Ok(Json(RetentionOut { settings: next, removed }))
}
