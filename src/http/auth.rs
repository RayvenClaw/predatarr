//! Authentication, CSRF and login throttling (SPEC §8.1).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;

use axum::extract::{ConnectInfo, FromRequestParts, MatchedPath, Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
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
const PROXY_USER_MAX: usize = crate::users::USERNAME_MAX;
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
    /// A failed login for a name that doesn't exist, per address.
    LoginUnknown(IpAddr),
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

/// Who made the request. Everyone is an admin but a user (or the proxy user of the same name) whose
/// role is `viewer`, whom [`super::viewer`] holds to watching.
#[derive(Debug, Clone)]
pub enum Principal {
    User {
        id: i64,
        username: String,
        session_id: i64,
        viewer: bool,
    },
    ApiKey {
        id: i64,
        name: String,
        /// A `read` key: refused every method but GET and HEAD.
        read_only: bool,
    },
    Proxy {
        username: String,
        viewer: bool,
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
            Self::Proxy { username, .. } => format!("proxy:{username}"),
            Self::Ai { id, .. } => format!("ai_key:{id}"),
        }
    }

    pub fn is_viewer(&self) -> bool {
        matches!(self, Self::User { viewer: true, .. } | Self::Proxy { viewer: true, .. })
    }

    /// Refuses a `read` key on a GET that hands out more than a read (the whole database).
    pub fn deny_read_only(&self) -> Result<(), ApiError> {
        match self {
            Self::ApiKey { read_only: true, .. } => Err(ApiError::READ_ONLY_KEY),
            _ => Ok(()),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Principal {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Principal>().cloned().ok_or(ApiError::UNAUTHORIZED)
    }
}

/// The client's address: the TCP peer, or behind a trusted proxy the one that proxy names. Login
/// throttles and the audit log key on it, so without this every visitor of a proxied install
/// would share one bucket and one failed-login lockout.
pub struct PeerIp(pub IpAddr);

impl FromRequestParts<AppState> for PeerIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let peer = peer_ip(&parts.extensions).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        Ok(Self(client_ip(peer, &parts.headers, |ip| st.cfg.is_trusted_proxy(ip))))
    }
}

/// The nearest address in `X-Forwarded-For` that is not itself a trusted proxy, read from the
/// right: a client writes whatever it likes on the left, only what trusted proxies appended counts.
/// Without a trusted peer the header means nothing; if it holds junk, the last good address stands.
fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: impl Fn(IpAddr) -> bool) -> IpAddr {
    let mut client = peer;
    if !trusted(peer) {
        return client;
    }
    let values: Vec<_> = headers.get_all("x-forwarded-for").iter().collect();
    let hops = values.iter().rev().flat_map(|v| v.to_str().unwrap_or_default().rsplit(','));
    for hop in hops.take(MAX_FORWARDED_HOPS) {
        let Ok(ip) = hop.trim().parse::<IpAddr>() else { break };
        client = canonical_ip(ip);
        if !trusted(client) {
            break;
        }
    }
    client
}

/// `X-Forwarded-For` entries looked at: more proxies than this in a row is not a real setup.
const MAX_FORWARDED_HOPS: usize = 16;

fn peer_ip(ext: &Extensions) -> Option<IpAddr> {
    ext.get::<ConnectInfo<SocketAddr>>().map(|c| canonical_ip(c.0.ip()))
}

/// Wraps every non-public route: no principal, no response.
pub async fn require_auth(State(st): State<AppState>, mut req: Request, next: Next) -> Result<Response, ApiError> {
    if st.cfg.auth_mode == AuthMode::Local && !st.setup_done().await? {
        return Err(ApiError::SETUP_REQUIRED);
    }
    let principal = authenticate(&st, req.headers(), peer_ip(req.extensions())).await?;
    if matches!(principal, Principal::ApiKey { read_only: true, .. })
        && !matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD)
    {
        return Err(ApiError::READ_ONLY_KEY);
    }
    if principal.is_viewer() {
        // By the route that matched, not the address as sent: no spelling of a path slips past.
        let template = req.extensions().get::<MatchedPath>().map_or("", |m| m.as_str());
        let base = st.cfg.base_path.trim_end_matches('/');
        if !super::viewer::may(req.method(), template.strip_prefix(base).unwrap_or(template)) {
            return Err(ApiError::VIEWER_ROLE);
        }
    }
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

