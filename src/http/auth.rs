//! Authentication, CSRF and login throttling (SPEC §8.1).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
use subtle::ConstantTimeEq;
use tracing::Instrument;

use crate::config::{AuthMode, Config, canonical_ip};
use crate::db::auth as db;
use crate::http::{ApiError, AppState};
use crate::secrets::{is_lower_hex, sha256};

pub const API_KEY_HEADER: &str = "x-api-key";
/// AI keys read `pdai_<id>_<64 hex>`: a prefix of their own, so a key can't be mistaken for an API key.
pub const AI_KEY_PREFIX: &str = "pdai_";
pub const SESSION_COOKIE: &str = "predatarr_session";
pub const SESSION_IDLE_SECS: i64 = 7 * 86_400;
pub const SESSION_ABSOLUTE_SECS: i64 = 30 * 86_400;
/// `last_seen_at` is written at most this often per session.
const SESSION_TOUCH_SECS: i64 = 60;
const PROXY_USER_MAX: usize = 256;
/// An API or AI key's `last_used_at` is written at most this often.
const KEY_TOUCH_SECS: i64 = 60;
/// A peer that sends the proxy user header without being a trusted proxy is audited at most this
/// often (the warning is logged every time).
const PROXY_REJECT_AUDIT_SECS: i64 = 600;
/// Entries [`Recent`] keeps before it starts over.
const RECENT_MAX: usize = 10_000;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Noted {
    ApiKey(i64),
    AiKey(i64),
    ProxyReject(IpAddr),
    /// A live read of an instance's *arr health checks.
    HealthRefresh(i64),
}

/// When each of a few things last caused a write or a live call, so busy clients cause at most one
/// per period.
#[derive(Default)]
pub struct Recent(Mutex<HashMap<Noted, i64>>);

impl Recent {
    /// Whether `what` is due now (and if so, notes it as done).
    pub(crate) fn due(&self, what: Noted, every: i64, now: i64) -> bool {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&what).is_some_and(|&last| now - last < every) {
            return false;
        }
        if m.len() >= RECENT_MAX {
            m.clear();
        }
        m.insert(what, now);
        true
    }
}

/// Who made the request. Every principal is an admin in v1.
#[derive(Debug, Clone)]
pub enum Principal {
    User {
        id: i64,
        username: String,
        session_id: i64,
    },
    ApiKey {
        id: i64,
        name: String,
    },
    Proxy {
        username: String,
    },
    /// A read-only AI agent key. It only opens `/api/v1/ai`; `authenticate` never yields it.
    Ai {
        id: i64,
        name: String,
    },
}

impl Principal {
    /// The audit-log actor string.
    pub fn actor(&self) -> String {
        match self {
            Self::User { username, .. } => format!("user:{username}"),
            Self::ApiKey { id, .. } => format!("api_key:{id}"),
            Self::Proxy { username } => format!("proxy:{username}"),
            Self::Ai { id, .. } => format!("ai_key:{id}"),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Principal {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Principal>().cloned().ok_or(ApiError::UNAUTHORIZED)
    }
}

/// The TCP peer address, if the server recorded one.
pub struct PeerIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for PeerIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(peer_ip(&parts.extensions).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))))
    }
}

fn peer_ip(ext: &Extensions) -> Option<IpAddr> {
    ext.get::<ConnectInfo<SocketAddr>>().map(|c| canonical_ip(c.0.ip()))
}

/// Wraps every non-public route: no principal, no response.
pub async fn require_auth(State(st): State<AppState>, mut req: Request, next: Next) -> Result<Response, ApiError> {
    if st.cfg.auth_mode == AuthMode::Local && !st.setup_done().await? {
        return Err(ApiError::SETUP_REQUIRED);
    }
    let principal = authenticate(&st, req.headers(), peer_ip(req.extensions())).await?;
    req.extensions_mut().insert(principal);
    Ok(next.run(req).await)
}

async fn authenticate(st: &AppState, headers: &HeaderMap, peer: Option<IpAddr>) -> Result<Principal, ApiError> {
    if let Some(value) = headers.get(API_KEY_HEADER) {
        return api_key_principal(st, value).await;
    }
    if st.cfg.auth_mode == AuthMode::Proxy
        && let Some(value) = headers.get(&st.cfg.proxy_user_header)
    {
        return proxy_principal(st, value, peer).await;
    }
    if let Some(token) = session_token(headers)
        && let Some(principal) = session_principal(st, token).await?
    {
        return Ok(principal);
    }
    Err(ApiError::UNAUTHORIZED)
}

/// Parse `pdt_<id>_<64 hex>`.
fn parse_api_key(raw: &str) -> Option<(i64, &str)> {
    parse_key(raw, "pdt_")
}

