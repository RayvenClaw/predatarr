//! `/proxies`: saved outbound proxies (SPEC §7.11). A proxy is made and tested here, then chosen by
//! an indexer or for all Usenet traffic. Its password and any VPN config are write-only.

use std::net::IpAddr;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::db::auth::audit;
use crate::db::indexers::IndexerRow;
use crate::db::proxies as db;
use crate::db::proxies::ProxyRow;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::proxy::{self, DialError, Endpoint, Saved, Scheme, Summary};
use crate::usenet::connect::tls_config;
use crate::vpn::{self, Config, Tunnel, VpnSecret};

const NAME_MAX: usize = 64;

#[derive(Serialize, ToSchema)]
pub struct ProxyOut {
    pub id: i64,
    pub name: String,
    pub scheme: Scheme,
    pub host: String,
    pub port: i64,
    pub username: Option<String>,
    pub has_password: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_test_at: Option<i64>,
    pub last_test_ok: Option<bool>,
    /// The address the last test came out of.
    pub last_exit_ip: Option<String>,
    /// How many indexers go through it.
    pub indexers: i64,
    /// All Usenet traffic goes through it.
    pub usenet: bool,
    /// How many notification channels go through it.
    pub notify_channels: i64,
    /// How many download clients go through it.
    pub download_clients: i64,
}

impl TryFrom<ProxyRow> for ProxyOut {
    type Error = ApiError;

