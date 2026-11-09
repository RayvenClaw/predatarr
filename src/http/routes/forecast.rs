//! `/stats/forecast`: how long the backlog takes, what holds it and what a change would do
//! (SPEC §7.12).

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::forecast as fdb;
use crate::db::history::DAY_SECS;
use crate::db::library as lib;
use crate::db::{outcomes as odb, probes};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::forecast::{self as model, Backlog, Knobs, Measured, Projection};
use crate::hunt::policy::TargetPolicies;
use crate::hunt::probe::CheckVerdict;
use crate::rules::kinds;
use crate::settings::InstanceSettings;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ForecastQuery {
    /// Only this instance; default all.
    pub instance: Option<i64>,
}

/// Open findings the hunt would not search, per reason. Nothing here enters the estimate.
#[derive(Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct ForecastHeld {
    /// The *arr's profile cannot reach the target, or no release in the language exists.
    pub blocked: i64,
    /// Ignored by a person.
    pub ignored: i64,
    /// Attempts used up.
    pub given_up: i64,
    /// Imported again and again without a fix.
    pub looping: i64,
    /// Being searched or downloaded now; it waits again if that does not fix it.
    pub in_progress: i64,
    /// A fresh release check found nothing a search could use.
    pub no_release: i64,
    /// Of a kind this instance does not hunt, such as subtitles left to Bazarr or only reported.
    pub not_hunted: i64,
    /// In a lane whose batch size is 0.
    pub batch_off: i64,
}

/// One forecast's figures.
#[derive(Serialize, ToSchema)]
pub struct ForecastEstimate {
    /// Searches per day while the round lasts.
    pub searches_per_day: f64,
    /// Items those searches cover per day.
    pub items_per_day: f64,
    /// Days to search everything that waits once. `null` when nothing can be searched.
    pub round_days: Option<f64>,
    /// Days until nothing waits, at the fixes seen so far. `null` when that cannot be told.
    pub clear_days: Option<f64>,
    /// Findings fixed per day. `null` on too few fixes to tell.
    pub fixes_per_day: Option<f64>,
    /// `clear`, `shrinking`, `growing`, `unknown` or `off`.
    pub trend: String,
    /// What holds the round: `daily_search_cap`, `hourly_search_cap`, `batch`, `daily_upgrade_cap`,
    /// `indexers`, `pace`, `cooldown` or `none`.
    pub limited_by: String,
}

impl From<Projection> for ForecastEstimate {
    fn from(p: Projection) -> Self {
        Self {
            searches_per_day: p.searches_per_day,
            items_per_day: p.items_per_day,
            round_days: p.round_days,
            clear_days: p.clear_days,
            fixes_per_day: p.fixes_per_day,
            trend: p.trend.as_str().to_owned(),
            limited_by: p.limited_by.as_str().to_owned(),
        }
    }
}

/// The estimate with one setting changed.
#[derive(Serialize, ToSchema)]
pub struct ForecastScenario {
    /// `daily_search_cap`, `hourly_search_cap`, `batch` (both batch sizes together),
    /// `daily_upgrade_cap`, `cycle_interval` or `item_cooldown`.
    pub setting: String,
    pub from: u32,
    pub to: u32,
    pub estimate: ForecastEstimate,
}

/// The estimate held against what the daily counts measured over the same window.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ForecastCheck {
    /// Day-to-day steps the measured change covers (jumps left out).
    pub days: i64,
    /// Open findings (below target or without a file) at the window's first snapshot and now.
    pub from_open: i64,
    pub to_open: i64,
    /// Days left out because the count jumped by more than 5 % at once (a target edit, a first
    /// sync): not something hunting did.
    pub jumps: i64,
    /// The measured change per day; positive grows.
    pub measured_per_day: f64,
    /// What the estimate expects per day: new findings minus fixes; `null` without an estimate.
    pub predicted_per_day: Option<f64>,
    /// `agrees`; `disagrees` (one says shrinking, the other growing); `slower` (both shrink, but
    /// the counts at under a quarter of the pace expected); `unknown` (under a week of counts, or no
    /// estimate).
    pub verdict: String,
}

/// A step bigger than this share of the count (and [`JUMP_FLOOR`]) is a jump, not a day's work.
const JUMP_SHARE: f64 = 0.05;
const JUMP_FLOOR: i64 = 200;
/// Fewer steps than this say nothing.
const CHECK_MIN_DAYS: i64 = 7;
/// Changes under this many findings a day count as flat.
const CHECK_NOISE: f64 = 1.0;

