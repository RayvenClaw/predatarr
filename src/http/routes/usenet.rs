//! `/usenet/providers` and `/usenet/guide`: the Usenet servers predatarr streams from
//! (docs/specs/streaming.md §6.4, §3). The password and the CA are accepted on write and never
//! returned; every principal is an admin in v1, so a valid session or API key is the whole check.

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::auth::audit;
use crate::db::proxies;
use crate::db::usenet::{self as db, NewProvider, ProviderRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::usenet::client::{ClientError, Connection, Timeouts};
use crate::usenet::connect::{ConnectError, connect_via, tls_config};
use crate::usenet::provider as check;

/// The whole connection test must fit the API's request limit.
const TEST_DEADLINE: Duration = Duration::from_secs(20);

#[derive(Serialize, ToSchema)]
pub struct ProviderOut {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub port: i64,
    pub username: String,
    /// The password is never returned; this says whether one is stored.
    pub has_password: bool,
    pub max_connections: i64,
    pub pipeline_depth: i64,
    /// 0 = primary, 1 = backup (only asked when the primaries lack an article).
    pub priority: i64,
    pub enabled: bool,
    /// Whether an extra CA certificate is configured (the text is never returned).
    pub has_ca: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// Gigabytes the account allows per period; 0 = no quota. Set with `PUT .../quota`.
    pub quota_gb: i64,
    /// Length of the quota's period in days.
    pub quota_days: i64,
    /// Bytes counted in the current period when last stored (the live count is in the status).
    pub quota_used_bytes: i64,
    /// Days of posts the provider keeps; 0 = not stated.
    pub retention_days: i64,
    /// The last day the paid account works (`YYYY-MM-DD`), as typed; `null` = not stated.
    pub account_ends_on: Option<String>,
}

impl From<ProviderRow> for ProviderOut {
    fn from(r: ProviderRow) -> Self {
        ProviderOut {
            id: r.id,
            name: r.name,
            host: r.host,
            port: r.port,
            username: r.username,
            has_password: !r.password_enc.is_empty(),
            max_connections: r.max_connections,
            pipeline_depth: r.pipeline_depth,
            priority: r.priority,
            enabled: r.enabled,
            has_ca: r.ca_pem.is_some(),
            created_at: r.created_at,
            updated_at: r.updated_at,
            quota_gb: r.quota_gb,
            quota_days: r.quota_days,
            quota_used_bytes: r.quota_used_bytes,
            retention_days: r.retention_days,
            account_ends_on: r.account_ends_on.and_then(crate::accounts::format),
        }
    }
}

/// A provider's data quota.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QuotaIn {
    /// Gigabytes per period, 0 to 1 000 000; 0 removes the quota.
    pub gb: i64,
    /// Length of the period in days, 1 to 366.
    pub days: i64,
    /// How many days of posts the provider keeps (0 to 20 000; 0 = not stated). Only used for an age
    /// hint in the NZB library. Absent: leave it as it is.
    pub retention_days: Option<i64>,
}

