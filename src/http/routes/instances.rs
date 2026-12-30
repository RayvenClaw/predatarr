//! `/instances`: Radarr/Sonarr connections, their settings, tags, assignments,
//! preflight and sync control.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::arr::models::Tag;
use crate::arr::{ArrClient, ArrError, ArrKind, validate_base_url};
use crate::db::hunts;
use crate::db::items as item_db;
use crate::db::library::{self as db, AssignmentRow, InstanceRow, NewInstance};
use crate::http::auth::Principal;
use crate::http::routes::bazarr::BazarrOut;
use crate::http::routes::hunts::{HuntOut, hunt_out};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::hunt::preflight::{Preflight, PreflightReport};
use crate::hunt::sync::{Meta, SyncReport, check_status};
use crate::hunt::{Control, Event, Resolver, RunState, SeriesType};
use crate::lang::Lang;
use crate::secrets::SecretString;
use crate::settings::{ArrWriteMode, FilterMode, InstanceSettings, SubtitleFix};

const NAME_MAX: usize = 64;
const KEY_MAX: usize = 128;
const MAX_OVERRIDES: usize = 100;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InstanceCreate {
    pub kind: ArrKind,
    pub name: String,
    pub base_url: String,
    /// Write-only; never returned.
    pub api_key: String,
    #[serde(default)]
    pub allow_http: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Partial settings over the defaults.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub settings: Option<serde_json::Value>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InstancePatch {
    pub name: Option<String>,
    /// Changing the URL requires sending `api_key` again.
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub allow_http: Option<bool>,
    pub enabled: Option<bool>,
    #[schema(value_type = Option<Object>)]
    pub settings: Option<serde_json::Value>,
}

#[derive(Serialize, ToSchema)]
pub struct LastSync {
    pub at: Option<i64>,
    pub ok: Option<bool>,
    pub error: Option<String>,
    pub report: Option<SyncReport>,
}

#[derive(Serialize, ToSchema)]
pub struct HuntStatus {
    /// Search units spent in the last hour / 24 hours (sliding windows).
    pub units_last_hour: i64,
    pub units_last_day: i64,
    pub hourly_cap: u32,
    pub daily_cap: u32,
    /// Real upgrades in the last 24 hours, vs. daily_upgrade_cap: releases the
    /// cycle's searches grabbed for items with a file, imported or still downloading.
    pub upgrades_last_day: i64,
    /// Of those, the ones still downloading.
    pub upgrades_downloading: i64,
    pub daily_upgrade_cap: u32,
    /// The *arr download queue size when last checked.
    pub queue_total: Option<i64>,
    /// Bytes still to download in the *arr queue when last checked (downloads a person left
    /// alone are included here; the hunt's byte gate leaves them out).
    pub queue_bytes: Option<i64>,
    pub queue_checked_at: Option<i64>,
    pub last_cycle_at: Option<i64>,
    pub consecutive_failures: i64,
    /// Error code of the last cycle, if it failed (e.g. `instance_auth_failed`).
    pub last_cycle_error: Option<String>,
    /// The command predatarr is waiting on, if any.
    pub outstanding: Option<HuntOut>,
    /// False while the schedule window keeps the cycle from sending commands.
    pub schedule_open: bool,
    /// When `schedule_open` next flips (Unix seconds); `null` without a window.
    pub schedule_changes_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct InstanceOut {
    pub id: i64,
    pub kind: ArrKind,
    pub name: String,
    pub base_url: String,
    pub allow_http: bool,
    pub enabled: bool,
    /// The API key itself is never returned.
    pub api_key_set: bool,
    pub paused_reason: Option<String>,
    /// With `paused_reason` `auth_failed`: when predatarr tries the key again (Unix seconds; 1 h,
    /// 6 h, then 24 h after each refusal in a row). `null`: at the worker's next pass.
    pub auth_retry_at: Option<i64>,
    pub version: Option<String>,
    pub settings: InstanceSettings,
    pub items: i64,
    pub run: RunState,
    pub last_sync: LastSync,
    pub hunt: HuntStatus,
    /// The Bazarr connection used for subtitles, if any.
    pub bazarr: BazarrOut,
    /// The *arr's own health checks, counted (docs/specs/arr-health.md §6).
    pub health: HealthSummary,
    /// When the *arr's setup (profiles, formats, indexers, download clients) last changed, and what
    /// a re-arm of the given-up items would cover (SPEC §5.4).
    pub setup_change: Option<SetupChange>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct SetupChange {
    /// Unix seconds of the sync that saw the change.
    pub at: i64,
    /// Given-up items (exhausted or looping) are waiting for a person to re-arm them.
    pub pending: bool,
    /// Items the re-arm covers: exhausted and looping ones. Counted while `pending`.
    pub given_up: i64,
}

#[derive(Serialize, ToSchema)]
pub struct HealthSummary {
    pub errors: usize,
    pub warnings: usize,
    /// Automatic searches are held back: the *arr says it cannot search or has no working
    /// download client.
    pub gate: bool,
    /// Why: `indexers` or `download_client`.
    pub gate_reason: Option<String>,
    /// The first error or warning about searching, downloading or importing.
    pub first: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionTest {
    pub kind: ArrKind,
    pub base_url: String,
    /// Omit to test with the stored key of `instance_id` (same URL only).
    pub api_key: Option<String>,
    #[serde(default)]
    pub allow_http: bool,
    pub instance_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct TestResult {
    pub ok: bool,
    pub version: Option<String>,
    pub code: Option<String>,
    pub message: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct TagOut {
    pub id: i64,
    pub label: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TagRule {
    pub tag_id: i64,
    /// Only series of this type (Sonarr); absent or `null` for every type.
    #[serde(default)]
    pub series_type: Option<SeriesType>,
    /// `null` excludes items with this tag.
    pub target_id: Option<i64>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TypeDefault {
    pub series_type: SeriesType,
    /// `null` excludes series of this type.
    pub target_id: Option<i64>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Assignments {
    /// Target for items no override and no type default matches; `null` excludes them.
    pub default_target_id: Option<i64>,
    /// Sonarr: the target of one series type (standard, daily, anime) when no override matches,
    /// before the default. A type not listed uses the default.
    #[serde(default)]
    pub type_defaults: Vec<TypeDefault>,
    /// Checked in order; the first tag the item carries wins. An override limited to a series type
    /// only applies to series of that type.
    pub overrides: Vec<TagRule>,
}

pub(crate) fn arr_error(e: &ArrError) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, e.code(), e.message())
}

fn validate_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Name must be 1–64 characters without control characters."));
    }
    Ok(name.to_owned())
}

pub(crate) fn validate_key(key: &str) -> Result<(), ApiError> {
    let ok = !key.is_empty() && key.len() <= KEY_MAX && key.bytes().all(|b| b.is_ascii_graphic());
    if ok { Ok(()) } else { Err(ApiError::invalid("The API key must be 1–128 printable characters.")) }
}

pub(crate) fn url_error(msg: &'static str) -> ApiError {
    ApiError::invalid(msg)
}

async fn to_out(st: &AppState, row: InstanceRow) -> Result<InstanceOut, ApiError> {
    let cp = db::get_checkpoint(&st.db, row.id).await?;
    let items = db::item_count(&st.db, row.id).await?;
    let settings = InstanceSettings::from_db(&row.settings_json);
    let now = crate::now();
    let hcp = hunts::hunt_checkpoint(&st.db, row.id).await?;
    let oldest_open = hunts::open_hunts(&st.db, row.id).await?.into_iter().take(1).collect();
    let outstanding = hunt_out(st, oldest_open, super::hunts::ITEMS_SHOWN).await?.into_iter().next();
    let (imported, downloading) = crate::db::outcomes::upgrade_grabs(&st.db, row.id, now - 86_400).await?;
    let hunt = HuntStatus {
        units_last_hour: hunts::units_since(&st.db, row.id, now - 3600).await?,
        units_last_day: hunts::units_since(&st.db, row.id, now - 86_400).await?,
        hourly_cap: settings.hourly_search_cap,
        daily_cap: settings.daily_search_cap,
        upgrades_last_day: imported + downloading,
        upgrades_downloading: downloading,
        daily_upgrade_cap: settings.daily_upgrade_cap,
        queue_total: hcp.queue_total,
        queue_bytes: hcp.queue_bytes,
        queue_checked_at: hcp.queue_checked_at,
        last_cycle_at: hcp.last_cycle_at,
        consecutive_failures: hcp.consecutive_failures,
        last_cycle_error: hcp.last_cycle_error,
        outstanding,
        schedule_open: settings.hunting_allowed(now),
        schedule_changes_at: settings.next_window_change(now),
    };
    let (checks, _) = crate::arrcfg::stored_health(st.hunt.deps(), row.id).await.map_err(|_| ApiError::INTERNAL)?;
    let config = db::get_config(&st.db, row.id).await?;
    let setup_change = match config.config_changed_at {
        Some(at) => Some(SetupChange {
            at,
            pending: config.rearm_pending,
            given_up: if config.rearm_pending { hunts::given_up(&st.db, row.id).await? } else { 0 },
        }),
        None => None,
    };
    let gate = crate::arrcfg::health::gate(&checks, &settings);
    let health = HealthSummary {
        errors: checks.iter().filter(|c| c.kind == "error").count(),
        warnings: checks.iter().filter(|c| c.kind == "warning").count(),
        gate: gate.is_some(),
        gate_reason: gate.map(|g| g.as_str().to_owned()),
        first: checks
            .iter()
            .filter(|c| c.kind != "notice" && crate::arrcfg::health::affects(&c.source) != "other")
            .map(|c| c.message.clone())
            .next(),
    };
    Ok(InstanceOut {
        id: row.id,
        kind: ArrKind::parse(&row.kind).unwrap_or(ArrKind::Radarr),
        name: row.name,
        base_url: row.base_url,
        allow_http: row.allow_http,
        enabled: row.enabled,
        api_key_set: !row.api_key_enc.is_empty(),
        auth_retry_at: if row.paused_reason.as_deref() == Some("auth_failed") { row.auth_retry_at } else { None },
        paused_reason: row.paused_reason,
        version: row.version,
        settings,
        items,
        run: st.hunt.run_state(row.id),
        hunt,
        bazarr: BazarrOut::from_row(crate::db::bazarr::get(&st.db, row.id).await?),
        health,
        setup_change,
        last_sync: LastSync {
            at: cp.last_full_sync_at,
            ok: cp.last_sync_ok,
            error: cp.last_sync_error,
            report: cp.last_sync_report.as_deref().and_then(|r| serde_json::from_str(r).ok()),
        },
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

pub(crate) async fn load(st: &AppState, id: i64) -> Result<InstanceRow, ApiError> {
    db::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

#[utoipa::path(get, path = "/api/v1/instances", tag = "instances", responses((status = 200, body = [InstanceOut])))]
pub async fn list_instances(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<InstanceOut>>, ApiError> {
    let mut out = Vec::new();
    for row in db::list_instances(&st.db).await? {
        out.push(to_out(&st, row).await?);
    }
    Ok(Json(out))
}

#[utoipa::path(
    post, path = "/api/v1/instances", tag = "instances", request_body = InstanceCreate,
    responses((status = 201, body = InstanceOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_instance(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<InstanceCreate>,
) -> Result<(StatusCode, Json<InstanceOut>), ApiError> {
    let name = validate_name(&req.name)?;
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    validate_key(&req.api_key)?;
    let settings = match &req.settings {
        Some(patch) => InstanceSettings::default().patched(patch).map_err(ApiError::invalid)?,
        None => InstanceSettings::default(),
    };
    settings_fit(req.kind, &settings)?;
    require_bazarr(&st.db, None, &settings).await?;
    let settings_json = serde_json::to_string(&settings).map_err(ApiError::internal)?;
    let new = NewInstance {
        kind: req.kind.as_str(),
        name: &name,
        base_url: url.as_str(),
        allow_http: req.allow_http,
        enabled: req.enabled,
        settings_json: &settings_json,
    };
    let key = st.key.clone();
    let api_key = req.api_key;
    let inserted =
        db::insert_instance(&st.db, &new, |id| key.encrypt(api_key.as_bytes(), &db::api_key_aad(id)), crate::now())
            .await?;
    let Some(id) = inserted else {
        // A taken name says so first; otherwise the install is full.
        let taken = db::list_instances(&st.db).await?.iter().any(|i| i.name.eq_ignore_ascii_case(&name));
        if !taken && db::counts(&st.db).await?.0 >= db::MAX_INSTANCES {
            return Err(ApiError::invalid("predatarr holds at most 50 instances: delete one first."));
        }
        return Err(ApiError::new(StatusCode::CONFLICT, "name_taken", "An instance with this name exists."));
    };
    audit(&st, &principal, "instance_created", id, json!({ "kind": req.kind, "name": name })).await?;
    st.hunt.start(id);
    crate::titles::changed();
    crate::filter::instance_changed(id);
    let row = load(&st, id).await?;
    Ok((StatusCode::CREATED, Json(to_out(&st, row).await?)))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = InstanceOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_instance(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<InstanceOut>, ApiError> {
    let row = load(&st, id).await?;
    Ok(Json(to_out(&st, row).await?))
}

#[utoipa::path(
    patch, path = "/api/v1/instances/{id}", tag = "instances", params(("id" = i64, Path)),
    request_body = InstancePatch,
    responses((status = 200, body = InstanceOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn update_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<InstancePatch>,
) -> Result<Json<InstanceOut>, ApiError> {
    // Read, patch and write back in one write transaction: the write covers every column, so two
    // overlapping patches (the settings form and the enable switch), or a patch beside a pause,
    // otherwise undid each other.
    let mut tx = crate::db::begin_write(&st.db).await?;
    let mut row = db::get_instance(&mut *tx, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let mut changed = Vec::new();
    if let Some(name) = &req.name {
        row.name = validate_name(name)?;
        changed.push("name");
    }
    let allow_http = req.allow_http.unwrap_or(row.allow_http);
    let new_url = match &req.base_url {
        Some(u) => validate_base_url(u, allow_http).map_err(url_error)?.to_string(),
        None => validate_base_url(&row.base_url, allow_http).map_err(url_error)?.to_string(),
    };
    // A stored key never follows the instance to a different server.
    if new_url != row.base_url && req.api_key.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "api_key_required",
            "Changing the URL requires entering the API key again.",
        ));
    }
    if new_url != row.base_url {
        changed.push("base_url");
    }
    row.base_url = new_url;
    row.allow_http = allow_http;
    if let Some(key) = &req.api_key {
        validate_key(key)?;
        row.api_key_enc = st.key.encrypt(key.as_bytes(), &db::api_key_aad(row.id));
        // A new key is the fix for `auth_failed`.
        if row.paused_reason.as_deref() == Some("auth_failed") {
            row.paused_reason = None;
        }
        changed.push("api_key");
    }
    if let Some(enabled) = req.enabled {
        row.enabled = enabled;
        changed.push("enabled");
    }
    // Evaluation reads only these two settings; re-evaluating a large library on any other
    // change read and diffed every item and finding for seconds inside the request.
    let mut policy_changed = false;
    if let Some(patch) = &req.settings {
        let prev = InstanceSettings::from_db(&row.settings_json);
        let next = prev.patched(patch).map_err(ApiError::invalid)?;
        policy_changed = (prev.monitored_only, prev.skip_unreleased) != (next.monitored_only, next.skip_unreleased);
        settings_fit(ArrKind::parse(&row.kind).ok_or(ApiError::INTERNAL)?, &next)?;
        require_bazarr(&mut *tx, Some(row.id), &next).await?;
        row.settings_json = serde_json::to_string(&next).map_err(ApiError::internal)?;
        changed.push("settings");
    }
    if !db::update_instance(&mut *tx, &row, crate::now()).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "name_taken", "An instance with this name exists."));
    }
    tx.commit().await?;
    audit(&st, &principal, "instance_updated", row.id, json!({ "fields": changed })).await?;
    crate::titles::changed();
    crate::filter::instance_changed(row.id);
    st.hunt.start(row.id);
    st.hunt.send(row.id, Control::Reload);
    if policy_changed {
        st.hunt.evaluate_soon(vec![row.id]).await.map_err(ApiError::internal)?;
    }
    let row = load(&st, id).await?;
    Ok(Json(to_out(&st, row).await?))
}

#[utoipa::path(
    delete, path = "/api/v1/instances/{id}", tag = "instances", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    st.hunt.stop(row.id);
    let lock = st.hunt.lock_for(row.id);
    let _guard = lock.lock().await;
    db::delete_instance(&st.db, row.id).await?;
    audit(&st, &principal, "instance_deleted", row.id, json!({ "name": row.name })).await?;
    crate::titles::changed();
    crate::filter::instance_changed(row.id);
    Ok(StatusCode::NO_CONTENT)
}

async fn run_test(client: &ArrClient) -> TestResult {
    match check_status(client).await {
        Ok(status) => TestResult { ok: true, version: Some(status.version), code: None, message: None },
        Err(e) => {
            tracing::info!(error = %e, "instance connection test failed");
            TestResult { ok: false, version: None, code: Some(e.code().into()), message: Some(e.message().into()) }
        }
    }
}

/// Test a connection before saving it (or with the stored key of an instance).
#[utoipa::path(
    post, path = "/api/v1/instances/test", tag = "instances", request_body = ConnectionTest,
    responses((status = 200, body = TestResult), (status = 400, body = ErrorBody)),
)]
pub async fn test_draft(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<ConnectionTest>,
) -> Result<Json<TestResult>, ApiError> {
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    let key: SecretString = match (&req.api_key, req.instance_id) {
        (Some(k), _) => {
            validate_key(k)?;
            k.clone().into()
        }
        (None, Some(id)) => {
            let row = load(&st, id).await?;
            if row.base_url != url.as_str() {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "api_key_required",
                    "Changing the URL requires entering the API key again.",
                ));
            }
            stored_key(&st, &row)?
        }
        (None, None) => return Err(ApiError::invalid("api_key is required.")),
    };
    let client = ArrClient::new(&st.http, req.kind, url, key);
    Ok(Json(run_test(&client).await))
}

fn stored_key(st: &AppState, row: &InstanceRow) -> Result<SecretString, ApiError> {
    let plain = st.key.decrypt(&row.api_key_enc, &db::api_key_aad(row.id)).map_err(ApiError::internal)?;
    String::from_utf8(plain.to_vec()).map(SecretString::from).map_err(ApiError::internal)
}

pub(crate) fn client_for(st: &AppState, row: &InstanceRow) -> Result<ArrClient, ApiError> {
    let kind = ArrKind::parse(&row.kind).ok_or(ApiError::INTERNAL)?;
    let url = validate_base_url(&row.base_url, row.allow_http).map_err(ApiError::internal)?;
    Ok(ArrClient::new(&st.http, kind, url, stored_key(st, row)?))
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/test", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = TestResult), (status = 404, body = ErrorBody)),
)]
pub async fn test_instance(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<TestResult>, ApiError> {
    let row = load(&st, id).await?;
    let client = client_for(&st, &row)?;
    let result = run_test(&client).await;
    if let Some(v) = &result.version {
        crate::hunt::sync::note_version(&st.db, row.id, v).await?;
    }
    Ok(Json(result))
}

/// Start a full sync now. Returns at once; poll the instance for progress.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/sync", tag = "instances", params(("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn sync_instance(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !row.enabled || row.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    st.hunt.request_sync(row.id);
    Ok(StatusCode::ACCEPTED)
}

/// Accept a library answer the sync held back because it had far fewer items than are stored, and
/// apply it with a sync now. 409 `nothing_held` when no answer is held.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/accept-library", tag = "instances", params(("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn accept_library(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !db::confirm_held(&st.db, row.id).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "nothing_held", "No library answer is held back."));
    }
    audit(&st, &principal, "instance_library_accepted", row.id, json!({})).await?;
    st.hunt.request_sync(row.id);
    Ok(StatusCode::ACCEPTED)
}

/// Start a hunt cycle now, ahead of the schedule. Returns at once; the cycle
/// plans and sends searches under the usual caps and schedule window.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/hunt", tag = "instances", params(("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn hunt_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !row.enabled || row.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    if !InstanceSettings::from_db(&row.settings_json).hunting_enabled {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "hunting_disabled",
            "Hunting is turned off for this instance.",
        ));
    }
    audit(&st, &principal, "instance_hunt_started", row.id, json!({})).await?;
    st.hunt.start(row.id);
    st.hunt.send(row.id, Control::Cycle);
    Ok(StatusCode::ACCEPTED)
}

