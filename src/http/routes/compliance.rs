//! `GET /stats/compliance`: the share of files that meet their target over time, per instance and
//! per target, with a mark where a rule changed or a version took over
//! (docs/specs/compliance-trend.md).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::history::date_of;
use super::valid_id;
use crate::db::history::{self as hdb, DAY_SECS, Share};
use crate::db::library as lib;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

const MAX_DAYS: i64 = 365;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ComplianceQuery {
    /// Days to cover, ending today (UTC): 1–365, default 90.
    pub days: Option<i64>,
    /// Only this instance; default all.
    pub instance: Option<i64>,
}

/// One day of one series: files that meet their target, are below it, or have no file.
#[derive(Serialize, ToSchema)]
pub struct CompliancePoint {
    pub ok: i64,
    pub violation: i64,
    pub missing: i64,
}

impl From<Share> for CompliancePoint {
    fn from(s: Share) -> Self {
        Self { ok: s.ok, violation: s.violation, missing: s.missing }
    }
}

/// A line of the chart: one point per day of the answer, `null` where nothing is known.
#[derive(Serialize, ToSchema)]
pub struct ComplianceSeries {
    /// The instance or target id; absent for the total.
    pub id: Option<i64>,
    pub name: String,
    pub points: Vec<Option<CompliancePoint>>,
}

/// Where something changed that can move the line.
#[derive(Serialize, ToSchema)]
pub struct ComplianceMark {
    pub at: i64,
    /// The UTC day the mark falls on, as in `days`.
    pub date: String,
    /// `rule` (a target or its assignment changed) or `version`.
    pub kind: String,
    /// What changed, safe to show: a target's name, or a version number.
    pub label: String,
}

#[derive(Serialize, ToSchema)]
pub struct ComplianceOut {
    /// The UTC days, oldest first, as `YYYY-MM-DD`.
    pub days: Vec<String>,
    pub total: ComplianceSeries,
    pub instances: Vec<ComplianceSeries>,
    /// Per target, from the first day predatarr recorded targets (it did not before). Absent
    /// targets, and days without a count, are `null`.
    pub targets: Vec<ComplianceSeries>,
    pub marks: Vec<ComplianceMark>,
}

fn series(
    id: Option<i64>,
    name: String,
    days: std::ops::RangeInclusive<i64>,
    by_day: &BTreeMap<i64, Share>,
) -> ComplianceSeries {
    ComplianceSeries { id, name, points: days.map(|d| by_day.get(&d).copied().map(Into::into)).collect() }
}

fn rule_label(action: &str, name: Option<&str>) -> String {
    let what = match action {
        "target_created" => "added",
        "target_updated" => "changed",
        "target_deleted" => "deleted",
        "target_imported" => "imported",
        _ => return "Assignments changed".to_owned(),
    };
    match name {
        Some(n) => format!("Target “{}” {what}", n.chars().take(64).collect::<String>()),
        None => format!("A target was {what}"),
    }
}

/// The share of files that meet their target, per day.
#[utoipa::path(
    get, path = "/api/v1/stats/compliance", tag = "items", params(ComplianceQuery),
    responses((status = 200, body = ComplianceOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn compliance(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ComplianceQuery>,
) -> Result<Json<ComplianceOut>, ApiError> {
    let n = q.days.unwrap_or(90);
    if !(1..=MAX_DAYS).contains(&n) {
        return Err(ApiError::invalid("days must be 1–365."));
    }
    if let Some(id) = q.instance
        && lib::get_instance(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    let now = crate::now();
    let (first, last) = hdb::last_days(now, n);
    let (from, to) = (first * DAY_SECS, (last + 1) * DAY_SECS);
    let range = first..=last;

    // The instances: their daily counts, summed for the total.
    let mut instances = Vec::new();
    let mut total: BTreeMap<i64, Share> = BTreeMap::new();
    for inst in lib::list_instances(&st.db).await? {
        if q.instance.is_some_and(|i| i != inst.id) {
            continue;
        }
        let counts = hdb::daily_counts(&st.db, first, last, Some(inst.id)).await?;
        let by_day: BTreeMap<i64, Share> = counts
            .into_iter()
            .map(|(d, c)| (d, Share { ok: c.ok, violation: c.violation, missing: c.missing }))
            .collect();
        for (d, s) in &by_day {
            let t = total.entry(*d).or_default();
            t.ok += s.ok;
            t.violation += s.violation;
            t.missing += s.missing;
        }
        instances.push(series(Some(inst.id), inst.name, range.clone(), &by_day));
    }

    let names: BTreeMap<i64, String> = lib::list_targets(&st.db).await?.into_iter().map(|t| (t.id, t.name)).collect();
    let mut targets = Vec::new();
    for (id, by_day) in hdb::target_days(&st.db, first, last, q.instance).await? {
        if let Some(name) = names.get(&id) {
            targets.push(series(Some(id), name.clone(), range.clone(), &by_day));
        }
    }
    targets.sort_by_key(|t| t.name.to_lowercase());

    let mut marks: Vec<ComplianceMark> = Vec::new();
    for (at, action, name) in hdb::rule_changes(&st.db, from, to - 1).await? {
        marks.push(ComplianceMark {
            at,
            date: date_of(at.div_euclid(DAY_SECS)),
            kind: "rule".into(),
            label: rule_label(&action, name.as_deref()),
        });
    }
    for (at, version, commit) in hdb::versions_between(&st.db, from, to - 1).await? {
        let commit = commit.map(|c| format!(" ({})", c.chars().take(12).collect::<String>())).unwrap_or_default();
        marks.push(ComplianceMark {
            at,
            date: date_of(at.div_euclid(DAY_SECS)),
            kind: "version".into(),
            label: format!("Version {}{commit}", version.chars().take(32).collect::<String>()),
        });
    }
    marks.sort_by_key(|m| m.at);

    Ok(Json(ComplianceOut {
        days: range.clone().map(date_of).collect(),
        total: series(None, "All".into(), range, &total),
        instances,
        targets,
        marks,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_labels_name_the_target_when_the_entry_kept_it() {
        assert_eq!(rule_label("target_updated", Some("German")), "Target “German” changed");
        assert_eq!(rule_label("target_deleted", None), "A target was deleted");
        assert_eq!(rule_label("assignments_updated", Some("x")), "Assignments changed");
    }
}
