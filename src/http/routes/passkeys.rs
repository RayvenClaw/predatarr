//! `/auth/passkeys*`: WebAuthn credentials of local users (SPEC §8.1).
//!
//! A passkey is added by a signed-in local user who proves the password (and a code, with
//! two-factor sign-in on), and then signs in by itself: device and user verification are two
//! factors, so no TOTP step follows. The checks themselves are `crate::webauthn`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::{HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::auth::establish_session;
use super::{two_factor, valid_id};
use crate::db::auth as db;
use crate::db::passkeys as pdb;
use crate::http::auth::{Noted, PeerIp, Principal, throttle_bucket};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::secrets::{SecretKey, random_bytes};
use crate::webauthn::{self, ClientData, PublicKey};

/// How long a challenge waits for its answer.
pub const CHALLENGE_SECS: i64 = 5 * 60;
/// The name failed passkey sign-ins of an address are counted under: no user name can be this.
const THROTTLE_NAME: &str = "*passkey";
/// A failed passkey sign-in is audited at most this often per address.
const FAILED_AUDIT_SECS: i64 = 60;
const NAME_MAX: usize = 64;

const NEED_NAME: ApiError = ApiError::new(
    StatusCode::BAD_REQUEST,
    "passkeys_need_name",
    "Passkeys need predatarr opened under a name such as predatarr.lan, not an IP address.",
);
const INVALID_PASSKEY: ApiError =
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid_passkey", "That passkey could not be used to sign in.");
const NOT_REGISTERED: ApiError =
    ApiError::new(StatusCode::BAD_REQUEST, "passkey_rejected", "The passkey could not be added. Try again.");
const LIMIT: ApiError =
    ApiError::new(StatusCode::CONFLICT, "passkey_limit", "This user has 10 passkeys already: remove one first.");
const KNOWN: ApiError = ApiError::new(StatusCode::CONFLICT, "passkey_exists", "This passkey is already added.");

/// Where the browser is and which site name a passkey is for: `(origin, RP ID)`. The origin is
/// the configured public one, or the request's own, which the CSRF guard has matched with `Host`
/// for every request that gets here.
fn relying_party(st: &AppState, headers: &HeaderMap) -> Result<(String, String), ApiError> {
    let origin = match &st.cfg.public_origin {
        Some(origin) => origin.clone(),
        None => {
            let origin = headers.get(ORIGIN).and_then(|v| v.to_str().ok()).ok_or(ApiError::CSRF)?.to_ascii_lowercase();
            let host = headers.get(HOST).and_then(|v| v.to_str().ok());
            let authority = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
            // An API key skips the CSRF guard, so the match is made here as well.
            if !authority.zip(host).is_some_and(|(a, h)| a.eq_ignore_ascii_case(h)) {
                return Err(ApiError::CSRF);
            }
            origin
        }
    };
    let authority = origin.split_once("://").map_or("", |(_, rest)| rest);
    let host = match authority.strip_prefix('[') {
        Some(_) => return Err(NEED_NAME),
        None => authority.split(':').next().unwrap_or(""),
    };
    if !webauthn::valid_rp_id(host) {
        return Err(NEED_NAME);
    }
    let host = host.to_owned();
    Ok((origin, host))
}

// ---- challenges -----------------------------------------------------------------------------

/// What a challenge was issued for; part of what its digest covers.
#[derive(Clone, Copy)]
enum Purpose {
    /// Adding a passkey to this user.
    Register(i64),
    Login,
}

impl Purpose {
    fn bytes(self) -> Vec<u8> {
        match self {
            Purpose::Register(user) => format!("register:{user}").into_bytes(),
            Purpose::Login => b"login".to_vec(),
        }
    }
}

/// The keyed digest that makes a challenge predatarr's own: over its random part, its end and
/// what it is for.
fn challenge_mac(key: &SecretKey, random: &[u8], expires: i64, purpose: Purpose) -> [u8; 16] {
    let mut data = random.to_vec();
    data.extend_from_slice(&expires.to_be_bytes());
    data.extend_from_slice(&purpose.bytes());
    let hex = key.tag("passkey_challenge", &data);
    let mut out = [0u8; 16];
    // The tag is 64 hex characters; half of it is taken.
    let _ = crate::hex::decode_to_slice(hex.get(..32).unwrap_or_default(), &mut out);
    out
}