/// The measured change of `open` (one count per day, oldest first), held against `predicted`.
pub fn check(open: &[i64], predicted: Option<f64>) -> Option<ForecastCheck> {
    let (&from_open, &to_open) = (open.first()?, open.last()?);
    let (mut sum, mut days, mut jumps) = (0i64, 0i64, 0i64);
    for w in open.windows(2) {
        let step = w[1] - w[0];
        if step.abs() > JUMP_FLOOR && (step.abs() as f64) > JUMP_SHARE * w[0].max(1) as f64 {
            jumps += 1;
        } else {
            sum += step;
            days += 1;
        }
    }
    let measured = if days > 0 { sum as f64 / days as f64 } else { 0.0 };
    let verdict = match predicted {
        _ if days < CHECK_MIN_DAYS => "unknown",
        None => "unknown",
        Some(p) if p < -CHECK_NOISE && measured > CHECK_NOISE => "disagrees",
        Some(p) if p > CHECK_NOISE && measured < -CHECK_NOISE => "disagrees",
        Some(p) if p < -CHECK_NOISE && measured > p * 0.25 => "slower",
        Some(_) => "agrees",
    };
    Some(ForecastCheck {
        days,
        from_open,
        to_open,
        jumps,
        measured_per_day: measured,
        predicted_per_day: predicted,
        verdict: verdict.to_owned(),
    })
}

/// What the estimate expects the open count to do per day.
fn predicted_per_day(p: &Projection, m: &Measured) -> Option<f64> {
    match p.trend {
        model::Trend::Shrinking | model::Trend::Growing => {
            p.fixes_per_day.map(|f| m.new_per_day - f - m.other_fixes_per_day)
        }
        _ => None,
    }
}

#[derive(Serialize, ToSchema)]
pub struct InstanceForecast {
    pub instance_id: i64,
    pub name: String,
    /// Findings below target or without a file.
    pub open: i64,
    /// Those a search would go out for, in cooldown or not.
    pub waiting: i64,
    /// Of those, items without a file.
    pub missing: i64,
    /// Of those, items waiting out their cooldown now.
    pub cooling: i64,
    /// Of those, items no search has covered yet.
    pub never_searched: i64,
    pub held: ForecastHeld,
    /// Seconds an item waits after a search.
    pub cooldown_secs: u32,
    /// The longest wait after searches in a row that brought nothing (`cooldown_max`); `null` while
    /// waits do not grow (SPEC §5.4).
    pub cooldown_max_secs: Option<u32>,
    /// Items one search covers, measured.
    pub items_per_search: f64,
    /// Items searched per finding a hunt fixed. `null` on too few fixes.
    pub searches_per_fix: Option<f64>,
    /// New findings on a usual day.
    pub new_per_day: f64,
    /// Findings fixed per day other than by hunts.
    pub other_fixes_per_day: f64,
    /// Searches per day, averaged over the last 7 days.
    pub recent_per_day: f64,
    /// The busiest of the last 14 days.
    pub peak_per_day: i64,
    pub estimate: ForecastEstimate,
    pub scenarios: Vec<ForecastScenario>,
    /// The estimate against the measured counts of the same window: says plainly when they disagree.
    pub check: Option<ForecastCheck>,
}

#[derive(Serialize, ToSchema)]
pub struct TargetBudget {
    pub target_id: Option<i64>,
    /// `null` for a target that was deleted.
    pub name: Option<String>,
    /// Searches, each hunt's split evenly over its items.
    pub searches: f64,
    /// Its share of the searches, 0 – 1.
    pub share: f64,
    /// Findings hunts fixed in the same days.
    pub fixed: i64,
    /// Findings open now.
    pub open: i64,
}

#[derive(Serialize, ToSchema)]
pub struct ForecastOut {
    /// Days the figures are measured over.
    pub window_days: i64,
    pub instances: Vec<InstanceForecast>,
    pub targets: Vec<TargetBudget>,
}

/// What waits and what does not, as the cycle would decide (SPEC §5.2).
struct Sorted {
    backlog: Backlog,
    cooling: i64,
    never_searched: i64,
    held: ForecastHeld,
}

fn sort_items(
    items: &[fdb::OpenItem],
    s: &InstanceSettings,
    policies: &TargetPolicies,
    futile: &HashSet<i64>,
) -> Sorted {
    let mut out = Sorted { backlog: Backlog::default(), cooling: 0, never_searched: 0, held: ForecastHeld::default() };
    for item in items {
        let missing = item.kinds as u8 & kinds::MISSING != 0;
        let batch = if missing { s.batch_missing } else { s.batch_upgrade };
        if item.ignored {
            out.held.ignored += 1;
        } else if item.blocked {
            out.held.blocked += 1;
        } else if item.given_up() {
            out.held.given_up += 1;
        } else if item.looping() {
            out.held.looping += 1;
        } else if item.in_progress() {
            out.held.in_progress += 1;
        } else if item.kinds as u8 & policies.hunted_kinds(item.target_id, s) == 0 {
            out.held.not_hunted += 1;
        } else if futile.contains(&item.item_id) {
            out.held.no_release += 1;
        } else if batch == 0 {
            out.held.batch_off += 1;
        } else {
            let lane = if missing { &mut out.backlog.missing } else { &mut out.backlog.upgrades };
            *lane += 1;
            out.cooling += i64::from(item.cooling);
            out.never_searched += i64::from(item.never_searched);
        }
    }
    out
}