/// Parse `<prefix><id>_<64 hex>`.
fn parse_key<'a>(raw: &'a str, prefix: &str) -> Option<(i64, &'a str)> {
    let (id, secret) = raw.strip_prefix(prefix)?.split_once('_')?;
    if id.is_empty() || id.len() > 18 || !id.bytes().all(|b| b.is_ascii_digit()) || !is_lower_hex(secret, 64) {
        return None;
    }
    let id: i64 = id.parse().ok()?;
    (id > 0).then_some((id, secret))
}

pub fn format_api_key(id: i64, secret: &str) -> String {
    format!("pdt_{id}_{secret}")
}

pub fn format_ai_key(id: i64, secret: &str) -> String {
    format!("{AI_KEY_PREFIX}{id}_{secret}")
}

/// The id and name of the API key in `value`, if it is well-formed and matches a stored one.
async fn verify_api_key(st: &AppState, value: &HeaderValue) -> Result<Option<(i64, String)>, sqlx::Error> {
    let Some((id, secret)) = value.to_str().ok().and_then(parse_api_key) else {
        return Ok(None);
    };
    let Some((name, stored)) = db::api_key_hash(&st.db, id).await? else {
        return Ok(None);
    };
    Ok(bool::from(sha256(secret.as_bytes())[..].ct_eq(&stored[..])).then_some((id, name)))
}

async fn api_key_principal(st: &AppState, value: &HeaderValue) -> Result<Principal, ApiError> {
    let Some((id, name)) = verify_api_key(st, value).await? else {
        return Err(ApiError::UNAUTHORIZED);
    };
    let now = crate::now();
    // Best effort, at most once a minute: a polling client wrote on every request, and a busy
    // write lock then failed its reads.
    if st.recent.due(Noted::ApiKey(id), KEY_TOUCH_SECS, now)
        && let Err(e) = db::touch_api_key(&st.db, id, now).await
    {
        tracing::warn!(error = %e, "recording API key use failed");
    }
    Ok(Principal::ApiKey { id, name })
}

/// Whether the credentials a long-lived response (the event stream) was opened with still hold:
/// the session is live, the API key not revoked. Writes nothing, so an open tab doesn't keep its
/// session alive. Checked by the secret, not only the id: SQLite reuses a deleted row's id.
pub(crate) async fn still_valid(st: &AppState, headers: &HeaderMap, principal: &Principal) -> Result<bool, ApiError> {
    Ok(match principal {
        Principal::User { session_id, .. } => match session_token(headers) {
            Some(token) => {
                let hash = sha256(token.as_bytes());
                db::session_active(&st.db, *session_id, &hash, crate::now(), SESSION_IDLE_SECS).await?
            }
            None => false,
        },
        Principal::ApiKey { id, .. } => match headers.get(API_KEY_HEADER) {
            Some(value) => verify_api_key(st, value).await?.is_some_and(|(key, _)| key == *id),
            None => false,
        },
        // The trusted proxy vouches for every request; there is nothing stored to re-check.
        Principal::Proxy { .. } => true,
        // No event stream is open to AI keys.
        Principal::Ai { .. } => false,
    })
}

/// The AI key of a request: `Authorization: Bearer <key>` or `X-Api-Key: <key>`.
fn ai_key_value(headers: &HeaderMap) -> Option<&str> {
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    bearer.or_else(|| headers.get(API_KEY_HEADER).and_then(|v| v.to_str().ok()))
}

/// Wraps `/api/v1/ai`: only a valid AI key passes, and only for reading. Session cookies, API keys
/// and the proxy header open nothing here, so a leaked AI key can't reach the rest of the API and
/// the regular credentials can't be used to impersonate an agent.
pub async fn require_ai_key(State(st): State<AppState>, mut req: Request, next: Next) -> Result<Response, ApiError> {
    let Some((id, secret)) = ai_key_value(req.headers()).and_then(|v| parse_key(v, AI_KEY_PREFIX)) else {
        return Err(ApiError::UNAUTHORIZED);
    };
    let Some((name, stored)) = db::ai_key_hash(&st.db, id).await? else {
        return Err(ApiError::UNAUTHORIZED);
    };
    if !bool::from(sha256(secret.as_bytes())[..].ct_eq(&stored[..])) {
        return Err(ApiError::UNAUTHORIZED);
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return Err(ApiError::METHOD_NOT_ALLOWED);
    }
    let now = crate::now();
    if st.recent.due(Noted::AiKey(id), KEY_TOUCH_SECS, now)
        && let Err(e) = db::touch_ai_key(&st.db, id, now).await
    {
        tracing::warn!(error = %e, "recording AI key use failed");
    }
    req.extensions_mut().insert(Principal::Ai { id, name });
    Ok(next.run(req).await)
}

fn valid_proxy_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= PROXY_USER_MAX
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b'+'))
}

