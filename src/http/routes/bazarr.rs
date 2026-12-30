//! `/instances/{id}/bazarr`: the optional Bazarr connection of an instance
//! (docs/specs/bazarr.md).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::instances::{audit, load, only_main_apps, url_error, validate_key};
use super::valid_id;
use crate::arr::validate_base_url;
use crate::bazarr::client::BazarrClient;
use crate::db::bazarr as bdb;
use crate::db::library as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::hunt::Control;
use crate::secrets::SecretString;
use crate::settings::{InstanceSettings, SubtitleFix};

#[derive(Serialize, ToSchema)]
pub struct BazarrOut {
    pub configured: bool,
    pub base_url: Option<String>,
    pub allow_http: bool,
    /// The API key itself is never returned.
    pub api_key_set: bool,
    pub version: Option<String>,
    /// Error code of the last failed request to Bazarr, if it failed.
    pub last_error: Option<String>,
    /// When a request to Bazarr last succeeded (Unix seconds).
    pub last_ok_at: Option<i64>,
}

impl BazarrOut {
    pub fn from_row(row: Option<bdb::BazarrRow>) -> Self {
        match row {
            Some(r) => Self {
                configured: true,
                base_url: Some(r.base_url),
                allow_http: r.allow_http,
                api_key_set: !r.api_key_enc.is_empty(),
                version: r.version,
                last_error: r.last_error,
                last_ok_at: r.last_ok_at,
            },
            None => Self {
                configured: false,
                base_url: None,
                allow_http: false,
                api_key_set: false,
                version: None,
                last_error: None,
                last_ok_at: None,
            },
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BazarrPut {
    pub base_url: String,
    /// Write-only. Required for a new connection and whenever the URL changes.
    pub api_key: Option<String>,
    #[serde(default)]
    pub allow_http: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BazarrTest {
    pub base_url: String,
    /// Omit to test with the stored key (same URL only).
    pub api_key: Option<String>,
    #[serde(default)]
    pub allow_http: bool,
}

#[derive(Serialize, ToSchema)]
pub struct BazarrTestResult {
    pub ok: bool,
    pub version: Option<String>,
    pub code: Option<String>,
    pub message: Option<String>,
}

fn no_key() -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "api_key_required", "Enter Bazarr's API key.")
}

fn new_url_needs_key() -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "api_key_required", "Changing the URL requires entering the API key again.")
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/bazarr", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = BazarrOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_bazarr(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<BazarrOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(BazarrOut::from_row(bdb::get(&st.db, inst.id).await?)))
}

#[utoipa::path(
    put, path = "/api/v1/instances/{id}/bazarr", tag = "instances", params(("id" = i64, Path)),
    request_body = BazarrPut,
    responses((status = 200, body = BazarrOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_bazarr(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<BazarrPut>,
) -> Result<Json<BazarrOut>, ApiError> {
    let inst = load(&st, id).await?;
    only_main_apps(&inst)?;
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    let existing = bdb::get(&st.db, inst.id).await?;
    let now = crate::now();
    match (&req.api_key, &existing) {
        (Some(key), _) => {
            validate_key(key)?;
            let enc = st.key.encrypt(key.as_bytes(), &bdb::api_key_aad(inst.id));
            bdb::put(&st.db, inst.id, url.as_str(), &enc, req.allow_http, now).await?;
        }
        // A stored key never follows the connection to a different server.
        (None, Some(row)) if row.base_url == url.as_str() => {
            bdb::put_url(&st.db, inst.id, url.as_str(), req.allow_http, now).await?;
        }
        (None, Some(_)) => return Err(new_url_needs_key()),
        (None, None) => return Err(no_key()),
    }
    audit(&st, &principal, "bazarr_configured", inst.id, json!({ "replaced": existing.is_some() })).await?;
    Ok(Json(BazarrOut::from_row(bdb::get(&st.db, inst.id).await?)))
}

#[utoipa::path(
    delete, path = "/api/v1/instances/{id}/bazarr", tag = "instances", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_bazarr(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    // One write transaction, as in the instance PATCH: the write-back covers every column.
    let mut tx = crate::db::begin_write(&st.db).await?;
    let mut inst = db::get_instance(&mut *tx, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    if !bdb::delete(&mut *tx, inst.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    // Subtitles can no longer be fetched through it; go back to reporting them.
    let mut settings = InstanceSettings::from_db(&inst.settings_json);
    let reload = settings.subtitle_fix == SubtitleFix::Bazarr;
    if reload {
        settings.subtitle_fix = SubtitleFix::Report;
        inst.settings_json = serde_json::to_string(&settings).map_err(ApiError::internal)?;
        db::update_instance(&mut *tx, &inst, crate::now()).await?;
    }
    tx.commit().await?;
    if reload {
        st.hunt.send(inst.id, Control::Reload);
    }
    audit(&st, &principal, "bazarr_removed", inst.id, json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Test a Bazarr connection before saving it, or the stored one.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/bazarr/test", tag = "instances", params(("id" = i64, Path)),
    request_body = BazarrTest,
    responses((status = 200, body = BazarrTestResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn test_bazarr(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<BazarrTest>,
) -> Result<Json<BazarrTestResult>, ApiError> {
    let inst = load(&st, id).await?;
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    let existing = bdb::get(&st.db, inst.id).await?;
    let (key, stored): (SecretString, bool) = match (&req.api_key, &existing) {
        (Some(k), _) => {
            validate_key(k)?;
            (k.clone().into(), false)
        }
        (None, Some(row)) if row.base_url == url.as_str() => {
            let plain = st.key.decrypt(&row.api_key_enc, &bdb::api_key_aad(inst.id)).map_err(ApiError::internal)?;
            (String::from_utf8(plain.to_vec()).map(SecretString::from).map_err(ApiError::internal)?, true)
        }
        (None, Some(_)) => return Err(new_url_needs_key()),
        (None, None) => return Err(no_key()),
    };
    let client = BazarrClient::new(&st.http, url, key);
    let out = match client.status().await {
        Ok(version) => {
            if stored {
                bdb::record(&st.db, inst.id, None, Some(&version), crate::now()).await?;
            }
            BazarrTestResult { ok: true, version: Some(version), code: None, message: None }
        }
        Err(e) => {
            tracing::info!(error = %e, "Bazarr connection test failed");
            if stored {
                bdb::record(&st.db, inst.id, Some(e.code()), None, crate::now()).await?;
            }
            BazarrTestResult {
                ok: false,
                version: None,
                code: Some(e.code().into()),
                message: Some(e.message().into()),
            }
        }
    };
    Ok(Json(out))
}