async fn instance_forecast(st: &AppState, inst: &lib::InstanceRow, now: i64) -> Result<InstanceForecast, ApiError> {
    let db = &st.db;
    let s = InstanceSettings::from_db(&inst.settings_json);
    let window = now - model::WINDOW_DAYS * DAY_SECS;

    let items = fdb::open_items(db, inst.id, now).await?;
    let futile: HashSet<i64> = if s.use_release_checks {
        probes::fresh(db, inst.id, now - i64::from(s.release_check_valid_for))
            .await?
            .into_iter()
            .filter(|(_, v)| CheckVerdict::parse(v).is_some_and(CheckVerdict::futile))
            .map(|(id, _)| id)
            .collect()
    } else {
        HashSet::new()
    };
    // Each finding is searched as its target's hunt policy says, as in the cycle (SPEC §5.7).
    let policies = TargetPolicies::load(db, inst.id).await?;
    let sorted = sort_items(&items, &s, &policies, &futile);

    let spent = fdb::searches(db, inst.id, window).await?;
    let outcome = odb::summary(db, window, now + 1, Some(inst.id)).await?;
    let since = odb::recorded_since(db, Some(inst.id)).await?.unwrap_or(now);
    let observed = ((now - since) / DAY_SECS).clamp(1, model::WINDOW_DAYS);
    // Outcomes carry no target: count the kinds any of them hunts.
    let opened = fdb::opened_days(db, inst.id, window, i64::from(policies.any_hunted_kinds(&s))).await?;
    let peak = fdb::search_days(db, inst.id, now - model::PACE_DAYS * DAY_SECS).await?;
    let recent = fdb::searches(db, inst.id, now - model::RECENT_DAYS * DAY_SECS).await?;
    let other_fixes = (outcome.fixed - outcome.fixed_by_hunt - outcome.fixed_by_subtitle).max(0);

    let measured = Measured {
        units: spent.units,
        items: spent.items,
        upgrade_items: spent.upgrade_items,
        upgrade_grabs: fdb::upgrade_grabs(db, inst.id, window).await?,
        hunt_fixes: outcome.fixed_by_hunt,
        other_fixes_per_day: other_fixes as f64 / observed as f64,
        new_per_day: model::usual_per_day(&opened, observed),
        peak_per_day: peak.iter().copied().max().unwrap_or(0),
        indexer_limit: fdb::indexer_query_limit(db, inst.id).await?,
    };
    let mut knobs = Knobs::of(&s);
    // The worker hunts only while enabled and not paused (hunt::mod's `active`).
    if !inst.enabled || inst.paused_reason.is_some() {
        knobs.active_share = 0.0;
    }
    let forecast = model::forecast(&knobs, &sorted.backlog, &measured);
    let open_days = fdb::open_by_day(db, inst.id, window, now).await?;
    let checked = check(&open_days, predicted_per_day(&forecast.now, &measured));

    Ok(InstanceForecast {
        instance_id: inst.id,
        name: inst.name.clone(),
        open: items.len() as i64,
        waiting: sorted.backlog.total(),
        missing: sorted.backlog.missing,
        cooling: sorted.cooling,
        never_searched: sorted.never_searched,
        held: sorted.held,
        cooldown_secs: s.item_cooldown,
        cooldown_max_secs: s.cooldown_growth.then_some(s.cooldown_max),
        items_per_search: measured.items_per_search(),
        searches_per_fix: measured.searches_per_fix(),
        new_per_day: measured.new_per_day,
        other_fixes_per_day: measured.other_fixes_per_day,
        recent_per_day: recent.units as f64 / model::RECENT_DAYS as f64,
        peak_per_day: measured.peak_per_day,
        check: checked,
        estimate: forecast.now.into(),
        scenarios: forecast
            .scenarios
            .into_iter()
            .map(|c| ForecastScenario {
                setting: c.setting.to_owned(),
                from: c.from,
                to: c.to,
                estimate: c.projection.into(),
            })
            .collect(),
    })
}

