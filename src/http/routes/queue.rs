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
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::hunt::{Control, Event};
use crate::queue::engine::reason;
use crate::settings::{InstanceSettings, QueueMode};

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ActionQuery {
    pub instance: Option<i64>,
    /// Comma-separated: proposed, approved, executing, done, failed, dismissed, expired.
    pub state: Option<String>,
    /// `import` or `remove`.
    pub action: Option<String>,
    /// Comma-separated reasons: better_download, failed, stalled, unimportable, not_upgrade,
    /// pending_not_upgrade, arr_upgrade, episode_mismatch, episode_offset, manual_import,
    /// manual_remove, no_progress.
    pub reason: Option<String>,
    /// The id of the last action of the previous page: actions come latest change first, and the
    /// page goes on after this one.
    pub before: Option<i64>,
    /// That action's `updated_at` as the previous page showed it (needs `before`). The page then
    /// goes on from there even if the action changed or was removed since; without it a cursor
    /// that changed since starts the list over.
    pub before_at: Option<i64>,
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
    /// Why it failed or expired, or why it is tried again (a short code).
    pub error: Option<String>,
    /// An approved action the *arr could not take (`error` says why): when it is tried again.
    pub retry_at: Option<i64>,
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
        retry_at: a.retry_at.filter(|_| a.state == state::APPROVED && a.error.is_some()),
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

/// How many proposals wait for a decision.
#[derive(Serialize, ToSchema)]
pub struct PendingOut {
    pub proposed: i64,
    /// Downloads that made no progress for the instance's warning time (`queue_no_progress_after`).
    pub no_progress: i64,
}

/// The navigation's badge, on every page: the number alone, however many are open.
#[utoipa::path(
    get, path = "/api/v1/queue/pending", tag = "queue",
    responses((status = 200, body = PendingOut)),
)]
pub async fn pending(State(st): State<AppState>, _: Principal) -> Result<Json<PendingOut>, ApiError> {
    let counts: HashMap<i64, i64> = qdb::pending_counts(&st.db).await?.into_iter().collect();
    let now = crate::now();
    let (mut proposed, mut no_progress) = (0, 0);
    for inst in lib::list_instances(&st.db).await? {
        let settings = InstanceSettings::from_db(&inst.settings_json);
        // With the download manager off its proposals cannot be approved (409 queue_off) and
        // nothing expires them, so they would count for good.
        if settings.queue_mode == QueueMode::Off {
            continue;
        }
        proposed += counts.get(&inst.id).copied().unwrap_or(0);
        let after = no_progress_after(&inst, &settings);
        if after > 0 {
            no_progress += qdb::no_progress_groups(&st.db, inst.id, now - after).await?;
        }
    }
    Ok(Json(PendingOut { proposed, no_progress }))
}

/// The instance's no-progress warning time, or 0 while its queue is not scanned (download manager
/// off, instance paused or disabled): the last scan's rows stand still then, and would all turn
/// into "no progress" once the warning time passed.
fn no_progress_after(inst: &lib::InstanceRow, settings: &InstanceSettings) -> i64 {
    let scanned = settings.queue_mode != QueueMode::Off && inst.enabled && inst.paused_reason.is_none();
    if scanned { i64::from(settings.queue_no_progress_after) } else { 0 }
}

/// Imports and removals, latest change first.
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
    let states = one_of_list(q.state.as_deref(), state::ALL, "Unknown action state.")?;
    let action = one_of_list(q.action.as_deref(), &["import", "remove"], "action must be import or remove.")?;
    if action.len() > 1 {
        return Err(ApiError::invalid("action must be import or remove."));
    }
    let reasons = one_of_list(q.reason.as_deref(), reason::ALL, "Unknown action reason.")?;
    let filter =
        qdb::ActionFilter { instance: q.instance, states: &states, action: action.first().copied(), reasons: &reasons };
    let before = match (q.before, q.before_at) {
        (Some(id), _) if id < 1 => return Err(ApiError::invalid("before must be an action id.")),
        (Some(_), Some(at)) if at < 0 => return Err(ApiError::invalid("before_at must be a time.")),
        (Some(id), updated_at) => Some(qdb::ActionCursor { id, updated_at }),
        (None, Some(_)) => return Err(ApiError::invalid("before_at needs before.")),
        (None, None) => None,
    };
    let rows = qdb::list_actions(&st.db, &filter, before, limit).await?;
    let names = names(&st).await?;
    Ok(Json(rows.into_iter().map(|a| action_out(&names, a)).collect()))
}