    fn try_from(r: ProxyRow) -> Result<Self, ApiError> {
        Ok(ProxyOut {
            id: r.id,
            scheme: Scheme::parse(&r.scheme).ok_or(ApiError::INTERNAL)?,
            name: r.name,
            host: r.host,
            port: r.port,
            username: r.username,
            has_password: r.has_password,
            created_at: r.created_at,
            updated_at: r.updated_at,
            last_test_at: r.last_test_at,
            last_test_ok: r.last_test_ok,
            last_exit_ip: r.last_exit_ip,
            indexers: r.indexers,
            usenet: r.usenet,
            notify_channels: r.notify_channels,
            download_clients: r.download_clients,
        })
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProxyIn {
    pub name: String,
    pub scheme: Scheme,
    /// Needed for every type but a VPN, whose config names its server.
    pub host: Option<String>,
    pub port: Option<u16>,
    /// Omit or leave empty for a proxy without a login.
    pub username: Option<String>,
    /// Write-only. Omit to keep the stored one (with the same user); empty removes it.
    pub password: Option<String>,
    /// Write-only. A VPN's `.conf` or `.ovpn` with its keys inline. Omit to keep the stored one.
    pub config: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProxyTest {
    /// Test this saved proxy as it is stored. With the other fields: their values, and its stored
    /// password where `password` is omitted.
    pub id: Option<i64>,
    pub scheme: Option<Scheme>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub config: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ProxyTestResult {
    pub ok: bool,
    pub code: Option<String>,
    /// What happened, in words that are safe to show.
    pub message: String,
    /// The address the world sees requests through this proxy come from.
    pub exit_ip: Option<String>,
    pub latency_ms: Option<u64>,
}

fn not_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

async fn load(st: &AppState, id: i64) -> Result<ProxyRow, ApiError> {
    db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)
}

fn unreadable(id: i64) -> ApiError {
    tracing::error!(proxy = id, "a proxy cannot be decrypted with this secret key");
    ApiError::INTERNAL
}

fn stored(st: &AppState, row: &ProxyRow) -> Result<Endpoint, ApiError> {
    proxy::open(&st.key, row.id, &row.url_enc).ok_or_else(|| unreadable(row.id))
}

/// What a row holds, with nothing started from it.
fn unsealed(st: &AppState, row: &ProxyRow) -> Result<Saved, ApiError> {
    proxy::read(&st.key, row.id, &row.url_enc).ok_or_else(|| unreadable(row.id))
}

/// The endpoint a form describes. The stored password stays only while the server and the user do:
/// typed elsewhere, it would go to whoever the form now names.
fn endpoint(
    scheme: Scheme,
    host: &str,
    port: u16,
    username: Option<&str>,
    password: Option<&str>,
    saved: Option<&Endpoint>,
) -> Result<Endpoint, ApiError> {
    let username = not_empty(username);
    let kept = saved.filter(|s| {
        s.scheme == scheme && s.host == proxy::bare_host(host) && s.port == port && s.username() == username
    });
    let password = match password {
        Some("") => None,
        Some(typed) => Some(typed),
        None => kept.and_then(Endpoint::password),
    };
    Endpoint::new(scheme, host, port, username, password).map_err(ApiError::invalid)
}

/// What a form makes: a proxy to seal, either kind.
enum Made {
    Url(Endpoint),
    Vpn(VpnSecret, Box<Config>),
}

impl Made {
    fn summary(&self) -> Summary<'_> {
        match self {
            Self::Url(endpoint) => endpoint.summary(),
            Self::Vpn(secret, config) => {
                let (host, port) = config.server();
                Summary {
                    scheme: secret.kind,
                    host,
                    port,
                    username: secret.username.as_deref(),
                    has_password: secret.password.is_some(),
                }
            }
        }
    }

    /// Whether traffic would now end somewhere else. Any change to a VPN's config counts: at the
    /// same address it can name another peer key or CA, and so another party.
    fn moves_from(&self, saved: &Saved) -> bool {
        match (self, saved) {
            (Self::Url(new), Saved::Url(old)) => (new.scheme, &new.host, new.port) != (old.scheme, &old.host, old.port),
            (Self::Vpn(new, _), Saved::Vpn(old)) => new.kind != old.kind || new.config != old.config,
            _ => true,
        }
    }

    /// Whether it holds exactly what is stored: then only the name may have changed, and nothing
    /// that uses the proxy needs to start again.
    fn same_as(&self, saved: &Saved) -> bool {
        match (self, saved) {
            (Self::Url(new), Saved::Url(old)) => new.url() == old.url(),
            (Self::Vpn(new, _), Saved::Vpn(old)) => {
                (new.kind, &new.config, &new.username, &new.password)
                    == (old.kind, &old.config, &old.username, &old.password)
            }
            _ => false,
        }
    }

    fn seal(&self, st: &AppState, id: i64) -> Vec<u8> {
        match self {
            Self::Url(endpoint) => proxy::seal(&st.key, id, endpoint),
            Self::Vpn(secret, _) => proxy::seal_vpn(&st.key, id, secret),
        }
    }
}

/// The VPN a form describes. Without a new config the stored one stays. The stored password stays
/// only for the same user and the same servers, proved the same way: under a new CA or with one more
/// `remote`, it would go to whoever that config names.
fn vpn(
    scheme: Scheme,
    username: Option<&str>,
    password: Option<&str>,
    config: Option<&str>,
    saved: Option<&VpnSecret>,
) -> Result<(VpnSecret, Config), ApiError> {
    let saved = saved.filter(|s| s.kind == scheme);
    let username = not_empty(username);
    let text = match not_empty(config) {
        Some(text) => text.to_owned(),
        None => saved.ok_or_else(|| ApiError::invalid("Paste the VPN's config."))?.config.clone(),
    };
    let same_user = saved.filter(|s| s.username.as_deref() == username);
    let kept = same_user.and_then(|s| s.password.clone());
    let typed = password.filter(|p| !p.is_empty()).map(str::to_owned);
    let keeps = typed.is_none() && password.is_none() && kept.is_some();
    let mut secret = VpnSecret {
        kind: scheme,
        config: text,
        username: username.map(str::to_owned),
        password: if password.is_none() { kept } else { typed },
    };
    let parsed = secret.parse().map_err(ApiError::invalid)?;
    if !keeps {
        return Ok((secret, parsed));
    }
    if saved.and_then(|s| s.parse().ok()).is_some_and(|old| old.same_party(&parsed)) {
        return Ok((secret, parsed));
    }
    secret.password = None;
    let parsed = secret.parse().map_err(ApiError::invalid)?;
    Ok((secret, parsed))
}

/// What a create, update or test describes. `saved` is what the id holds, if there is one.
fn make(
    scheme: Scheme,
    host: Option<&str>,
    port: Option<u16>,
    username: Option<&str>,
    password: Option<&str>,
    config: Option<&str>,
    saved: Option<&Saved>,
) -> Result<Made, ApiError> {
    if scheme.is_vpn() {
        let saved = match saved {
            Some(Saved::Vpn(secret)) => Some(secret),
            _ => None,
        };
        let (secret, parsed) = vpn(scheme, username, password, config, saved)?;
        return Ok(Made::Vpn(secret, Box::new(parsed)));
    }
    let (Some(host), Some(port)) = (host, port) else {
        return Err(ApiError::invalid("A proxy needs a type, a host and a port."));
    };
    let saved = match saved {
        Some(Saved::Url(endpoint)) => Some(endpoint),
        _ => None,
    };
    endpoint(scheme, host, port, username, password, saved).map(Made::Url)
}

fn check_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("A name is 1–64 characters."));
    }
    Ok(name)
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "proxy_name_taken", "A proxy has that name already.")
}