#[utoipa::path(
    get, path = "/api/v1/stats/forecast", tag = "items", params(ForecastQuery),
    responses((status = 200, body = ForecastOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn forecast(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ForecastQuery>,
) -> Result<Json<ForecastOut>, ApiError> {
    let list = match q.instance {
        Some(id) => vec![lib::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?],
        None => lib::list_instances(&st.db).await?,
    };
    let now = crate::now();
    let mut instances = Vec::with_capacity(list.len());
    for inst in &list {
        instances.push(instance_forecast(&st, inst, now).await?);
    }

    let budget = fdb::target_budget(&st.db, now - model::WINDOW_DAYS * DAY_SECS, q.instance).await?;
    // Of every target's searches, not only of the ones listed.
    let total = budget.first().map_or(0.0, |t| t.all_searches);
    let targets = budget
        .into_iter()
        .map(|t| TargetBudget {
            target_id: t.target_id,
            name: t.name,
            searches: t.searches,
            share: if total > 0.0 { t.searches / total } else { 0.0 },
            fixed: t.fixed,
            open: t.open,
        })
        .collect();
    Ok(Json(ForecastOut { window_days: model::WINDOW_DAYS, instances, targets }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, kinds: u8) -> fdb::OpenItem {
        fdb::OpenItem {
            item_id: id,
            kinds: i64::from(kinds),
            blocked: false,
            ignored: false,
            cooling: false,
            never_searched: false,
            hunt_state: "idle".to_owned(),
            downloading: false,
            target_id: None,
        }
    }

    #[test]
    fn the_estimate_is_held_against_the_measured_counts() {
        // A backlog said to shrink 86 a day that grew 13 a day, with a target edit in the middle.
        let mut open = vec![10_400];
        for i in 0..14 {
            let last = *open.last().unwrap();
            open.push(if i == 5 { last - 9000 } else { last + 13 });
        }
        let c = check(&open, Some(-86.0)).unwrap();
        assert_eq!((c.days, c.jumps, c.verdict.as_str()), (13, 1, "disagrees"));
        assert!((c.measured_per_day - 13.0).abs() < 1e-9);
        assert_eq!((c.from_open, c.to_open), (10_400, open[14]));

        let falling: Vec<i64> = (0..10).map(|d| 5000 - 80 * d).collect();
        assert_eq!(check(&falling, Some(-86.0)).unwrap().verdict, "agrees");
        let crawling: Vec<i64> = (0..10).map(|d| 5000 - 10 * d).collect();
        assert_eq!(check(&crawling, Some(-86.0)).unwrap().verdict, "slower");
        assert_eq!(check(&falling, Some(40.0)).unwrap().verdict, "disagrees", "said to grow, shrank");
        assert_eq!(check(&falling[..5], Some(-86.0)).unwrap().verdict, "unknown", "under a week");
        assert_eq!(check(&falling, None).unwrap().verdict, "unknown");
        assert!(check(&[], Some(-1.0)).is_none());
        // Small counts move freely: 30 of 100 is under the jump floor.
        let small = [100, 130, 130, 130, 130, 130, 130, 130];
        assert_eq!(check(&small, Some(-5.0)).unwrap().jumps, 0);
    }

    #[test]
    fn items_are_sorted_the_way_the_cycle_would_pick_them() {
        let s = InstanceSettings { batch_missing: 0, ..InstanceSettings::default() };
        let items = [
            fdb::OpenItem { cooling: true, never_searched: true, ..item(1, kinds::AUDIO) },
            fdb::OpenItem { ignored: true, blocked: true, ..item(2, kinds::AUDIO) },
            fdb::OpenItem { blocked: true, ..item(3, kinds::AUDIO) },
            fdb::OpenItem { hunt_state: "exhausted".to_owned(), ..item(4, kinds::QUALITY) },
            fdb::OpenItem { hunt_state: "looping".to_owned(), ..item(5, kinds::AUDIO) },
            item(6, kinds::SUBTITLE),
            item(7, kinds::AUDIO),
            item(8, kinds::MISSING),
            fdb::OpenItem { hunt_state: "grabbed".to_owned(), ..item(9, kinds::AUDIO) },
            fdb::OpenItem { downloading: true, ..item(10, kinds::AUDIO) },
        ];
        let got = sort_items(&items, &s, &TargetPolicies::default(), &HashSet::from([7]));
        assert_eq!(got.backlog, Backlog { missing: 0, upgrades: 1 });
        assert_eq!((got.cooling, got.never_searched), (1, 1));
        assert_eq!(
            got.held,
            ForecastHeld {
                blocked: 1,
                ignored: 1,
                given_up: 1,
                looping: 1,
                in_progress: 2,
                no_release: 1,
                not_hunted: 1,
                batch_off: 1
            }
        );
    }
}
