//! `/stats/outcomes`: time to fix, cost per fix and grabs per indexer (SPEC §7.10).

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::history::DAY_SECS;
use crate::db::library as lib;
use crate::db::outcomes as odb;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

const MAX_DAYS: i64 = 365;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct OutcomesQuery {
    /// Days to cover, ending now: 1–365, default 30.
    pub days: Option<i64>,
    /// Only this instance; default all.
    pub instance: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct OutcomeSummary {
    /// Findings that appeared in the range.
    pub opened: i64,
    /// Findings fixed in the range (not counting those a rule change cleared).
    pub fixed: i64,
    /// Of those, fixed by a predatarr hunt (search, grab, import).
    pub fixed_by_hunt: i64,
    /// Fixed by importing a download from the *arr queue.
    pub fixed_by_queue: i64,
    /// Fixed by a subtitle download through Bazarr.
    pub fixed_by_subtitle: i64,
    /// Fixed some other way (the *arr's own searches, manual imports …).
    pub fixed_elsewhere: i64,
    /// Findings a rule change cleared in the range (target, assignment, setting or *arr profile
    /// edits): no longer flagged, but not fixed, so left out of `fixed` and the time to fix.
    pub reassessed: i64,
    /// Findings still open now, whatever the range.
    pub open_now: i64,
    /// Search units spent in the range.
    pub searches: i64,
    /// Search units per finding a hunt fixed; `null` while none was.
    pub searches_per_hunt_fix: Option<f64>,
}

#[derive(Serialize, ToSchema)]
pub struct KindTime {
    /// `missing`, `quality`, `audio` or `subtitle`.
    pub kind: String,
    pub count: i64,
    pub median_secs: i64,
}

#[derive(Serialize, ToSchema)]
pub struct TimeToFix {
    /// Fixes in the range.
    pub count: i64,
    pub median_secs: Option<i64>,
    pub p90_secs: Option<i64>,
    pub by_kind: Vec<KindTime>,
}

#[derive(Serialize, ToSchema)]
pub struct IndexerOutcome {
    pub indexer: String,
    pub grabs: i64,
    /// Imported, and the item then met its target.
    pub fixed: i64,
    /// Imported, but the item still violates its target.
    pub no_fix: i64,
    /// Imported, but the file could not be judged yet (e.g. the *arr has not analysed it): neither a
    /// fix nor a failure until a later read can tell.
    pub unverified: i64,
    pub failed: i64,
    /// Never imported within the import timeout.
    pub stalled: i64,
    /// Still downloading or waiting for import.
    pub pending: i64,
    /// `fixed` over grabs that ended and were judged (`unverified` ones left out); `null` while none.
    pub fix_rate: Option<f64>,
}

#[derive(Serialize, ToSchema)]
pub struct TargetOutcome {
    pub target_id: Option<i64>,
    /// `null` for a target that was deleted.
    pub name: Option<String>,
    pub open: i64,
    pub fixed: i64,
    /// Searches over all these findings.
    pub searches: i64,
    /// Searches spent on findings that are still open.
    pub unresolved_searches: i64,
    /// Open findings the hunt has given up on.
    pub exhausted: i64,
    /// Open findings the hunt leaves alone because their imports never fixed them (upgrade loops).
    pub looping: i64,
}

#[derive(Serialize, ToSchema)]
pub struct OutcomesOut {
    pub days: i64,
    /// When recording began (Unix seconds); nothing earlier can be reported. `null` before the first finding.
    pub recorded_since: Option<i64>,
    pub summary: OutcomeSummary,
    pub time_to_fix: TimeToFix,
    pub indexers: Vec<IndexerOutcome>,
    pub targets: Vec<TargetOutcome>,
}

#[utoipa::path(
    get, path = "/api/v1/stats/outcomes", tag = "items", params(OutcomesQuery),
    responses((status = 200, body = OutcomesOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn outcomes(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<OutcomesQuery>,
) -> Result<Json<OutcomesOut>, ApiError> {
    let days = q.days.unwrap_or(30);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(ApiError::invalid("days must be 1–365."));
    }
    if let Some(id) = q.instance
        && lib::get_instance(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    // Whole UTC days, like the history charts on the same page.
    let (first, last) = crate::db::history::last_days(crate::now(), days);
    let (from, to) = (first * DAY_SECS, (last + 1) * DAY_SECS);

    let s = odb::summary(&st.db, from, to, q.instance).await?;
    let searches: i64 = crate::db::history::hunt_days(&st.db, from, to, crate::db::history::DAY_SECS, q.instance)
        .await?
        .iter()
        .map(|d| d.searches)
        .sum();
    let ttf = odb::time_to_fix(&st.db, from, to, q.instance).await?;
    let indexers = odb::indexers(&st.db, from, to, q.instance).await?;
    let targets = odb::targets(&st.db, from, to, q.instance).await?;
    let recorded_since = odb::recorded_since(&st.db, q.instance).await?;

    Ok(Json(OutcomesOut {
        days,
        recorded_since,
        summary: OutcomeSummary {
            opened: s.opened,
            fixed: s.fixed,
            fixed_by_hunt: s.fixed_by_hunt,
            fixed_by_queue: s.fixed_by_queue,
            fixed_by_subtitle: s.fixed_by_subtitle,
            fixed_elsewhere: s.fixed - s.fixed_by_hunt - s.fixed_by_queue - s.fixed_by_subtitle,
            reassessed: s.reassessed,
            open_now: s.open_now,
            searches,
            searches_per_hunt_fix: (s.fixed_by_hunt > 0).then(|| searches as f64 / s.fixed_by_hunt as f64),
        },
        time_to_fix: TimeToFix {
            count: ttf.count,
            median_secs: ttf.median_secs,
            p90_secs: ttf.p90_secs,
            by_kind: ttf
                .by_kind
                .into_iter()
                .map(|k| KindTime { kind: k.kind.to_owned(), count: k.count, median_secs: k.median_secs })
                .collect(),
        },
        indexers: indexers
            .into_iter()
            .map(|i| {
                let ended = i.fixed + i.no_fix + i.failed + i.stalled;
                IndexerOutcome {
                    fix_rate: (ended > 0).then(|| i.fixed as f64 / ended as f64),
                    indexer: i.indexer,
                    grabs: i.grabs,
                    fixed: i.fixed,
                    no_fix: i.no_fix,
                    unverified: i.unverified,
                    failed: i.failed,
                    stalled: i.stalled,
                    pending: i.pending,
                }
            })
            .collect(),
        targets: targets
            .into_iter()
            .map(|t| TargetOutcome {
                target_id: t.target_id,
                name: t.name,
                open: t.open,
                fixed: t.fixed,
                searches: t.searches,
                unresolved_searches: t.unresolved_searches,
                exhausted: t.exhausted,
                looping: t.looping,
            })
            .collect(),
    }))
}
