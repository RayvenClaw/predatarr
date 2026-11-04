//! Sending a release on (docs/specs/nzb-library.md, "Sending a release on"): download clients
//! (SABnzbd, NZBGet) and the push to Sonarr and Radarr. Opt-in: nothing here runs until the user sets up
//! a client or switches the push on for an instance. A client's key is accepted on write and never
//! returned; every principal is an admin in v1, so a valid session or API key is the whole check.
//! Names of releases, folders and clients stay out of logs and the audit log.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::HOST;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use url::Url;
use utoipa::ToSchema;

use super::nzb_library::{name_from_title, open};
use super::stream::fetch_nzb;
use super::torznab::served;
use super::valid_id;
use crate::db::auth::audit;
use crate::db::download_client::{self as db, ClientRow, NewClient, secret_aad};
use crate::db::nzb_library::{self as lib, Inserted, NewEntry};
use crate::db::proxies;
use crate::http::auth::{PeerIp, Principal};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::proxy::Endpoint;
use crate::sendto::{self, Kind, Target};
use crate::stream::source::{self, NzbSource};
use crate::usenet::nzb::{self, Password};

const MAX_CLIENTS: usize = 5;
const NAME_MAX: usize = 64;
const LOGIN_MAX: usize = 256;
/// How long the link the *arr fetches the NZB from works: past the longest delay profile, as the
/// *arr's own links do, because a delayed release is fetched when the delay ends.
const LINK_TTL: i64 = 8 * 24 * 3600;
const THROTTLE: &str = "nzb-push";