/// The id, name and whether it is read-only, of the API key in `value`, if it is well-formed,
/// matches a stored one and has not expired.
async fn verify_api_key(st: &AppState, value: &HeaderValue) -> Result<Option<(i64, String, bool)>, sqlx::Error> {
    let Some((id, secret)) = value.to_str().ok().and_then(parse_api_key) else {
        return Ok(None);
    };
    let Some((name, stored, expires_at, scope)) = db::api_key_hash(&st.db, id).await? else {
        return Ok(None);
    };
    // Checked after the secret, so an expired key and a wrong one answer alike.
    let live =
        crate::hash::ct_eq(&sha256(secret.as_bytes()), &stored[..]) && expires_at.is_none_or(|at| at > crate::now());
    Ok(live.then_some((id, name, scope == "read")))
}

async fn api_key_principal(st: &AppState, value: &HeaderValue) -> Result<Principal, ApiError> {
    let Some((id, name, read_only)) = verify_api_key(st, value).await? else {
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
    Ok(Principal::ApiKey { id, name, read_only })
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
            Some(value) => verify_api_key(st, value).await?.is_some_and(|(key, ..)| key == *id),
            None => false,
        },
        // The trusted proxy vouches for every request; there is nothing stored to re-check.
        Principal::Proxy { .. } => true,
        // No event stream is open to AI keys.
        Principal::Ai { .. } => false,
    })
}

/// Whether whoever is behind `actor` (a [`Principal::actor`]) may still use predatarr: for a credential
/// that outlives a request and names nobody, such as a cast link. The proxy alone knows its users.
pub(crate) async fn actor_stands(st: &AppState, actor: &str) -> Result<bool, sqlx::Error> {
    Ok(match actor.split_once(':') {
        Some(("user", name)) => db::find_user(&st.db, name).await?.is_some(),
        Some(("api_key", id)) => match id.parse() {
            Ok(id) => db::api_key_hash(&st.db, id)
                .await?
                .is_some_and(|(_, _, expires_at, _)| expires_at.is_none_or(|at| at > crate::now())),
            Err(_) => false,
        },
        Some(("proxy", _)) => true,
        _ => false,
    })
}

/// How long an event stream of a proxy-authenticated user runs. Each request is vouched for by the
/// proxy, so only a new one notices a signed-out user; the GUI reconnects by itself.
const PROXY_STREAM_MAX: Duration = Duration::from_secs(15 * 60);

