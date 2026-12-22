//! `/stuck`: why findings stay open, grouped by cause and title (SPEC §7.12.1).

use std::collections::{BTreeSet, HashMap};

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::hunts::{self, state};
use crate::db::library as lib;
use crate::db::probes;
use crate::db::stuck::{self, StuckRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::chance::{Chances, Subject, WINDOW};
use crate::hunt::policy::TargetPolicies;
use crate::hunt::probe::CheckVerdict;
use crate::rules::kinds;
use crate::settings::InstanceSettings;

const PAGE: usize = 50;
const PAGE_MAX: usize = 200;
/// What `POST /items/actions` takes at once.
const IDS_MAX: usize = 1000;
const Q_MAX: usize = 200;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct StuckQuery {
    /// Only this instance; default all.
    pub instance: Option<i64>,
    /// List the titles stuck for this cause (a `cause` of the answer). Without it only the counts.
    pub cause: Option<String>,
    /// Only titles that contain this text (at most 200 characters).
    pub q: Option<String>,
    /// Titles to skip, from `next_offset`.
    pub offset: Option<usize>,
    /// Titles per page: 1–200, default 50.
    pub limit: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub struct StuckCause {
    /// `looping`, `given_up`, `untagged_audio`, `no_release`, `long_shot`, `not_hunted`, `waiting`,
    /// `due`, `in_progress`, or for a finding a search cannot fix its `blocked_reason`.
    pub cause: String,
    /// A search cannot fix these: something has to change first.
    pub blocked: bool,
    pub items: usize,
    /// Movies and series.
    pub titles: usize,
    /// Searches spent on these findings since they opened.
    pub searches: i64,
}

#[derive(Serialize, ToSchema)]
pub struct StuckTitle {
    pub instance_id: i64,
    pub instance_name: String,
    /// `movie` or `series`.
    pub media: String,
    pub title: String,
    pub year: Option<i64>,
    pub series_arr_id: Option<i64>,
    /// Findings of the title with this cause.
    pub items: usize,
    /// Seasons they are in.
    pub seasons: Vec<i64>,
    /// Of them, files whose audio names no language (`PUT /items/{id}/audio-language`).
    pub untagged: usize,
    pub searches: i64,
    pub last_searched_at: Option<i64>,
    /// The findings' item ids, at most 1000: what `POST /items/actions` takes.
    pub item_ids: Vec<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct StuckOut {
    /// Open findings nobody ignored.
    pub total: usize,
    /// Every cause there is, most findings first.
    pub causes: Vec<StuckCause>,
    /// The titles of the `cause` asked for, most findings first.
    pub titles: Vec<StuckTitle>,
    pub next_offset: Option<usize>,
}

/// What is counted of one cause.
#[derive(Default)]
struct Count {
    blocked: bool,
    items: usize,
    searches: i64,
    titles: BTreeSet<(i64, i64)>,
}

/// Why the finding is still open: the first that applies, in the order the hunt decides.
fn cause(
    r: &StuckRow,
    now: i64,
    policies: &TargetPolicies,
    settings: &InstanceSettings,
    futile: bool,
    chances: &Chances,
) -> String {
    let fixed = |s: &str| s.to_owned();
    if r.downloading
        || [state::QUEUED, state::DISPATCHED, state::SEARCHED, state::GRABBED].contains(&r.hunt_state.as_str())
    {
        return fixed("in_progress");
    }
    if let Some(reason) = &r.blocked_reason {
        return reason.clone();
    }
    match r.hunt_state.as_str() {
        state::LOOPING => return fixed("looping"),
        state::EXHAUSTED => return fixed("given_up"),
        _ => {}
    }
    let hunted = policies.hunted_kinds(r.target_id, settings);
    let bazarr = policies.via_bazarr(r.target_id, settings) && r.kinds as u8 == kinds::SUBTITLE;
    if !settings.hunting_enabled || r.kinds as u8 & hunted == 0 && !bazarr {
        return fixed("not_hunted");
    }
    if r.untagged && r.kinds as u8 & kinds::AUDIO != 0 {
        return fixed("untagged_audio");
    }
    if futile {
        return fixed("no_release");
    }
    let subject = Subject {
        item_id: r.item_id,
        series_arr_id: r.series_arr_id,
        season: r.season,
        target_id: r.target_id,
        original_lang: r.original_lang.as_deref(),
    };
    if r.kinds as u8 & kinds::MISSING == 0 && chances.of(subject).is_some_and(|c| c.long_shot()) {
        return fixed("long_shot");
    }
    fixed(if r.cooldown_until.is_some_and(|t| t > now) { "waiting" } else { "due" })
}

/// Why findings are still open, by cause, and the titles behind one cause. Each finding has one
/// cause, the first that applies; ignored ones are left out.
#[utoipa::path(
    get, path = "/api/v1/stuck", tag = "items", params(StuckQuery),
    responses((status = 200, body = StuckOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn stuck(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<StuckQuery>,
) -> Result<Json<StuckOut>, ApiError> {
    let limit = q.limit.unwrap_or(PAGE);
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    if q.cause.as_ref().is_some_and(|c| c.is_empty() || c.len() > 64) {
        return Err(ApiError::invalid("Unknown cause."));
    }
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_lowercase);
    if text.as_ref().is_some_and(|t| t.chars().count() > Q_MAX) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    let instances = match q.instance {
        Some(id) => vec![lib::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?],
        None => lib::list_instances(&st.db).await?,
    };
    let now = crate::now();
    let mut total = 0;
    let mut causes: HashMap<String, Count> = HashMap::new();
    let mut titles: HashMap<(i64, i64), StuckTitle> = HashMap::new();
    for inst in &instances {
        let settings = InstanceSettings::from_db(&inst.settings_json);
        let policies = TargetPolicies::load(&st.db, inst.id).await?;
        let chances = if settings.hunt_by_chance {
            Chances::new(&hunts::chance_rows(&st.db, inst.id, now - WINDOW).await?)
        } else {
            Chances::default()
        };
        let futile: std::collections::HashSet<i64> = if settings.use_release_checks {
            probes::fresh(&st.db, inst.id, now - i64::from(settings.release_check_valid_for))
                .await?
                .into_iter()
                .filter(|(_, v)| CheckVerdict::parse(v).is_some_and(CheckVerdict::futile))
                .map(|(id, _)| id)
                .collect()
        } else {
            std::collections::HashSet::new()
        };
        for r in stuck::rows(&st.db, inst.id, now).await? {
            if text.as_ref().is_some_and(|t| !r.title.to_lowercase().contains(t)) {
                continue;
            }
            total += 1;
            let why = cause(&r, now, &policies, &settings, futile.contains(&r.item_id), &chances);
            let key = (inst.id, r.series_arr_id.unwrap_or(-r.item_id));
            let c = causes.entry(why.clone()).or_default();
            c.blocked = r.blocked_reason.as_deref() == Some(why.as_str());
            c.items += 1;
            c.searches += r.searches;
            c.titles.insert(key);
            if q.cause.as_deref() != Some(why.as_str()) {
                continue;
            }
            let t = titles.entry(key).or_insert_with(|| StuckTitle {
                instance_id: inst.id,
                instance_name: inst.name.clone(),
                media: if r.kind == "movie" { "movie" } else { "series" }.to_owned(),
                title: r.title.clone(),
                year: r.year,
                series_arr_id: r.series_arr_id,
                items: 0,
                seasons: Vec::new(),
                untagged: 0,
                searches: 0,
                last_searched_at: None,
                item_ids: Vec::new(),
            });
            t.items += 1;
            t.untagged += usize::from(r.untagged);
            t.searches += r.searches;
            t.last_searched_at = t.last_searched_at.max(r.last_searched_at);
            if let Some(n) = r.season.filter(|n| !t.seasons.contains(n)) {
                t.seasons.push(n);
            }
            if t.item_ids.len() < IDS_MAX {
                t.item_ids.push(r.item_id);
            }
        }
    }
    let mut causes: Vec<StuckCause> = causes
        .into_iter()
        .map(|(cause, c)| StuckCause {
            cause,
            blocked: c.blocked,
            items: c.items,
            titles: c.titles.len(),
            searches: c.searches,
        })
        .collect();
    causes.sort_by(|a, b| b.items.cmp(&a.items).then_with(|| a.cause.cmp(&b.cause)));
    let mut titles: Vec<StuckTitle> = titles.into_values().collect();
    titles.sort_by(|a, b| {
        b.items.cmp(&a.items).then_with(|| a.title.cmp(&b.title)).then_with(|| a.item_ids.cmp(&b.item_ids))
    });
    let offset = q.offset.unwrap_or(0).min(titles.len());
    let next_offset = (titles.len() - offset > limit).then_some(offset + limit);
    let titles = titles.into_iter().skip(offset).take(limit).collect();
    Ok(Json(StuckOut { total, causes, titles, next_offset }))
}