#[derive(Serialize, ToSchema)]
pub struct ResetExhaustedResult {
    /// Exhausted and looping items given another chance.
    pub affected: u64,
}

/// Give every exhausted or looping item of the instance another chance now: attempts and cooldown are
/// cleared, and the next cycles hunt them again under the usual caps. Works on the whole library
/// at once, however large; resetting items one by one goes through `/items/actions`.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/reset-exhausted", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = ResetExhaustedResult), (status = 404, body = ErrorBody)),
)]
pub async fn reset_exhausted(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ResetExhaustedResult>, ApiError> {
    let row = load(&st, id).await?;
    let affected = hunts::reset_exhausted(&st.db, row.id, crate::now()).await?;
    db::clear_rearm_pending(&st.db, row.id).await?;
    audit(&st, &principal, "instance_exhausted_reset", row.id, json!({ "affected": affected })).await?;
    if affected > 0 {
        // Statuses and counts changed: every open GUI refetches them.
        let _ = st.hunt.events.send(Event::ItemsUpdated { instance_id: row.id });
    }
    Ok(Json(ResetExhaustedResult { affected }))
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/pause", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = InstanceOut), (status = 404, body = ErrorBody)),
)]
pub async fn pause_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<InstanceOut>, ApiError> {
    let row = load(&st, id).await?;
    db::set_paused(&st.db, row.id, Some("user")).await?;
    audit(&st, &principal, "instance_paused", row.id, json!({})).await?;
    st.hunt.send(row.id, Control::Reload);
    Ok(Json(to_out(&st, load(&st, id).await?).await?))
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/resume", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = InstanceOut), (status = 404, body = ErrorBody)),
)]
pub async fn resume_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<InstanceOut>, ApiError> {
    let row = load(&st, id).await?;
    db::set_paused(&st.db, row.id, None).await?;
    audit(&st, &principal, "instance_resumed", row.id, json!({})).await?;
    st.hunt.start(row.id);
    st.hunt.send(row.id, Control::Reload);
    Ok(Json(to_out(&st, load(&st, id).await?).await?))
}