#[derive(Serialize, ToSchema)]
pub struct DownloadClientOut {
    pub id: i64,
    pub name: String,
    /// `sabnzbd` or `nzbget`.
    pub kind: String,
    pub base_url: String,
    pub allow_http: bool,
    /// NZBGet's user name.
    pub username: Option<String>,
    pub category: Option<String>,
    pub enabled: bool,
    pub proxy_id: Option<i64>,
    pub last_sent_at: Option<i64>,
    /// The last send's failure code, until one goes through.
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<ClientRow> for DownloadClientOut {
    fn from(r: ClientRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            kind: r.kind,
            base_url: r.base_url,
            allow_http: r.allow_http,
            username: r.username,
            category: r.category,
            enabled: r.enabled,
            proxy_id: r.proxy_id,
            last_sent_at: r.last_sent_at,
            last_error: r.last_error,
            last_error_at: r.last_error_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadClientKind {
    Sabnzbd,
    Nzbget,
}

impl DownloadClientKind {
    fn kind(self) -> Kind {
        match self {
            Self::Sabnzbd => Kind::Sabnzbd,
            Self::Nzbget => Kind::Nzbget,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DownloadClientIn {
    pub name: String,
    pub kind: DownloadClientKind,
    /// The client's address, without `/api`: `https://sab.lan:8090/sabnzbd`.
    pub base_url: String,
    /// Allow an `http://` address (a client on your own network). Off: https only.
    #[serde(default)]
    pub allow_http: bool,
    /// NZBGet's user name (SABnzbd has none).
    pub username: Option<String>,
    /// The category the downloads land in; empty for the client's default.
    pub category: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// A saved proxy to send through. If it cannot be used, nothing is sent.
    pub proxy_id: Option<i64>,
    /// Write-only: SABnzbd's API key, or NZBGet's password. Required for a new client and whenever the
    /// address, user name, kind or proxy changes; omit to keep the stored one.
    pub secret: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, ToSchema)]
pub struct SendTestResult {
    pub ok: bool,
    pub code: Option<String>,
    /// What happened, in words that are safe to show.
    pub message: String,
}

fn bad(message: &'static str) -> ApiError {
    ApiError::invalid(message)
}

fn printable(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

struct Checked {
    name: String,
    base_url: String,
    username: Option<String>,
    category: Option<String>,
}

fn check(req: &DownloadClientIn) -> Result<Checked, ApiError> {
    let name = req.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(bad("The name must be 1–64 characters without control characters."));
    }
    let url = crate::arr::validate_base_url(&req.base_url, req.allow_http).map_err(bad)?;
    let username = req.username.as_deref().map(str::trim).filter(|u| !u.is_empty());
    if let Some(u) = username
        && (u.len() > 128 || !printable(u) || u.contains(':'))
    {
        return Err(bad("The user name is up to 128 plain characters and has no colon."));
    }
    if req.kind == DownloadClientKind::Sabnzbd && username.is_some() {
        return Err(bad("SABnzbd logs in with an API key only."));
    }
    let category = req.category.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if category.is_some_and(|c| !sendto::valid_category(c)) {
        return Err(bad("A category is up to 64 letters, digits, spaces and _ - . ( )."));
    }
    Ok(Checked {
        name,
        base_url: url.to_string(),
        username: username.map(str::to_owned),
        category: category.map(str::to_owned),
    })
}

fn checked_secret(kind: DownloadClientKind, secret: &str) -> Result<(), ApiError> {
    if secret.len() > LOGIN_MAX || !printable(secret) {
        return Err(bad("The key or password is up to 256 plain characters."));
    }
    // NZBGet may run without a password; SABnzbd cannot be reached without its key.
    if secret.is_empty() && kind == DownloadClientKind::Sabnzbd {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "api_key_required",
            "Enter SABnzbd's API key (Config, General).",
        ));
    }
    Ok(())
}

async fn checked_proxy(st: &AppState, id: Option<i64>) -> Result<Option<i64>, ApiError> {
    match id {
        None => Ok(None),
        Some(id) => {
            proxies::get(&st.db, valid_id(id).map_err(|_| bad("That proxy does not exist."))?)
                .await?
                .ok_or_else(|| bad("That proxy does not exist."))?;
            Ok(Some(id))
        }
    }
}

async fn load(st: &AppState, id: i64) -> Result<ClientRow, ApiError> {
    db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "Another download client has that name.")
}

/// Every download client.
#[utoipa::path(get, path = "/api/v1/download-clients", tag = "download-clients", responses((status = 200, body = Vec<DownloadClientOut>)))]
pub async fn list_download_clients(
    State(st): State<AppState>,
    _: Principal,
) -> Result<Json<Vec<DownloadClientOut>>, ApiError> {
    Ok(Json(db::list(&st.db).await?.into_iter().map(Into::into).collect()))
}

/// Adds a download client.
#[utoipa::path(
    post, path = "/api/v1/download-clients", tag = "download-clients", request_body = DownloadClientIn,
    responses((status = 201, body = DownloadClientOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_download_client(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(body): ApiJson<DownloadClientIn>,
) -> Result<(StatusCode, Json<DownloadClientOut>), ApiError> {
    let c = check(&body)?;
    let proxy_id = checked_proxy(&st, body.proxy_id).await?;
    let secret = body.secret.as_deref().ok_or_else(|| {
        ApiError::new(StatusCode::BAD_REQUEST, "api_key_required", "Enter the client's API key or password.")
    })?;
    checked_secret(body.kind, secret)?;
    if db::list(&st.db).await?.len() >= MAX_CLIENTS {
        return Err(bad("At most 5 download clients can be set up."));
    }
    if db::name_taken(&st.db, &c.name, None).await? {
        return Err(name_taken());
    }
    let new = NewClient {
        name: &c.name,
        kind: body.kind.kind().as_str(),
        base_url: &c.base_url,
        allow_http: body.allow_http,
        username: c.username.as_deref(),
        category: c.category.as_deref(),
        enabled: body.enabled,
        proxy_id,
    };
    let now = crate::now();
    let id = db::insert(&st.db, &new, |id| st.key.encrypt(secret.as_bytes(), &secret_aad(id)), now).await?;
    audit(
        &st.db,
        now,
        &principal.actor(),
        "download_client_created",
        Some(&format!("download_client:{id}")),
        json!({}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(load(&st, id).await?.into())))
}

/// Changes a download client. The stored key stays unless a new one is given, and a new one is
/// required when the address, user name or proxy changes: a stored key never goes to a new place.
#[utoipa::path(
    put, path = "/api/v1/download-clients/{id}", tag = "download-clients", params(("id" = i64, Path)), request_body = DownloadClientIn,
    responses((status = 200, body = DownloadClientOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_download_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<DownloadClientIn>,
) -> Result<Json<DownloadClientOut>, ApiError> {
    let row = load(&st, id).await?;
    let c = check(&body)?;
    let proxy_id = checked_proxy(&st, body.proxy_id).await?;
    if body.kind.kind().as_str() != row.kind {
        return Err(bad("A download client keeps its kind. Add a new one instead."));
    }
    let moved = c.base_url != row.base_url
        || c.username != row.username
        || proxy_id != row.proxy_id
        || (body.allow_http && !row.allow_http);
    if moved && body.secret.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "api_key_required",
            "Enter the key or password again: it is needed when the address, user name or proxy changes.",
        ));
    }
    if let Some(s) = body.secret.as_deref() {
        checked_secret(body.kind, s)?;
    }
    if db::name_taken(&st.db, &c.name, Some(row.id)).await? {
        return Err(name_taken());
    }
    let new = NewClient {
        name: &c.name,
        kind: &row.kind,
        base_url: &c.base_url,
        allow_http: body.allow_http,
        username: c.username.as_deref(),
        category: c.category.as_deref(),
        enabled: body.enabled,
        proxy_id,
    };
    let sealed = body.secret.as_deref().map(|s| st.key.encrypt(s.as_bytes(), &secret_aad(row.id)));
    let now = crate::now();
    if !db::update(&st.db, row.id, &new, sealed.as_deref(), now).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "download_client_updated",
        Some(&format!("download_client:{}", row.id)),
        json!({ "secret_changed": sealed.is_some() }),
    )
    .await?;
    Ok(Json(load(&st, row.id).await?.into()))
}

#[utoipa::path(
    delete, path = "/api/v1/download-clients/{id}", tag = "download-clients", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_download_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !db::delete(&st.db, row.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "download_client_deleted",
        Some(&format!("download_client:{}", row.id)),
        json!({}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The client opened: its settings, key and proxy.
fn opened(st: &AppState, row: &ClientRow) -> Result<(Target, Option<Endpoint>), &'static str> {
    let kind = Kind::parse(&row.kind).ok_or("unreadable")?;
    let plain = st.key.decrypt(&row.secret_enc, &secret_aad(row.id)).map_err(|_| "unreadable")?;
    let secret = String::from_utf8(plain.to_vec()).map_err(|_| "unreadable")?;
    let base = crate::arr::validate_base_url(&row.base_url, row.allow_http).map_err(|_| "unreadable")?;
    let proxy = match row.proxy_id {
        None => None,
        Some(id) => Some(
            row.proxy_url_enc
                .as_deref()
                .and_then(|enc| crate::proxy::open(&st.key, id, enc))
                .ok_or("proxy_unusable")?,
        ),
    };
    let target =
        Target { kind, base, secret: secret.into(), username: row.username.clone(), category: row.category.clone() };
    Ok((target, proxy))
}

fn http_for(st: &AppState, proxy: Option<&Endpoint>) -> Result<reqwest::Client, &'static str> {
    match proxy {
        None => Ok(st.http.reqwest().clone()),
        Some(p) => st.http.through(p.url()).map(|c| c.reqwest().clone()).map_err(|_| "proxy_unusable"),
    }
}

/// Asks the client for its version and tries the login, without adding anything.
#[utoipa::path(
    post, path = "/api/v1/download-clients/{id}/test", tag = "download-clients", params(("id" = i64, Path)),
    responses((status = 200, body = SendTestResult), (status = 404, body = ErrorBody)),
)]
pub async fn test_download_client(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<SendTestResult>, ApiError> {
    let row = load(&st, id).await?;
    let result = async {
        let (target, proxy) = opened(&st, &row)?;
        sendto::probe(&http_for(&st, proxy.as_ref())?, &target).await
    }
    .await;
    Ok(Json(match result {
        Ok(version) => SendTestResult { ok: true, code: None, message: format!("Connected. Version {version}.") },
        Err(code) => SendTestResult { ok: false, code: Some(code.into()), message: sendto::explain(code).into() },
    }))
}

// ---- what can be sent to ----------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct SendClient {
    pub id: i64,
    pub name: String,
    pub kind: String,
}