/// Every saved proxy; passwords stay out.
#[utoipa::path(get, path = "/api/v1/proxies", tag = "proxies", responses((status = 200, body = [ProxyOut])))]
pub async fn list_proxies(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ProxyOut>>, ApiError> {
    let rows = db::list(&st.db).await?;
    Ok(Json(rows.into_iter().map(ProxyOut::try_from).collect::<Result<_, _>>()?))
}

fn from_form(req: &ProxyIn, saved: Option<&Saved>) -> Result<Made, ApiError> {
    make(
        req.scheme,
        req.host.as_deref(),
        req.port,
        req.username.as_deref(),
        req.password.as_deref(),
        req.config.as_deref(),
        saved,
    )
}

#[utoipa::path(
    post, path = "/api/v1/proxies", tag = "proxies", request_body = ProxyIn,
    responses((status = 201, body = ProxyOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_proxy(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<ProxyIn>,
) -> Result<(StatusCode, Json<ProxyOut>), ApiError> {
    let name = check_name(&req.name)?;
    let made = from_form(&req, None)?;
    if db::name_taken(&st.db, name, None).await? {
        return Err(name_taken());
    }
    let now = crate::now();
    let id =
        super::name_clash(db::insert(&st.db, name, &made.summary(), |id| made.seal(&st, id), now).await, name_taken)?;
    audit(&st.db, now, &principal.actor(), "proxy_created", Some(&format!("proxy:{id}")), json!({ "name": name }))
        .await?;
    Ok((StatusCode::CREATED, Json(load(&st, id).await?.try_into()?)))
}

#[utoipa::path(
    put, path = "/api/v1/proxies/{id}", tag = "proxies", params(("id" = i64, Path)), request_body = ProxyIn,
    responses((status = 200, body = ProxyOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_proxy(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ProxyIn>,
) -> Result<Json<ProxyOut>, ApiError> {
    let row = load(&st, id).await?;
    let name = check_name(&req.name)?;
    let saved = unsealed(&st, &row)?;
    let made = from_form(&req, Some(&saved))?;
    if db::name_taken(&st.db, name, Some(id)).await? {
        return Err(name_taken());
    }
    let now = crate::now();
    if made.same_as(&saved) {
        // A rename: the tunnel, the streams through it and its last test carry on.
        super::name_clash(db::rename(&st.db, id, name, now).await, name_taken)?;
    } else {
        // A proxy reads a plain http request whole, its key or password included. Choosing a proxy
        // for such a connection asks for the secret again; moving the proxy must not get around that.
        let moves = made.moves_from(&saved);
        let sealed = made.seal(&st, id);
        if !super::name_clash(db::update(&st.db, id, name, &made.summary(), &sealed, moves, now).await, name_taken)? {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "proxy_carries_plain_key",
                "Something that may use plain http goes through this proxy, which sees its key or password. Take the proxy off it first.",
            ));
        }
        // Its old tunnel must not carry on: what uses this proxy now goes the new way or fails.
        vpn::forget(&row.url_enc);
        if row.usenet {
            st.streams.drop_all().await;
        }
    }
    audit(&st.db, now, &principal.actor(), "proxy_updated", Some(&format!("proxy:{id}")), json!({ "name": name }))
        .await?;
    Ok(Json(load(&st, id).await?.try_into()?))
}

#[utoipa::path(
    delete, path = "/api/v1/proxies/{id}", tag = "proxies", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn delete_proxy(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !db::delete(&st.db, id).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "proxy_in_use",
            "Something still goes through this proxy. Choose another for it first.",
        ));
    }
    vpn::forget(&row.url_enc);
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "proxy_deleted",
        Some(&format!("proxy:{id}")),
        json!({ "name": row.name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn dial_message(e: DialError) -> &'static str {
    match e {
        DialError::Tcp | DialError::BadHost => "The test server could not be reached.",
        DialError::Timeout => "The proxy did not answer in time.",
        DialError::ProxyUnreachable => "The proxy could not be reached.",
        DialError::ProxyAuth => "The proxy refused the user or password.",
        DialError::ProxyRefused => "The proxy answered, but would not connect onward.",
        DialError::ProxyTls => "The proxy's TLS certificate is not trusted.",
        DialError::ProxyProtocol => "That is not a proxy of this kind.",
    }
}

fn failed(code: &str, message: &str) -> ProxyTestResult {
    ProxyTestResult { ok: false, code: Some(code.into()), message: message.into(), exit_ip: None, latency_ms: None }
}

/// Bring a VPN up first, so its failure is named, then test it as any proxy.
async fn run_vpn_test(st: &AppState, tunnel: &Tunnel) -> ProxyTestResult {
    if let Err(e) = tunnel.wait_up().await {
        return failed(e.code(), e.message());
    }
    run_test(st, tunnel.endpoint()).await
}

async fn run_test(st: &AppState, endpoint: &Endpoint) -> ProxyTestResult {
    let config = match tls_config(None) {
        Ok(c) => c,
        Err(_) => {
            return failed("internal", "The test could not start.");
        }
    };
    let found = proxy::probe(endpoint, proxy::TEST_HOST, proxy::TEST_PATH, 443, &config).await;
    let probe = match found {
        Ok(p) => p,
        Err(e) => {
            tracing::info!(proxy = ?endpoint, error = %e, "proxy test failed");
            return failed(e.code(), dial_message(e));
        }
    };
    // Indexers use reqwest's proxy code, so that takes its own turn.
    let url = format!("https://{}{}", proxy::TEST_HOST, proxy::TEST_PATH);
    let http = match st.indexers.client_via(Some(endpoint.url())) {
        Some(client) => client.reqwest().get(url).send().await.is_ok_and(|r| r.status().is_success()),
        None => false,
    };
    if !http {
        return failed(
            "proxy_http_failed",
            "Usenet would work through this proxy, but web requests to indexers failed.",
        );
    }
    let exit_ip = probe.exit_ip.map(|ip: IpAddr| ip.to_string());
    ProxyTestResult {
        ok: true,
        code: None,
        message: "Connected through the proxy.".into(),
        exit_ip,
        latency_ms: Some(probe.latency_ms),
    }
}

/// Try a proxy: tunnel to a public test server with TLS verified, and read which address came out.
/// Nothing but this button calls that server. Answers 200 with `ok: false` when the proxy fails.
#[utoipa::path(
    post, path = "/api/v1/proxies/test", tag = "proxies", request_body = ProxyTest,
    responses((status = 200, body = ProxyTestResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn test_proxy(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<ProxyTest>,
) -> Result<Json<ProxyTestResult>, ApiError> {
    let row = match req.id {
        Some(id) => Some(load(&st, id).await?),
        None => None,
    };
    let saved = row.as_ref().map(|r| unsealed(&st, r)).transpose()?;
    // Only a test of what is stored says anything about the saved proxy.
    let as_stored = req.scheme.is_none() && req.host.is_none();
    let result = match (req.scheme, saved) {
        (Some(scheme), saved) => {
            let made = make(
                scheme,
                req.host.as_deref(),
                req.port,
                req.username.as_deref(),
                req.password.as_deref(),
                req.config.as_deref(),
                saved.as_ref(),
            )?;
            match made {
                Made::Url(endpoint) => run_test(&st, &endpoint).await,
                // Its own tunnel, gone with the test: this config is not saved.
                Made::Vpn(_, config) => match Tunnel::start(*config) {
                    Ok(tunnel) => run_vpn_test(&st, &tunnel).await,
                    Err(e) => failed(e.code(), e.message()),
                },
            }
        }
        (None, Some(Saved::Url(endpoint))) => run_test(&st, &endpoint).await,
        (None, Some(Saved::Vpn(secret))) => {
            let sealed = row.as_ref().map(|r| r.url_enc.as_slice()).unwrap_or_default();
            match vpn::saved(sealed, &secret) {
                Some(tunnel) => run_vpn_test(&st, &tunnel).await,
                None => failed(vpn::VpnError::Protocol.code(), "This VPN's config can no longer be used."),
            }
        }
        (None, None) => return Err(ApiError::invalid("A proxy needs a type, a host and a port.")),
    };
    if let Some(row) = row.filter(|_| as_stored) {
        db::record_test(&st.db, row.id, result.ok, result.exit_ip.as_deref(), crate::now()).await?;
    }
    Ok(Json(result))
}

/// `ix` for the Usenet flow: a stream's or manual download's NZB fetch goes through the indexer's
/// own proxy, or else the one all Usenet traffic uses.
pub(crate) async fn usenet_route(st: &AppState, mut ix: IndexerRow) -> Result<IndexerRow, ApiError> {
    if ix.proxy_id.is_none()
        && ix.protocol == "usenet"
        && let Some(global) = db::usenet_proxy(&st.db).await?
    {
        ix.proxy_id = Some(global.id);
        ix.proxy_url_enc = Some(global.url_enc);
    }
    Ok(ix)
}

/// The proxy all Usenet connections take, opened. An error when it cannot be read: going direct
/// instead would show the provider this address.
pub(crate) async fn usenet_endpoint(st: &AppState) -> Result<Option<std::sync::Arc<Endpoint>>, ApiError> {
    match db::usenet_proxy(&st.db).await? {
        Some(row) => Ok(Some(std::sync::Arc::new(stored(st, &row)?))),
        None => Ok(None),
    }
}

/// A saved proxy someone chose, opened; 400 when it is gone.
pub(crate) async fn saved_endpoint(st: &AppState, id: i64) -> Result<Endpoint, ApiError> {
    let row = db::get(&st.db, id).await?.ok_or_else(|| ApiError::invalid("That proxy does not exist."))?;
    stored(st, &row)
}