/// What a detach would take back from the *arr (SPEC §7.15). Reads only.
#[utoipa::path(
    get, path = "/api/v1/instances/{id}/detach", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = crate::detach::DetachReport), (status = 404, body = ErrorBody)),
)]
pub async fn detach_preview(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<crate::detach::DetachReport>, ApiError> {
    let row = load(&st, id).await?;
    Ok(Json(crate::detach::detach(&st, &row, false, "preview").await))
}

/// Take back what predatarr wrote to the *arr, in one step, and pause the instance (`detached`).
/// A part that fails is reported with its code; the others still run.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/detach", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = crate::detach::DetachReport), (status = 404, body = ErrorBody)),
)]
pub async fn detach_instance(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<crate::detach::DetachReport>, ApiError> {
    let row = load(&st, id).await?;
    let report = crate::detach::detach(&st, &row, true, &principal.actor()).await;
    let _ = st.hunt.events.send(Event::InstanceStatus { instance_id: row.id });
    Ok(Json(report))
}

async fn meta(st: &AppState, id: i64) -> Result<Meta, ApiError> {
    Ok(Meta::from_cache(db::get_cache(&st.db, id).await?.as_ref()))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/tags", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = [TagOut]), (status = 404, body = ErrorBody)),
)]
pub async fn instance_tags(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<Vec<TagOut>>, ApiError> {
    let row = load(&st, id).await?;
    let mut tags: Vec<TagOut> =
        meta(&st, row.id).await?.tags.into_iter().map(|Tag { id, label }| TagOut { id, label }).collect();
    tags.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(Json(tags))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/preflight", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = PreflightReport), (status = 404, body = ErrorBody)),
)]
pub async fn instance_preflight(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<PreflightReport>, ApiError> {
    let row = load(&st, id).await?;
    let resolver = Resolver::load(&st.db, row.id).await?;
    let mut langs: Vec<Lang> = resolver.targets().flat_map(|t| t.audio_langs(None)).collect();
    langs.extend(item_db::violating_originals(&st.db, row.id).await?.iter().filter_map(|l| Lang::parse(l)));
    langs.sort();
    langs.dedup();
    let wants_external = resolver.targets().any(|t| t.wants_external_subs());
    let counts: HashMap<i64, i64> = item_db::profile_counts(&st.db, row.id).await?.into_iter().collect();
    let held = crate::hunt::preflight::held_by_revision(&st.db, row.id).await?;
    let preflight = Preflight::new(&meta(&st, row.id).await?).for_kind(&row.kind).with_held_by_revision(held);
    Ok(Json(preflight.report(&langs, &counts, wants_external)))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/assignments", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = Assignments), (status = 404, body = ErrorBody)),
)]
pub async fn get_assignments(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<Assignments>, ApiError> {
    let row = load(&st, id).await?;
    let rows = db::assignments(&st.db, row.id).await?;
    let default_target_id =
        rows.iter().find(|r| r.arr_tag_id.is_none() && r.series_type.is_none()).and_then(|r| r.target_id);
    let type_defaults = rows
        .iter()
        .filter(|r| r.arr_tag_id.is_none())
        .filter_map(|r| {
            Some(TypeDefault { series_type: SeriesType::of(r.series_type.as_deref())?, target_id: r.target_id })
        })
        .collect();
    let overrides = rows
        .iter()
        .filter_map(|r| {
            r.arr_tag_id.map(|tag_id| TagRule {
                tag_id,
                series_type: SeriesType::of(r.series_type.as_deref()),
                target_id: r.target_id,
            })
        })
        .collect();
    Ok(Json(Assignments { default_target_id, type_defaults, overrides }))
}

#[utoipa::path(
    put, path = "/api/v1/instances/{id}/assignments", tag = "instances", params(("id" = i64, Path)),
    request_body = Assignments,
    responses((status = 200, body = Assignments), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_assignments(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<Assignments>,
) -> Result<Json<Assignments>, ApiError> {
    let row = load(&st, id).await?;
    if req.overrides.len() > MAX_OVERRIDES {
        return Err(ApiError::invalid("At most 100 tag overrides are allowed."));
    }
    let targets: Vec<i64> = db::list_targets(&st.db).await?.into_iter().map(|t| t.id).collect();
    let mut seen = Vec::new();
    for rule in &req.overrides {
        if rule.tag_id <= 0 || seen.contains(&(rule.tag_id, rule.series_type)) {
            return Err(ApiError::invalid("Tag ids must be positive and listed once per series type."));
        }
        seen.push((rule.tag_id, rule.series_type));
    }
    let mut types = Vec::new();
    for d in &req.type_defaults {
        if types.contains(&d.series_type) {
            return Err(ApiError::invalid("A series type is listed once among the type defaults."));
        }
        types.push(d.series_type);
    }
    if row.kind != "sonarr" && (!types.is_empty() || req.overrides.iter().any(|r| r.series_type.is_some())) {
        return Err(ApiError::invalid("Only a Sonarr instance has series types."));
    }
    let all_targets = req
        .overrides
        .iter()
        .filter_map(|r| r.target_id)
        .chain(req.type_defaults.iter().filter_map(|d| d.target_id))
        .chain(req.default_target_id);
    for t in all_targets {
        if !targets.contains(&t) {
            return Err(ApiError::invalid("A referenced target does not exist."));
        }
    }
    let name = |t: Option<SeriesType>| t.map(|t| t.as_str().to_owned());
    let mut rows: Vec<AssignmentRow> = req
        .overrides
        .iter()
        .map(|r| AssignmentRow { arr_tag_id: Some(r.tag_id), series_type: name(r.series_type), target_id: r.target_id })
        .collect();
    rows.extend(req.type_defaults.iter().map(|d| AssignmentRow {
        arr_tag_id: None,
        series_type: name(Some(d.series_type)),
        target_id: d.target_id,
    }));
    rows.push(AssignmentRow { arr_tag_id: None, series_type: None, target_id: req.default_target_id });
    db::set_assignments(&st.db, row.id, &rows).await?;
    audit(
        &st,
        &principal,
        "assignments_updated",
        row.id,
        json!({ "overrides": req.overrides.len(), "type_defaults": req.type_defaults.len() }),
    )
    .await?;
    st.hunt.evaluate_soon(vec![row.id]).await.map_err(ApiError::internal)?;
    // External subtitles are only fetched for items whose target can use them;
    // a newly assigned target may need them now, not at the next full sync.
    if Resolver::load(&st.db, row.id).await?.targets().any(|t| t.wants_external_subs()) {
        st.hunt.request_sync(row.id);
    }
    Ok(Json(req))
}

/// Record an instance change in the audit log.
pub(crate) async fn audit(
    st: &AppState,
    principal: &Principal,
    action: &str,
    instance_id: i64,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    let target = format!("instance:{instance_id}");
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), action, Some(&target), detail).await
}

