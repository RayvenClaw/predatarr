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
    /// The key stops working after this many days (1–3650). Left out: it never expires. Not for AI keys.
    pub expires_in_days: Option<u32>,
    /// `full` (default) or `read`: a `read` key is refused every method but GET and HEAD. Not for AI keys.
    pub scope: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ApiKeyInfo {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    /// When it stops working; `null` for never.
    pub expires_at: Option<i64>,
    /// True once `expires_at` has passed: the key is refused.
    pub expired: bool,
    /// `full` or `read`.
    pub scope: String,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedApiKey {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub scope: String,
    /// Shown once. Only its hash is stored.
    pub key: String,
}

#[derive(Serialize, ToSchema)]
pub struct SessionInfo {
    pub id: i64,
    pub username: String,
    /// The client address the session was opened from, as the proxy rules trust it.
    pub ip: Option<String>,
    /// A short device name such as "Firefox on Linux"; the User-Agent itself is not kept.
    pub device: Option<String>,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    /// True for the session making this request.
    pub current: bool,
}

#[utoipa::path(get, path = "/api/v1/api-keys", tag = "api-keys", responses((status = 200, body = [ApiKeyInfo])))]
pub async fn list_api_keys(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ApiKeyInfo>>, ApiError> {
    let keys = db::list_api_keys(&st.db).await?;
    Ok(Json(keys.into_iter().map(key_info).collect()))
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
    let scope = match req.scope.as_deref() {
        None | Some("full") => "full",
        Some("read") => "read",
        Some(_) => return Err(ApiError::invalid("scope must be full or read.")),
    };
    if req.expires_in_days.is_some_and(|d| !(1..=3650).contains(&d)) {
        return Err(ApiError::invalid("expires_in_days must be 1 to 3650."));
    }
    let secret = random_token();
    let now = crate::now();
    let expires_at = req.expires_in_days.map(|d| now + i64::from(d) * 86_400);
    let id = db::insert_api_key(&st.db, name, &sha256(secret.as_bytes()), now, expires_at, scope)
        .await?
        .ok_or(ApiError::invalid("predatarr holds at most 500 API keys: revoke one first."))?;
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "api_key_created",
        Some(&format!("api_key:{id}")),
        json!({ "name": name, "scope": scope, "expires_at": expires_at }),
    )
    .await?;
    let created = CreatedApiKey {
        id,
        name: name.to_owned(),
        created_at: now,
        expires_at,
        scope: scope.to_owned(),
        key: format_api_key(id, &secret),
    };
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
    // The next key may get this id, and a cast link of its streams needs no key.
    st.streams.sessions().stop_owner(&format!("api_key:{id}"));
    db::audit(&st.db, crate::now(), &principal.actor(), "api_key_revoked", Some(&format!("api_key:{id}")), json!({}))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read-only keys for AI agents: they open `/api/v1/ai` and nothing else. Only their hash is stored.
#[utoipa::path(get, path = "/api/v1/ai-keys", tag = "api-keys", responses((status = 200, body = [ApiKeyInfo])))]
pub async fn list_ai_keys(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ApiKeyInfo>>, ApiError> {
    let keys = db::list_ai_keys(&st.db).await?;
    Ok(Json(keys.into_iter().map(key_info).collect()))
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
    if req.scope.is_some() || req.expires_in_days.is_some() {
        return Err(ApiError::invalid("AI keys are always read-only and have no expiry."));
    }
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Name must be 1–64 characters without control characters."));
    }
    let secret = random_token();
    let now = crate::now();
    let id = db::insert_ai_key(&st.db, name, &sha256(secret.as_bytes()), now)
        .await?
        .ok_or(ApiError::invalid("predatarr holds at most 100 AI keys: revoke one first."))?;
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "ai_key_created",
        Some(&format!("ai_key:{id}")),
        json!({ "name": name }),
    )
    .await?;
    let created = CreatedApiKey {
        id,
        name: name.to_owned(),
        created_at: now,
        expires_at: None,
        scope: "read".to_owned(),
        key: format_ai_key(id, &secret),
    };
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
    let sessions = db::list_sessions(&st.db, crate::now(), crate::http::auth::SESSION_IDLE_SECS).await?;
    Ok(Json(
        sessions
            .into_iter()
            .map(|s| SessionInfo {
                id: s.id,
                username: s.username,
                ip: s.ip,
                device: s.device,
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
    let username = db::session_username(&st.db, id).await?;
    if !db::delete_session(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    // A stream belongs to the user, not to one session, and a cast link needs neither: whoever is
    // shut out must not keep one.
    if let Some(name) = username {
        super::users::stop_streams(&st, &name).await;
    }
    db::audit(&st.db, crate::now(), &principal.actor(), "session_revoked", Some(&format!("session:{id}")), json!({}))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// Only actions that start with this text (1–64 of `a-z 0-9 _ .`): `login`, `nzb_library.`,
    /// `queue_action_approved`.
    pub action: Option<String>,
    /// Only this actor, exactly: `predatarr` or `user:<name>` (1–300 characters).
    pub actor: Option<String>,
    /// Only entries at or after this Unix time.
    pub since: Option<i64>,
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
    let action = q.action.as_deref().map(str::trim);
    if action.is_some_and(|a| {
        a.is_empty()
            || a.len() > 64
            || !a.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
    }) {
        return Err(ApiError::invalid("action must be 1–64 characters of a–z, 0–9, _ and ."));
    }
    let actor = q.actor.as_deref().map(str::trim);
    if actor.is_some_and(|a| a.is_empty() || a.chars().count() > 300 || a.chars().any(char::is_control)) {
        return Err(ApiError::invalid("actor must be 1–300 characters of text."));
    }
    if q.since.is_some_and(|s| s < 0) || q.before.is_some_and(|b| b < 1) {
        return Err(ApiError::invalid("since and before must be positive."));
    }
    let filter = db::AuditFilter { action, actor, since: q.since, before: q.before };
    let rows = db::list_audit(&st.db, &filter, limit).await?;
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

fn key_info(k: db::ApiKeyRow) -> ApiKeyInfo {
    ApiKeyInfo {
        id: k.id,
        name: k.name,
        created_at: k.created_at,
        last_used_at: k.last_used_at,
        expired: k.expires_at.is_some_and(|at| at <= crate::now()),
        expires_at: k.expires_at,
        scope: k.scope,
    }
}

#[derive(Serialize, ToSchema)]
pub struct RevokedSessions {
    pub revoked: u64,
}

/// Sign the signed-in user out everywhere but here.
#[utoipa::path(
    post, path = "/api/v1/sessions/revoke-others", tag = "sessions",
    responses((status = 200, body = RevokedSessions), (status = 409, body = ErrorBody)),
)]
pub async fn revoke_other_sessions(
    State(st): State<AppState>,
    principal: Principal,
) -> Result<Json<RevokedSessions>, ApiError> {
    let Principal::User { id, username, session_id, .. } = &principal else {
        return Err(ApiError::NOT_LOCAL_USER);
    };
    let revoked = db::delete_user_sessions(&st.db, *id, Some(*session_id)).await?;
    super::users::stop_streams(&st, username).await;
    db::audit(&st.db, crate::now(), &principal.actor(), "sessions_revoked_others", None, json!({ "revoked": revoked }))
        .await?;
    Ok(Json(RevokedSessions { revoked }))
}
