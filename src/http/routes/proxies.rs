//! `/proxies`: saved outbound proxies (SPEC §7.11). A proxy is made and tested here, then chosen by
//! an indexer or for all Usenet traffic. Its password is write-only.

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
use crate::proxy::{self, DialError, Endpoint, Scheme};
use crate::usenet::connect::tls_config;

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
        })
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProxyIn {
    pub name: String,
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    /// Omit or leave empty for a proxy without a login.
    pub username: Option<String>,
    /// Write-only. Omit to keep the stored one (with the same user); empty removes it.
    pub password: Option<String>,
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

fn stored(st: &AppState, row: &ProxyRow) -> Result<Endpoint, ApiError> {
    proxy::open(&st.key, row.id, &row.url_enc).ok_or_else(|| {
        tracing::error!(proxy = row.id, "a proxy cannot be decrypted with this secret key");
        ApiError::INTERNAL
    })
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
        s.scheme == scheme && s.host == host.trim().to_ascii_lowercase() && s.port == port && s.username() == username
    });
    let password = match password {
        Some("") => None,
        Some(typed) => Some(typed),
        None => kept.and_then(Endpoint::password),
    };
    Endpoint::new(scheme, host, port, username, password).map_err(ApiError::invalid)
}

fn check_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX {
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
    let made = endpoint(req.scheme, &req.host, req.port, req.username.as_deref(), req.password.as_deref(), None)?;
    if db::name_taken(&st.db, name, None).await? {
        return Err(name_taken());
    }
    let now = crate::now();
    let id = db::insert(&st.db, name, &made, |id| proxy::seal(&st.key, id, &made), now).await?;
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
    let saved = stored(&st, &row)?;
    let made =
        endpoint(req.scheme, &req.host, req.port, req.username.as_deref(), req.password.as_deref(), Some(&saved))?;
    if db::name_taken(&st.db, name, Some(id)).await? {
        return Err(name_taken());
    }
    // A proxy reads the whole request of a plain http indexer, its key included. Choosing a proxy
    // for such an indexer asks for the key again; moving the proxy must not get around that.
    let moved = (made.scheme, &made.host, made.port) != (saved.scheme, &saved.host, saved.port);
    if moved && db::plain_http_indexers(&st.db, id).await? > 0 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "proxy_carries_plain_key",
            "An indexer on plain http uses this proxy, which sees its key. Take the proxy off that indexer first.",
        ));
    }
    let now = crate::now();
    db::update(&st.db, id, name, &made, &proxy::seal(&st.key, id, &made), now).await?;
    if row.usenet {
        st.streams.drop_all().await;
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

async fn run_test(st: &AppState, endpoint: &Endpoint) -> ProxyTestResult {
    let config = match tls_config(None) {
        Ok(c) => c,
        Err(_) => {
            return ProxyTestResult {
                ok: false,
                code: Some("internal".into()),
                message: "The test could not start.".into(),
                exit_ip: None,
                latency_ms: None,
            };
        }
    };
    let found = proxy::probe(endpoint, proxy::TEST_HOST, proxy::TEST_PATH, 443, &config).await;
    let probe = match found {
        Ok(p) => p,
        Err(e) => {
            tracing::info!(proxy = ?endpoint, error = %e, "proxy test failed");
            return ProxyTestResult {
                ok: false,
                code: Some(e.code().into()),
                message: dial_message(e).into(),
                exit_ip: None,
                latency_ms: None,
            };
        }
    };
    // Indexers use reqwest's proxy code, so that takes its own turn.
    let url = format!("https://{}{}", proxy::TEST_HOST, proxy::TEST_PATH);
    let http = match st.indexers.client_via(Some(endpoint.url())) {
        Some(client) => client.reqwest().get(url).send().await.is_ok_and(|r| r.status().is_success()),
        None => false,
    };
    if !http {
        return ProxyTestResult {
            ok: false,
            code: Some("proxy_http_failed".into()),
            message: "Usenet would work through this proxy, but web requests to indexers failed.".into(),
            exit_ip: None,
            latency_ms: None,
        };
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
    let saved = row.as_ref().map(|r| stored(&st, r)).transpose()?;
    let tested = match (&req.host, saved) {
        (Some(host), saved) => {
            let (Some(scheme), Some(port)) = (req.scheme, req.port) else {
                return Err(ApiError::invalid("A proxy needs a type, a host and a port."));
            };
            endpoint(scheme, host, port, req.username.as_deref(), req.password.as_deref(), saved.as_ref())?
        }
        (None, Some(saved)) => saved,
        (None, None) => return Err(ApiError::invalid("A proxy needs a type, a host and a port.")),
    };
    let result = run_test(&st, &tested).await;
    // Only a test of what is stored says anything about the saved proxy.
    if let Some(row) = row.filter(|_| req.host.is_none()) {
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
