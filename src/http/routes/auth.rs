//! `/auth/*`: login, logout, whoami, password change. The second factor is in `two_factor`.

use std::sync::OnceLock;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::header::{SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::two_factor;
use crate::db::auth as db;
use crate::http::auth::{Noted, PeerIp, Principal, SESSION_ABSOLUTE_SECS, SESSION_COOKIE, throttle_bucket};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::secrets::{random_token, sha256};
use crate::users::{self, PASSWORD_MAX};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    User,
    ApiKey,
    Proxy,
}

#[derive(Serialize, ToSchema)]
pub struct Me {
    pub kind: PrincipalKind,
    pub name: String,
    pub role: Role,
}

/// What a signed-in person may do (SPEC §8.1.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Everything.
    #[default]
    Admin,
    /// Watch the NZB library, and look after their own sign-in.
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Viewer => "viewer",
        }
    }

    pub fn of(viewer: bool) -> Self {
        if viewer { Self::Viewer } else { Self::Admin }
    }
}

impl From<&Principal> for Me {
    fn from(p: &Principal) -> Self {
        let (kind, name) = match p {
            Principal::User { username, .. } => (PrincipalKind::User, username),
            Principal::ApiKey { name, .. } => (PrincipalKind::ApiKey, name),
            Principal::Proxy { username, .. } => (PrincipalKind::Proxy, username),
            // Never reaches `/auth/me`: an AI key only opens `/api/v1/ai`.
            Principal::Ai { name, .. } => (PrincipalKind::ApiKey, name),
        };
        Me { kind, name: name.clone(), role: Role::of(p.is_viewer()) }
    }
}

fn session_cookie(st: &AppState, token: &str, max_age: i64) -> String {
    format!("{SESSION_COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path={}; Max-Age={max_age}", st.cfg.base_path)
}

/// How long a password check waits for an argon2 slot before answering "busy".
const ARGON2_WAIT: Duration = Duration::from_secs(10);
/// A failed login for an unknown name is audited at most this often per address.
const UNKNOWN_AUDIT_SECS: i64 = 60;

/// Argon2 runs (19 MiB and a core each) at a time, about one per core. Unbounded, a flood of
/// sign-ins queued hundreds on the blocking pool: gigabytes of memory, and every check kept running
/// after its request timed out.
fn argon2_slots() -> &'static Semaphore {
    static SLOTS: OnceLock<Semaphore> = OnceLock::new();
    SLOTS.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Semaphore::new(cores.clamp(1, 8))
    })
}

/// Run argon2 work on a blocking thread once a slot is free, or answer "busy". The slot is held
/// until the work ends, even if the request is dropped first.
async fn argon2<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    let slot = tokio::time::timeout(ARGON2_WAIT, argon2_slots().acquire())
        .await
        .map_err(|_| ApiError::BUSY)?
        .map_err(|_| ApiError::INTERNAL)?;
    Ok(tokio::task::spawn_blocking(move || {
        let _slot = slot;
        work()
    })
    .await?)
}

/// Check `password` against `hash` on a blocking thread (argon2 is CPU-bound).
pub(super) async fn verify(password: String, hash: String) -> Result<bool, ApiError> {
    let password = Zeroizing::new(password);
    argon2(move || users::verify_password(&password, &hash)).await
}