/// Sets how much data the account allows per period (docs/specs/streaming.md §37). Near the cap the
/// provider stops being a primary; at it, it is not asked until the period ends.
#[utoipa::path(
    put, path = "/api/v1/usenet/providers/{id}/quota", tag = "usenet", request_body = QuotaIn,
    params(("id" = i64, Path)),
    responses((status = 200, body = ProviderOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn set_quota(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<QuotaIn>,
) -> Result<Json<ProviderOut>, ApiError> {
    load(&st, id).await?;
    if !(0..=1_000_000).contains(&req.gb) || !(1..=366).contains(&req.days) {
        return Err(invalid("The quota or its period is outside its range."));
    }
    if req.retention_days.is_some_and(|d| !(0..=20_000).contains(&d)) {
        return Err(invalid("The retention is outside its range."));
    }
    db::set_quota(&st.db, id, req.gb, req.days).await?;
    if let Some(days) = req.retention_days {
        db::set_retention(&st.db, id, days).await?;
    }
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "usenet_provider_quota_set",
        Some(&format!("usenet_provider:{id}")),
        json!({ "gb": req.gb, "days": req.days }),
    )
    .await?;
    Ok(Json(load(&st, id).await?.into()))
}

fn default_port() -> i64 {
    563
}
fn default_connections() -> i64 {
    8
}
fn default_depth() -> i64 {
    2
}
fn default_true() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderIn {
    /// 1–64 characters.
    pub name: String,
    /// DNS name or IP address, no scheme, port or path.
    pub host: String,
    /// TLS port, 1–65535 (default 563). Plain-text NNTP is not offered.
    #[serde(default = "default_port")]
    pub port: i64,
    pub username: String,
    /// 1–256 bytes. Write-only.
    pub password: String,
    /// Connections predatarr may open, 1–100. Count the ones SABnzbd uses on the same account.
    #[serde(default = "default_connections")]
    pub max_connections: i64,
    /// Commands in flight per connection, 1–4.
    #[serde(default = "default_depth")]
    pub pipeline_depth: i64,
    /// 0 = primary, 1 = backup.
    #[serde(default)]
    pub priority: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Extra CA certificate (PEM, at most 64 KiB) for a server with a private certificate.
    pub ca_pem: Option<String>,
    /// The last day the paid account works, `YYYY-MM-DD` (2000–2199): predatarr reminds 14 and 3 days
    /// before it and when it has passed. Omit or `null` for none.
    pub account_ends_on: Option<String>,
}

/// `null` is a value (remove), an absent field is not (keep).
pub(super) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderPatch {
    pub name: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub username: Option<String>,
    /// Only sent when it changes; absent keeps the stored one.
    pub password: Option<String>,
    pub max_connections: Option<i64>,
    pub pipeline_depth: Option<i64>,
    pub priority: Option<i64>,
    pub enabled: Option<bool>,
    /// A PEM string sets the CA, `null` removes it, absent keeps it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub ca_pem: Option<Option<String>>,
    /// A date (`YYYY-MM-DD`) sets the account's last day, `null` removes it, absent keeps it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub account_ends_on: Option<Option<String>>,
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "A provider with this name exists.")
}

fn invalid(msg: &'static str) -> ApiError {
    ApiError::invalid(msg)
}

