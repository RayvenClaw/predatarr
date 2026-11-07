//! `/notifications`: where predatarr sends word of what needs attention
//! (docs/specs/notifications.md). A channel's address, token, password and recipients are accepted
//! on write and never returned; every principal is an admin in v1, so a valid session or API key is
//! the whole check.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::auth::audit;
use crate::db::notify::{self as db, ChannelRow, NewChannel, config_aad};
use crate::db::proxies;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::notify::channel::Config;
use crate::notify::{Kind, Sender, test_message};

const MAX_CHANNELS: i64 = 20;

/// The cap and the name are checked inside the write (see [`db::Refused`]).
fn refused(r: db::Refused) -> ApiError {
    match r {
        db::Refused::Full => ApiError::invalid("At most 20 channels can be set up."),
        db::Refused::NameTaken => ApiError::new(StatusCode::CONFLICT, "name_taken", "Another channel has that name."),
    }
}

#[derive(Serialize, ToSchema)]
pub struct ChannelOut {
    pub id: i64,
    pub name: String,
    /// `ntfy`, `webhook` or `email`.
    pub kind: String,
    /// The server it sends to, without a topic, path, token or address.
    pub summary: String,
    pub events: Vec<Kind>,
    pub enabled: bool,
    pub allow_http: bool,
    pub proxy_id: Option<i64>,
    pub last_sent_at: Option<i64>,
    /// The last send's failure code, until one goes through.
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<ChannelRow> for ChannelOut {
    fn from(r: ChannelRow) -> Self {
        Self {
            events: serde_json::from_str(&r.events).unwrap_or_default(),
            id: r.id,
            name: r.name,
            kind: r.kind,
            summary: r.summary,
            enabled: r.enabled,
            allow_http: r.allow_http,
            proxy_id: r.proxy_id,
            last_sent_at: r.last_sent_at,
            last_error: r.last_error,
            last_error_at: r.last_error_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelIn {
    pub name: String,
    /// What it is told about; each kind at most once.
    pub events: Vec<Kind>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Allow an `http://` address (a server on your own network). Off: https only.
    #[serde(default)]
    pub allow_http: bool,
    /// A saved proxy to send through. If it cannot be used, nothing is sent.
    pub proxy_id: Option<i64>,
    /// Write-only. Required for a new channel; omit to keep the stored one.
    pub config: Option<Config>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, ToSchema)]
pub struct NotifyTestResult {
    pub ok: bool,
    pub code: Option<String>,
    /// What happened, in words that are safe to show.
    pub message: String,
}

/// The words for a failure code. Never the receiver's own text: that can echo a token back.
pub fn explain(code: &str) -> &'static str {
    match code {
        "timeout" => "The server did not answer in time.",
        "unreachable" => "The server could not be reached.",
        "tls" => "The TLS connection failed: the certificate is not trusted or not for this name.",
        "proxy" | "proxy_unusable" => "The proxy could not be used, so nothing was sent.",
        "auth_failed" => "The server refused the login or token.",
        "auth_unsupported" => "The mail server offers no login this client speaks (PLAIN or LOGIN).",
        "no_starttls" => "The mail server does not offer STARTTLS. Use TLS or another port.",
        "rejected" => "The server refused the message.",
        "busy" => "The server is busy and asked to try later.",
        "redirected" => "The server answered with a redirect, which is not followed. Use the final address.",
        "server_error" => "The server failed to take the message.",
        "unreadable" => "The stored settings cannot be read with this secret key. Enter them again.",
        "protocol" => "The server's answer makes no sense.",
        _ => "Sending failed.",
    }
}

pub fn sender(st: &AppState) -> Sender {
    let origin = st.cfg.public_origin.as_ref().map(|o| format!("{o}{}", st.cfg.base_path.trim_end_matches('/')));
    Sender { db: st.db.clone(), key: st.key.clone(), http: st.http.clone(), origin }
}

async fn load(st: &AppState, id: i64) -> Result<ChannelRow, ApiError> {
    db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

fn checked_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Give the channel a name of 1–64 characters."));
    }
    Ok(name)
}

fn checked_events(events: &[Kind]) -> Result<String, ApiError> {
    let mut seen = Vec::new();
    for k in events {
        if seen.contains(k) {
            return Err(ApiError::invalid("Each event is chosen at most once."));
        }
        seen.push(*k);
    }
    serde_json::to_string(&seen).map_err(ApiError::internal)
}

async fn checked_proxy(st: &AppState, id: Option<i64>) -> Result<Option<i64>, ApiError> {
    match id {
        None => Ok(None),
        Some(id) => {
            proxies::get(&st.db, valid_id(id).map_err(|_| ApiError::invalid("That proxy does not exist."))?)
                .await?
                .ok_or_else(|| ApiError::invalid("That proxy does not exist."))?;
            Ok(Some(id))
        }
    }
}

/// Every channel.
#[utoipa::path(get, path = "/api/v1/notifications", tag = "notifications", responses((status = 200, body = Vec<ChannelOut>)))]
pub async fn list_channels(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ChannelOut>>, ApiError> {
    Ok(Json(db::list(&st.db).await?.into_iter().map(Into::into).collect()))
}

/// Adds a channel.
#[utoipa::path(
    post, path = "/api/v1/notifications", tag = "notifications", request_body = ChannelIn,
    responses((status = 201, body = ChannelOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_channel(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(body): ApiJson<ChannelIn>,
) -> Result<(StatusCode, Json<ChannelOut>), ApiError> {
    let name = checked_name(&body.name)?;
    let events = checked_events(&body.events)?;
    let proxy_id = checked_proxy(&st, body.proxy_id).await?;
    let mut config = body.config.ok_or_else(|| ApiError::invalid("Enter where the notifications go."))?;
    config.validate(body.allow_http).map_err(ApiError::invalid)?;
    let summary = config.summary();
    let new = NewChannel {
        name,
        kind: config.kind(),
        summary: &summary,
        events: &events,
        enabled: body.enabled,
        allow_http: body.allow_http,
        proxy_id,
    };
    let now = crate::now();
    let id = db::insert(&st.db, &new, MAX_CHANNELS, |id| st.key.encrypt(&config.to_json(), &config_aad(id)), now)
        .await?
        .map_err(refused)?;
    audit(
        &st.db,
        now,
        &principal.actor(),
        "notify_channel_created",
        Some(&format!("notify_channel:{id}")),
        json!({ "name": name }),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(load(&st, id).await?.into())))
}

/// Changes a channel. Without `config` the stored one stays, and must still pass under the new
/// `allow_http`.
#[utoipa::path(
    put, path = "/api/v1/notifications/{id}", tag = "notifications", params(("id" = i64, Path)), request_body = ChannelIn,
    responses((status = 200, body = ChannelOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_channel(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ChannelIn>,
) -> Result<Json<ChannelOut>, ApiError> {
    let row = load(&st, id).await?;
    let name = checked_name(&body.name)?;
    let events = checked_events(&body.events)?;
    let proxy_id = checked_proxy(&st, body.proxy_id).await?;
    // As for indexers: with `allow_http` a token or login may travel in the clear, and a proxy reads
    // a plain request whole. Only gaining a reader counts; going direct sends it to no one new.
    let reproxied = body.allow_http && proxy_id.is_some() && (proxy_id != row.proxy_id || !row.allow_http);
    if reproxied && body.config.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "config_required",
            "Enter the channel's settings again: they are needed when it goes through another proxy.",
        ));
    }
    let (mut config, fresh) = match body.config {
        Some(c) => (c, true),
        None => {
            let plain = st.key.decrypt(&row.config_enc, &config_aad(row.id)).map_err(|_| {
                ApiError::invalid("The stored settings cannot be read with this secret key. Enter them again.")
            })?;
            (Config::from_json(&plain).ok_or(ApiError::INTERNAL)?, false)
        }
    };
    if config.kind() != row.kind {
        return Err(ApiError::invalid("A channel keeps its kind. Add a new channel instead."));
    }
    config.validate(body.allow_http).map_err(ApiError::invalid)?;
    let summary = config.summary();
    let new = NewChannel {
        name,
        kind: config.kind(),
        summary: &summary,
        events: &events,
        enabled: body.enabled,
        allow_http: body.allow_http,
        proxy_id,
    };
    let sealed = fresh.then(|| st.key.encrypt(&config.to_json(), &config_aad(row.id)));
    let now = crate::now();
    if !db::update(&st.db, row.id, &new, sealed.as_deref(), now).await?.map_err(refused)? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "notify_channel_updated",
        Some(&format!("notify_channel:{}", row.id)),
        json!({ "name": name, "settings_changed": fresh }),
    )
    .await?;
    Ok(Json(load(&st, row.id).await?.into()))
}

#[utoipa::path(
    delete, path = "/api/v1/notifications/{id}", tag = "notifications", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_channel(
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
        "notify_channel_deleted",
        Some(&format!("notify_channel:{}", row.id)),
        json!({ "name": row.name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends a test message now, also on a channel that is switched off.
#[utoipa::path(
    post, path = "/api/v1/notifications/{id}/test", tag = "notifications", params(("id" = i64, Path)),
    responses((status = 200, body = NotifyTestResult), (status = 404, body = ErrorBody)),
)]
pub async fn test_channel(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<NotifyTestResult>, ApiError> {
    let row = load(&st, id).await?;
    let s = sender(&st);
    let msg = test_message(s.origin.as_deref(), crate::now());
    Ok(Json(match s.send(&row, &msg).await {
        Ok(()) => NotifyTestResult { ok: true, code: None, message: "Sent. Check that it arrived.".into() },
        Err(code) => NotifyTestResult { ok: false, code: Some(code.into()), message: explain(code).into() },
    }))
}