/// A new challenge: 16 random bytes, when it ends, and the digest. Nothing is stored for it.
fn new_challenge(key: &SecretKey, purpose: Purpose, now: i64) -> Vec<u8> {
    let random: [u8; 16] = random_bytes();
    let expires = now + CHALLENGE_SECS;
    let mut out = random.to_vec();
    out.extend_from_slice(&expires.to_be_bytes());
    out.extend_from_slice(&challenge_mac(key, &random, expires, purpose));
    out
}

/// When a challenge predatarr issued for `purpose` ends, if it is one and has not run out.
fn challenge_end(key: &SecretKey, challenge: &[u8], purpose: Purpose, now: i64) -> Option<i64> {
    if challenge.len() != 40 {
        return None;
    }
    let (random, rest) = challenge.split_at(16);
    let (end, mac) = rest.split_at(8);
    let expires = i64::from_be_bytes(end.try_into().ok()?);
    let want = challenge_mac(key, random, expires, purpose);
    (bool::from(want.ct_eq(mac)) && expires > now).then_some(expires)
}

/// The user handle an authenticator stores with a credential: the user's id, no name.
fn user_handle(user_id: i64) -> [u8; 8] {
    user_id.to_be_bytes()
}

fn local_user(principal: &Principal) -> Result<(i64, &str), ApiError> {
    match principal {
        Principal::User { id, username, .. } => Ok((*id, username)),
        _ => Err(ApiError::NOT_LOCAL_USER),
    }
}

fn algorithm_name(algorithm: i64) -> &'static str {
    match algorithm {
        -7 => "ES256",
        -8 => "EdDSA",
        _ => "RS256",
    }
}

fn checked_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("The name must be 1–64 characters without control characters."));
    }
    Ok(name)
}

// ---- managing -------------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct PasskeyOut {
    pub id: i64,
    pub name: String,
    /// The site name it was made for; it signs in only when predatarr is opened under this name.
    pub rp_id: String,
    /// `ES256`, `EdDSA` or `RS256`.
    pub algorithm: String,
    /// The authenticator keeps it somewhere besides the device (a synced passkey).
    pub backed_up: bool,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl From<pdb::PasskeyRow> for PasskeyOut {
    fn from(r: pdb::PasskeyRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            rp_id: r.rp_id,
            algorithm: algorithm_name(r.algorithm).to_owned(),
            backed_up: r.backed_up,
            created_at: r.created_at,
            last_used_at: r.last_used_at,
        }
    }
}