/// Choosing Bazarr for subtitles needs the instance's Bazarr connection.
/// Bazarr, language formats and delay profiles are for Radarr and Sonarr
/// (docs/specs/more-apps.md §6).
pub(super) fn only_main_apps(inst: &InstanceRow) -> Result<(), ApiError> {
    match ArrKind::parse(&inst.kind).and_then(ArrKind::main) {
        Some(_) => Ok(()),
        None => Err(ApiError::new(StatusCode::CONFLICT, "not_applicable", "This is for Radarr and Sonarr only.")),
    }
}

/// Settings that do nothing for an app other than Radarr and Sonarr stay off there, so nobody
/// waits for what never comes.
fn settings_fit(kind: ArrKind, s: &InstanceSettings) -> Result<(), ApiError> {
    let on = s.titles_enabled
        || s.filter_mode != FilterMode::Off
        || s.refuse_no_upgrade_grabs
        || s.check_grab_audio
        || s.formats_mode != ArrWriteMode::Off
        || s.delay_mode != ArrWriteMode::Off
        || s.subtitle_fix == SubtitleFix::Bazarr;
    if on && kind.main().is_none() {
        return Err(ApiError::invalid(
            "Language titles, the release filter, checks before a grab, language formats, delay profiles and Bazarr work \
             with Radarr and Sonarr only.",
        ));
    }
    Ok(())
}

async fn require_bazarr(
    db: impl sqlx::SqliteExecutor<'_>,
    instance_id: Option<i64>,
    settings: &InstanceSettings,
) -> Result<(), ApiError> {
    if settings.subtitle_fix != SubtitleFix::Bazarr {
        return Ok(());
    }
    let connected = match instance_id {
        Some(id) => crate::db::bazarr::get(db, id).await?.is_some(),
        None => false,
    };
    if connected {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "bazarr_not_configured",
            "Connect Bazarr to this instance before choosing it for subtitles.",
        ))
    }
}
