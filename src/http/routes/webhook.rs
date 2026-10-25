//! `/api/v1/instances/{id}/webhook`: the *arr's `Webhook (predatarr)` connection
//! (docs/specs/arr-webhook.md §8). The secret is never returned.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::instances::load;
use crate::db::indexers as ixdb;
use crate::db::webhook::{self as db, WebhookRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::syncer::valid_proxy_url;
use crate::webhook::WebhookError;
use crate::webhook::plan::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookLevel {
    Off,
    On,
}

impl WebhookLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct WebhookEntry {
    /// `off`, `pending` (on, not synced yet), `synced`, `missing` (synced, but the *arr has no
    /// entry) or `error`.
    pub state: String,
    /// The *arr's id of the entry.
    pub arr_id: Option<i64>,
    pub last_synced_at: Option<i64>,
    /// The *arr's message or an error code from the last sync.
    pub last_error: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct WebhookOut {
    pub level: WebhookLevel,
    /// The address the *arr reaches predatarr at (shared with index sync).
    pub address: Option<String>,
    /// What the *arr calls: `<address>/hooks/<instance id>`.
    pub hook_url: Option<String>,
    pub secret_set: bool,
    pub rotated_at: Option<i64>,
    pub entry: WebhookEntry,
    pub last_event_at: Option<i64>,
    pub last_event_type: Option<String>,
    pub last_test_at: Option<i64>,
    pub events_received: i64,
    pub events_ignored: i64,
}

fn out(row: Option<WebhookRow>, address: Option<String>, instance_id: i64) -> WebhookOut {
    let on = row.as_ref().is_some_and(|r| r.level == "on");
    let state = match &row {
        _ if !on => "off",
        Some(r) if r.last_sync_error.is_some() => "error",
        Some(r) if r.arr_notification_id.is_some() => "synced",
        Some(r) if r.last_synced_at.is_none() => "pending",
        _ => "missing",
    };
    let hook_url = address.as_ref().map(|a| format!("{a}/hooks/{instance_id}"));
    let r = row.as_ref();
    WebhookOut {
        level: if on { WebhookLevel::On } else { WebhookLevel::Off },
        address,
        hook_url,
        secret_set: r.is_some_and(|r| r.secret_enc.is_some()),
        rotated_at: r.and_then(|r| r.rotated_at),
        entry: WebhookEntry {
            state: state.to_owned(),
            arr_id: r.and_then(|r| r.arr_notification_id),
            last_synced_at: r.and_then(|r| r.last_synced_at),
            last_error: r.and_then(|r| r.last_sync_error.clone()),
        },
        last_event_at: r.and_then(|r| r.last_event_at),
        last_event_type: r.and_then(|r| r.last_event_type.clone()),
        last_test_at: r.and_then(|r| r.last_test_at),
        events_received: r.map_or(0, |r| r.events_received),
        events_ignored: r.map_or(0, |r| r.events_ignored),
    }
}

async fn state_of(st: &AppState, instance_id: i64) -> Result<WebhookOut, ApiError> {
    let address = st.webhooks.address(instance_id).await?;
    Ok(out(db::get(&st.db, instance_id).await?, address, instance_id))
}

fn error(e: WebhookError) -> ApiError {
    match e {
        WebhookError::NotFound => ApiError::NOT_FOUND,
        WebhookError::AddressRequired => ApiError::new(
            StatusCode::BAD_REQUEST,
            "address_required",
            "Set the address the *arr reaches predatarr at (for example http://predatarr:9797).",
        ),
        WebhookError::NameTaken => ApiError::new(
            StatusCode::CONFLICT,
            "name_taken",
            "The *arr already has a connection named \"Webhook (predatarr)\" that predatarr did not make. Rename it there.",
        ),
        WebhookError::Arr(code) => {
            ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written.")
        }
        WebhookError::Rejected(_) | WebhookError::Internal => ApiError::INTERNAL,
    }
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/webhook", tag = "webhook", params(("id" = i64, Path)),
    responses((status = 200, body = WebhookOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_webhook(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<WebhookOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(state_of(&st, inst.id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookIn {
    pub level: WebhookLevel,
    /// The address the *arr reaches predatarr at; also index sync's. Left out: unchanged.
    #[serde(default)]
    pub address: Option<String>,
}

#[utoipa::path(
    put, path = "/api/v1/instances/{id}/webhook", tag = "webhook", params(("id" = i64, Path)),
    request_body = WebhookIn,
    responses((status = 200, body = WebhookOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_webhook(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<WebhookIn>,
) -> Result<Json<WebhookOut>, ApiError> {
    let inst = load(&st, id).await?;
    let now = crate::now();
    let mut address_changed = false;
    if let Some(raw) = req.address.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        let address = valid_proxy_url(raw)
            .ok_or_else(|| ApiError::invalid("The address is not a valid http(s) URL without credentials or query."))?;
        let sync = ixdb::get_sync(&st.db, inst.id).await?;
        if sync.as_ref().and_then(|s| s.proxy_url.as_deref()) != Some(address.as_str()) {
            let (level, drift, purge) =
                sync.map_or(("off".to_owned(), 6, true), |s| (s.level, s.drift_check_hours, s.purge_before_hunt));
            ixdb::put_sync(&st.db, inst.id, &level, Some(&address), drift, purge, now).await?;
            address_changed = true;
        }
    }
    if req.level == WebhookLevel::On && st.webhooks.address(inst.id).await?.is_none() {
        return Err(error(WebhookError::AddressRequired));
    }
    db::set_level(&st.db, inst.id, req.level.as_str(), now).await?;
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "webhook_configured",
        Some(&format!("instance:{}", inst.id)),
        json!({ "level": req.level.as_str(), "address_changed": address_changed }),
    )
    .await?;
    if address_changed {
        // Index sync's entries point at the same address.
        st.indexers.request_sync();
    }
    st.webhooks.request_sync(inst.id, principal.actor());
    Ok(Json(state_of(&st, inst.id).await?))
}

#[derive(Serialize, ToSchema)]
pub struct WebhookPreview {
    /// `create`, `update`, `delete` or `none`.
    pub action: String,
    /// Fields an update would change (`password` when the secret changed).
    pub changes: Vec<String>,
    /// Names of the *arr's connections predatarr did not make. It never touches them.
    pub unmanaged: Vec<String>,
    /// Why nothing can be done: `address_required` or `name_taken`.
    pub blocked: Option<String>,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/webhook/preview", tag = "webhook", params(("id" = i64, Path)),
    responses((status = 200, body = WebhookPreview), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn webhook_preview(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<WebhookPreview>, ApiError> {
    let inst = load(&st, id).await?;
    let p = st.webhooks.preview(inst.id).await.map_err(error)?;
    // With the webhook off, the plan shows what switching on would do.
    let (action, changes) = match p.plan.actions.first() {
        Some(Action::Create) => ("create", vec![]),
        Some(Action::Update { changes, .. }) => ("update", changes.clone()),
        Some(Action::Delete { .. }) => ("delete", vec![]),
        None => ("none", vec![]),
    };
    let blocked = if p.hook_url.is_none() { Some("address_required") } else { p.plan.blocked };
    let action = if blocked.is_some() { "none" } else { action };
    Ok(Json(WebhookPreview {
        action: action.to_owned(),
        changes,
        unmanaged: p.plan.unmanaged,
        blocked: blocked.map(str::to_owned),
    }))
}

#[derive(Serialize, ToSchema)]
pub struct WebhookSyncOut {
    pub ok: bool,
    /// `create`, `update`, `delete` or `none`.
    pub action: String,
    pub arr_id: Option<i64>,
    /// The *arr's message when it refused the write.
    pub error: Option<String>,
}

fn sync_out(r: Result<crate::webhook::Outcome, WebhookError>) -> Result<Json<WebhookSyncOut>, ApiError> {
    match r {
        Ok(o) => Ok(Json(WebhookSyncOut { ok: true, action: o.action.to_owned(), arr_id: o.arr_id, error: None })),
        Err(WebhookError::Rejected(msg)) => {
            Ok(Json(WebhookSyncOut { ok: false, action: "none".into(), arr_id: None, error: Some(msg) }))
        }
        Err(e) => Err(error(e)),
    }
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/webhook/sync", tag = "webhook", params(("id" = i64, Path)),
    responses((status = 200, body = WebhookSyncOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn sync_webhook(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<WebhookSyncOut>, ApiError> {
    let inst = load(&st, id).await?;
    sync_out(st.webhooks.sync(inst.id, &principal.actor()).await)
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/webhook/rotate", tag = "webhook", params(("id" = i64, Path)),
    responses((status = 200, body = WebhookSyncOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn rotate_webhook(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<WebhookSyncOut>, ApiError> {
    let inst = load(&st, id).await?;
    sync_out(st.webhooks.rotate(inst.id, &principal.actor()).await)
}
