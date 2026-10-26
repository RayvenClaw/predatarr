//! `/queue`: what download-queue automation proposed or did, and the
//! approve / dismiss decisions (docs/specs/queue-automation.md §7).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::library as lib;
use crate::db::queue::{self as qdb, ActionRow, SeenRow, state};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::{Control, Event};
use crate::settings::{InstanceSettings, QueueMode};

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ActionQuery {
    pub instance: Option<i64>,
    /// Comma-separated: proposed, approved, executing, done, failed, dismissed, expired.
    pub state: Option<String>,
    /// Return actions older than this id.
    pub before: Option<i64>,
    /// 1–200, default 50.
    pub limit: Option<i64>,
}

/// An import or removal predatarr proposed or ran.
#[derive(Serialize, ToSchema)]
pub struct ActionOut {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// `import` or `remove`.
    pub action: String,
    /// `better_download`, `failed`, `stalled`, `unimportable` or `not_upgrade`.
    pub reason: String,
    pub title: String,
    /// proposed, approved, executing, done, failed, dismissed or expired.
    pub state: String,
    /// `auto` (predatarr decided) or `manual` (a person approved it).
    pub trigger: String,
    /// Why it failed or expired (a short code).
    pub error: Option<String>,
    /// The *arr queue entries of the download.
    pub queue_ids: Vec<i64>,
    /// The library items an import fills or replaces.
    pub item_ids: Vec<i64>,
    /// The evidence: the *arr's status and messages, and for each file in the
    /// download its quality, languages, and the verdict.
    #[schema(value_type = Object)]
    pub detail: serde_json::Value,
    pub created_at: i64,
    pub updated_at: i64,
    pub finished_at: Option<i64>,
}

fn action_out(names: &HashMap<i64, String>, a: ActionRow) -> ActionOut {
    ActionOut {
        id: a.id,
        instance_id: a.instance_id,
        instance_name: names.get(&a.instance_id).cloned().unwrap_or_default(),
        queue_ids: serde_json::from_str(&a.queue_ids_json).unwrap_or_default(),
        item_ids: serde_json::from_str(&a.item_ids_json).unwrap_or_default(),
        detail: serde_json::from_str(&a.detail_json).unwrap_or_default(),
        action: a.action,
        reason: a.reason,
        title: a.title,
        state: a.state,
        trigger: a.trigger,
        error: a.error,
        created_at: a.created_at,
        updated_at: a.updated_at,
        finished_at: a.finished_at,
    }
}

async fn names(st: &AppState) -> Result<HashMap<i64, String>, ApiError> {
    Ok(lib::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect())
}

/// Imports and removals, newest first.
#[utoipa::path(
    get, path = "/api/v1/queue/actions", tag = "queue", params(ActionQuery),
    responses((status = 200, body = [ActionOut]), (status = 400, body = ErrorBody)),
)]
pub async fn list_actions(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ActionQuery>,
) -> Result<Json<Vec<ActionOut>>, ApiError> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    let states: Vec<&str> = match q.state.as_deref().filter(|s| !s.is_empty()) {
        None => vec![],
        Some(s) => s
            .split(',')
            .take(8)
            .map(|x| {
                state::ALL.iter().copied().find(|h| *h == x.trim()).ok_or(ApiError::invalid("Unknown action state."))
            })
            .collect::<Result<_, _>>()?,
    };
    let rows = qdb::list_actions(&st.db, q.instance, &states, q.before, limit).await?;
    let names = names(&st).await?;
    Ok(Json(rows.into_iter().map(|a| action_out(&names, a)).collect()))
}

async fn load_action(st: &AppState, id: i64) -> Result<ActionRow, ApiError> {
    qdb::get_action(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

async fn audit(st: &AppState, principal: &Principal, what: &str, a: &ActionRow) -> Result<(), sqlx::Error> {
    let target = format!("instance:{}", a.instance_id);
    let detail = json!({ "action_id": a.id, "action": a.action, "reason": a.reason, "title": a.title });
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), what, Some(&target), detail).await
}