/// Whether a stream must end so its next request goes past the proxy again.
pub(crate) fn stream_outlived(principal: &Principal, age: Duration) -> bool {
    matches!(principal, Principal::Proxy { .. }) && age >= PROXY_STREAM_MAX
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
    if !crate::hash::ct_eq(&sha256(secret.as_bytes()), &stored[..]) {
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
        let peer_key = throttle_bucket(peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        if st.recent.due(Noted::ProxyReject(peer_key), PROXY_REJECT_AUDIT_SECS, now) {
            db::audit(&st.db, now, "anonymous", "proxy_header_rejected", None, serde_json::json!({ "ip": ip })).await?;
        }
        return Err(ApiError::UNAUTHORIZED);
    }
    match value.to_str() {
        Ok(name) if valid_proxy_user(name) => {
            let viewer = db::is_viewer(&st.db, name).await?;
            Ok(Principal::Proxy { username: name.to_owned(), viewer })
        }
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
    Ok(Some(Principal::User {
        id: session.user_id,
        username: session.username,
        session_id: session.id,
        viewer: session.viewer,
    }))
}

/// Runs in front of every `/api` route, public ones included (login CSRF).
/// State-changing requests must be JSON; unless they carry an API key, which a
/// browser can't attach cross-site, their `Origin` must be ours.
pub async fn csrf_guard(State(st): State<AppState>, req: Request, next: Next) -> Result<Response, ApiError> {
    // A webhook call carries its own credential and no cookie authority (arr-webhook.md §4). This
    // guard runs inside the router nested at the base path, which has already stripped it.
    let hook = crate::http::routes::hooks::is_hook_path(req.uri().path());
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
/// Failed logins one address may make across all usernames in a window, so a single client can't
/// fill the table with lockouts of made-up names.
pub const MAX_ADDRESS_FAILURES: usize = 30;
pub const FAILURE_WINDOW_SECS: i64 = 15 * 60;
pub const LOCKOUT_SECS: i64 = 15 * 60;
const MAX_TRACKED: usize = 10_000;
/// The username of an address's entry across all names: not a valid username (`users.rs`).
const ANY_USER: &str = "*";

/// The address a throttle entry is kept under. An IPv6 client usually holds a whole /64, so each
/// of its addresses counts as the same one.
pub(crate) fn throttle_bucket(ip: IpAddr) -> IpAddr {
    match canonical_ip(ip) {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

type Key = (String, IpAddr);

/// Failed logins per (lower-cased username, address) and per address. In memory: a restart clears
/// it.
#[derive(Default)]
pub struct LoginThrottle {
    entries: Mutex<HashMap<Key, Attempts>>,
}

#[derive(Default)]
struct Attempts {
    failures: Vec<i64>,
    locked_until: i64,
    /// Checks under way (see [`LoginThrottle::begin`]).
    pending: usize,
}

impl Attempts {
    fn last_activity(&self) -> i64 {
        self.failures.last().copied().unwrap_or(0).max(self.locked_until)
    }

    fn fail(&mut self, now: i64, limit: usize) -> bool {
        self.failures.retain(|&t| now - t < FAILURE_WINDOW_SECS);
        self.failures.push(now);
        if self.failures.len() >= limit {
            self.failures.clear();
            self.locked_until = now + LOCKOUT_SECS;
            return true;
        }
        false
    }
}

fn key(username: &str, ip: IpAddr) -> Key {
    (username.to_ascii_lowercase(), throttle_bucket(ip))
}

/// Room for `key` in `map`: forget stale entries, then the least recently active idle one. False
/// when every slot is a live lockout or a check under way.
fn make_room(map: &mut HashMap<Key, Attempts>, key: &Key, now: i64) -> bool {
    if map.contains_key(key) || map.len() < MAX_TRACKED {
        return true;
    }
    map.retain(|_, a| a.pending > 0 || a.locked_until > now || a.last_activity() > now - FAILURE_WINDOW_SECS);
    if map.len() < MAX_TRACKED {
        return true;
    }
    let oldest = map
        .iter()
        .filter(|(_, a)| a.locked_until <= now && a.pending == 0)
        .min_by_key(|(_, a)| a.last_activity())
        .map(|(k, _)| k.clone());
    oldest.is_some_and(|k| map.remove(&k).is_some())
}

impl LoginThrottle {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Attempts>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_locked(&self, username: &str, ip: IpAddr, now: i64) -> bool {
        self.lock().get(&key(username, ip)).is_some_and(|a| a.locked_until > now)
    }

    /// Record a failure. Returns true if this failure starts a lockout.
    pub fn record_failure(&self, username: &str, ip: IpAddr, now: i64) -> bool {
        let mut map = self.lock();
        let key = key(username, ip);
        // Every slot is a live lockout: this needs ~50 000 failures in 15 min, so stop tracking
        // rather than grow. The keys this guards are random 256-bit secrets.
        if !make_room(&mut map, &key, now) {
            return false;
        }
        map.entry(key).or_default().fail(now, MAX_FAILURES)
    }

    pub fn clear(&self, username: &str, ip: IpAddr) {
        self.lock().remove(&key(username, ip));
    }

    /// Reserve a password check for `username` from `ip`, or `None` if it must be refused: the
    /// name or the address is locked, or as many checks are already under way as would lock it
    /// once they fail, or the table is full. Checks under way count against the limit, so
    /// parallel guesses can't all pass before the first failure is recorded. Fails closed.
    pub fn begin(self: &std::sync::Arc<Self>, username: &str, ip: IpAddr, now: i64) -> Option<Attempt> {
        let keys = [key(username, ip), key(ANY_USER, ip)];
        let limits = [MAX_FAILURES, MAX_ADDRESS_FAILURES];
        let mut map = self.lock();
        for (k, limit) in keys.iter().zip(limits) {
            if !make_room(&mut map, k, now) {
                return None;
            }
            let a = map.entry(k.clone()).or_default();
            a.failures.retain(|&t| now - t < FAILURE_WINDOW_SECS);
            if a.locked_until > now || a.failures.len() + a.pending >= limit {
                return None;
            }
        }
        for k in &keys {
            map.entry(k.clone()).or_default().pending += 1;
        }
        drop(map);
        Some(Attempt { throttle: self.clone(), keys: Some(keys) })
    }

    fn settle(&self, keys: &[Key; 2], outcome: Outcome) -> bool {
        let mut map = self.lock();
        let mut locked = false;
        for (k, limit) in keys.iter().zip([MAX_FAILURES, MAX_ADDRESS_FAILURES]) {
            let Some(a) = map.get_mut(k) else { continue };
            a.pending = a.pending.saturating_sub(1);
            if let Outcome::Failed(now) = outcome {
                locked |= a.fail(now, limit);
            }
        }
        if outcome == Outcome::Passed {
            map.remove(&keys[0]);
        }
        locked
    }

    /// How many (name, IP) pairs have failures or a lockout on record.
    pub fn tracked(&self) -> usize {
        self.lock().len()
    }
}

/// A password check reserved by [`LoginThrottle::begin`]. Dropped unsettled (the request timed
/// out), it is released without counting as a failure.
pub struct Attempt {
    throttle: std::sync::Arc<LoginThrottle>,
    keys: Option<[Key; 2]>,
}

impl Attempt {
    /// The check failed. Returns true if this failure starts a lockout.
    pub fn failed(mut self, now: i64) -> bool {
        self.keys.take().is_some_and(|keys| self.throttle.settle(&keys, Outcome::Failed(now)))
    }

    /// The check passed: the name's failures from this address are forgotten.
    pub fn succeeded(mut self) {
        if let Some(keys) = self.keys.take() {
            self.throttle.settle(&keys, Outcome::Passed);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Failed(i64),
    Passed,
    /// Neither: the reservation is released and nothing else changes.
    Abandoned,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if let Some(keys) = self.keys.take() {
            self.throttle.settle(&keys, Outcome::Abandoned);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_is_the_nearest_address_no_trusted_proxy_vouches_past() {
        let proxy: IpAddr = "10.0.0.1".parse().unwrap();
        let trusted = |ip: IpAddr| ip.to_string().starts_with("10.");
        let ip = |headers: &[&str], peer| {
            let mut h = HeaderMap::new();
            for v in headers {
                h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
            }
            client_ip(peer, &h, trusted).to_string()
        };
        assert_eq!(ip(&["203.0.113.9"], proxy), "203.0.113.9");
        assert_eq!(ip(&["1.1.1.1, 203.0.113.9"], proxy), "203.0.113.9", "the left is the client's to write");
        assert_eq!(ip(&["203.0.113.9, 10.0.0.2"], proxy), "203.0.113.9", "a second proxy is skipped");
        assert_eq!(ip(&["1.1.1.1", "203.0.113.9"], proxy), "203.0.113.9", "several headers read as one list");
        assert_eq!(ip(&["::ffff:203.0.113.9"], proxy), "203.0.113.9");
        assert_eq!(ip(&[], proxy), "10.0.0.1", "no header: the proxy itself");
        assert_eq!(ip(&["junk"], proxy), "10.0.0.1");
        assert_eq!(ip(&["1.1.1.1, junk, 10.0.0.2"], proxy), "10.0.0.2", "nothing past junk counts");
        // Anyone else cannot choose their own address.
        assert_eq!(ip(&["203.0.113.9"], "192.0.2.7".parse().unwrap()), "192.0.2.7");
    }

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
    fn checks_under_way_count_against_the_limit() {
        let t = std::sync::Arc::new(LoginThrottle::default());
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let held: Vec<_> = (0..MAX_FAILURES).map(|_| t.begin("admin", ip, 100).expect("free")).collect();
        assert!(t.begin("Admin", ip, 100).is_none(), "a sixth parallel guess is refused");
        assert!(t.begin("other", ip, 100).is_some(), "another name is not");
        for a in held {
            a.failed(100);
        }
        assert!(t.is_locked("admin", ip, 101));
    }

    #[test]
    fn an_abandoned_check_frees_its_slot_and_a_pass_forgets_failures() {
        let t = std::sync::Arc::new(LoginThrottle::default());
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for _ in 0..MAX_FAILURES - 1 {
            t.begin("u", ip, 100).unwrap().failed(100);
        }
        drop(t.begin("u", ip, 100).unwrap());
        let last = t.begin("u", ip, 100).expect("the dropped check released its slot");
        last.succeeded();
        for _ in 0..MAX_FAILURES - 1 {
            t.begin("u", ip, 100).unwrap().failed(100);
        }
        assert!(!t.is_locked("u", ip, 100), "the pass cleared the earlier failures");
    }

    #[test]
    fn one_address_cannot_try_unlimited_names() {
        let t = std::sync::Arc::new(LoginThrottle::default());
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for i in 0..MAX_ADDRESS_FAILURES {
            t.begin(&format!("u{i}"), ip, 100).expect("under the address limit").failed(100);
        }
        assert!(t.begin("admin", ip, 100).is_none());
        assert!(t.begin("admin", "10.0.0.2".parse().unwrap(), 100).is_some());
        assert!(t.begin("admin", ip, 100 + LOCKOUT_SECS).is_some(), "the address lockout ends");
    }

    #[test]
    fn an_ipv6_slash_64_is_one_address() {
        let t = std::sync::Arc::new(LoginThrottle::default());
        for i in 0..MAX_FAILURES {
            let ip: IpAddr = format!("2001:db8:1:2::{:x}", i + 1).parse().unwrap();
            t.begin("admin", ip, 100).unwrap().failed(100);
        }
        assert!(t.begin("admin", "2001:db8:1:2:ffff::9".parse().unwrap(), 100).is_none());
        assert!(t.begin("admin", "2001:db8:1:3::1".parse().unwrap(), 100).is_some());
        assert_eq!(throttle_bucket("::ffff:10.0.0.1".parse().unwrap()), "10.0.0.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn a_full_table_refuses_new_checks() {
        let t = std::sync::Arc::new(LoginThrottle::default());
        let mut held = Vec::new();
        // Checks under way can't be evicted; fill the table with them.
        for i in 0..MAX_TRACKED / 2 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i as u32));
            held.push(t.begin("x", ip, 100).unwrap());
        }
        assert!(t.begin("admin", "192.0.2.1".parse().unwrap(), 100).is_none(), "fails closed");
        drop(held);
        assert!(t.begin("admin", "192.0.2.1".parse().unwrap(), 100).is_some());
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

#[cfg(test)]
mod stream_age {
    use super::*;

    #[test]
    fn only_a_proxy_user_stream_has_to_come_back_past_the_proxy() {
        let proxy = Principal::Proxy { username: "a".into(), viewer: false };
        let user = Principal::User { id: 1, username: "a".into(), session_id: 1, viewer: false };
        assert!(!stream_outlived(&proxy, PROXY_STREAM_MAX - Duration::from_secs(1)));
        assert!(stream_outlived(&proxy, PROXY_STREAM_MAX));
        assert!(!stream_outlived(&user, PROXY_STREAM_MAX * 100));
    }
}
