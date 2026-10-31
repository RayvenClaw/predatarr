//! `/health`, `/system/status` and the local CA a device installs to trust this server.

use axum::Json;
use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use serde::Serialize;
use utoipa::ToSchema;

use crate::config::{Config, TlsMode};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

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

#[derive(Serialize, ToSchema)]
pub struct DeviceCertificate {
    /// SHA-256 of the local CA, to compare with what a device shows before trusting it. Null when
    /// this server has no local CA: its certificate comes from a file or a TLS proxy.
    pub sha256: Option<String>,
}

/// The local CA, when this server generated its own certificates.
async fn local_ca(cfg: &Config) -> Result<Option<Vec<u8>>, ApiError> {
    if !matches!(cfg.tls, TlsMode::Auto { .. }) {
        return Ok(None);
    }
    let dir = cfg.data_dir.join("tls");
    match tokio::task::spawn_blocking(move || crate::tls::ca_der(&dir)).await {
        Ok(Ok(der)) => Ok(Some(der)),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(Err(e)) => Err(ApiError::internal(e)),
        Err(e) => Err(ApiError::internal(e)),
    }
}

#[utoipa::path(get, path = "/api/v1/system/certificate", tag = "system", responses((status = 200, body = DeviceCertificate)))]
pub async fn certificate(State(st): State<AppState>, _: Principal) -> Result<Json<DeviceCertificate>, ApiError> {
    let sha256 = local_ca(&st.cfg).await?.map(|der| crate::tls::fingerprint(&der));
    Ok(Json(DeviceCertificate { sha256 }))
}

/// The local CA as a file a phone's certificate installer takes. Public by nature, but like the
/// rest of the API it answers only to someone signed in.
#[utoipa::path(
    get, path = "/api/v1/system/certificate/download", tag = "system",
    responses((status = 200, content_type = "application/x-x509-ca-cert", description = "The certificate, DER"), (status = 404, body = ErrorBody)),
)]
pub async fn certificate_download(
    State(st): State<AppState>,
    _: Principal,
) -> Result<([(axum::http::HeaderName, &'static str); 2], Vec<u8>), ApiError> {
    let der = local_ca(&st.cfg).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((
        [
            (CONTENT_TYPE, "application/x-x509-ca-cert"),
            (CONTENT_DISPOSITION, "attachment; filename=\"predatarr-ca.crt\""),
        ],
        der,
    ))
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
