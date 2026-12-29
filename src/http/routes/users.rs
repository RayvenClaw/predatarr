//! `/users`: the people who can sign in (SPEC §8.1). Viewers never get here (`http::viewer`), so every
//! caller is an admin.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::auth::Role;
use super::valid_id;
use crate::db::auth::{self as db, Deleted, Renamed, RoleSet};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::users;

#[derive(Serialize, ToSchema)]
pub struct UserInfo {
    pub id: i64,
    pub username: String,
    pub role: Role,
    pub created_at: i64,
    /// `null` for a user who has not signed in since this was recorded.
    pub last_login_at: Option<i64>,
    pub two_factor: bool,
    /// Passkeys the user can sign in with.
    pub passkeys: i64,
    /// Sessions open now.
    pub sessions: i64,
    /// The signed-in user making this request.
    pub current: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateUser {
    pub username: String,
    /// 12–256 characters.
    pub password: String,
    /// `admin` unless said otherwise.
    #[serde(default)]
    pub role: Role,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateUser {
    /// A new name (1–256 characters from A–Z, a–z, 0–9, `.`, `_`, `-`, `@`, `+`).
    pub username: Option<String>,
    /// A new password (12–256 characters). Every session of the user ends, except the caller's own.
    pub password: Option<String>,
    /// A new role. Every session of the user ends. Not your own, and never the last admin's.
    pub role: Option<Role>,
}

#[utoipa::path(get, path = "/api/v1/users", tag = "users", responses((status = 200, body = [UserInfo])))]
pub async fn list_users(State(st): State<AppState>, principal: Principal) -> Result<Json<Vec<UserInfo>>, ApiError> {
    let me = match principal {
        Principal::User { id, .. } => Some(id),
        _ => None,
    };
    let rows = db::list_users(&st.db, crate::now(), crate::http::auth::SESSION_IDLE_SECS).await?;
    Ok(Json(
        rows.into_iter()
            .map(|u| UserInfo {
                current: Some(u.id) == me,
                id: u.id,
                username: u.username,
                role: Role::of(u.viewer),
                created_at: u.created_at,
                last_login_at: u.last_login_at,
                two_factor: u.two_factor,
                passkeys: u.passkeys,
                sessions: u.sessions,
            })
            .collect(),
    ))
}

/// Ends the streams of the user `name`, signed in here or through the proxy: their cast links carry
/// their own credential and would play on for hours.
pub(super) async fn stop_streams(st: &AppState, name: &str) {
    for kind in ["user", "proxy"] {
        st.streams.sessions().stop_owner(&format!("{kind}:{name}"));
    }
}

async fn hash(password: String) -> Result<String, ApiError> {
    let password = Zeroizing::new(password);
    super::auth::argon2_hash(password).await
}

#[utoipa::path(
    post, path = "/api/v1/users", tag = "users", request_body = CreateUser,
    responses((status = 201, body = UserInfo), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_user(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<CreateUser>,
) -> Result<(StatusCode, Json<UserInfo>), ApiError> {
    users::validate_username(&req.username).map_err(ApiError::invalid)?;
    users::validate_password(&req.password).map_err(ApiError::invalid)?;
    let hash = hash(req.password).await?;
    let now = crate::now();
    let Some(id) = db::insert_user_as(&st.db, &req.username, &hash, req.role.as_str(), now).await? else {
        // A taken name says so first; otherwise the install is full.
        if db::find_user(&st.db, &req.username).await?.is_none() && db::count_users(&st.db).await? >= db::MAX_USERS {
            return Err(ApiError::invalid("predatarr holds at most 100 users: delete one first."));
        }
        return Err(ApiError::new(StatusCode::CONFLICT, "username_taken", "That username is already taken."));
    };
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "user_created",
        Some(&format!("user:{}", req.username)),
        json!({ "role": req.role }),
    )
    .await?;
    let info = UserInfo {
        id,
        username: req.username,
        role: req.role,
        created_at: now,
        last_login_at: None,
        two_factor: false,
        passkeys: 0,
        sessions: 0,
        current: false,
    };
    Ok((StatusCode::CREATED, Json(info)))
}

/// Rename a user, reset their password, or change their role.
#[utoipa::path(
    patch, path = "/api/v1/users/{id}", tag = "users", params(("id" = i64, Path)), request_body = UpdateUser,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_user(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<UpdateUser>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if req.username.is_none() && req.password.is_none() && req.role.is_none() {
        return Err(ApiError::invalid("Give a new username, password or role."));
    }
    if let Some(name) = &req.username {
        users::validate_username(name).map_err(ApiError::invalid)?;
    }
    if let Some(p) = &req.password {
        users::validate_password(p).map_err(ApiError::invalid)?;
    }
    let user = db::user_by_id(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let now = crate::now();
    let actor = principal.actor();
    // First: refusing it must leave nothing half done.
    if let Some(role) = req.role {
        if matches!(&principal, Principal::User { id: me, .. } if *me == id) && role == Role::Viewer {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "cannot_demote_self",
                "You cannot take the admin role from the account you are signed in with.",
            ));
        }
        match db::set_role(&st.db, id, role.as_str()).await? {
            RoleSet::Same => {}
            RoleSet::Missing => return Err(ApiError::NOT_FOUND),
            RoleSet::LastAdmin => {
                return Err(ApiError::new(StatusCode::CONFLICT, "last_admin", "The last admin must stay an admin."));
            }
            RoleSet::Done => {
                stop_streams(&st, &user.username).await;
                let who = format!("user:{}", user.username);
                db::audit(&st.db, now, &actor, "user_role_changed", Some(&who), json!({ "role": role })).await?;
            }
        }
    }
    if let Some(name) = &req.username
        && *name != user.username
    {
        match db::rename_user(&st.db, id, name).await? {
            Renamed::Done => stop_streams(&st, &user.username).await,
            Renamed::Missing => return Err(ApiError::NOT_FOUND),
            Renamed::Taken => {
                return Err(ApiError::new(StatusCode::CONFLICT, "username_taken", "That username is already taken."));
            }
        }
        db::audit(&st.db, now, &actor, "user_renamed", Some(&format!("user:{name}")), json!({ "from": user.username }))
            .await?;
    }
    if let Some(password) = req.password {
        let hash = hash(password).await?;
        db::set_password(&st.db, id, &hash).await?;
        // The caller's own session stays, so resetting your own password does not sign you out.
        let keep = match &principal {
            Principal::User { id: me, session_id, .. } if *me == id => Some(*session_id),
            _ => None,
        };
        let revoked = db::delete_user_sessions(&st.db, id, keep).await?;
        if keep.is_none() {
            stop_streams(&st, req.username.as_deref().unwrap_or(&user.username)).await;
        }
        db::audit(
            &st.db,
            now,
            &actor,
            "password_reset",
            Some(&format!("user:{}", req.username.as_deref().unwrap_or(&user.username))),
            json!({ "revoked_sessions": revoked }),
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Turn off a user's two-factor sign-in (the way back for someone who lost their codes).
#[utoipa::path(
    delete, path = "/api/v1/users/{id}/two-factor", tag = "users", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn reset_user_two_factor(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    let user = db::user_by_id(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let was_on = db::delete_two_factor(&st.db, id).await?;
    db::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "two_factor_reset",
        Some(&format!("user:{}", user.username)),
        json!({ "was_on": was_on }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete a user with their sessions and two-factor data. Not yourself, and never the last admin.
/// API keys belong to no user, so they stay.
#[utoipa::path(
    delete, path = "/api/v1/users/{id}", tag = "users", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn delete_user(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if matches!(&principal, Principal::User { id: me, .. } if *me == id) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "cannot_delete_self",
            "You cannot delete the account you are signed in with.",
        ));
    }
    let user = db::user_by_id(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    match db::delete_user(&st.db, id).await? {
        Deleted::Done => stop_streams(&st, &user.username).await,
        Deleted::Missing => return Err(ApiError::NOT_FOUND),
        Deleted::Last => {
            return Err(ApiError::new(StatusCode::CONFLICT, "last_user", "The last admin cannot be deleted."));
        }
    }
    db::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "user_deleted",
        Some(&format!("user:{}", user.username)),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