#[derive(Serialize, ToSchema)]
pub struct SendArr {
    pub id: i64,
    pub name: String,
    pub kind: String,
}

#[derive(Serialize, ToSchema)]
pub struct SendTargets {
    /// Enabled download clients.
    pub clients: Vec<SendClient>,
    /// Instances the push is switched on for.
    pub arrs: Vec<SendArr>,
    /// The address the *arr is told to fetch the NZB from, as worked out for this page: the configured
    /// public origin, else the address the page was opened at.
    pub origin: Option<String>,
}

/// Where a release can be sent now. The GUI shows its Send buttons only when this is not empty.
#[utoipa::path(get, path = "/api/v1/send-targets", tag = "download-clients", responses((status = 200, body = SendTargets)))]
pub async fn send_targets(
    State(st): State<AppState>,
    _: Principal,
    headers: HeaderMap,
) -> Result<Json<SendTargets>, ApiError> {
    let clients = db::list(&st.db)
        .await?
        .into_iter()
        .filter(|c| c.enabled)
        .map(|c| SendClient { id: c.id, name: c.name, kind: c.kind })
        .collect();
    let arrs = crate::db::library::list_instances(&st.db)
        .await?
        .into_iter()
        .filter(|i| i.enabled && crate::settings::InstanceSettings::from_db(&i.settings_json).allow_release_push)
        .map(|i| SendArr { id: i.id, name: i.name, kind: i.kind })
        .collect();
    Ok(Json(SendTargets { clients, arrs, origin: origin_of(&st, &headers) }))
}