/// The signed-in user's passkeys.
#[utoipa::path(
    get, path = "/api/v1/auth/passkeys", tag = "auth",
    responses((status = 200, body = [PasskeyOut]), (status = 403, body = ErrorBody)),
)]
pub async fn list_passkeys(
    State(st): State<AppState>,
    principal: Principal,
) -> Result<Json<Vec<PasskeyOut>>, ApiError> {
    let (id, _) = local_user(&principal)?;
    Ok(Json(pdb::list(&st.db, id).await?.into_iter().map(PasskeyOut::from).collect()))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasskeyOptionsRequest {
    pub password: String,
    /// The code from the authenticator app or a recovery code: needed with two-factor sign-in on.
    pub code: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PasskeyRp {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct PasskeyUser {
    /// The user handle, base64url.
    pub id: String,
    pub name: String,
}

/// What `navigator.credentials.create()` needs. Binary values are base64url without padding.
#[derive(Serialize, ToSchema)]
pub struct PasskeyCreateOptions {
    pub challenge: String,
    pub rp: PasskeyRp,
    pub user: PasskeyUser,
    /// COSE algorithm numbers, most wanted first.
    pub algorithms: Vec<i64>,
    pub timeout_ms: i64,
    /// Credential ids this user has already: the authenticator must not make a second one.
    pub exclude: Vec<String>,
}

/// Start adding a passkey. Takes the password and, with two-factor sign-in on, a code.
#[utoipa::path(
    post, path = "/api/v1/auth/passkeys/register/options", tag = "auth",
    request_body = PasskeyOptionsRequest,
    responses(
        (status = 200, body = PasskeyCreateOptions),
        (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn passkey_register_options(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    principal: Principal,
    ApiJson(req): ApiJson<PasskeyOptionsRequest>,
) -> Result<Json<PasskeyCreateOptions>, ApiError> {
    let (id, username) = local_user(&principal)?;
    let (_, rp_id) = relying_party(&st, &headers)?;
    let now = crate::now();
    let code = req.code.map(Zeroizing::new);
    two_factor::confirm_owner(&st, &principal, ip, req.password, code.as_ref().map(|c| c.as_str()), now).await?;
    let have = pdb::list(&st.db, id).await?;
    if have.len() as i64 >= pdb::MAX_PER_USER {
        return Err(LIMIT);
    }
    Ok(Json(PasskeyCreateOptions {
        challenge: webauthn::b64(&new_challenge(&st.key, Purpose::Register(id), now)),
        rp: PasskeyRp { id: rp_id, name: "predatarr".to_owned() },
        user: PasskeyUser { id: webauthn::b64(&user_handle(id)), name: username.to_owned() },
        algorithms: webauthn::ALGORITHMS.to_vec(),
        timeout_ms: CHALLENGE_SECS * 1000,
        exclude: have.iter().map(|p| webauthn::b64(&p.credential_id)).collect(),
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasskeyRegister {
    /// What to call it in the list, 1–64 characters.
    pub name: String,
    /// `response.clientDataJSON` of the new credential, base64url.
    pub client_data_json: String,
    /// `response.attestationObject`, base64url.
    pub attestation_object: String,
}

/// Finish adding a passkey with what the authenticator made.
#[utoipa::path(
    post, path = "/api/v1/auth/passkeys/register", tag = "auth",
    request_body = PasskeyRegister,
    responses(
        (status = 201, body = PasskeyOut),
        (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ),
)]
pub async fn passkey_register(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    principal: Principal,
    ApiJson(req): ApiJson<PasskeyRegister>,
) -> Result<(StatusCode, Json<PasskeyOut>), ApiError> {
    let (id, _) = local_user(&principal)?;
    let name = checked_name(&req.name)?;
    let (origin, rp_id) = relying_party(&st, &headers)?;
    let now = crate::now();
    let refused = |why: webauthn::Error| {
        tracing::debug!(user_id = id, reason = ?why, "a passkey registration was refused");
        NOT_REGISTERED
    };
    let client_json = webauthn::unb64(&req.client_data_json, webauthn::CLIENT_DATA_MAX)
        .ok_or(refused(webauthn::Error::ClientData))?;
    let attestation = webauthn::unb64(&req.attestation_object, webauthn::ATTESTATION_MAX)
        .ok_or(refused(webauthn::Error::AuthData))?;
    let client = ClientData::parse(&client_json).map_err(refused)?;
    // Issued to this user for this purpose, and not run out; used up further down.
    let Some(expires) = challenge_end(&st.key, &client.challenge, Purpose::Register(id), now) else {
        return Err(ApiError::TWO_FACTOR_EXPIRED);
    };
    let made = webauthn::verify_registration(&client, &attestation, &origin, &rp_id).map_err(refused)?;
    if !pdb::take_challenge(&st.db, &webauthn::sha256(&client.challenge), expires).await? {
        return Err(ApiError::TWO_FACTOR_EXPIRED);
    }
    let new = pdb::NewPasskey {
        user_id: id,
        credential_id: &made.credential_id,
        algorithm: made.key.algorithm(),
        public_key: &made.key.to_stored(),
        sign_count: i64::from(made.sign_count),
        name,
        rp_id: &rp_id,
        backed_up: made.backed_up,
    };
    let row_id = match pdb::insert(&st.db, &new, now).await? {
        Ok(row_id) => row_id,
        Err(pdb::NotAdded::Full) => return Err(LIMIT),
        Err(pdb::NotAdded::Known) => return Err(KNOWN),
    };
    db::audit(
        &st.db,
        now,
        &principal.actor(),
        "passkey_added",
        Some(&format!("passkey:{row_id}")),
        json!({ "name": name, "ip": ip.to_string() }),
    )
    .await?;
    let row = pdb::list(&st.db, id).await?.into_iter().find(|p| p.id == row_id).ok_or(ApiError::NOT_FOUND)?;
    Ok((StatusCode::CREATED, Json(row.into())))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasskeyRename {
    pub name: String,
}

/// Rename one of the signed-in user's passkeys.
#[utoipa::path(
    patch, path = "/api/v1/auth/passkeys/{id}", tag = "auth", params(("id" = i64, Path)),
    request_body = PasskeyRename,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn rename_passkey(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<PasskeyRename>,
) -> Result<StatusCode, ApiError> {
    let (user, _) = local_user(&principal)?;
    let name = checked_name(&req.name)?;
    if !pdb::rename(&st.db, user, valid_id(id)?, name).await? {
        return Err(ApiError::NOT_FOUND);
    }
    db::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "passkey_renamed",
        Some(&format!("passkey:{id}")),
        json!({ "name": name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove one of the signed-in user's passkeys. The session is enough: it only narrows who gets in.
#[utoipa::path(
    delete, path = "/api/v1/auth/passkeys/{id}", tag = "auth", params(("id" = i64, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn delete_passkey(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let (user, _) = local_user(&principal)?;
    let Some(name) = pdb::delete(&st.db, user, valid_id(id)?).await? else {
        return Err(ApiError::NOT_FOUND);
    };
    db::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "passkey_removed",
        Some(&format!("passkey:{id}")),
        json!({ "name": name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- signing in -----------------------------------------------------------------------------

/// What `navigator.credentials.get()` needs: no user and no credential is named.
#[derive(Serialize, ToSchema)]
pub struct PasskeyGetOptions {
    /// Base64url.
    pub challenge: String,
    pub rp_id: String,
    pub timeout_ms: i64,
}

/// Start a sign-in with a passkey.
#[utoipa::path(
    post, path = "/api/v1/auth/passkeys/login/options", tag = "auth", security(()),
    responses((status = 200, body = PasskeyGetOptions), (status = 400, body = ErrorBody)),
)]
pub async fn passkey_login_options(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PasskeyGetOptions>, ApiError> {
    let (_, rp_id) = relying_party(&st, &headers)?;
    Ok(Json(PasskeyGetOptions {
        challenge: webauthn::b64(&new_challenge(&st.key, Purpose::Login, crate::now())),
        rp_id,
        timeout_ms: CHALLENGE_SECS * 1000,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasskeyLogin {
    /// The credential's `rawId`, base64url.
    pub credential_id: String,
    /// `response.clientDataJSON`, base64url.
    pub client_data_json: String,
    /// `response.authenticatorData`, base64url.
    pub authenticator_data: String,
    /// `response.signature`, base64url.
    pub signature: String,
    /// `response.userHandle`, base64url, when the authenticator sent one.
    pub user_handle: Option<String>,
}

/// The parts of a sign-in answer, decoded.
struct Answer {
    credential_id: Vec<u8>,
    client_json: Vec<u8>,
    auth_data: Vec<u8>,
    signature: Vec<u8>,
    user_handle: Option<Vec<u8>>,
}

fn decode(req: &PasskeyLogin) -> Option<Answer> {
    Some(Answer {
        credential_id: webauthn::unb64(&req.credential_id, webauthn::CREDENTIAL_ID_MAX)?,
        client_json: webauthn::unb64(&req.client_data_json, webauthn::CLIENT_DATA_MAX)?,
        auth_data: webauthn::unb64(&req.authenticator_data, webauthn::AUTH_DATA_MAX)?,
        signature: webauthn::unb64(&req.signature, webauthn::SIGNATURE_MAX)?,
        user_handle: match &req.user_handle {
            Some(h) => Some(webauthn::unb64(h, 64)?),
            None => None,
        },
    })
}

/// Why a sign-in answer does not open a session. For the log; the client gets one answer.
#[derive(Debug)]
enum Refused {
    Malformed,
    Challenge,
    UnknownCredential,
    OtherSite,
    // Read through `Debug`, in the log line.
    Check(#[allow(dead_code)] webauthn::Error),
    UserHandle,
    Replayed,
    Counter,
    UserGone,
}

/// Check a sign-in answer and note the use. The user it signs in.
async fn accept(
    st: &AppState,
    req: &PasskeyLogin,
    origin: &str,
    rp_id: &str,
    now: i64,
) -> Result<Result<db::UserRow, Refused>, ApiError> {
    let Some(answer) = decode(req) else { return Ok(Err(Refused::Malformed)) };
    let Ok(client) = ClientData::parse(&answer.client_json) else { return Ok(Err(Refused::Malformed)) };
    let Some(expires) = challenge_end(&st.key, &client.challenge, Purpose::Login, now) else {
        return Ok(Err(Refused::Challenge));
    };
    let Some(row) = pdb::by_credential(&st.db, &answer.credential_id).await? else {
        return Ok(Err(Refused::UnknownCredential));
    };
    if row.rp_id != rp_id {
        return Ok(Err(Refused::OtherSite));
    }
    let Some(key) = PublicKey::from_stored(row.algorithm, &row.public_key) else {
        tracing::error!(passkey = row.id, "a stored passkey's public key cannot be read");
        return Err(ApiError::INTERNAL);
    };
    let asserted = match webauthn::verify_assertion(
        &client,
        &answer.client_json,
        &answer.auth_data,
        &answer.signature,
        &key,
        origin,
        rp_id,
    ) {
        Ok(a) => a,
        Err(e) => return Ok(Err(Refused::Check(e))),
    };
    if answer.user_handle.as_deref().is_some_and(|h| h != user_handle(row.user_id)) {
        return Ok(Err(Refused::UserHandle));
    }
    // From here on the answer is genuine: it is used up, so it opens one session at most.
    if !pdb::take_challenge(&st.db, &webauthn::sha256(&client.challenge), expires).await? {
        return Ok(Err(Refused::Replayed));
    }
    if !pdb::used(&st.db, row.id, i64::from(asserted.sign_count), asserted.backed_up, now).await? {
        tracing::warn!(
            passkey = row.id,
            user_id = row.user_id,
            "a passkey's signature counter went back: a copy of the authenticator may be in use"
        );
        return Ok(Err(Refused::Counter));
    }
    match db::user_by_id(&st.db, row.user_id).await? {
        Some(user) => Ok(Ok(user)),
        None => Ok(Err(Refused::UserGone)),
    }
}

/// Finish a sign-in with a passkey; sets the session cookie.
#[utoipa::path(
    post, path = "/api/v1/auth/passkeys/login", tag = "auth", security(()),
    request_body = PasskeyLogin,
    responses(
        (status = 200, body = super::auth::Me),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn passkey_login(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PasskeyLogin>,
) -> Result<Response, ApiError> {
    let (origin, rp_id) = relying_party(&st, &headers)?;
    let now = crate::now();
    // Reserved before the check, as for a password.
    let Some(attempt) = st.throttle.begin(THROTTLE_NAME, ip, now) else {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    };
    let user = match accept(&st, &req, &origin, &rp_id, now).await? {
        Ok(user) => user,
        Err(why) => {
            let locked = attempt.failed(now);
            tracing::debug!(%ip, reason = ?why, "a passkey sign-in was refused");
            // Anyone can send these: audited once a minute per address, like made-up user names.
            if locked || st.recent.due(Noted::LoginUnknown(throttle_bucket(ip)), FAILED_AUDIT_SECS, now) {
                let detail = json!({ "ip": ip.to_string(), "locked": locked });
                db::audit(&st.db, now, "anonymous", "passkey_login_failed", None, detail).await?;
            }
            if locked {
                tracing::warn!(%ip, "passkey sign-in locked for an address after repeated failures");
                crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::LoginLocked));
            }
            return Err(INVALID_PASSKEY);
        }
    };
    attempt.succeeded();
    establish_session(&st, &user, ip, &headers, Some("passkey"), now).await
}

// ---- administration -------------------------------------------------------------------------

/// Remove every passkey of a user (for an admin, when a device was lost or stolen).
#[utoipa::path(
    delete, path = "/api/v1/users/{id}/passkeys", tag = "users", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn reset_user_passkeys(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    let user = db::user_by_id(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let removed = pdb::delete_all(&st.db, id).await?;
    db::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "passkeys_reset",
        Some(&format!("user:{}", user.username)),
        json!({ "removed": removed }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_is_only_good_for_its_purpose_its_time_and_this_key() {
        let key = SecretKey::from_bytes([7; 32]);
        let c = new_challenge(&key, Purpose::Login, 1_000);
        assert_eq!(c.len(), 40);
        assert_eq!(challenge_end(&key, &c, Purpose::Login, 1_000), Some(1_000 + CHALLENGE_SECS));
        assert_eq!(challenge_end(&key, &c, Purpose::Login, 1_000 + CHALLENGE_SECS), None, "run out");
        assert_eq!(challenge_end(&key, &c, Purpose::Register(1), 1_000), None, "issued for a sign-in");
        assert_eq!(challenge_end(&SecretKey::from_bytes([8; 32]), &c, Purpose::Login, 1_000), None);
        let r = new_challenge(&key, Purpose::Register(1), 1_000);
        assert!(challenge_end(&key, &r, Purpose::Register(1), 1_000).is_some());
        assert_eq!(challenge_end(&key, &r, Purpose::Register(2), 1_000), None, "another user's");
        // A later end typed into it does not hold: the digest covers the end.
        let mut longer = c.clone();
        longer[16..24].copy_from_slice(&(9_999_999_i64).to_be_bytes());
        assert_eq!(challenge_end(&key, &longer, Purpose::Login, 1_000), None);
        assert_eq!(challenge_end(&key, &c[..39], Purpose::Login, 1_000), None);
        assert_ne!(c, new_challenge(&key, Purpose::Login, 1_000), "random each time");
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(checked_name("  Laptop  ").unwrap(), "Laptop");
        assert!(checked_name("").is_err() && checked_name("   ").is_err());
        assert!(checked_name(&"x".repeat(65)).is_err() && checked_name("a\nb").is_err());
        assert_eq!(algorithm_name(-7), "ES256");
    }
}