/// A comma-separated list where every entry is one of `allowed`; empty or absent is no filter.
fn one_of_list(v: Option<&str>, allowed: &[&'static str], what: &'static str) -> Result<Vec<&'static str>, ApiError> {
    let Some(v) = v.filter(|v| !v.is_empty()) else { return Ok(vec![]) };
    let parts: Vec<&str> = v.split(',').collect();
    if parts.len() > allowed.len() {
        return Err(ApiError::invalid(what));
    }
    parts.into_iter().map(|x| allowed.iter().copied().find(|a| *a == x.trim()).ok_or(ApiError::invalid(what))).collect()
}

async fn load_action(st: &AppState, id: i64) -> Result<ActionRow, ApiError> {
    qdb::get_action(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

async fn audit(st: &AppState, principal: &Principal, what: &str, a: &ActionRow) -> Result<(), sqlx::Error> {
    let target = format!("instance:{}", a.instance_id);
    let detail = json!({ "action_id": a.id, "action": a.action, "reason": a.reason, "title": a.title });
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), what, Some(&target), detail).await
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ApproveQuery {
    /// Only for an `episode_mismatch`: also remember how this series' names number its episodes, so
    /// its next downloads with the same difference need no confirmation.
    #[serde(default)]
    pub remember: bool,
}

/// The numberings an `episode_mismatch` proposal asks to confirm, from its evidence.
fn numberings_of(a: &ActionRow) -> Vec<qdb::Numbering> {
    if a.reason != reason::EPISODE_MISMATCH {
        return vec![];
    }
    let detail: serde_json::Value = serde_json::from_str(&a.detail_json).unwrap_or_default();
    let files = detail["files"].as_array().cloned().unwrap_or_default();
    files
        .iter()
        .filter(|f| f["selected"] == true)
        .filter_map(|f| {
            let n = &f["numbering"];
            Some(qdb::Numbering {
                series_arr_id: n["series_arr_id"].as_i64()?,
                name_season: n["name_season"].as_i64()?,
                season: n["season"].as_i64()?,
                shift: n["shift"].as_i64()?,
            })
        })
        .collect()
}

/// Let predatarr carry out a proposed import or removal. It is judged once
/// more right before it runs, so it can still expire.
#[utoipa::path(
    post, path = "/api/v1/queue/actions/{id}/approve", tag = "queue", params(("id" = i64, Path), ApproveQuery),
    responses((status = 200, body = ActionOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn approve_action(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ApproveQuery>,
) -> Result<Json<ActionOut>, ApiError> {
    let action = load_action(&st, id).await?;
    let numberings = if q.remember { numberings_of(&action) } else { vec![] };
    if q.remember && numberings.is_empty() {
        return Err(ApiError::invalid("This proposal has no episode numbering to remember."));
    }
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
    for n in numberings {
        if qdb::remember_numbering(&st.db, inst.id, n, crate::now()).await? {
            let detail = json!({
                "series_arr_id": n.series_arr_id, "name_season": n.name_season, "season": n.season, "shift": n.shift,
            });
            let target = format!("instance:{}", inst.id);
            let (who, what) = (principal.actor(), "episode_offset_saved");
            crate::db::auth::audit(&st.db, crate::now(), &who, what, Some(&target), detail).await?;
        }
    }
    // Other tabs learn of the decision now; the scan it starts reports what came of it.
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: inst.id });
    st.hunt.send(inst.id, Control::Queue);
    let fresh = load_action(&st, id).await?;
    Ok(Json(action_out(&names(&st).await?, fresh)))
}

/// How a series' release names number its episodes, confirmed by a person on an import.
#[derive(Serialize, ToSchema)]
pub struct EpisodeOffsetOut {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    pub series_arr_id: i64,
    /// The series; null once it left the library.
    pub title: Option<String>,
    /// The season the names give; null for absolute numbers.
    pub name_season: Option<i64>,
    /// The *arr's season.
    pub season: i64,
    /// The name's episode number minus the *arr's.
    pub shift: i64,
    pub created_at: i64,
}

/// The confirmed episode numberings, newest first.
#[utoipa::path(
    get, path = "/api/v1/queue/episode-offsets", tag = "queue", responses((status = 200, body = [EpisodeOffsetOut])),
)]
pub async fn list_episode_offsets(
    State(st): State<AppState>,
    _: Principal,
) -> Result<Json<Vec<EpisodeOffsetOut>>, ApiError> {
    let names = names(&st).await?;
    let rows = qdb::list_numberings(&st.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| EpisodeOffsetOut {
                id: r.id,
                instance_name: names.get(&r.instance_id).cloned().unwrap_or_default(),
                instance_id: r.instance_id,
                series_arr_id: r.series_arr_id,
                title: r.title,
                name_season: (r.name_season >= 0).then_some(r.name_season),
                season: r.season,
                shift: r.shift,
                created_at: r.created_at,
            })
            .collect(),
    ))
}