/// `scheme://host[:port]` + base path the *arr can fetch from: `PREDATARR_PUBLIC_ORIGIN`, else the
/// address this request used.
fn origin_of(st: &AppState, headers: &HeaderMap) -> Option<String> {
    let base = st.cfg.base_path.trim_end_matches('/');
    if let Some(o) = &st.cfg.public_origin {
        return Some(format!("{o}{base}"));
    }
    let host = headers.get(HOST)?.to_str().ok()?;
    let scheme = if st.cfg.tls.enabled() { "https" } else { "http" };
    let url = Url::parse(&format!("{scheme}://{host}")).ok()?;
    (url.path() == "/" && url.query().is_none() && url.username().is_empty())
        .then(|| format!("{scheme}://{host}{base}"))
}

/// An address someone typed for the *arr to fetch from: http(s), a host, no login, no query, link-local
/// literals refused (the *arr is told to call it).
fn checked_origin(raw: &str) -> Result<String, ApiError> {
    let url = crate::arr::validate_base_url(raw, true)
        .map_err(|_| bad("The address for the *arr to reach predatarr at is not valid."))?;
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

// ---- sending ------------------------------------------------------------------------------------

#[derive(Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SendTarget {
    /// A download client set up under Settings.
    Client { id: i64 },
    /// Sonarr or Radarr, through its release push. The instance must have the push switched on.
    Arr {
        id: i64,
        /// The address the *arr fetches the NZB from; omit for the one `GET /send-targets` names.
        origin: Option<String>,
    },
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SendIn {
    pub target: SendTarget,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SendSearchIn {
    /// The release's indexer and token, as in `POST /stream`.
    pub indexer: i64,
    pub token: String,
    pub target: SendTarget,
}

#[derive(Serialize, ToSchema)]
pub struct SendResult {
    /// The client took the file, or the *arr answered (see `approved`).
    pub ok: bool,
    pub code: Option<String>,
    /// What happened, in words that are safe to show.
    pub message: String,
    /// The *arr's verdict, for a push: it approved the release and grabbed it.
    pub approved: Option<bool>,
    /// Why the *arr did not take it, in its own words.
    pub rejections: Vec<String>,
    /// The library entry the NZB is kept in, when a push saved it there.
    pub entry_id: Option<i64>,
}

impl SendResult {
    fn failed(code: &'static str, message: &str) -> Self {
        Self {
            ok: false,
            code: Some(code.into()),
            message: message.into(),
            approved: None,
            rejections: vec![],
            entry_id: None,
        }
    }
}

/// An NZB to hand on, and what is known of it.
struct Release {
    /// The title the downloader and the *arr see, with the key in `{{ }}` when there is one.
    title: String,
    bytes: zeroize::Zeroizing<Vec<u8>>,
    /// What the NZB weighs on Usenet.
    posted_bytes: Option<u64>,
}

/// `Name{{key}}` when the key has only characters a file name carries safely, else `Name`.
fn keyed_title(name: &str, password: Option<&Password>) -> String {
    match password.map(Password::as_str) {
        Some(key) if key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) => {
            format!("{name}{{{{{key}}}}}")
        }
        _ => name.to_owned(),
    }
}

/// Sends a saved NZB to a download client or pushes it to an *arr.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/send", tag = "nzb-library", params(("id" = i64, Path)), request_body = SendIn,
    responses((status = 200, body = SendResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn send_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<SendIn>,
) -> Result<Json<SendResult>, ApiError> {
    let id = valid_id(id)?;
    let target = prepare(&st, &body.target, &headers).await?;
    let row = lib::sealed(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let name = row.name.clone();
    let (bytes, password) = open(&st, id, row).await.ok_or(ApiError::INTERNAL)?;
    let entry = lib::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let release = Release {
        title: keyed_title(&name, password.as_ref()),
        bytes,
        posted_bytes: u64::try_from(entry.posted_bytes).ok().filter(|b| *b > 0),
    };
    let result = deliver(&st, target, release, Some((id, entry.posted_at))).await?;
    record(&st, &p, "nzb_library.send", &body.target, &result, Some(id)).await?;
    Ok(Json(result))
}

/// Sends a release found by the manual search. A push to an *arr keeps the NZB in the library first
/// (Unsorted): the *arr has to fetch it from predatarr.
#[utoipa::path(
    post, path = "/api/v1/search/send", tag = "indexers", request_body = SendSearchIn,
    responses((status = 200, body = SendResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn send_found_release(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    ApiJson(body): ApiJson<SendSearchIn>,
) -> Result<Json<SendResult>, ApiError> {
    let indexer_id = valid_id(body.indexer)?;
    if body.token.is_empty() || body.token.len() > 4096 {
        return Err(ApiError::INVALID_REQUEST);
    }
    let target = prepare(&st, &body.target, &headers).await?;
    let link = st.indexers.open_manual_link(indexer_id, &body.token).ok_or(ApiError::NOT_FOUND)?;
    let ix = crate::db::indexers::get(&st.db, indexer_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if ix.protocol != "usenet" {
        return Err(bad("Only Usenet releases can be sent."));
    }
    let fetched = match fetch_nzb(st.clone(), ix, link.url, link.title).await {
        Ok(f) => f,
        Err(e) => return Ok(Json(SendResult::failed("fetch_failed", &e.message))),
    };
    let src = fetched.source.ok_or(ApiError::INTERNAL)?;
    let result = match &target {
        Prepared::Client(..) => {
            let title = name_from_title(src.title.as_deref());
            let release = Release {
                title: keyed_title(&title, src.title_password.as_ref()),
                bytes: zeroize::Zeroizing::new(src.bytes.to_vec()),
                posted_bytes: Some(src.posted_bytes),
            };
            deliver(&st, target, release, None).await?
        }
        Prepared::Arr { .. } => {
            let entry = match save_source(&st, &src).await? {
                Some(entry) => entry,
                None => {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "library_full",
                        "The NZB library is full. Delete some entries first.",
                    ));
                }
            };
            let title = name_from_title(src.title.as_deref());
            let release = Release {
                title: keyed_title(&title, src.title_password.as_ref()),
                bytes: zeroize::Zeroizing::new(Vec::new()),
                posted_bytes: Some(src.posted_bytes),
            };
            let mut r =
                deliver(&st, target, release, Some((entry, nzb::oldest_post_date(&src.bytes, crate::now())))).await?;
            r.entry_id = Some(entry);
            r
        }
    };
    record(&st, &p, "search.send", &body.target, &result, result.entry_id).await?;
    Ok(Json(result))
}

/// Keeps a fetched NZB in the library, as Save NZB does; `None` when the library is full.
async fn save_source(st: &AppState, src: &Arc<NzbSource>) -> Result<Option<i64>, ApiError> {
    if let Some(saved) = lib::id_of(&st.db, &src.digest).await? {
        return Ok(Some(saved));
    }
    let (key, sealing) = (Arc::clone(&st.key), Arc::clone(src));
    let body_enc = tokio::task::spawn_blocking(move || source::seal_body(&key, &sealing.digest, &sealing.bytes))
        .await?
        .ok_or(ApiError::INTERNAL)?;
    let password_enc = src.title_password.as_ref().map(|pw| source::seal_password(&st.key, &src.digest, pw));
    let name = name_from_title(src.title.as_deref());
    let new = NewEntry {
        name: &name,
        indexer: src.indexer.as_deref(),
        digest: &src.digest,
        files: i64::try_from(src.files).unwrap_or(i64::MAX),
        posted_bytes: i64::try_from(src.posted_bytes).unwrap_or(i64::MAX),
        nzb_bytes: i64::try_from(src.bytes.len()).unwrap_or(i64::MAX),
        password_enc: password_enc.as_deref(),
        body_enc: &body_enc,
    };
    match lib::insert(&st.db, &new, crate::now()).await? {
        Inserted::New(entry) => {
            if let Some(at) = nzb::oldest_post_date(&src.bytes, crate::now()) {
                lib::set_posted_at(&st.db, entry, at).await?;
            }
            Ok(Some(entry))
        }
        Inserted::Existing(entry) => Ok(Some(entry)),
        Inserted::Full => Ok(None),
    }
}

/// A target that passed its checks, before anything is sent.
enum Prepared {
    Client(Box<ClientRow>),
    Arr { instance: Box<crate::db::library::InstanceRow>, origin: String },
}

/// Checks the target exists and is allowed before the NZB is read or fetched.
async fn prepare(st: &AppState, target: &SendTarget, headers: &HeaderMap) -> Result<Prepared, ApiError> {
    match target {
        SendTarget::Client { id } => {
            let row = load(st, *id).await?;
            if !row.enabled {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "client_disabled",
                    "That download client is switched off.",
                ));
            }
            Ok(Prepared::Client(Box::new(row)))
        }
        SendTarget::Arr { id, origin } => {
            let instance =
                crate::db::library::get_instance(&st.db, valid_id(*id)?).await?.ok_or(ApiError::NOT_FOUND)?;
            let allowed = instance.enabled
                && crate::settings::InstanceSettings::from_db(&instance.settings_json).allow_release_push;
            if !allowed {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "push_disabled",
                    "Sending releases to this instance is switched off in its settings.",
                ));
            }
            let origin = match origin.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                Some(o) => checked_origin(o)?,
                None => origin_of(st, headers).ok_or_else(|| {
                    bad("The address this page was opened at cannot be used. Enter the address the *arr reaches predatarr at.")
                })?,
            };
            Ok(Prepared::Arr { instance: Box::new(instance), origin })
        }
    }
}

