//! `/auth/2fa*`: TOTP and recovery codes (SPEC §8.1).
//!
//! The password step in `auth::login` hands a user with a second factor a challenge instead of a
//! session; `/auth/login/2fa` swaps it, with a code, for the session. Everything else here belongs
//! to a signed-in local user: an API key or a proxy user has no password and no second factor.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::auth::{establish_session, verify};
use crate::db::auth as db;
use crate::http::auth::{PeerIp, Principal};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::secrets::{SecretKey, random_token, sha256};
use crate::totp;
use crate::users::PASSWORD_MAX;

/// How long a right password waits for its code.
pub const CHALLENGE_SECS: i64 = 5 * 60;
/// Wrong codes in a row, from anywhere, before the account takes none for `LOCK_SECS`. Six digits
/// are few: this per-account limit is what keeps guessing out, whichever addresses it comes from.
const MAX_WRONG_CODES: i64 = 5;
const LOCK_SECS: i64 = 15 * 60;
/// A setup nobody finished is forgotten after this.
pub const SETUP_SECS: i64 = 60 * 60;
/// Longer than any recovery code however it is spaced.
const CODE_MAX: usize = 32;

#[derive(Serialize, ToSchema)]
pub struct TwoFactorChallenge {
    /// Hand this back with the code. Good for one sign-in.
    pub challenge: String,
    pub expires_in: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TwoFactorLogin {
    pub challenge: String,
    /// The six digits from the app, or a recovery code.
    pub code: String,
}

#[derive(Serialize, ToSchema)]
pub struct TwoFactorStatus {
    pub enabled: bool,
    pub enabled_at: Option<i64>,
    pub recovery_codes_left: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TwoFactorSetupRequest {
    pub password: String,
}

#[derive(Serialize, ToSchema)]
pub struct TwoFactorSetup {
    /// The secret in base32, for typing into an app.
    pub secret: String,
    /// The `otpauth://` link.
    pub uri: String,
    /// The link as a QR code: one string of `0` and `1` per row.
    pub qr: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TwoFactorEnableRequest {
    pub code: String,
}

/// The password and a current code, or a recovery code.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TwoFactorConfirm {
    pub password: String,
    pub code: String,
}

#[derive(Serialize, ToSchema)]
pub struct RecoveryCodes {
    /// Shown this once.
    pub recovery_codes: Vec<String>,
}

pub(crate) fn totp_aad(user_id: i64) -> String {
    format!("user_totp:{user_id}")
}

fn seal(st: &AppState, user_id: i64, secret: &[u8]) -> Vec<u8> {
    st.key.encrypt(secret, totp_aad(user_id).as_bytes())
}

fn open(st: &AppState, user_id: i64, row: &db::TotpRow) -> Result<Zeroizing<Vec<u8>>, ApiError> {
    st.key.decrypt(&row.secret, totp_aad(user_id).as_bytes()).map_err(|_| {
        tracing::error!(user_id, "a TOTP secret cannot be decrypted with this secret key");
        ApiError::INTERNAL
    })
}

fn recovery_tag(key: &SecretKey, user_id: i64, normalized: &str) -> String {
    key.tag(&format!("recovery_code:{user_id}"), normalized.as_bytes())
}

/// Fresh recovery codes, for showing, and their digests, for storing.
fn new_recovery_codes(st: &AppState, user_id: i64) -> (Vec<String>, Vec<String>) {
    let shown: Vec<String> = (0..totp::RECOVERY_CODES).map(|_| totp::new_recovery_code().to_string()).collect();
    let tags = shown
        .iter()
        .filter_map(|c| totp::normalize_recovery_code(c))
        .map(|c| recovery_tag(&st.key, user_id, &c))
        .collect();
    (shown, tags)
}

/// How a code was accepted.
#[derive(Clone, Copy)]
enum Accepted {
    App,
    RecoveryCode,
}

impl Accepted {
    fn name(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::RecoveryCode => "recovery_code",
        }
    }
}

/// Check a code against the app's secret or the user's recovery codes, and use it up.
async fn accept_code(
    st: &AppState,
    user_id: i64,
    row: &db::TotpRow,
    code: &str,
    now: i64,
) -> Result<Option<Accepted>, ApiError> {
    if code.len() > CODE_MAX {
        return Ok(None);
    }
    let code = code.trim();
    if totp::looks_like_code(code) {
        let secret = open(st, user_id, row)?;
        let Some(step) = totp::matching_step(&secret, code, now, row.last_step) else {
            return Ok(None);
        };
        return Ok(db::claim_totp_step(&st.db, user_id, step).await?.then_some(Accepted::App));
    }
    let Some(normalized) = totp::normalize_recovery_code(code) else {
        return Ok(None);
    };
    let tag = recovery_tag(&st.key, user_id, &normalized);
    let mut matched = None;
    for (id, stored) in db::recovery_codes(&st.db, user_id).await? {
        if crate::hash::ct_eq(stored.as_bytes(), tag.as_bytes()) {
            matched = Some(id);
        }
    }
    let Some(id) = matched else {
        return Ok(None);
    };
    Ok(db::take_recovery_code(&st.db, id).await?.then_some(Accepted::RecoveryCode))
}

/// `accept_code` behind the account's lockout, which counts a wrong code and audits it.
async fn guarded_code(
    st: &AppState,
    user_id: i64,
    actor: &str,
    ip: std::net::IpAddr,
    row: &db::TotpRow,
    code: &str,
    now: i64,
) -> Result<Option<Accepted>, ApiError> {
    // Reserved before the check, so parallel guesses can't all pass before the first one fails.
    let Some(locks) = db::reserve_totp_guess(&st.db, user_id, MAX_WRONG_CODES, now, now + LOCK_SECS).await? else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let accepted = accept_code(st, user_id, row, code, now).await?;
    match accepted {
        Some(Accepted::App) => {}
        Some(Accepted::RecoveryCode) => {
            db::clear_totp_failures(&st.db, user_id).await?;
            db::audit(&st.db, now, actor, "recovery_code_used", None, json!({ "ip": ip.to_string() })).await?;
        }
        None => {
            db::audit(&st.db, now, actor, "two_factor_failed", None, json!({ "ip": ip.to_string() })).await?;
            if locks {
                tracing::warn!(user_id, %ip, "two-factor codes locked after repeated failures");
                crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::LoginLocked).detail("two_factor"));
                db::audit(&st.db, now, actor, "two_factor_locked", None, json!({ "ip": ip.to_string() })).await?;
            }
        }
    }
    Ok(accepted)
}

