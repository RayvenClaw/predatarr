//! `/health` and `/system/status`.

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;

use crate::http::auth::Principal;
use crate::http::{ApiError, AppState};

#[derive(Serialize, ToSchema)]
pub struct Health {
    pub status: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct SystemStatus {
    pub version: &'static str,
    pub uptime_seconds: u64,
    pub db_size_bytes: i64,
}

/// Liveness. Public, so it reveals nothing, not even the version.
#[utoipa::path(get, path = "/api/v1/health", tag = "system", security(()), responses((status = 200, body = Health)))]
pub async fn health() -> Json<Health> {
    Json(Health { status: "ok" })
}

#[utoipa::path(get, path = "/api/v1/system/status", tag = "system", responses((status = 200, body = SystemStatus)))]
pub async fn status(State(st): State<AppState>, _: Principal) -> Result<Json<SystemStatus>, ApiError> {
    let db_size_bytes: i64 =
        sqlx::query_scalar("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()")
            .fetch_one(&st.db)
            .await?;
    Ok(Json(SystemStatus {
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: st.started.elapsed().as_secs(),
        db_size_bytes,
    }))
}