/// `entry` is the library entry (and its posting date) a push points the *arr at.
async fn deliver(
    st: &AppState,
    target: Prepared,
    release: Release,
    entry: Option<(i64, Option<i64>)>,
) -> Result<SendResult, ApiError> {
    match target {
        Prepared::Client(row) => {
            let sent = async {
                let (t, proxy) = opened(st, &row)?;
                sendto::send(&http_for(st, proxy.as_ref())?, &t, &release.title, &release.bytes).await
            }
            .await;
            let now = crate::now();
            db::record(&st.db, row.id, sent.err(), now).await?;
            Ok(match sent {
                Ok(()) => SendResult {
                    ok: true,
                    code: None,
                    message: "Sent. The download client has it.".into(),
                    approved: None,
                    rejections: vec![],
                    entry_id: None,
                },
                Err(code) => SendResult::failed(code, sendto::explain(code)),
            })
        }
        Prepared::Arr { instance, origin } => {
            let (entry_id, posted) = entry.ok_or(ApiError::INTERNAL)?;
            let link = push_link(st, instance.id, entry_id, &origin);
            let deps = crate::hunt::Deps { db: st.db.clone(), key: Arc::clone(&st.key), http: st.http.clone() };
            let client = match crate::hunt::sync::client_for(&deps, &instance) {
                Ok(c) => c,
                Err(_) => return Ok(SendResult::failed("instance_unreachable", "That instance cannot be used.")),
            };
            let published = posted.unwrap_or_else(crate::now).min(crate::now());
            match sendto::arr::push(&client, &release.title, &link, release.posted_bytes, published).await {
                Ok(o) => Ok(SendResult {
                    ok: true,
                    code: None,
                    message: if o.approved {
                        "The *arr approved the release and grabbed it.".into()
                    } else {
                        "The *arr did not take the release.".into()
                    },
                    approved: Some(o.approved),
                    rejections: o.rejections,
                    entry_id: Some(entry_id),
                }),
                Err(e) => Ok(SendResult::failed(e.code(), e.message())),
            }
        }
    }
}