async fn proxy_principal(st: &AppState, value: &HeaderValue, peer: Option<IpAddr>) -> Result<Principal, ApiError> {
    let trusted = peer.is_some_and(|ip| st.cfg.is_trusted_proxy(ip));
    if !trusted {
        let ip = peer.map(|ip| ip.to_string()).unwrap_or_default();
        tracing::warn!(peer = %ip, "proxy user header from an untrusted peer");
        // Anyone who reaches the port can send the header: one audit row per peer and period, so
        // they can't grow the audit log (kept forever by default) or queue up writes.
        let now = crate::now();
        let peer_key = peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        if st.recent.due(Noted::ProxyReject(peer_key), PROXY_REJECT_AUDIT_SECS, now) {
            db::audit(&st.db, now, "anonymous", "proxy_header_rejected", None, serde_json::json!({ "ip": ip })).await?;
        }
        return Err(ApiError::UNAUTHORIZED);
    }
    match value.to_str() {
        Ok(name) if valid_proxy_user(name) => Ok(Principal::Proxy { username: name.to_owned() }),
        _ => Err(ApiError::UNAUTHORIZED),
    }
}

/// The session token from the `Cookie` header(s), if well-formed.
pub fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value)
        .filter(|value| is_lower_hex(value, 64))
}

async fn session_principal(st: &AppState, token: &str) -> Result<Option<Principal>, ApiError> {
    let Some(session) = db::find_session(&st.db, &sha256(token.as_bytes())).await? else {
        return Ok(None);
    };
    let now = crate::now();
    if now >= session.expires_at || now - session.last_seen_at >= SESSION_IDLE_SECS {
        db::delete_session(&st.db, session.id).await?;
        return Ok(None);
    }
    // Best effort: a missed touch only lets the session go idle sooner, which
    // is no reason to fail the request, nor to hold it up while another writer
    // has the lock.
    if now - session.last_seen_at >= SESSION_TOUCH_SECS {
        let (db, id) = (st.db.clone(), session.id);
        tokio::spawn(
            async move {
                if let Err(e) = db::touch_session(&db, id, now).await {
                    tracing::warn!(error = %e, "recording session activity failed");
                }
            }
            .in_current_span(),
        );
    }
    Ok(Some(Principal::User { id: session.user_id, username: session.username, session_id: session.id }))
}

/// Runs in front of every `/api` route, public ones included (login CSRF).
/// State-changing requests must be JSON; unless they carry an API key, which a
/// browser can't attach cross-site, their `Origin` must be ours.
pub async fn csrf_guard(State(st): State<AppState>, req: Request, next: Next) -> Result<Response, ApiError> {
    // A webhook call carries its own credential and no cookie authority (arr-webhook.md §4).
    let hook = req
        .uri()
        .path()
        .strip_prefix(st.cfg.base_path.trim_end_matches('/'))
        .is_some_and(crate::http::routes::hooks::is_hook_path);
    if !hook && matches!(*req.method(), Method::POST | Method::PUT | Method::PATCH | Method::DELETE) {
        if !is_json(req.headers()) {
            return Err(ApiError::UNSUPPORTED_MEDIA_TYPE);
        }
        if !req.headers().contains_key(API_KEY_HEADER) && !origin_allowed(&st.cfg, &req) {
            // A reverse proxy that rewrites `Host` sends every sign-in here: log what was compared,
            // so the admin can see the fix. Neither value is secret.
            let expected = st.cfg.public_origin.as_deref().or_else(|| request_host(&req));
            tracing::warn!(
                origin = %loggable(req.headers().get(ORIGIN).and_then(|v| v.to_str().ok())),
                expected = %loggable(expected),
                "request origin rejected; behind a reverse proxy, set PREDATARR_PUBLIC_ORIGIN"
            );
            return Err(ApiError::CSRF);
        }
    }
    Ok(next.run(req).await)
}

/// The `Host` header, or the URI's authority (HTTP/2).
fn request_host(req: &Request) -> Option<&str> {
    req.headers().get(HOST).and_then(|v| v.to_str().ok()).or_else(|| req.uri().authority().map(|a| a.as_str()))
}

/// A request value for the log: at most 256 characters, `-` when absent.
fn loggable(value: Option<&str>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| v.chars().take(256).collect())
}

pub(crate) fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
}

fn origin_allowed(cfg: &Config, req: &Request) -> bool {
    let Some(origin) = req.headers().get(ORIGIN).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let origin = origin.to_ascii_lowercase();
    if let Some(expected) = &cfg.public_origin {
        return origin == *expected;
    }
    let Some(host) = request_host(req) else { return false };
    let authority = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
    authority.is_some_and(|a| a.eq_ignore_ascii_case(host))
}

pub const MAX_FAILURES: usize = 5;
pub const FAILURE_WINDOW_SECS: i64 = 15 * 60;
pub const LOCKOUT_SECS: i64 = 15 * 60;
const MAX_TRACKED: usize = 10_000;