/// Sign in with username and password; sets the session cookie.
#[utoipa::path(
    post, path = "/api/v1/auth/login", tag = "auth", security(()),
    request_body = LoginRequest,
    responses(
        (status = 200, body = Me),
        (status = 202, description = "The password was right; a code comes next", body = two_factor::TwoFactorChallenge),
        (status = 401, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn login(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    ApiJson(req): ApiJson<LoginRequest>,
) -> Result<Response, ApiError> {
    let LoginRequest { username, password } = req;
    let now = crate::now();
    if users::validate_username(&username).is_err() || password.chars().count() > PASSWORD_MAX {
        return Err(ApiError::INVALID_CREDENTIALS);
    }
    // Reserved before the check, so parallel guesses can't all pass before the first one fails.
    let Some(attempt) = st.throttle.begin(&username, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };

    let user = db::find_user(&st.db, &username).await?;
    // Unknown users still cost one argon2 verification.
    let hash = user.as_ref().map_or_else(|| st.dummy_hash.to_string(), |u| u.password_hash.clone());
    let user = match (verify(password, hash).await?, user) {
        (true, Some(user)) => user,
        (_, user) => {
            let locked = attempt.failed(now);
            let detail = json!({ "ip": ip.to_string() });
            // Made-up names are audited once a minute per address: anyone can send them, and the
            // audit log is kept forever by default.
            let audit =
                user.is_some() || st.recent.due(Noted::LoginUnknown(throttle_bucket(ip)), UNKNOWN_AUDIT_SECS, now);
            if audit {
                db::audit(&st.db, now, "anonymous", "login_failed", Some(&username), detail.clone()).await?;
            }
            if locked {
                tracing::warn!(%username, %ip, "login locked after repeated failures");
                crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::LoginLocked));
                db::audit(&st.db, now, "anonymous", "login_locked", Some(&username), detail).await?;
            }
            return Err(ApiError::INVALID_CREDENTIALS);
        }
    };
    attempt.succeeded();

    if let Some(challenge) = two_factor::begin_challenge(&st, user.id, &user.password_hash, now).await? {
        return Ok((StatusCode::ACCEPTED, Json(challenge)).into_response());
    }
    establish_session(&st, &user, ip, &headers, None, now).await
}

/// Open a session for a user who passed every check, and audit how.
pub(super) async fn establish_session(
    st: &AppState,
    user: &db::UserRow,
    ip: std::net::IpAddr,
    headers: &HeaderMap,
    second_factor: Option<&str>,
    now: i64,
) -> Result<Response, ApiError> {
    let token = Zeroizing::new(random_token());
    let device = device_name(headers.get(USER_AGENT).and_then(|v| v.to_str().ok()));
    // The user as the check saw them: a password change, a reset or two-factor turned on since wins.
    let who = db::NewSession {
        user_id: user.id,
        password_hash: &user.password_hash,
        without_second_factor: second_factor.is_none(),
    };
    let opened = db::insert_session(
        &st.db,
        &sha256(token.as_bytes()),
        &who,
        now,
        now + SESSION_ABSOLUTE_SECS,
        Some(&ip.to_string()),
        device.as_deref(),
    )
    .await?;
    if opened.is_none() {
        return Err(if second_factor.is_some() { ApiError::TWO_FACTOR_EXPIRED } else { ApiError::INVALID_CREDENTIALS });
    }
    db::touch_login(&st.db, user.id, now).await?;
    let mut detail = json!({ "ip": ip.to_string() });
    if let Some(factor) = second_factor {
        detail["second_factor"] = json!(factor);
    }
    db::audit(&st.db, now, &format!("user:{}", user.username), "login", None, detail).await?;

    let role = Role::of(db::is_viewer(&st.db, &user.username).await?);
    let me = Me { kind: PrincipalKind::User, name: user.username.clone(), role };
    Ok(([(SET_COOKIE, session_cookie(st, &token, SESSION_ABSOLUTE_SECS))], Json(me)).into_response())
}

/// End the current session and clear the cookie.
#[utoipa::path(post, path = "/api/v1/auth/logout", tag = "auth", responses((status = 204)))]
pub async fn logout(State(st): State<AppState>, principal: Principal) -> Result<Response, ApiError> {
    if let Principal::User { session_id, .. } = &principal {
        db::delete_session(&st.db, *session_id).await?;
        db::audit(&st.db, crate::now(), &principal.actor(), "logout", None, json!({})).await?;
    }
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, session_cookie(&st, "", 0))]).into_response())
}

/// The authenticated principal.
#[utoipa::path(get, path = "/api/v1/auth/me", tag = "auth", responses((status = 200, body = Me)))]
pub async fn me(principal: Principal) -> Json<Me> {
    Json(Me::from(&principal))
}