/// The audit line of a send: which target, whether it worked; never a name.
async fn record(
    st: &AppState,
    p: &Principal,
    action: &str,
    target: &SendTarget,
    result: &SendResult,
    entry: Option<i64>,
) -> Result<(), ApiError> {
    let (kind, id) = match target {
        SendTarget::Client { id } => ("client", *id),
        SendTarget::Arr { id, .. } => ("arr", *id),
    };
    audit(
        &st.db,
        crate::now(),
        &p.actor(),
        action,
        entry.map(|e| e.to_string()).as_deref(),
        json!({ "target": kind, "target_id": id, "ok": result.ok, "code": result.code, "approved": result.approved }),
    )
    .await?;
    Ok(())
}

// ---- the link the *arr fetches the NZB from ------------------------------------------------------

fn link_tag(st: &AppState, instance: i64, entry: i64, exp: i64) -> String {
    st.key.tag("nzb-push", format!("{instance}\n{entry}\n{exp}").as_bytes())
}

/// `<origin>/torznab/nzb/<instance>/<entry>-<exp>-<tag>`: a capability for one entry and one instance,
/// good for [`LINK_TTL`]. It names no release and never reaches the log.
fn push_link(st: &AppState, instance: i64, entry: i64, origin: &str) -> String {
    let exp = crate::now().saturating_add(LINK_TTL);
    format!("{origin}/torznab/nzb/{instance}/{entry}-{exp}-{}", link_tag(st, instance, entry, exp))
}