/// Forget a confirmed numbering: the next download numbered like that is asked about again.
#[utoipa::path(
    delete, path = "/api/v1/queue/episode-offsets/{id}", tag = "queue", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_episode_offset(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let instance_id = qdb::forget_numbering(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let target = format!("instance:{instance_id}");
    let (who, detail) = (principal.actor(), json!({ "id": id }));
    crate::db::auth::audit(&st.db, crate::now(), &who, "episode_offset_removed", Some(&target), detail).await?;
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id });
    Ok(StatusCode::NO_CONTENT)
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

/// Take a dismissal back: predatarr may propose that download again at its next scan.
#[utoipa::path(
    post, path = "/api/v1/queue/actions/{id}/undismiss", tag = "queue", params(("id" = i64, Path)),
    responses((status = 200, body = ActionOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn undismiss_action(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ActionOut>, ApiError> {
    let action = load_action(&st, id).await?;
    if !qdb::undismiss(&st.db, &action, crate::now()).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "not_dismissed", "Only a dismissed action can be taken back."));
    }
    audit(&st, &principal, "queue_action_undismissed", &action).await?;
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: action.instance_id });
    st.hunt.send(action.instance_id, Control::Queue);
    let fresh = load_action(&st, id).await?;
    Ok(Json(action_out(&names(&st).await?, fresh)))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct EntryQuery {
    pub instance: Option<i64>,
    /// Comma-separated: healthy, failed, stalled, import_wait.
    pub class: Option<String>,
    /// Only downloads that made no progress for the instance's warning time (`true`), or only
    /// the others (`false`).
    pub no_progress: Option<bool>,
    /// Only downloads a person chose to leave alone (`true`), or only the others (`false`).
    pub left: Option<bool>,
    /// Text in the release title, case-insensitive, at most 200 characters.
    pub q: Option<String>,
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
    /// The reason of the open proposal or action for this download, if any.
    pub open_action: Option<String>,
    /// A person chose to leave it alone: it does not count toward the hunt's queue gate.
    pub left: bool,
    /// It should be moving but made no progress for the instance's warning time
    /// (`queue_no_progress_after`).
    pub no_progress: bool,
    /// What the linked download client says about it (queue-automation §5.10): paused, out of
    /// space, its place and the bytes ahead of it. `null` without a linked client or a fresh reading.
    pub client: Option<crate::sendto::queue::ClientNote>,
}