/// A challenge for a user whose password was right. `None` when they have no second factor.
pub async fn begin_challenge(
    st: &AppState,
    user_id: i64,
    password_hash: &str,
    now: i64,
) -> Result<Option<TwoFactorChallenge>, ApiError> {
    if !db::totp(&st.db, user_id).await?.is_some_and(|row| row.enabled_at.is_some()) {
        return Ok(None);
    }
    let token = Zeroizing::new(random_token());
    // The password changed while it was checked: that sign-in is over.
    if !db::insert_challenge(&st.db, &sha256(token.as_bytes()), user_id, password_hash, now + CHALLENGE_SECS).await? {
        return Err(ApiError::INVALID_CREDENTIALS);
    }
    Ok(Some(TwoFactorChallenge { challenge: token.to_string(), expires_in: CHALLENGE_SECS }))
}

/// Finish a sign-in with the code from the app or a recovery code; sets the session cookie.
#[utoipa::path(
    post, path = "/api/v1/auth/login/2fa", tag = "auth", security(()),
    request_body = TwoFactorLogin,
    responses(
        (status = 200, body = super::auth::Me),
        (status = 401, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn login_code(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    ApiJson(req): ApiJson<TwoFactorLogin>,
) -> Result<Response, ApiError> {
    let TwoFactorLogin { challenge, code } = req;
    let code = Zeroizing::new(code);
    let now = crate::now();
    let token = sha256(challenge.as_bytes());
    let user = db::challenge_user(&st.db, &token, now).await?.ok_or(ApiError::TWO_FACTOR_EXPIRED)?;
    let Some(attempt) = st.throttle.begin(&user.username, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let row =
        db::totp(&st.db, user.id).await?.filter(|r| r.enabled_at.is_some()).ok_or(ApiError::TWO_FACTOR_EXPIRED)?;
    let actor = format!("user:{}", user.username);
    let Some(accepted) = guarded_code(&st, user.id, &actor, ip, &row, &code, now).await? else {
        attempt.failed(now);
        return Err(ApiError::WRONG_LOGIN_CODE);
    };
    attempt.succeeded();
    if !db::take_challenge(&st.db, &token).await? {
        return Err(ApiError::TWO_FACTOR_EXPIRED);
    }
    establish_session(&st, &user, ip, &headers, Some(accepted.name()), now).await
}

fn local_user(principal: &Principal) -> Result<(i64, &str, i64), ApiError> {
    match principal {
        Principal::User { id, username, session_id, .. } => Ok((*id, username, *session_id)),
        _ => Err(ApiError::NOT_LOCAL_USER),
    }
}

/// Whether the signed-in user has a second factor, and how many recovery codes are left.
#[utoipa::path(
    get, path = "/api/v1/auth/2fa", tag = "auth",
    responses((status = 200, body = TwoFactorStatus), (status = 403, body = ErrorBody)),
)]
pub async fn two_factor_status(
    State(st): State<AppState>,
    principal: Principal,
) -> Result<Json<TwoFactorStatus>, ApiError> {
    let (id, ..) = local_user(&principal)?;
    let enabled_at = db::totp(&st.db, id).await?.and_then(|row| row.enabled_at);
    Ok(Json(TwoFactorStatus {
        enabled: enabled_at.is_some(),
        enabled_at,
        recovery_codes_left: db::count_recovery_codes(&st.db, id).await?,
    }))
}

/// Check the signed-in user's password again, under the sign-in throttle.
async fn confirm_password(
    st: &AppState,
    principal: &Principal,
    ip: std::net::IpAddr,
    password: String,
    now: i64,
) -> Result<(), ApiError> {
    let (id, username, _) = local_user(principal)?;
    let Some(attempt) = st.throttle.begin(username, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let user = db::user_by_id(&st.db, id).await?.ok_or(ApiError::UNAUTHORIZED)?;
    if password.chars().count() > PASSWORD_MAX || !verify(password, user.password_hash).await? {
        attempt.failed(now);
        db::audit(&st.db, now, &principal.actor(), "two_factor_change_failed", None, json!({ "ip": ip.to_string() }))
            .await?;
        return Err(ApiError::WRONG_PASSWORD);
    }
    attempt.succeeded();
    Ok(())
}

/// The password and, with two-factor sign-in on, a code: what a change that adds a way in takes
/// (a passkey). Without two-factor sign-in the password alone, as its own setup does.
pub(super) async fn confirm_owner(
    st: &AppState,
    principal: &Principal,
    ip: std::net::IpAddr,
    password: String,
    code: Option<&str>,
    now: i64,
) -> Result<(), ApiError> {
    let (id, ..) = local_user(principal)?;
    confirm_password(st, principal, ip, password, now).await?;
    let Some(row) = db::totp(&st.db, id).await?.filter(|r| r.enabled_at.is_some()) else {
        return Ok(());
    };
    let Some(code) = code else { return Err(ApiError::WRONG_CODE) };
    if guarded_code(st, id, &principal.actor(), ip, &row, code, now).await?.is_none() {
        return Err(ApiError::WRONG_CODE);
    }
    Ok(())
}

/// Start setting up an authenticator app: a new secret, off until confirmed with a code.
#[utoipa::path(
    post, path = "/api/v1/auth/2fa/setup", tag = "auth",
    request_body = TwoFactorSetupRequest,
    responses((status = 200, body = TwoFactorSetup), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn two_factor_setup(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    principal: Principal,
    ApiJson(req): ApiJson<TwoFactorSetupRequest>,
) -> Result<Json<TwoFactorSetup>, ApiError> {
    let (id, username, _) = local_user(&principal)?;
    let now = crate::now();
    confirm_password(&st, &principal, ip, req.password, now).await?;
    let secret = totp::generate_secret();
    if !db::begin_totp(&st.db, id, &seal(&st, id, secret.as_ref()), now).await? {
        return Err(ApiError::TWO_FACTOR_ON);
    }
    let uri = totp::otpauth_uri(username, secret.as_ref());
    let qr = totp::qr_rows(&uri).ok_or(ApiError::INTERNAL)?;
    Ok(Json(TwoFactorSetup { secret: totp::base32(secret.as_ref()), uri, qr }))
}

/// Finish the setup with a code from the app. Signs out every other session and returns the
/// recovery codes, this once.
#[utoipa::path(
    post, path = "/api/v1/auth/2fa/enable", tag = "auth",
    request_body = TwoFactorEnableRequest,
    responses((status = 200, body = RecoveryCodes), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn two_factor_enable(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    principal: Principal,
    ApiJson(req): ApiJson<TwoFactorEnableRequest>,
) -> Result<Json<RecoveryCodes>, ApiError> {
    let (id, username, session_id) = local_user(&principal)?;
    let code = Zeroizing::new(req.code);
    let now = crate::now();
    let row = db::totp(&st.db, id).await?.ok_or(ApiError::TWO_FACTOR_NO_SETUP)?;
    if row.enabled_at.is_some() {
        return Err(ApiError::TWO_FACTOR_ON);
    }
    let Some(attempt) = st.throttle.begin(username, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let secret = open(&st, id, &row)?;
    let trimmed = code.trim();
    let step = totp::looks_like_code(trimmed).then(|| totp::matching_step(&secret, trimmed, now, 0)).flatten();
    let Some(step) = step else {
        attempt.failed(now);
        return Err(ApiError::WRONG_CODE);
    };
    attempt.succeeded();
    let (shown, tags) = new_recovery_codes(&st, id);
    if !db::enable_totp(&st.db, id, &row.secret, step, &tags, now).await? {
        // Turned on meanwhile, or a new setup replaced the secret this code was checked against.
        let on = db::totp(&st.db, id).await?.is_some_and(|r| r.enabled_at.is_some());
        return Err(if on { ApiError::TWO_FACTOR_ON } else { ApiError::TWO_FACTOR_NO_SETUP });
    }
    let revoked = db::delete_user_sessions(&st.db, id, Some(session_id)).await?;
    super::users::stop_streams(&st, username).await;
    db::audit(&st.db, now, &principal.actor(), "two_factor_enabled", None, json!({ "revoked_sessions": revoked }))
        .await?;
    Ok(Json(RecoveryCodes { recovery_codes: shown }))
}

/// The password and a code, checked for a change to an enabled second factor.
async fn confirm_change(
    st: &AppState,
    principal: &Principal,
    ip: std::net::IpAddr,
    req: TwoFactorConfirm,
    now: i64,
) -> Result<i64, ApiError> {
    let (id, ..) = local_user(principal)?;
    let TwoFactorConfirm { password, code } = req;
    let code = Zeroizing::new(code);
    let row = db::totp(&st.db, id).await?.filter(|r| r.enabled_at.is_some()).ok_or(ApiError::TWO_FACTOR_OFF)?;
    confirm_password(st, principal, ip, password, now).await?;
    if guarded_code(st, id, &principal.actor(), ip, &row, &code, now).await?.is_none() {
        return Err(ApiError::WRONG_CODE);
    }
    Ok(id)
}

/// Turn the second factor off. Takes the password and a code.
#[utoipa::path(
    post, path = "/api/v1/auth/2fa/disable", tag = "auth",
    request_body = TwoFactorConfirm,
    responses((status = 204), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn two_factor_disable(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    principal: Principal,
    ApiJson(req): ApiJson<TwoFactorConfirm>,
) -> Result<StatusCode, ApiError> {
    let now = crate::now();
    let id = confirm_change(&st, &principal, ip, req, now).await?;
    db::delete_two_factor(&st.db, id).await?;
    db::audit(&st.db, now, &principal.actor(), "two_factor_disabled", None, json!({ "ip": ip.to_string() })).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Replace the recovery codes; the old ones stop working. Takes the password and a code.
#[utoipa::path(
    post, path = "/api/v1/auth/2fa/recovery-codes", tag = "auth",
    request_body = TwoFactorConfirm,
    responses((status = 200, body = RecoveryCodes), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn two_factor_recovery_codes(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    principal: Principal,
    ApiJson(req): ApiJson<TwoFactorConfirm>,
) -> Result<Json<RecoveryCodes>, ApiError> {
    let now = crate::now();
    let id = confirm_change(&st, &principal, ip, req, now).await?;
    let (shown, tags) = new_recovery_codes(&st, id);
    db::replace_recovery_codes(&st.db, id, &tags).await?;
    db::audit(&st.db, now, &principal.actor(), "recovery_codes_replaced", None, json!({ "ip": ip.to_string() }))
        .await?;
    Ok(Json(RecoveryCodes { recovery_codes: shown }))
}