/// Serves the NZB a push pointed the *arr at. Failures are all the same 404, and count towards the lockout.
pub async fn push_download(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    Path((instance, token)): Path<(i64, String)>,
) -> Result<Response, ApiError> {
    let now = crate::now();
    if st.key_throttle.is_locked(THROTTLE, ip, now) {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    }
    let Some(entry) = open_link(&st, instance, &token, now) else {
        st.key_throttle.record_failure(THROTTLE, ip, now);
        return Err(ApiError::NOT_FOUND);
    };
    let row = lib::sealed(&st.db, entry).await?.ok_or(ApiError::NOT_FOUND)?;
    let (bytes, _) = open(&st, entry, row).await.ok_or(ApiError::NOT_FOUND)?;
    Ok(served(bytes.to_vec(), "application/x-nzb", "release.nzb"))
}

/// The entry a link names, when it is genuine and alive.
fn open_link(st: &AppState, instance: i64, token: &str, now: i64) -> Option<i64> {
    let mut parts = token.splitn(3, '-');
    let entry: i64 = parts.next()?.parse().ok()?;
    let exp: i64 = parts.next()?.parse().ok()?;
    let given = parts.next()?;
    if token.len() > 128 || instance < 1 || entry < 1 || exp < now || exp > now.saturating_add(LINK_TTL + 60) {
        return None;
    }
    let want = link_tag(st, instance, entry, exp);
    bool::from(want.as_bytes().ct_eq(given.as_bytes())).then_some(entry)
}
