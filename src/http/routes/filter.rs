//! `/instances/{id}/release-filter`: what the release filter did for an instance, and what it
//! could not judge (docs/specs/release-filter.md §8).

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::library as lib_db;
use crate::filter::service::Removal;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::settings::{FilterMode, InstanceSettings};

#[derive(Deserialize, IntoParams)]
pub struct ReportQuery {
    /// Days of counters, 1 – 90 (default 30).
    pub days: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct FilterDay {
    /// UTC day number (Unix seconds / 86 400).
    pub day: i64,
    pub judged: i64,
    /// Removed, or in `log` mode would have been.
    pub removed: i64,
    /// Kept because something could not be judged for sure.
    pub kept_unknown: i64,
    /// Kept by the RSS guards (never empty, oldest release stays).
    pub kept_guard: i64,
    pub quality_not_allowed: i64,
    pub below_min_format_score: i64,
    pub not_an_upgrade: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Unsupported {
    pub implementation: String,
    pub count: usize,
}

/// What the filter works with for this instance.
#[derive(Serialize, ToSchema)]
pub struct FilterEngine {
    pub profiles: usize,
    /// Profiles used by an item: they judge RSS and searches for unknown items.
    pub profiles_in_use: usize,
    pub formats: usize,
    /// Specifications always judged "unknown", by implementation.
    pub unsupported: Vec<Unsupported>,
    /// Formats with a pattern that did not compile.
    pub broken: Vec<String>,
    /// Patterns switched off after running into the backtracking limit.
    pub runaway_patterns: u64,
}

#[derive(Serialize, ToSchema)]
pub struct FilterReport {
    pub instance_id: i64,
    /// The server's current UTC day number; `days` covers the days up to it.
    pub today: i64,
    pub mode: FilterMode,
    pub upgrades: bool,
    /// Oldest first.
    pub days: Vec<FilterDay>,
    /// The last removals (at most 200), newest first; kept in memory only.
    pub recent: Vec<Removal>,
    /// `None` while the filter is off or not built yet.
    pub engine: Option<FilterEngine>,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/release-filter", tag = "instances",
    params(("id" = i64, Path), ReportQuery),
    responses((status = 200, body = FilterReport), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn filter_report(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<FilterReport>, ApiError> {
    let days = q.days.unwrap_or(30);
    if !(1..=90).contains(&days) {
        return Err(ApiError::invalid("The days must be 1 – 90."));
    }
    let inst = lib_db::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let today = crate::now().div_euclid(86_400);
    let from = today - days + 1;
    let rows = st.filter.days(inst.id, from).await?;
    let engine = st.filter.instance(inst.id).map(|f| FilterEngine {
        profiles: f.profiles.len(),
        profiles_in_use: f.in_use.len(),
        formats: f.formats.len(),
        unsupported: f
            .formats
            .unsupported
            .iter()
            .map(|(implementation, count)| Unsupported { implementation: implementation.clone(), count: *count })
            .collect(),
        broken: f.formats.broken.clone(),
        runaway_patterns: f.formats.blown(),
    });
    Ok(Json(FilterReport {
        instance_id: inst.id,
        today,
        mode: settings.filter_mode,
        upgrades: settings.filter_upgrades,
        days: rows
            .into_iter()
            .map(|(day, c)| FilterDay {
                day,
                judged: c.judged,
                removed: c.removed,
                kept_unknown: c.kept_unknown,
                kept_guard: c.kept_guard,
                quality_not_allowed: c.by_rule[0],
                below_min_format_score: c.by_rule[1],
                not_an_upgrade: c.by_rule[2],
            })
            .collect(),
        recent: if settings.filter_mode == FilterMode::Off { Vec::new() } else { st.filter.recent(inst.id) },
        engine,
    }))
}