/// Change the signed-in user's password. Revokes all their other sessions.
#[utoipa::path(
    post, path = "/api/v1/auth/password", tag = "auth",
    request_body = PasswordChange,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody)),
)]
pub async fn change_password(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    principal: Principal,
    ApiJson(req): ApiJson<PasswordChange>,
) -> Result<StatusCode, ApiError> {
    let Principal::User { id, username, session_id, .. } = &principal else {
        return Err(ApiError::NOT_LOCAL_USER);
    };
    let PasswordChange { current_password, new_password } = req;
    let new_password = Zeroizing::new(new_password);
    users::validate_password(&new_password).map_err(ApiError::invalid)?;
    let now = crate::now();
    let Some(attempt) = st.throttle.begin(username, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let user = db::user_by_id(&st.db, *id).await?.ok_or(ApiError::UNAUTHORIZED)?;
    if current_password.chars().count() > PASSWORD_MAX || !verify(current_password, user.password_hash).await? {
        attempt.failed(now);
        db::audit(&st.db, now, &principal.actor(), "password_change_failed", None, json!({ "ip": ip.to_string() }))
            .await?;
        return Err(ApiError::WRONG_PASSWORD);
    }
    attempt.succeeded();
    let hash = argon2(move || users::hash_password(&new_password)).await?;
    db::set_password(&st.db, *id, &hash).await?;
    let revoked = db::delete_user_sessions(&st.db, *id, Some(*session_id)).await?;
    super::users::stop_streams(&st, username).await;
    db::audit(&st.db, now, &principal.actor(), "password_changed", None, json!({ "revoked_sessions": revoked }))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A short device name for the session list, made only from words this function knows
/// ("Firefox on Linux"), so nothing a client typed into its User-Agent is stored. `None` when the
/// header is missing or names nothing known.
pub(crate) fn device_name(user_agent: Option<&str>) -> Option<String> {
    let ua = user_agent?;
    // Only the start: a User-Agent is capped by the header limit anyway, and this is a lookup.
    let ua = ua.get(..512).unwrap_or(ua);
    let has = |needle: &str| ua.contains(needle);
    // Order matters: Chrome's string holds "Safari", Edge's and Opera's hold "Chrome".
    let browser = if has("Edg/") || has("EdgA/") || has("EdgiOS/") {
        "Edge"
    } else if has("OPR/") {
        "Opera"
    } else if has("Firefox/") || has("FxiOS/") {
        "Firefox"
    } else if has("Chrome/") || has("CriOS/") {
        "Chrome"
    } else if has("Safari/") {
        "Safari"
    } else if has("curl/") {
        "curl"
    } else {
        ""
    };
    // iPhone's string holds "like Mac OS X", Android's holds "Linux".
    let os = if has("Windows") {
        "Windows"
    } else if has("Android") {
        "Android"
    } else if has("iPhone") || has("iPad") {
        "iOS"
    } else if has("Macintosh") || has("Mac OS X") {
        "macOS"
    } else if has("CrOS") {
        "ChromeOS"
    } else if has("Linux") || has("X11") {
        "Linux"
    } else {
        ""
    };
    match (browser, os) {
        ("", "") => None,
        (b, "") => Some(b.to_owned()),
        ("", o) => Some(o.to_owned()),
        (b, o) => Some(format!("{b} on {o}")),
    }
}

/// Hash a new password on a blocking thread once an argon2 slot is free.
pub(super) async fn argon2_hash(password: Zeroizing<String>) -> Result<String, ApiError> {
    argon2(move || users::hash_password(&password)).await
}

#[cfg(test)]
mod device_tests {
    use super::device_name;

    #[test]
    fn a_device_name_comes_from_known_words_only() {
        let cases = [
            ("Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0", "Firefox on Linux"),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 Edg/130.0",
                "Edge on Windows",
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15",
                "Safari on macOS",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Version/17.0 Mobile/15E148 Safari/604.1",
                "Safari on iOS",
            ),
            (
                "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/130.0 Mobile Safari/537.36",
                "Chrome on Android",
            ),
            ("curl/8.5.0", "curl"),
        ];
        for (ua, want) in cases {
            assert_eq!(device_name(Some(ua)).as_deref(), Some(want), "{ua}");
        }
        assert_eq!(device_name(None), None);
        assert_eq!(device_name(Some("totally-unknown <script>alert(1)</script>")), None);
        // Whatever a client puts in its header, only the known words come back.
        let name = device_name(Some("Firefox/1 Linux '); DROP TABLE session; --")).unwrap();
        assert_eq!(name, "Firefox on Linux");
    }
}