async fn load(st: &AppState, id: i64) -> Result<ProviderRow, ApiError> {
    db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

#[utoipa::path(get, path = "/api/v1/usenet/providers", tag = "usenet", responses((status = 200, body = [ProviderOut])))]
pub async fn list_providers(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ProviderOut>>, ApiError> {
    Ok(Json(db::list(&st.db).await?.into_iter().map(ProviderOut::from).collect()))
}

#[utoipa::path(
    post, path = "/api/v1/usenet/providers", tag = "usenet", request_body = ProviderIn,
    responses((status = 201, body = ProviderOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_provider(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<ProviderIn>,
) -> Result<(StatusCode, Json<ProviderOut>), ApiError> {
    let name = check::name(&req.name).map_err(invalid)?;
    let host = check::host(&req.host).map_err(invalid)?;
    let port = i64::from(check::port(req.port).map_err(invalid)?);
    check::credential(&req.username, "user").map_err(invalid)?;
    check::credential(&req.password, "password").map_err(invalid)?;
    let ca = match req.ca_pem.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => Some(check::ca_pem(c).map_err(invalid)?),
        None => None,
    };
    let new = NewProvider {
        name,
        host,
        port,
        username: &req.username,
        max_connections: check::connections(req.max_connections).map_err(invalid)?,
        pipeline_depth: check::pipeline_depth(req.pipeline_depth).map_err(invalid)?,
        priority: check::priority(req.priority).map_err(invalid)?,
        enabled: req.enabled,
        ca_pem: ca,
    };
    let ends = super::indexers::account_end(&req.account_ends_on.clone().map(Some))?.flatten();
    if db::name_taken(&st.db, name, None).await? {
        return Err(name_taken());
    }
    let now = crate::now();
    let id = super::name_clash(
        db::insert(&st.db, &new, |id| st.key.encrypt(req.password.as_bytes(), &db::password_aad(id)), now).await,
        name_taken,
    )?;
    if ends.is_some() {
        crate::accounts::set(&st.db, crate::accounts::Account::Usenet, id, ends).await?;
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "usenet_provider_created",
        Some(&format!("usenet_provider:{id}")),
        json!({ "name": name }),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(load(&st, id).await?.into())))
}

#[utoipa::path(
    patch, path = "/api/v1/usenet/providers/{id}", tag = "usenet", params(("id" = i64, Path)), request_body = ProviderPatch,
    responses((status = 200, body = ProviderOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_provider(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ProviderPatch>,
) -> Result<Json<ProviderOut>, ApiError> {
    let row = load(&st, id).await?;
    let ends = super::indexers::account_end(&req.account_ends_on)?;
    let name = match req.name.as_deref() {
        Some(n) => check::name(n).map_err(invalid)?.to_owned(),
        None => row.name.clone(),
    };
    let host = match req.host.as_deref() {
        Some(h) => check::host(h).map_err(invalid)?.to_owned(),
        None => row.host.clone(),
    };
    let port = match req.port {
        Some(p) => i64::from(check::port(p).map_err(invalid)?),
        None => row.port,
    };
    let username = req.username.clone().unwrap_or_else(|| row.username.clone());
    check::credential(&username, "user").map_err(invalid)?;
    let ca: Option<String> = match &req.ca_pem {
        None => row.ca_pem.clone(),
        Some(None) => None,
        Some(Some(c)) if c.trim().is_empty() => None,
        Some(Some(c)) => Some(check::ca_pem(c.trim()).map_err(invalid)?.to_owned()),
    };
    // A stored password never follows the account to another server or user. A new CA counts: the
    // server it vouches for under the same name may be anyone holding that CA's key. Dropping
    // the CA only narrows who is trusted.
    let new_ca = ca.is_some() && ca != row.ca_pem;
    if req.password.is_none() && (host != row.host || port != row.port || username != row.username || new_ca) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "password_required",
            "Enter the password again when the server, the user name or the certificate changes.",
        ));
    }
    let sealed = match req.password.as_deref() {
        Some(p) => {
            check::credential(p, "password").map_err(invalid)?;
            Some(st.key.encrypt(p.as_bytes(), &db::password_aad(row.id)))
        }
        None => None,
    };
    let new = NewProvider {
        name: &name,
        host: &host,
        port,
        username: &username,
        max_connections: check::connections(req.max_connections.unwrap_or(row.max_connections)).map_err(invalid)?,
        pipeline_depth: check::pipeline_depth(req.pipeline_depth.unwrap_or(row.pipeline_depth)).map_err(invalid)?,
        priority: check::priority(req.priority.unwrap_or(row.priority)).map_err(invalid)?,
        enabled: req.enabled.unwrap_or(row.enabled),
        ca_pem: ca.as_deref(),
    };
    if db::name_taken(&st.db, &name, Some(row.id)).await? {
        return Err(name_taken());
    }
    // Only a change a running stream feels ends the streams; a rename or an empty save does not.
    let connection_changed = sealed.is_some()
        || host != row.host
        || port != row.port
        || username != row.username
        || new.max_connections != row.max_connections
        || new.pipeline_depth != row.pipeline_depth
        || new.priority != row.priority
        || new.enabled != row.enabled
        || new.ca_pem != row.ca_pem.as_deref();
    let now = crate::now();
    if !super::name_clash(db::update(&st.db, row.id, &new, sealed.as_deref(), now).await, name_taken)? {
        return Err(ApiError::NOT_FOUND);
    }
    if let Some(day) = ends {
        crate::accounts::set(&st.db, crate::accounts::Account::Usenet, row.id, day).await?;
    }
    if connection_changed {
        st.streams.drop_all().await;
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "usenet_provider_updated",
        Some(&format!("usenet_provider:{}", row.id)),
        json!({ "name": name, "password_changed": sealed.is_some() }),
    )
    .await?;
    Ok(Json(load(&st, row.id).await?.into()))
}

#[utoipa::path(
    delete, path = "/api/v1/usenet/providers/{id}", tag = "usenet", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_provider(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !db::delete(&st.db, row.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    st.streams.drop_all().await;
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "usenet_provider_deleted",
        Some(&format!("usenet_provider:{}", row.id)),
        json!({ "name": row.name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct TestOut {
    pub ok: bool,
    /// Milliseconds to connect, verify the certificate and log in.
    pub login_ms: Option<u64>,
    /// Milliseconds for one command round trip (`DATE`).
    pub round_trip_ms: Option<u64>,
    /// What happened, in words that are safe to show.
    pub message: String,
}

fn connect_message(e: &ConnectError) -> &'static str {
    match e {
        ConnectError::BadCa(_) => "The CA certificate is not usable.",
        ConnectError::BadHost => "The host name is not valid.",
        ConnectError::Tcp => "Could not connect to the server.",
        ConnectError::Timeout => "The server did not answer in time.",
        ConnectError::Tls => "The TLS handshake failed or the certificate is not trusted.",
        ConnectError::Proxy(_) => "The Usenet proxy did not connect. Test it under Settings → Proxies.",
    }
}

fn client_message(e: &ClientError) -> String {
    match e {
        ClientError::Auth => "The server refused the user name or password.".into(),
        ClientError::Unavailable(code) => format!("The server is not accepting connections (status {code})."),
        ClientError::Busy(code) => format!(
            "The server is full or limiting connections right now (status {code}). Try again in a minute, \
             and check that max connections is not above what the plan allows."
        ),
        ClientError::Timeout => "The server did not answer in time.".into(),
        ClientError::Io(_) | ClientError::Protocol(_) => "The server did not answer as an NNTP server should.".into(),
    }
}

fn failed(message: impl Into<String>) -> TestOut {
    TestOut { ok: false, login_ms: None, round_trip_ms: None, message: message.into() }
}

/// Connects, logs in and sends `DATE`. Nothing is fetched and nothing is stored.
async fn run_test(st: &AppState, row: &ProviderRow) -> TestOut {
    let password = match st.key.decrypt(&row.password_enc, &db::password_aad(row.id)) {
        Ok(p) => p,
        Err(_) => {
            tracing::error!(provider = row.id, "stored provider password cannot be decrypted");
            return failed("The stored password cannot be read. Enter it again.");
        }
    };
    let Ok(password) = std::str::from_utf8(&password) else {
        return failed("The stored password cannot be read. Enter it again.");
    };
    let Ok(port) = u16::try_from(row.port) else { return failed("The port is not valid.") };
    let config = match tls_config(row.ca_pem.as_deref().map(str::as_bytes)) {
        Ok(c) => c,
        Err(e) => return failed(connect_message(&e)),
    };
    let started = Instant::now();
    let proxy = match super::proxies::usenet_endpoint(st).await {
        Ok(p) => p,
        Err(_) => return failed("The Usenet proxy cannot be read."),
    };
    let tls = match connect_via(proxy.as_deref(), &row.host, port, &config).await {
        Ok(s) => s,
        Err(e) => {
            tracing::info!(provider = row.id, error = %e, "usenet provider test: connect failed");
            return failed(connect_message(&e));
        }
    };
    let mut conn = match Connection::open(tls, Some((&row.username, password)), Timeouts::default()).await {
        Ok(c) => c,
        Err(e) => {
            tracing::info!(provider = row.id, error = %e, "usenet provider test: login failed");
            return failed(client_message(&e));
        }
    };
    let login_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let ping = Instant::now();
    if let Err(e) = conn.date().await {
        tracing::info!(provider = row.id, error = %e, "usenet provider test: DATE failed");
        return failed(client_message(&e));
    }
    let round_trip_ms = u64::try_from(ping.elapsed().as_millis()).unwrap_or(u64::MAX);
    conn.quit().await;
    TestOut {
        ok: true,
        login_ms: Some(login_ms),
        round_trip_ms: Some(round_trip_ms),
        message: "Connected and logged in.".into(),
    }
}

#[utoipa::path(
    post, path = "/api/v1/usenet/providers/{id}/test", tag = "usenet", params(("id" = i64, Path)),
    responses((status = 200, body = TestOut), (status = 404, body = ErrorBody)),
)]
pub async fn test_provider(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<TestOut>, ApiError> {
    let row = load(&st, id).await?;
    let out = tokio::time::timeout(TEST_DEADLINE, run_test(&st, &row))
        .await
        .unwrap_or_else(|_| failed("The server did not answer in time."));
    Ok(Json(out))
}

// ---- the connection guide --------------------------------------------------------------------

/// A quality tier with the bit rates it spans, in Mbit/s.
const TIERS: [(&str, u32, u32); 3] = [("1080p WEB-DL", 8, 15), ("1080p remux", 25, 40), ("4K remux", 60, 80)];
/// Readahead must outrun playback, so fetching targets this multiple of the bit rate.
const HEADROOM: f64 = 1.5;
/// Connections kept spare for hedged (repeated) requests.
const SPARE: u32 = 2;
/// A typical single-connection rate when none was measured, in MB/s.
const DEFAULT_MBPS: f64 = 0.75;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GuideQuery {
    /// Measured throughput of one connection in MB/s (0.1–50); default 0.75.
    pub mbps: Option<f64>,
}

#[derive(Serialize, ToSchema)]
pub struct GuideProvider {
    pub id: i64,
    pub name: String,
    pub priority: i64,
    pub max_connections: i64,
}

#[derive(Serialize, ToSchema)]
pub struct GuideTier {
    pub name: String,
    pub mbit_min: u32,
    pub mbit_max: u32,
    /// Connections one stream of this tier needs, at the lowest and the highest bit rate.
    pub connections_min: u32,
    pub connections_max: u32,
    /// Streams of this tier the configured primary connections carry at once (at the highest rate).
    pub streams: u32,
}

#[derive(Serialize, ToSchema)]
pub struct Guide {
    /// Enabled providers.
    pub providers: Vec<GuideProvider>,
    /// Connections of the enabled primary providers: what streams run on.
    pub total_connections: i64,
    /// Connections of enabled backup providers, used only when a primary lacks an article.
    pub backup_connections: i64,
    pub mbps_per_connection: f64,
    pub tiers: Vec<GuideTier>,
    /// Shown next to the connection counts.
    pub warning: String,
}

/// connections = ceil(1.5 × bit rate ÷ throughput of one connection) + 2 spare for hedging.
fn needed(mbit: u32, mbps: f64) -> u32 {
    let per_connection_mbit = mbps * 8.0;
    let n = (HEADROOM * f64::from(mbit) / per_connection_mbit).ceil();
    (n as u32).saturating_add(SPARE)
}

#[utoipa::path(
    get, path = "/api/v1/usenet/guide", tag = "usenet", params(GuideQuery),
    responses((status = 200, body = Guide), (status = 400, body = ErrorBody)),
)]
pub async fn guide(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<GuideQuery>,
) -> Result<Json<Guide>, ApiError> {
    let mbps = q.mbps.unwrap_or(DEFAULT_MBPS);
    if !mbps.is_finite() || !(0.1..=50.0).contains(&mbps) {
        return Err(invalid("Throughput per connection must be between 0.1 and 50 MB/s."));
    }
    let rows: Vec<ProviderRow> = db::list(&st.db).await?.into_iter().filter(|r| r.enabled).collect();
    let total: i64 = rows.iter().filter(|r| r.priority == 0).map(|r| r.max_connections).sum();
    let backup: i64 = rows.iter().filter(|r| r.priority != 0).map(|r| r.max_connections).sum();
    let tiers = TIERS
        .iter()
        .map(|&(name, lo, hi)| {
            let max = needed(hi, mbps);
            GuideTier {
                name: name.to_owned(),
                mbit_min: lo,
                mbit_max: hi,
                connections_min: needed(lo, mbps),
                connections_max: max,
                streams: u32::try_from(total).unwrap_or(0).checked_div(max).unwrap_or(0),
            }
        })
        .collect();
    Ok(Json(Guide {
        providers: rows.into_iter().map(|r| GuideProvider { id: r.id, name: r.name, priority: r.priority, max_connections: r.max_connections }).collect(),
        total_connections: total,
        backup_connections: backup,
        mbps_per_connection: mbps,
        tiers,
        warning: "predatarr and SABnzbd (and any other downloader) share your Usenet account. Your provider's connection limit \
                  applies to all of them together: if a download keeps every connection busy, streams stall. Keep the connections \
                  set here plus the ones SABnzbd uses at or below the limit of your account."
            .to_owned(),
    }))
}

/// How streaming behaves (docs/specs/streaming.md §17.4).
#[derive(Debug, Serialize, ToSchema)]
pub struct StreamSettings {
    /// Play XviD/DivX (MPEG-4 part 2) video by converting it to H.264 on the server. It uses CPU: about
    /// one core per converted stream. Off: those files are refused by name.
    pub convert_video: bool,
    /// Check a Usenet release's articles on these providers before Sonarr or Radarr get its NZB, and
    /// refuse a clearly incomplete one so they take the next release (indexer-proxy spec §5.8). Acts
    /// only while a provider is enabled.
    pub grab_check: bool,
    /// A cast link also works over plain http: for a TV on the local network that cannot trust
    /// predatarr's own certificate. The film then crosses the network unencrypted.
    pub cast_http: bool,
    /// The saved proxy every Usenet connection takes, and a stream's NZB fetch when its indexer has
    /// no proxy of its own; `null` = direct.
    pub proxy_id: Option<i64>,
    /// Streams one user may run at once (1 to 10).
    pub stream_per_user: i64,
    /// Streams the server runs at once, all users together (1 to 32).
    pub stream_total: i64,
    /// Seconds without a request after which a stream ends (30 to 3600).
    pub stream_idle_s: i64,
    /// Seconds a stream lives after its page was closed or reloaded (5 to 300).
    pub stream_detach_s: i64,
    /// Cap on what is downloaded from the Usenet providers, megabits per second; 0 = no cap.
    pub download_limit_mbps: i64,
    /// Cap on what is sent to players and downloads, megabits per second; 0 = no cap.
    pub serve_limit_mbps: i64,
    /// Days between automatic availability checks of the NZB library (0 to 365); 0 = off.
    pub library_check_days: i64,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StreamSettingsPatch {
    pub stream_per_user: Option<i64>,
    pub stream_total: Option<i64>,
    pub stream_idle_s: Option<i64>,
    pub stream_detach_s: Option<i64>,
    pub download_limit_mbps: Option<i64>,
    pub serve_limit_mbps: Option<i64>,
    pub library_check_days: Option<i64>,
    pub convert_video: Option<bool>,
    pub grab_check: Option<bool>,
    pub cast_http: Option<bool>,
    /// A proxy id sets it, `null` goes direct, absent keeps it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub proxy_id: Option<Option<i64>>,
}

async fn settings(st: &AppState) -> Result<StreamSettings, ApiError> {
    let l = db::stream_limits(&st.db).await?;
    Ok(StreamSettings {
        stream_per_user: l.per_user,
        stream_total: l.total,
        stream_idle_s: l.idle_s,
        stream_detach_s: l.detach_s,
        download_limit_mbps: l.download_mbps,
        serve_limit_mbps: l.serve_mbps,
        library_check_days: l.library_check_days,
        convert_video: db::convert_video(&st.db).await?,
        cast_http: db::cast_http(&st.db).await?,
        grab_check: db::grab_check(&st.db).await?,
        proxy_id: proxies::usenet_proxy(&st.db).await?.map(|p| p.id),
    })
}

#[utoipa::path(get, path = "/api/v1/usenet/settings", tag = "usenet", responses((status = 200, body = StreamSettings)))]
pub async fn get_settings(State(st): State<AppState>, _: Principal) -> Result<Json<StreamSettings>, ApiError> {
    Ok(Json(settings(&st).await?))
}

#[utoipa::path(
    patch, path = "/api/v1/usenet/settings", tag = "usenet", request_body = StreamSettingsPatch,
    responses((status = 200, body = StreamSettings), (status = 400, body = ErrorBody)),
)]
pub async fn patch_settings(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<StreamSettingsPatch>,
) -> Result<Json<StreamSettings>, ApiError> {
    // One patch at a time: the limits are read, merged and written back whole, so two forms saved
    // at once (a number on blur beside a switch) would otherwise undo each other.
    static PATCHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _held = PATCHING.lock().await;
    // Everything is checked before anything is written: a refused request changes nothing.
    if let Some(Some(id)) = req.proxy_id
        && proxies::get(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(invalid("That proxy does not exist."));
    }
    let mut limits = db::stream_limits(&st.db).await?;
    let before = limits;
    for (new, field, lo, hi) in [
        (req.stream_per_user, &mut limits.per_user, 1, 10),
        (req.stream_total, &mut limits.total, 1, 32),
        (req.stream_idle_s, &mut limits.idle_s, 30, 3600),
        (req.stream_detach_s, &mut limits.detach_s, 5, 300),
        (req.download_limit_mbps, &mut limits.download_mbps, 0, 100_000),
        (req.serve_limit_mbps, &mut limits.serve_mbps, 0, 100_000),
        (req.library_check_days, &mut limits.library_check_days, 0, 365),
    ] {
        if let Some(v) = new {
            if !(lo..=hi).contains(&v) {
                return Err(invalid("A stream limit or cap is outside its range."));
            }
            *field = v;
        }
    }
    if limits.per_user > limits.total {
        return Err(invalid("One user cannot have more streams than the server allows in all."));
    }
    if limits != before {
        db::set_stream_limits(&st.db, &limits).await?;
        if let Some(sessions) = st.streams.current().await {
            super::stream::apply_limits(&st, &sessions).await?;
        } else {
            // No registry yet: the serving cap does not wait for one.
            let bytes = u64::try_from(limits.serve_mbps).unwrap_or(0).saturating_mul(125_000);
            st.streams.serve().set_rate(bytes);
        }
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "stream_settings_updated",
            Some("stream_settings"),
            json!({
                "stream_per_user": limits.per_user, "stream_total": limits.total, "stream_idle_s": limits.idle_s,
                "stream_detach_s": limits.detach_s, "download_limit_mbps": limits.download_mbps,
                "serve_limit_mbps": limits.serve_mbps, "library_check_days": limits.library_check_days,
            }),
        )
        .await?;
    }
    if let Some(on) = req.convert_video {
        db::set_convert_video(&st.db, on).await?;
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "stream_settings_updated",
            Some("stream_settings"),
            json!({ "convert_video": on }),
        )
        .await?;
    }
    if let Some(on) = req.grab_check {
        db::set_grab_check(&st.db, on).await?;
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "stream_settings_updated",
            Some("stream_settings"),
            json!({ "grab_check": on }),
        )
        .await?;
    }
    if let Some(on) = req.cast_http {
        db::set_cast_http(&st.db, on).await?;
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "stream_settings_updated",
            Some("stream_settings"),
            json!({ "cast_http": on }),
        )
        .await?;
    }
    if let Some(proxy) = req.proxy_id {
        proxies::set_usenet_proxy(&st.db, proxy).await?;
        // A running stream must not keep the old path: that may be the direct one.
        st.streams.drop_all().await;
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "stream_settings_updated",
            Some("stream_settings"),
            json!({ "proxy_id": proxy }),
        )
        .await?;
    }
    Ok(Json(settings(&st).await?))
}