/// Failed logins per (lower-cased username, IP). In memory: a restart clears it.
#[derive(Default)]
pub struct LoginThrottle {
    entries: Mutex<HashMap<(String, IpAddr), Attempts>>,
}

#[derive(Default)]
struct Attempts {
    failures: Vec<i64>,
    locked_until: i64,
}

impl Attempts {
    fn last_activity(&self) -> i64 {
        self.failures.last().copied().unwrap_or(0).max(self.locked_until)
    }
}

impl LoginThrottle {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, IpAddr), Attempts>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_locked(&self, username: &str, ip: IpAddr, now: i64) -> bool {
        self.lock().get(&(username.to_ascii_lowercase(), ip)).is_some_and(|a| a.locked_until > now)
    }

    /// Record a failure. Returns true if this failure starts a lockout.
    pub fn record_failure(&self, username: &str, ip: IpAddr, now: i64) -> bool {
        let mut map = self.lock();
        let key = (username.to_ascii_lowercase(), ip);
        if !map.contains_key(&key) && map.len() >= MAX_TRACKED {
            // Forget stale entries, then the least recently active unlocked one.
            map.retain(|_, a| a.locked_until > now || a.last_activity() > now - FAILURE_WINDOW_SECS);
            if map.len() >= MAX_TRACKED {
                let oldest = map
                    .iter()
                    .filter(|(_, a)| a.locked_until <= now)
                    .min_by_key(|(_, a)| a.last_activity())
                    .map(|(k, _)| k.clone());
                match oldest {
                    Some(k) => {
                        map.remove(&k);
                    }
                    // Every slot is a live lockout; this needs ~50 000 failed
                    // argon2 checks in 15 min, so stop tracking rather than grow.
                    None => return false,
                }
            }
        }
        let attempts = map.entry(key).or_default();
        attempts.failures.retain(|&t| now - t < FAILURE_WINDOW_SECS);
        attempts.failures.push(now);
        if attempts.failures.len() >= MAX_FAILURES {
            attempts.failures.clear();
            attempts.locked_until = now + LOCKOUT_SECS;
            return true;
        }
        false
    }

    pub fn clear(&self, username: &str, ip: IpAddr) {
        self.lock().remove(&(username.to_ascii_lowercase(), ip));
    }

    /// How many (name, IP) pairs have failures or a lockout on record.
    pub fn tracked(&self) -> usize {
        self.lock().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_format() {
        let secret = "a".repeat(64);
        assert_eq!(parse_api_key(&format_api_key(7, &secret)), Some((7, secret.as_str())));
        for bad in [
            format!("pdt_0_{secret}"),
            format!("pdt_-1_{secret}"),
            format!("pdt__{secret}"),
            format!("pdt_7_{}", "A".repeat(64)),
            format!("pdt_7_{}", "a".repeat(63)),
            format!("xyz_7_{secret}"),
            format!("pdt_99999999999999999999_{secret}"),
            "pdt_7".to_string(),
        ] {
            assert_eq!(parse_api_key(&bad), None, "{bad}");
        }
    }

    #[test]
    fn session_cookie_parsing() {
        let token = "0123456789abcdef".repeat(4);
        let mut h = HeaderMap::new();
        h.insert(COOKIE, format!("a=b; {SESSION_COOKIE}={token}; c=d").parse().unwrap());
        assert_eq!(session_token(&h), Some(token.as_str()));
        h.insert(COOKIE, format!("{SESSION_COOKIE}=nothex").parse().unwrap());
        assert_eq!(session_token(&h), None);
    }

    #[test]
    fn throttle_locks_after_five_failures_and_expires() {
        let t = LoginThrottle::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for i in 0..4 {
            assert!(!t.record_failure("Admin", ip, 1000 + i));
        }
        assert!(!t.is_locked("admin", ip, 1004));
        assert!(t.record_failure("admin", ip, 1004));
        assert!(t.is_locked("ADMIN", ip, 1005));
        assert!(!t.is_locked("admin", "10.0.0.2".parse().unwrap(), 1005));
        assert!(!t.is_locked("other", ip, 1005));
        assert!(!t.is_locked("admin", ip, 1004 + LOCKOUT_SECS));
    }

    #[test]
    fn throttle_window_slides() {
        let t = LoginThrottle::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for i in 0..4 {
            t.record_failure("u", ip, i * FAILURE_WINDOW_SECS);
        }
        assert!(!t.is_locked("u", ip, 4 * FAILURE_WINDOW_SECS));
    }

    #[test]
    fn throttle_memory_is_bounded() {
        let t = LoginThrottle::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for i in 0..(MAX_TRACKED + 50) {
            t.record_failure(&format!("u{i}"), ip, 100);
        }
        assert!(t.lock().len() <= MAX_TRACKED);
    }
}