/// Let predatarr carry out a proposed import or removal. It is judged once
/// more right before it runs, so it can still expire.
#[utoipa::path(
    post, path = "/api/v1/queue/actions/{id}/approve", tag = "queue", params(("id" = i64, Path)),
    responses((status = 200, body = ActionOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn approve_action(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ActionOut>, ApiError> {
    let action = load_action(&st, id).await?;
    let inst = lib::get_instance(&st.db, action.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if InstanceSettings::from_db(&inst.settings_json).queue_mode == QueueMode::Off {
        return Err(ApiError::new(StatusCode::CONFLICT, "queue_off", "Queue automation is off for this instance."));
    }
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    if !qdb::approve(&st.db, action.id, crate::now()).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "not_proposed", "Only a proposed action can be approved."));
    }
    audit(&st, &principal, "queue_action_approved", &action).await?;
    // Other tabs learn of the decision now; the scan it starts reports what came of it.
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: inst.id });
    st.hunt.send(inst.id, Control::Queue);
    let fresh = load_action(&st, id).await?;
    Ok(Json(action_out(&names(&st).await?, fresh)))
}

/// Turn a proposal down. predatarr doesn't propose that download again.
#[utoipa::path(
    post, path = "/api/v1/queue/actions/{id}/dismiss", tag = "queue", params(("id" = i64, Path)),
    responses((status = 200, body = ActionOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn dismiss_action(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ActionOut>, ApiError> {
    let action = load_action(&st, id).await?;
    if !qdb::transition(&st.db, action.id, &[state::PROPOSED], state::DISMISSED, None, crate::now()).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "not_proposed", "Only a proposed action can be dismissed."));
    }
    audit(&st, &principal, "queue_action_dismissed", &action).await?;
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: action.instance_id });
    let fresh = load_action(&st, id).await?;
    Ok(Json(action_out(&names(&st).await?, fresh)))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct EntryQuery {
    pub instance: Option<i64>,
}

/// A download in an *arr queue, as predatarr last saw it.
#[derive(Serialize, ToSchema)]
pub struct EntryOut {
    pub instance_id: i64,
    pub instance_name: String,
    pub queue_id: i64,
    pub title: String,
    /// The *arr's status: downloading, completed, failed…
    pub status: String,
    /// healthy, failed, stalled or import_wait.
    pub class: String,
    /// Why predatarr is holding back, if it looked: `waiting`, `no_files`,
    /// `listing_failed`, `rejected_by_arr`, `not_matched`, `no_target`,
    /// `current_meets_target`, `language_unverified`, `no_improvement`…, or why a judged
    /// download got no proposal: `arr_would_upgrade`, `import_off`, `dismissed`.
    pub note: Option<String>,
    /// What the *arr says holds a finished download back: `not_upgrade`,
    /// `matched_by_id` or `other`; none without a message.
    pub arr_block: Option<String>,
    /// The *arr's own message lines, newline-separated.
    pub arr_message: Option<String>,
    pub first_seen_at: i64,
    pub last_progress_at: i64,
    /// When a finished download started waiting for an import.
    pub blocked_since: Option<i64>,
    pub bytes_left: Option<i64>,
}

/// What is in the *arr queues, as of each instance's last scan.
#[utoipa::path(
    get, path = "/api/v1/queue/entries", tag = "queue", params(EntryQuery),
    responses((status = 200, body = [EntryOut])),
)]
pub async fn list_entries(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<EntryQuery>,
) -> Result<Json<Vec<EntryOut>>, ApiError> {
    let mut out = Vec::new();
    for inst in lib::list_instances(&st.db).await? {
        if q.instance.is_some_and(|i| i != inst.id) {
            continue;
        }
        for r in qdb::load_seen(&st.db, inst.id).await? {
            let SeenRow {
                queue_id,
                title,
                status,
                first_seen_at,
                last_progress_at,
                sizeleft,
                blocked_since,
                class,
                note,
                arr_block,
                arr_message,
                ..
            } = r;
            out.push(EntryOut {
                instance_id: inst.id,
                instance_name: inst.name.clone(),
                queue_id,
                title,
                status,
                class,
                note,
                arr_block,
                arr_message,
                first_seen_at,
                last_progress_at,
                blocked_since,
                bytes_left: sizeleft,
            });
        }
    }
    Ok(Json(out))
}

/// Scan the instance's download queue now. Returns at once.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/queue/scan", tag = "queue", params(("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn scan_queue(State(st): State<AppState>, _: Principal, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let inst = lib::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    if InstanceSettings::from_db(&inst.settings_json).queue_mode == QueueMode::Off {
        return Err(ApiError::new(StatusCode::CONFLICT, "queue_off", "Queue automation is off for this instance."));
    }
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    st.hunt.send(inst.id, Control::Queue);
    Ok(StatusCode::ACCEPTED)
}