const CLASSES: &[&str] = &["healthy", "failed", "stalled", "import_wait"];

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
    let classes = one_of_list(q.class.as_deref(), CLASSES, "class must be healthy, failed, stalled or import_wait.")?;
    let text = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if text.is_some_and(|s| s.chars().count() > 200 || s.chars().any(char::is_control)) {
        return Err(ApiError::invalid("q must be at most 200 characters of text."));
    }
    let text = text.map(str::to_lowercase);
    let mut out = Vec::new();
    for inst in lib::list_instances(&st.db).await? {
        if q.instance.is_some_and(|i| i != inst.id) {
            continue;
        }
        let after = no_progress_after(&inst, &InstanceSettings::from_db(&inst.settings_json));
        let now = crate::now();
        let left = qdb::left(&st.db, inst.id).await?;
        let open: HashMap<String, String> =
            qdb::open_actions(&st.db, inst.id).await?.into_iter().map(|a| (a.group_key, a.reason)).collect();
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
                group_key,
                ..
            } = r;
            let no_progress =
                crate::queue::classify::no_progress(&class, &status, sizeleft, last_progress_at, now, after);
            let is_left = left.contains(&group_key);
            if (!classes.is_empty() && !classes.contains(&class.as_str()))
                || q.no_progress.is_some_and(|want| want != no_progress)
                || q.left.is_some_and(|want| want != is_left)
                || text.as_deref().is_some_and(|t| !title.to_lowercase().contains(t))
            {
                continue;
            }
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
                open_action: open.get(&group_key).cloned(),
                left: is_left,
                no_progress,
                client: group_key.strip_prefix("d:").and_then(|d| crate::sendto::queue::note(inst.id, d, now)),
            });
        }
    }
    Ok(Json(out))
}

/// What a person decides for a download in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryDecision {
    /// Import its files anyway (a finished download only).
    Import,
    /// Remove it from the queue.
    Remove,
    /// Leave it alone: it stops counting toward the hunt's queue gate.
    Leave,
    /// Count it toward the queue gate again.
    Count,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DecideBody {
    pub decision: EntryDecision,
}