/// The enabled providers with their passwords opened, for the `/dl` completeness check
/// (indexer-proxy spec §5.8). `None` when there is none or one cannot be opened: the check is then
/// skipped, never the grab. Matches what a stream uses, so the registry is shared.
pub(crate) async fn provider_configs(st: &AppState) -> Option<Vec<crate::usenet::dialer::ProviderConfig>> {
    let proxy = super::proxies::usenet_endpoint(st).await.ok()?;
    let mut out = Vec::new();
    for r in db::list(&st.db).await.ok()?.into_iter().filter(|r| r.enabled) {
        let plain = st.key.decrypt(&r.password_enc, &db::password_aad(r.id)).ok()?;
        let password = crate::secrets::SecretString::from(String::from_utf8(plain.to_vec()).ok()?);
        let quota = r.quota_config();
        out.push(crate::usenet::dialer::ProviderConfig {
            name: r.name,
            host: r.host,
            port: u16::try_from(r.port).ok()?,
            username: r.username,
            password,
            ca_pem: r.ca_pem,
            max_connections: usize::try_from(r.max_connections).unwrap_or(1),
            pipeline_depth: usize::try_from(r.pipeline_depth).unwrap_or(1),
            backup: r.priority != 0,
            proxy: proxy.clone(),
            quota,
        });
    }
    (!out.is_empty()).then_some(out)
}
