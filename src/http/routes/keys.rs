//! `/api-keys` and `/sessions`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::auth as db;
use crate::http::auth::{Principal, format_ai_key, format_api_key};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::secrets::{random_token, sha256};

const NAME_MAX: usize = 64;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKey {
    /// 1–64 characters, no control characters.
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct ApiKeyInfo {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedApiKey {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    /// Shown once. Only its hash is stored.
    pub key: String,
}

#[derive(Serialize, ToSchema)]
pub struct SessionInfo {
    pub id: i64,
    pub username: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    /// True for the session making this request.
    pub current: bool,
}

#[utoipa::path(get, path = "/api/v1/api-keys", tag = "api-keys", responses((status = 200, body = [ApiKeyInfo])))]
pub async fn list_api_keys(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ApiKeyInfo>>, ApiError> {
    let keys = db::list_api_keys(&st.db).await?;
    Ok(Json(
        keys.into_iter()
            .map(|k| ApiKeyInfo { id: k.id, name: k.name, created_at: k.created_at, last_used_at: k.last_used_at })
            .collect(),
    ))
}

#[utoipa::path(
    post, path = "/api/v1/api-keys", tag = "api-keys",
    request_body = CreateApiKey,
    responses((status = 201, body = CreatedApiKey), (status = 400, body = ErrorBody)),
)]
pub async fn create_api_key(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<CreateApiKey>,
) -> Result<(StatusCode, Json<CreatedApiKey>), ApiError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Name must be 1–64 characters without control characters."));
    }
    let secret = random_token();
    let now = crate::now();
    let id = db::insert_api_key(&st.db, name, &sha256(secret.as_bytes()), now).await?;
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "api_key_created",
        Some(&format!("api_key:{id}")),
        json!({ "name": name }),
    )
    .await?;
    let created = CreatedApiKey { id, name: name.to_owned(), created_at: now, key: format_api_key(id, &secret) };
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    delete, path = "/api/v1/api-keys/{id}", tag = "api-keys",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_api_key(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::delete_api_key(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    db::audit(&st.db, crate::now(), &principal.actor(), "api_key_revoked", Some(&format!("api_key:{id}")), json!({}))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read-only keys for AI agents: they open `/api/v1/ai` and nothing else. Only their hash is stored.
#[utoipa::path(get, path = "/api/v1/ai-keys", tag = "api-keys", responses((status = 200, body = [ApiKeyInfo])))]
pub async fn list_ai_keys(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ApiKeyInfo>>, ApiError> {
    let keys = db::list_ai_keys(&st.db).await?;
    Ok(Json(
        keys.into_iter()
            .map(|k| ApiKeyInfo { id: k.id, name: k.name, created_at: k.created_at, last_used_at: k.last_used_at })
            .collect(),
    ))
}

#[utoipa::path(
    post, path = "/api/v1/ai-keys", tag = "api-keys",
    request_body = CreateApiKey,
    responses((status = 201, body = CreatedApiKey), (status = 400, body = ErrorBody)),
)]
pub async fn create_ai_key(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<CreateApiKey>,
) -> Result<(StatusCode, Json<CreatedApiKey>), ApiError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Name must be 1–64 characters without control characters."));
    }
    let secret = random_token();
    let now = crate::now();
    let id = db::insert_ai_key(&st.db, name, &sha256(secret.as_bytes()), now).await?;
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "ai_key_created",
        Some(&format!("ai_key:{id}")),
        json!({ "name": name }),
    )
    .await?;
    let created = CreatedApiKey { id, name: name.to_owned(), created_at: now, key: format_ai_key(id, &secret) };
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    delete, path = "/api/v1/ai-keys/{id}", tag = "api-keys",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_ai_key(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::delete_ai_key(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    db::audit(&st.db, crate::now(), &principal.actor(), "ai_key_revoked", Some(&format!("ai_key:{id}")), json!({}))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/sessions", tag = "sessions", responses((status = 200, body = [SessionInfo])))]
pub async fn list_sessions(
    State(st): State<AppState>,
    principal: Principal,
) -> Result<Json<Vec<SessionInfo>>, ApiError> {
    let current = match principal {
        Principal::User { session_id, .. } => Some(session_id),
        _ => None,
    };
    let sessions = db::list_sessions(&st.db).await?;
    Ok(Json(
        sessions
            .into_iter()
            .map(|s| SessionInfo {
                id: s.id,
                username: s.username,
                created_at: s.created_at,
                last_seen_at: s.last_seen_at,
                expires_at: s.expires_at,
                current: Some(s.id) == current,
            })
            .collect(),
    ))
}

#[utoipa::path(
    delete, path = "/api/v1/sessions/{id}", tag = "sessions",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_session(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::delete_session(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    db::audit(&st.db, crate::now(), &principal.actor(), "session_revoked", Some(&format!("session:{id}")), json!({}))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// Return entries older than this id.
    pub before: Option<i64>,
    /// 1–500, default 100.
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct AuditEntry {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub target: Option<String>,
    #[schema(value_type = Object)]
    pub detail: serde_json::Value,
}

/// The audit log: logins, user, key, instance and target changes. Newest first.
#[utoipa::path(
    get, path = "/api/v1/audit", tag = "settings", params(AuditQuery),
    responses((status = 200, body = [AuditEntry]), (status = 400, body = ErrorBody)),
)]
pub async fn list_audit(
    State(st): State<AppState>,
    _: Principal,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> Result<Json<Vec<AuditEntry>>, ApiError> {
    let limit = q.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–500."));
    }
    let rows = db::list_audit(&st.db, q.before, limit).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| AuditEntry {
                id: r.id,
                at: r.at,
                actor: r.actor,
                action: r.action,
                target: r.target,
                detail: serde_json::from_str(&r.detail_json).unwrap_or(serde_json::Value::Null),
            })
            .collect(),
    ))
}