/// Act on a download in the queue by hand (queue-automation spec §5.7). Import and remove become
/// approved manual actions that the instance's next scan runs; the answer is that action.
#[utoipa::path(
    post, path = "/api/v1/queue/entries/{instance}/{queue_id}/decide", tag = "queue",
    params(("instance" = i64, Path), ("queue_id" = i64, Path)), request_body = DecideBody,
    responses((status = 200, body = Option<ActionOut>), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn decide_entry(
    State(st): State<AppState>,
    principal: Principal,
    Path((instance, queue_id)): Path<(i64, i64)>,
    ApiJson(body): ApiJson<DecideBody>,
) -> Result<Json<Option<ActionOut>>, ApiError> {
    use crate::queue::engine::{action_for, reason};
    let inst = lib::get_instance(&st.db, valid_id(instance)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let seen = qdb::seen_group(&st.db, inst.id, valid_id(queue_id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let target = format!("instance:{}", inst.id);
    let now = crate::now();
    if matches!(body.decision, EntryDecision::Leave | EntryDecision::Count) {
        let leave = body.decision == EntryDecision::Leave;
        if leave {
            qdb::leave(&st.db, inst.id, &seen.group_key, now).await?;
        } else {
            qdb::unleave(&st.db, inst.id, &seen.group_key).await?;
        }
        let what = if leave { "queue_download_left" } else { "queue_download_counted" };
        crate::db::auth::audit(&st.db, now, &principal.actor(), what, Some(&target), json!({ "queue_id": queue_id }))
            .await?;
        let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: inst.id });
        return Ok(Json(None));
    }
    // Import and remove run in the instance's scan, so automation must be on and the instance running.
    if InstanceSettings::from_db(&inst.settings_json).queue_mode == QueueMode::Off {
        return Err(ApiError::new(StatusCode::CONFLICT, "queue_off", "Queue automation is off for this instance."));
    }
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    let import = body.decision == EntryDecision::Import;
    if import && seen.class != "import_wait" {
        return Err(ApiError::new(StatusCode::CONFLICT, "not_finished", "Only a finished download can be imported."));
    }
    let busy = || ApiError::new(StatusCode::CONFLICT, "action_open", "This download already has an open action.");
    if qdb::open_actions(&st.db, inst.id).await?.iter().any(|a| a.group_key == seen.group_key) {
        return Err(busy());
    }
    let queue_ids: Vec<i64> = qdb::load_seen(&st.db, inst.id)
        .await?
        .into_iter()
        .filter(|r| r.group_key == seen.group_key)
        .map(|r| r.queue_id)
        .collect();
    let why = if import { reason::MANUAL_IMPORT } else { reason::MANUAL_REMOVE };
    let new = qdb::NewAction {
        instance_id: inst.id,
        group_key: &seen.group_key,
        queue_ids: &queue_ids,
        title: &seen.title,
        action: action_for(why),
        reason: why,
        item_ids: &[],
        detail: &json!({ "status": seen.status, "entries": queue_ids.len() }),
        state: state::APPROVED,
        trigger: "manual",
    };
    let Some(id) = qdb::insert_action(&st.db, &new, now).await? else { return Err(busy()) };
    let a = load_action(&st, id).await?;
    audit(&st, &principal, "queue_action_manual", &a).await?;
    let _ = st.hunt.events.send(Event::QueueUpdated { instance_id: inst.id });
    st.hunt.send(inst.id, Control::Queue);
    Ok(Json(Some(action_out(&names(&st).await?, a))))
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

// ---- quality claims (spec §10) ---------------------------------------------

const VERDICTS: [&str; 4] = ["agrees", "lower", "higher", "differs"];

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ClaimQuery {
    pub instance: Option<i64>,
    /// agrees, lower, higher or differs.
    pub verdict: Option<String>,
    /// Text in the release title, ≤ 200 characters.
    pub q: Option<String>,
    /// Seen within the last 1–365 days.
    pub days: Option<i64>,
    /// Claims older than this id (paging).
    pub before: Option<i64>,
    /// 1–500, default 100.
    pub limit: Option<i64>,
}

/// What a listed file's release name claimed, against what the *arr read from the file.
#[derive(Serialize, ToSchema)]
pub struct ClaimOut {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    pub download_id: String,
    pub file_name: String,
    /// The release the *arr grabbed.
    pub release_title: String,
    pub indexer: Option<String>,
    pub protocol: Option<String>,
    pub release_group: Option<String>,
    /// `movie` or `episode`.
    pub item_kind: String,
    /// The *arr's movie or episode id.
    pub arr_item_id: Option<i64>,
    /// The *arr's parse of the release name at grab time.
    pub claimed_quality: String,
    pub claimed_source: String,
    pub claimed_resolution: i64,
    /// predatarr's own release-filter parse of the title; none where it is not sure.
    pub parsed_quality: Option<String>,
    /// The *arr's reading of the downloaded file.
    pub file_quality: String,
    pub file_source: String,
    pub file_resolution: i64,
    /// agrees, lower (file below the claimed resolution), higher or differs.
    pub verdict: String,
    /// The release name's technical words, as the summary counts them.
    pub markers: Vec<String>,
    /// The *arr's reasons for not importing the file.
    pub rejections: Vec<String>,
    /// not_upgrade, matched_by_id or other.
    pub arr_block: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    /// Scans that listed the file.
    pub seen_count: i64,
}

fn claim_days(days: Option<i64>, default: i64) -> Result<i64, ApiError> {
    let d = days.unwrap_or(default);
    if !(1..=365).contains(&d) {
        return Err(ApiError::invalid("days must be 1 – 365."));
    }
    Ok(d)
}

/// Every file of a finished download predatarr listed, with what its release name claimed and
/// what the *arr read from it, newest first. Evidence for release-filter rules; nothing is
/// filtered on it.
#[utoipa::path(
    get, path = "/api/v1/queue/quality-claims", tag = "queue", params(ClaimQuery),
    responses((status = 200, body = [ClaimOut]), (status = 400, body = ErrorBody)),
)]
pub async fn list_quality_claims(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ClaimQuery>,
) -> Result<Json<Vec<ClaimOut>>, ApiError> {
    let limit = q.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1 – 500."));
    }
    if q.verdict.as_deref().is_some_and(|v| !VERDICTS.contains(&v)) {
        return Err(ApiError::invalid("verdict must be agrees, lower, higher or differs."));
    }
    if q.q.as_deref().is_some_and(|t| t.chars().count() > 200 || t.chars().any(char::is_control)) {
        return Err(ApiError::invalid("q must be at most 200 characters without control characters."));
    }
    let since = match q.days {
        Some(_) => Some(crate::now() - claim_days(q.days, 90)? * 86_400),
        None => None,
    };
    let filter = qdb::ClaimFilter {
        instance_id: q.instance.map(valid_id).transpose()?,
        verdict: q.verdict,
        q: q.q.filter(|t| !t.trim().is_empty()),
        since,
        before: q.before.map(valid_id).transpose()?,
        limit,
    };
    let names = names(&st).await?;
    let rows = qdb::list_claims(&st.db, &filter).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| ClaimOut {
                instance_name: names.get(&r.instance_id).cloned().unwrap_or_default(),
                markers: crate::queue::claims::markers(&r.release_title),
                rejections: serde_json::from_str(&r.rejections_json).unwrap_or_default(),
                id: r.id,
                instance_id: r.instance_id,
                download_id: r.download_id,
                file_name: r.file_name,
                release_title: r.release_title,
                indexer: r.indexer,
                protocol: r.protocol,
                release_group: r.release_group,
                item_kind: r.item_kind,
                arr_item_id: r.arr_item_id,
                claimed_quality: r.claimed_quality,
                claimed_source: r.claimed_source,
                claimed_resolution: r.claimed_resolution,
                parsed_quality: r.parsed_quality,
                file_quality: r.file_quality,
                file_source: r.file_source,
                file_resolution: r.file_resolution,
                verdict: r.verdict,
                arr_block: r.arr_block,
                first_seen_at: r.first_seen_at,
                last_seen_at: r.last_seen_at,
                seen_count: r.seen_count,
            })
            .collect(),
    ))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ClaimSummaryQuery {
    pub instance: Option<i64>,
    /// Claims seen within the last 1–365 days (default 90).
    pub days: Option<i64>,
    /// Entries per list, 1–200 (default 50).
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct ClaimSummaryOut {
    pub days: i64,
    /// Files summarized (at most 50,000, the newest).
    pub files: usize,
    #[serde(flatten)]
    pub summary: crate::queue::claims::ClaimSummary,
}

/// The claims grouped the ways a release-filter rule could key on: `claimed → file` qualities,
/// release-name markers, release groups and indexers, each with files and downloads per verdict.
/// A marker is only worth a rule where nearly all of its files are `lower`.
#[utoipa::path(
    get, path = "/api/v1/queue/quality-claims/summary", tag = "queue", params(ClaimSummaryQuery),
    responses((status = 200, body = ClaimSummaryOut), (status = 400, body = ErrorBody)),
)]
pub async fn quality_claims_summary(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ClaimSummaryQuery>,
) -> Result<Json<ClaimSummaryOut>, ApiError> {
    let days = claim_days(q.days, 90)?;
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1 – 200."));
    }
    let instance = q.instance.map(valid_id).transpose()?;
    let since = crate::now() - days * 86_400;
    let rows = qdb::claim_facts(&st.db, instance, since, crate::retention::CLAIM_KEEP_ROWS).await?;
    let summary = crate::queue::claims::summarize(&rows, limit as usize);
    Ok(Json(ClaimSummaryOut { days, files: rows.len(), summary }))
}
