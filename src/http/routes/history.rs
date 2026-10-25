//! `/stats/history`: trends for the History page (SPEC §7.9).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::macros::format_description;
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::history::{self as hdb, Counts, DAY_SECS, HOUR_SECS};
use crate::db::library as lib;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

const MAX_DAYS: i64 = 365;
/// Hourly snapshots are kept a fortnight; a week is what the page offers.
const MAX_HOURS: i64 = 168;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// Days to cover, ending today (UTC): 1–365, default 30.
    pub days: Option<i64>,
    /// Hours to cover instead of days, ending with the current hour (UTC): 1–168. Each entry
    /// of the answer is then one hour.
    pub hours: Option<i64>,
    /// Only this instance; default all.
    pub instance: Option<i64>,
}

/// Item counts at the end of a day, as on the dashboard.
#[derive(Serialize, ToSchema)]
pub struct FindingCounts {
    pub total: i64,
    pub violation: i64,
    pub missing: i64,
    pub unknown: i64,
    pub ok: i64,
    pub ignored: i64,
    pub excluded: i64,
    /// Actionable (violation or missing) items per kind; an item can count in several.
    pub audio: i64,
    pub subtitle: i64,
    pub quality: i64,
    pub blocked: i64,
}

impl From<Counts> for FindingCounts {
    fn from(c: Counts) -> Self {
        Self {
            total: c.total,
            violation: c.violation,
            missing: c.missing,
            unknown: c.unknown,
            ok: c.ok,
            ignored: c.ignored,
            excluded: c.excluded,
            audio: c.audio,
            subtitle: c.subtitle,
            quality: c.quality,
            blocked: c.blocked,
        }
    }
}

/// One UTC day, or one UTC hour when asked for hours.
#[derive(Serialize, ToSchema)]
pub struct HistoryDay {
    /// `YYYY-MM-DD`, UTC; `YYYY-MM-DDTHH` for an hour.
    pub date: String,
    /// The counts at the end of the day. Absent before predatarr first recorded any.
    pub findings: Option<FindingCounts>,
    /// Hunts that started in this period.
    pub hunts: i64,
    /// Hunts that failed or were aborted.
    pub failed_hunts: i64,
    /// Search units those hunts used (rescans use none).
    pub searches: i64,
    /// Items the cycle picked as upgrades.
    pub upgrades: i64,
    /// Items covered by hunts that finished.
    pub checked: i64,
    /// Of those, no longer violating when the hunt finished.
    pub fixed: i64,
    /// Queue imports completed this day.
    pub imports: i64,
    /// Queue removals completed this day.
    pub removals: i64,
}

#[derive(Serialize, ToSchema)]
pub struct HistoryOut {
    /// `day` or `hour`: the span of each entry.
    pub granularity: String,
    /// Oldest first, one entry per day (or hour) in the range, the current one last.
    pub days: Vec<HistoryDay>,
}

pub(crate) fn date_of(day: i64) -> String {
    OffsetDateTime::from_unix_timestamp(day * DAY_SECS)
        .ok()
        .and_then(|t| t.date().format(format_description!("[year]-[month]-[day]")).ok())
        .unwrap_or_default()
}

pub(crate) fn hour_of(hour: i64) -> String {
    OffsetDateTime::from_unix_timestamp(hour * HOUR_SECS)
        .ok()
        .and_then(|t| t.format(format_description!("[year]-[month]-[day]T[hour]")).ok())
        .unwrap_or_default()
}

#[utoipa::path(
    get, path = "/api/v1/stats/history", tag = "items", params(HistoryQuery),
    responses((status = 200, body = HistoryOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn history(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<HistoryOut>, ApiError> {
    let hourly = match (q.days, q.hours) {
        (Some(_), Some(_)) => return Err(ApiError::invalid("Give days or hours, not both.")),
        (_, Some(h)) if !(1..=MAX_HOURS).contains(&h) => return Err(ApiError::invalid("hours must be 1–168.")),
        (_, Some(_)) => true,
        (d, None) if !(1..=MAX_DAYS).contains(&d.unwrap_or(30)) => {
            return Err(ApiError::invalid("days must be 1–365."));
        }
        _ => false,
    };
    if let Some(id) = q.instance
        && lib::get_instance(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    let now = crate::now();
    let (secs, (first, last)) = match q.hours {
        Some(h) => (HOUR_SECS, hdb::last_hours(now, h)),
        None => (DAY_SECS, hdb::last_days(now, q.days.unwrap_or(30))),
    };
    let (from, to) = (first * secs, (last + 1) * secs);

    let mut counts = if hourly {
        hdb::hourly_counts(&st.db, first, last, q.instance).await?
    } else {
        hdb::daily_counts(&st.db, first, last, q.instance).await?
    };
    let hunts: HashMap<i64, _> =
        hdb::hunt_days(&st.db, from, to, secs, q.instance).await?.into_iter().map(|h| (h.day, h)).collect();
    let queue: HashMap<i64, _> =
        hdb::queue_days(&st.db, from, to, secs, q.instance).await?.into_iter().map(|d| (d.day, d)).collect();

    let days = (first..=last)
        .map(|n| {
            let h = hunts.get(&n).cloned().unwrap_or_default();
            let qd = queue.get(&n).cloned().unwrap_or_default();
            HistoryDay {
                date: if hourly { hour_of(n) } else { date_of(n) },
                findings: counts.remove(&n).map(Into::into),
                hunts: h.hunts,
                failed_hunts: h.failed,
                searches: h.searches,
                upgrades: h.upgrades,
                checked: h.checked,
                fixed: h.fixed,
                imports: qd.imports,
                removals: qd.removals,
            }
        })
        .collect();
    let granularity = if hourly { "hour" } else { "day" }.to_string();
    Ok(Json(HistoryOut { granularity, days }))
}
