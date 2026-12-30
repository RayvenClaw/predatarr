//! `/api/v1/instances/{id}/delay`: the delay profile for items whose target wants another
//! language (docs/specs/arr-delay-profiles.md §5). Apply writes exactly the plan it was shown.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::instances::{load, only_main_apps};
use crate::arrcfg::{self, Error, Run};
use crate::db::arrcfg::DelayState;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::settings::{ArrWriteMode, InstanceSettings};

#[derive(Serialize, ToSchema)]
pub struct DelayTag {
    pub label: String,
    /// The target the tag selects.
    pub target: String,
    pub covered: bool,
    pub why_not: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct DelayOut {
    pub mode: ArrWriteMode,
    pub minutes: u32,
    pub default_profile: bool,
    pub plan_hash: String,
    pub in_sync: bool,
    /// Why nothing is managed: `no_language_score`.
    pub blocked: Option<String>,
    /// The score a release must reach to skip the wait.
    pub bypass_score: Option<i64>,
    /// `create`, `update` or `none` for predatarr's delay profile.
    pub action: String,
    /// What a write changes, readable.
    pub changes: Vec<String>,
    pub tags: Vec<DelayTag>,
    /// Untagged items want another language, and the default profile is left to the user.
    pub default_uncovered: bool,
    /// Changes someone made since; left as they are.
    pub left: Vec<String>,
    /// predatarr's profile or edits are in the *arr, whatever the mode: Remove has work to do.
    pub managed: bool,
    /// When predatarr last changed the *arr's delay profiles.
    pub last_applied_at: Option<i64>,
    /// Why the last write failed; gone once one works. An `auto` write has nobody watching.
    pub last_error: Option<String>,
}

fn show(v: &serde_json::Value) -> String {
    v.to_string()
}

fn out(settings: &InstanceSettings, r: arrcfg::DelayReport, state: DelayState) -> DelayOut {
    let p = r.plan;
    let mut changes = Vec::new();
    if p.create_marker {
        changes.push(format!("Create the tag {}", arrcfg::delay::MARKER));
    }
    match p.action.as_str() {
        "create" => changes.push(format!(
            "Create a delay profile: {} min, skipped from score {}",
            settings.delay_minutes,
            r.bypass_score.unwrap_or(0)
        )),
        "update" => changes.push(format!("Repair predatarr's delay profile: {}", p.changes.join(", "))),
        _ => {}
    }
    for id in &p.delete {
        changes.push(format!("Delete predatarr's delay profile {id}"));
    }
    for e in &p.default_edits {
        let undo = if e.restore { " (put back)" } else { "" };
        changes.push(format!("Default delay profile, {}: {} → {}{undo}", e.field, show(&e.from), show(&e.to)));
    }
    DelayOut {
        mode: settings.delay_mode,
        minutes: settings.delay_minutes,
        default_profile: settings.delay_default_profile,
        plan_hash: r.hash,
        in_sync: p.is_empty(),
        blocked: p.blocked.clone(),
        bypass_score: r.bypass_score,
        action: p.action.clone(),
        changes,
        tags: p
            .tags
            .into_iter()
            .map(|t| DelayTag { label: t.label, target: t.target, covered: t.covered, why_not: t.why_not })
            .collect(),
        default_uncovered: p.default_uncovered,
        left: p.left,
        managed: p.managed,
        last_applied_at: state.last_applied_at,
        last_error: state.last_error,
    }
}

fn error(e: Error) -> ApiError {
    match e {
        Error::PlanChanged => ApiError::new(
            StatusCode::CONFLICT,
            "plan_changed",
            "The *arr or the settings changed since the plan was shown. Review the new plan.",
        ),
        Error::Rejected(_) => ApiError::new(StatusCode::BAD_GATEWAY, "arr_rejected", "The *arr refused the change."),
        Error::Arr(code) => ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written."),
        Error::Internal => ApiError::INTERNAL,
    }
}

async fn run(st: &AppState, id: i64, run: Run<'_>, actor: &str) -> Result<Json<DelayOut>, ApiError> {
    let inst = load(st, id).await?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    // Only a change waits for the instance: see `formats::run`.
    let lock = st.hunt.lock_for(inst.id);
    let report = {
        let _guard = if run == Run::Preview { None } else { Some(lock.lock().await) };
        let done = arrcfg::delay_profiles(st.hunt.deps(), &inst, run, actor).await.map_err(error)?;
        if run == Run::Preview {
            done
        } else {
            arrcfg::delay_profiles(st.hunt.deps(), &inst, Run::Preview, actor).await.map_err(error)?
        }
    };
    let state = crate::db::arrcfg::delay_state(&st.db, id).await?;
    Ok(Json(out(&settings, report, state)))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/delay", tag = "delay", params(("id" = i64, Path)),
    responses((status = 200, body = DelayOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn get_delay(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<DelayOut>, ApiError> {
    run(&st, id, Run::Preview, &principal.actor()).await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DelayApply {
    pub plan_hash: String,
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/delay/apply", tag = "delay", params(("id" = i64, Path)),
    request_body = DelayApply,
    responses((status = 200, body = DelayOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn apply_delay(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<DelayApply>,
) -> Result<Json<DelayOut>, ApiError> {
    if req.plan_hash.len() > 64 {
        return Err(ApiError::invalid("plan_hash is too long."));
    }
    let inst = load(&st, id).await?;
    only_main_apps(&inst)?;
    if InstanceSettings::from_db(&inst.settings_json).delay_mode == ArrWriteMode::Off {
        return Err(ApiError::new(StatusCode::CONFLICT, "delay_off", "Turn the delay profile on first."));
    }
    run(&st, id, Run::Apply { expected: Some(&req.plan_hash) }, &principal.actor()).await
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/delay/remove", tag = "delay", params(("id" = i64, Path)),
    responses((status = 200, body = DelayOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn remove_delay(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<DelayOut>, ApiError> {
    run(&st, id, Run::Remove, &principal.actor()).await
}
