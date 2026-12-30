//! `/api/v1/instances/{id}/formats`: language custom formats (docs/specs/arr-language-formats.md
//! §7). The plan is read live from the *arr; Apply writes exactly the plan it was shown.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::instances::{load, only_main_apps};
use crate::arrcfg::{self, Error, Run};
use crate::db::arrcfg as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::settings::{ArrWriteMode, InstanceSettings};

#[derive(Serialize, ToSchema)]
pub struct FormatRow {
    pub profile_id: i64,
    pub profile_name: String,
    /// Items on the profile whose target wants the language.
    pub items: i64,
    pub language: String,
    pub language_name: String,
    pub score_before: i64,
    pub score_after: i64,
    /// A format of the user's that already scores the language in this profile.
    pub scored_by: Option<String>,
    pub cutoff_before: i64,
    pub cutoff_after: i64,
    pub upgrade_allowed_before: bool,
    pub upgrade_allowed_after: bool,
    /// Radarr's profile language, before and after.
    pub language_before: Option<String>,
    pub language_after: Option<String>,
    pub fixable_after: bool,
}

#[derive(Serialize, ToSchema)]
pub struct FormatChange {
    /// `create` or `delete`.
    pub action: String,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct ProfileChange {
    pub profile_id: i64,
    pub name: String,
    /// What changes, e.g. `German Audio (predatarr): 0 → 1000`, `cutoffFormatScore: 0 → 1000`.
    pub changes: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct FormatsOut {
    pub mode: ArrWriteMode,
    pub score: u32,
    /// Send it back with Apply.
    pub plan_hash: String,
    /// Nothing to write.
    pub in_sync: bool,
    pub rows: Vec<FormatRow>,
    pub formats: Vec<FormatChange>,
    pub profiles: Vec<ProfileChange>,
    /// Changes predatarr made that someone changed since; they stay as they are.
    pub left: Vec<String>,
    /// Formats named like predatarr's that it did not make.
    pub unmanaged: Vec<String>,
    /// Wanted languages without a format, and why.
    pub skipped: Vec<String>,
    /// predatarr's formats or profile edits are in the *arr, whatever the mode.
    pub managed: bool,
    pub last_applied_at: Option<i64>,
    pub last_error: Option<String>,
}

fn show(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Object(o) => o.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_owned(),
        other => other.to_string(),
    }
}

async fn out(st: &AppState, settings: &InstanceSettings, id: i64, r: arrcfg::Report) -> Result<FormatsOut, ApiError> {
    let state = db::formats_state(&st.db, id).await?;
    let p = r.plan;
    let formats = p
        .create
        .iter()
        .map(|f| FormatChange { action: "create".into(), name: f.name.clone() })
        .chain(p.delete.iter().map(|(_, n)| FormatChange { action: "delete".into(), name: n.clone() }))
        .collect();
    let profiles = p
        .profiles
        .iter()
        .map(|e| ProfileChange {
            profile_id: e.profile_id,
            name: e.name.clone(),
            changes: e
                .scores
                .iter()
                .map(|s| format!("{}: {} → {}", s.name, s.from, s.to))
                .chain(e.fields.iter().map(|f| {
                    let undo = if f.restore { " (put back)" } else { "" };
                    format!("{}: {} → {}{undo}", f.field, show(&f.from), show(&f.to))
                }))
                .collect(),
        })
        .collect();
    let in_sync = p.is_empty();
    let rows = p
        .rows
        .into_iter()
        .map(|w| FormatRow {
            language_name: crate::lang::Lang::parse(&w.language).map(|l| l.name().to_owned()).unwrap_or_default(),
            profile_id: w.profile_id,
            profile_name: w.profile_name,
            items: w.items,
            language: w.language,
            score_before: w.score_before,
            score_after: w.score_after,
            scored_by: w.scored_by,
            cutoff_before: w.cutoff_before,
            cutoff_after: w.cutoff_after,
            upgrade_allowed_before: w.upgrade_allowed_before,
            upgrade_allowed_after: w.upgrade_allowed_after,
            language_before: w.language_before,
            language_after: w.language_after,
            fixable_after: w.fixable_after,
        })
        .collect();
    Ok(FormatsOut {
        mode: settings.formats_mode,
        score: settings.formats_score,
        plan_hash: r.hash,
        in_sync,
        rows,
        formats,
        profiles,
        left: p.left,
        unmanaged: p.unmanaged,
        skipped: p.skipped,
        managed: p.managed,
        last_applied_at: state.last_applied_at,
        last_error: state.last_error,
    })
}

fn error(e: Error) -> ApiError {
    match e {
        Error::PlanChanged => ApiError::new(
            StatusCode::CONFLICT,
            "plan_changed",
            "The *arr or the settings changed since the plan was shown. Review the new plan.",
        ),
        Error::Rejected(_) => {
            ApiError::new(StatusCode::BAD_GATEWAY, "arr_rejected", "The *arr refused a change. See the last error.")
        }
        Error::Arr(code) => ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written."),
        Error::Internal => ApiError::INTERNAL,
    }
}

async fn run(st: &AppState, id: i64, run: Run<'_>, actor: &str) -> Result<Json<FormatsOut>, ApiError> {
    let inst = load(st, id).await?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    // A change never runs beside a sync or a hunt tick of the same instance. A preview only reads,
    // and a sync can hold the lock for minutes: it must not wait out the request's timeout.
    let lock = st.hunt.lock_for(inst.id);
    let report = {
        let _guard = if run == Run::Preview { None } else { Some(lock.lock().await) };
        let done = arrcfg::language_formats(st.hunt.deps(), &inst, run, actor).await.map_err(error)?;
        if run == Run::Preview {
            done
        } else {
            st.hunt.notify_items(inst.id);
            // Answer with what is there now, not with the plan that was just written.
            arrcfg::language_formats(st.hunt.deps(), &inst, Run::Preview, actor).await.map_err(error)?
        }
    };
    Ok(Json(out(st, &settings, inst.id, report).await?))
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/formats", tag = "formats", params(("id" = i64, Path)),
    responses((status = 200, body = FormatsOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn get_formats(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<FormatsOut>, ApiError> {
    run(&st, id, Run::Preview, &principal.actor()).await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FormatsApply {
    /// The `plan_hash` of the plan that was shown.
    pub plan_hash: String,
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/formats/apply", tag = "formats", params(("id" = i64, Path)),
    request_body = FormatsApply,
    responses((status = 200, body = FormatsOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn apply_formats(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<FormatsApply>,
) -> Result<Json<FormatsOut>, ApiError> {
    if req.plan_hash.len() > 64 {
        return Err(ApiError::invalid("plan_hash is too long."));
    }
    let inst = load(&st, id).await?;
    only_main_apps(&inst)?;
    if InstanceSettings::from_db(&inst.settings_json).formats_mode == ArrWriteMode::Off {
        return Err(ApiError::new(StatusCode::CONFLICT, "formats_off", "Turn language formats on first."));
    }
    run(&st, id, Run::Apply { expected: Some(&req.plan_hash) }, &principal.actor()).await
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/formats/remove", tag = "formats", params(("id" = i64, Path)),
    responses((status = 200, body = FormatsOut), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn remove_formats(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<FormatsOut>, ApiError> {
    run(&st, id, Run::Remove, &principal.actor()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_names_or_numbers() {
        assert_eq!(show(&serde_json::json!({ "id": -1, "name": "Any" })), "Any");
        assert_eq!(show(&serde_json::json!(1000)), "1000");
        assert_eq!(show(&serde_json::json!(true)), "true");
    }
}
