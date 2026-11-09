//! How long the backlog takes, what holds it and what a changed setting would do (SPEC §7.12).
//! Pure: `src/db/forecast.rs` reads the figures, the route puts them together.

use crate::settings::InstanceSettings;

/// Days of hunts and fixes the estimate is measured over.
pub const WINDOW_DAYS: i64 = 30;
/// Days whose busiest one sets the recent pace.
pub const PACE_DAYS: i64 = 14;
/// Days the recent searches per day are averaged over.
pub const RECENT_DAYS: i64 = 7;
/// Fixes below this say nothing about what a fix costs.
const MIN_FIXES: i64 = 5;
/// Upgrade items searched below this say nothing about how many get grabbed.
const MIN_UPGRADE_ITEMS: i64 = 20;
/// The recent pace counts as a limit only this far below what the settings allow.
const PACE_SHARE: f64 = 0.8;
const DAY: f64 = 86_400.0;
const HOURS: f64 = 24.0;

/// What holds a round of searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    DailySearchCap,
    HourlySearchCap,
    Batch,
    DailyUpgradeCap,
    Indexers,
    Pace,
    Cooldown,
    /// Nothing waits, or nothing can be searched.
    Nothing,
}

impl Limit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DailySearchCap => "daily_search_cap",
            Self::HourlySearchCap => "hourly_search_cap",
            Self::Batch => "batch",
            Self::DailyUpgradeCap => "daily_upgrade_cap",
            Self::Indexers => "indexers",
            Self::Pace => "pace",
            Self::Cooldown => "cooldown",
            Self::Nothing => "none",
        }
    }
}

/// Where the backlog is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    /// Nothing waits.
    Clear,
    Shrinking,
    /// New findings outrun the fixes.
    Growing,
    /// Too few fixes to tell.
    Unknown,
    /// Hunting is off, or nothing can be searched.
    Off,
}

impl Trend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Shrinking => "shrinking",
            Self::Growing => "growing",
            Self::Unknown => "unknown",
            Self::Off => "off",
        }
    }
}

/// The settings a forecast turns on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knobs {
    pub cycle_interval: u32,
    pub batch_missing: u32,
    pub batch_upgrade: u32,
    pub hourly_search_cap: u32,
    pub daily_search_cap: u32,
    pub daily_upgrade_cap: u32,
    pub item_cooldown: u32,
    /// The longest a growing wait gets (`cooldown_max`); `None` while waits do not grow.
    pub cooldown_max: Option<u32>,
    /// Share of the week hunting is allowed, 0 – 1.
    pub active_share: f64,
}

impl Knobs {
    pub fn of(s: &InstanceSettings) -> Self {
        Self {
            cycle_interval: s.cycle_interval,
            batch_missing: s.batch_missing,
            batch_upgrade: s.batch_upgrade,
            hourly_search_cap: s.hourly_search_cap,
            daily_search_cap: s.daily_search_cap,
            daily_upgrade_cap: s.daily_upgrade_cap,
            item_cooldown: s.item_cooldown,
            cooldown_max: s.cooldown_growth.then_some(s.cooldown_max),
            active_share: s.hunting_share(),
        }
    }

    fn cooldown_days(&self) -> f64 {
        f64::from(self.item_cooldown) / DAY
    }

    /// Days the searches after an item's first one take, when each comes a round or its wait after
    /// the one before, whichever is longer: `searches` more of them (fractional). Without growth
    /// every wait is `item_cooldown`; with it the n-th wait is that doubled n−1 times, at most
    /// `cooldown_max` (SPEC §5.4). It assumes no new release sets the growth back, so with growth
    /// it is the longest the backlog may take at that rate.
    fn later_searches_days(&self, searches: f64, round: f64) -> f64 {
        if searches <= 0.0 {
            return 0.0;
        }
        let base = self.cooldown_days();
        let cap = self.cooldown_max.map_or(base, |m| (f64::from(m) / DAY).max(base));
        let (mut total, mut left, mut wait) = (0.0, searches, base);
        // The wait doubles until it reaches the cap; after that every search costs the same.
        while left > 0.0 && wait < cap {
            let step = left.min(1.0);
            total += step * round.max(wait);
            left -= step;
            wait = (wait * 2.0).min(cap);
        }
        total + left * round.max(cap)
    }
}

/// Items waiting for a search, per lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Backlog {
    pub missing: i64,
    pub upgrades: i64,
}

impl Backlog {
    pub fn total(&self) -> i64 {
        self.missing.saturating_add(self.upgrades)
    }
}

/// What the last weeks showed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    /// Search units spent over `WINDOW_DAYS`.
    pub units: i64,
    /// Items those units covered.
    pub items: i64,
    /// Upgrade items the cycle searched over `WINDOW_DAYS`.
    pub upgrade_items: i64,
    /// Real upgrades among them.
    pub upgrade_grabs: i64,
    /// Findings hunts fixed over `WINDOW_DAYS`.
    pub hunt_fixes: i64,
    /// Findings fixed any other way, per day.
    pub other_fixes_per_day: f64,
    /// Findings opened on a usual day.
    pub new_per_day: f64,
    /// Most units on one day of the last `PACE_DAYS`.
    pub peak_per_day: i64,
    /// The largest linked indexer's daily queries; `None` when one has no limit.
    pub indexer_limit: Option<i64>,
}

impl Measured {
    /// Items one search unit covers: 1 for movies, more with season searches.
    pub fn items_per_search(&self) -> f64 {
        if self.units > 0 { (self.items as f64 / self.units as f64).max(1.0) } else { 1.0 }
    }

    /// Items searched per finding a hunt fixed; `None` on too few fixes.
    pub fn searches_per_fix(&self) -> Option<f64> {
        (self.hunt_fixes >= MIN_FIXES).then(|| (self.items as f64 / self.hunt_fixes as f64).max(1.0))
    }

    /// Real upgrades per upgrade item searched. `None` when none was grabbed, so the upgrade limit
    /// cannot be reached; 1, the strictest reading, on too few items to tell.
    fn grabs_per_upgrade(&self) -> Option<f64> {
        if self.upgrade_items < MIN_UPGRADE_ITEMS {
            return Some(1.0);
        }
        (self.upgrade_grabs > 0).then(|| (self.upgrade_grabs as f64 / self.upgrade_items as f64).min(1.0))
    }
}

/// Every limit in search units per day; infinite when it does not apply.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ceilings {
    daily: f64,
    hourly: f64,
    indexers: f64,
    pace: f64,
    missing_batch: f64,
    upgrade_batch: f64,
    upgrade_cap: f64,
}

impl Ceilings {
    fn of(k: &Knobs, m: &Measured) -> Self {
        let per_cycle = DAY * k.active_share / f64::from(k.cycle_interval);
        // The upgrade limit counts grabs: how many searches it takes to reach them.
        let per_grab = m.grabs_per_upgrade().map(|g| g * m.items_per_search());
        Self {
            daily: f64::from(k.daily_search_cap),
            hourly: f64::from(k.hourly_search_cap) * HOURS * k.active_share,
            indexers: m.indexer_limit.map_or(f64::INFINITY, |q| q as f64),
            pace: f64::INFINITY,
            missing_batch: f64::from(k.batch_missing) * per_cycle,
            upgrade_batch: f64::from(k.batch_upgrade) * per_cycle,
            upgrade_cap: per_grab.map_or(f64::INFINITY, |g| f64::from(k.daily_upgrade_cap) / g),
        }
    }

    fn shared(&self) -> f64 {
        self.daily.min(self.hourly).min(self.indexers).min(self.pace)
    }

    fn upgrades(&self) -> f64 {
        self.upgrade_batch.min(self.upgrade_cap)
    }

    /// Only `limit`, as if nothing else held the searches.
    fn only(&self, limit: Limit) -> Self {
        let mut alone = Self {
            daily: f64::INFINITY,
            hourly: f64::INFINITY,
            indexers: f64::INFINITY,
            pace: f64::INFINITY,
            missing_batch: f64::INFINITY,
            upgrade_batch: f64::INFINITY,
            upgrade_cap: f64::INFINITY,
        };
        match limit {
            Limit::DailySearchCap => alone.daily = self.daily,
            Limit::HourlySearchCap => alone.hourly = self.hourly,
            Limit::Indexers => alone.indexers = self.indexers,
            Limit::Pace => alone.pace = self.pace,
            Limit::DailyUpgradeCap => alone.upgrade_cap = self.upgrade_cap,
            Limit::Batch => {
                alone.missing_batch = self.missing_batch;
                alone.upgrade_batch = self.upgrade_batch;
            }
            Limit::Cooldown | Limit::Nothing => {}
        }
        alone
    }

    /// Days to search every waiting item once: missing items first, the two lanes sharing the
    /// search limits, and the lane left over speeding up once the other is through. `None` when
    /// something waits that nothing moves.
    fn round_days(&self, b: &Backlog, items_per_search: f64) -> Option<f64> {
        let shared = self.shared();
        let (missing, upgrades) = (b.missing as f64, b.upgrades as f64);
        let missing_rate = if b.missing > 0 { self.missing_batch.min(shared) * items_per_search } else { 0.0 };
        let spare = (shared - missing_rate / items_per_search).max(0.0);
        let upgrade_rate = if b.upgrades > 0 { self.upgrades().min(spare) * items_per_search } else { 0.0 };
        let (missing_days, upgrade_days) = (span(missing, missing_rate), span(upgrades, upgrade_rate));
        let first = missing_days.min(upgrade_days);
        if !first.is_finite() {
            return None;
        }
        // Whichever lane is left runs alone. Missing items lose nothing by that: they went first.
        let last = if missing_days >= upgrade_days {
            missing_days
        } else {
            let left = upgrades - upgrade_rate * first;
            first + span(left, self.upgrades().min(shared) * items_per_search)
        };
        last.is_finite().then_some(last)
    }

    /// What a round's length comes down to: the limit that alone would make it longest. Of two
    /// that allow the same, the first listed.
    fn holding(&self, b: &Backlog, items_per_search: f64) -> Limit {
        const ALL: [Limit; 6] = [
            Limit::DailySearchCap,
            Limit::HourlySearchCap,
            Limit::Batch,
            Limit::DailyUpgradeCap,
            Limit::Indexers,
            Limit::Pace,
        ];
        let mut best = (0.0, Limit::Nothing);
        for limit in ALL {
            if let Some(days) = self.only(limit).round_days(b, items_per_search)
                && days > best.0
            {
                best = (days, limit);
            }
        }
        best.1
    }
}

/// Days for `items` at `rate` a day: 0 with nothing to do, infinite with nothing moving.
fn span(items: f64, rate: f64) -> f64 {
    if items <= 0.0 {
        0.0
    } else if rate > 0.0 {
        items / rate
    } else {
        f64::INFINITY
    }
}

/// One setting's forecast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    pub searches_per_day: f64,
    pub items_per_day: f64,
    pub round_days: Option<f64>,
    pub clear_days: Option<f64>,
    pub fixes_per_day: Option<f64>,
    pub trend: Trend,
    pub limited_by: Limit,
}

/// One setting changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub setting: &'static str,
    pub from: u32,
    pub to: u32,
    pub projection: Projection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub now: Projection,
    pub scenarios: Vec<Scenario>,
}

fn project(k: &Knobs, b: &Backlog, m: &Measured, pace: f64) -> Projection {
    let per_search = m.items_per_search();
    let ceilings = Ceilings { pace, ..Ceilings::of(k, m) };
    let waiting = b.total() as f64;
    let idle = |trend, round| Projection {
        searches_per_day: 0.0,
        items_per_day: 0.0,
        round_days: round,
        clear_days: None,
        fixes_per_day: None,
        trend,
        limited_by: Limit::Nothing,
    };
    if b.total() == 0 {
        return idle(Trend::Clear, Some(0.0));
    }
    let Some(round) = ceilings.round_days(b, per_search).filter(|_| k.active_share > 0.0) else {
        return idle(Trend::Off, None);
    };
    let cooldown = k.cooldown_days();
    let items_per_day = waiting / round;
    let limited_by = if round < cooldown { Limit::Cooldown } else { ceilings.holding(b, per_search) };

    let (fixes_per_day, clear_days, trend) = match m.searches_per_fix() {
        None => (None, None, Trend::Unknown),
        Some(per_fix) => {
            let backlog_days = round + k.later_searches_days(per_fix - 1.0, round);
            let fixes = waiting / backlog_days;
            let net = fixes + m.other_fixes_per_day - m.new_per_day;
            if net > 0.0 {
                (Some(fixes), Some(waiting / net), Trend::Shrinking)
            } else {
                (Some(fixes), None, Trend::Growing)
            }
        }
    };
    Projection {
        searches_per_day: items_per_day / per_search,
        items_per_day,
        round_days: Some(round),
        clear_days,
        fixes_per_day,
        trend,
        limited_by,
    }
}

/// The recent pace, when it says more than the settings do: the busiest day was well under what
/// they allow, and could not have covered the backlog.
fn pace_limit(k: &Knobs, b: &Backlog, m: &Measured) -> f64 {
    let c = Ceilings::of(k, m);
    let lanes = if b.missing > 0 { c.missing_batch } else { 0.0 } + if b.upgrades > 0 { c.upgrades() } else { 0.0 };
    let allowed = lanes.min(c.shared());
    let peak = m.peak_per_day as f64;
    let held = m.peak_per_day > 0 && peak < allowed * PACE_SHARE && peak * m.items_per_search() < b.total() as f64;
    if held { peak } else { f64::INFINITY }
}

/// The settings a person can turn, one at a time, each within its range (SPEC §5.5).
fn levers(k: &Knobs, b: &Backlog) -> Vec<(&'static str, u32, u32, Knobs)> {
    let doubled = |v: u32, max: u32| v.saturating_mul(2).min(max).max(v);
    let halved = |v: u32, min: u32| (v / 2).max(min).min(v);
    let mut out = Vec::new();
    let mut lever = |name, from, to, next: Knobs| {
        if from != to {
            out.push((name, from, to, next));
        }
    };
    let daily = doubled(k.daily_search_cap, 10_000);
    lever("daily_search_cap", k.daily_search_cap, daily, Knobs { daily_search_cap: daily, ..*k });
    let hourly = doubled(k.hourly_search_cap, 1000);
    lever("hourly_search_cap", k.hourly_search_cap, hourly, Knobs { hourly_search_cap: hourly, ..*k });
    let (missing, upgrade) = (doubled(k.batch_missing, 100), doubled(k.batch_upgrade, 100));
    let batches = k.batch_missing.saturating_add(k.batch_upgrade);
    let next = Knobs { batch_missing: missing, batch_upgrade: upgrade, ..*k };
    lever("batch", batches, missing.saturating_add(upgrade), next);
    if b.upgrades > 0 {
        let upgrades = doubled(k.daily_upgrade_cap, 10_000);
        lever("daily_upgrade_cap", k.daily_upgrade_cap, upgrades, Knobs { daily_upgrade_cap: upgrades, ..*k });
    }
    let cycle = halved(k.cycle_interval, 300);
    lever("cycle_interval", k.cycle_interval, cycle, Knobs { cycle_interval: cycle, ..*k });
    let cooldown = halved(k.item_cooldown, 3600);
    lever("item_cooldown", k.item_cooldown, cooldown, Knobs { item_cooldown: cooldown, ..*k });
    out
}

/// The forecast at the current settings, and with each lever turned. The recent pace stays what
/// it is: it holds whatever the settings say.
pub fn forecast(k: &Knobs, b: &Backlog, m: &Measured) -> Forecast {
    let pace = pace_limit(k, b, m);
    let now = project(k, b, m, pace);
    let scenarios = if now.trend == Trend::Off || now.trend == Trend::Clear {
        Vec::new()
    } else {
        levers(k, b)
            .into_iter()
            .map(|(setting, from, to, next)| Scenario { setting, from, to, projection: project(&next, b, m, pace) })
            .collect()
    };
    Forecast { now, scenarios }
}

/// The usual value of `days` days, of which `rows` holds the ones with any: the median, so that a
/// first sync or a target edit that opens thousands in a day does not read as a daily rate.
pub fn usual_per_day(rows: &[i64], days: i64) -> f64 {
    let days = usize::try_from(days).unwrap_or(0).max(rows.len()).max(1);
    let mut all = rows.to_vec();
    all.resize(days, 0);
    all.sort_unstable();
    all.get(days / 2).copied().unwrap_or(0) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOBS: Knobs = Knobs {
        cycle_interval: 900,
        batch_missing: 5,
        batch_upgrade: 5,
        hourly_search_cap: 20,
        daily_search_cap: 200,
        daily_upgrade_cap: 50,
        item_cooldown: 7 * 86_400,
        cooldown_max: None,
        active_share: 1.0,
    };
    const UPGRADES: Backlog = Backlog { missing: 0, upgrades: 8000 };

    fn no_upgrade_limit() -> Measured {
        Measured { upgrade_items: 1000, ..Measured::default() }
    }

    fn close(a: Option<f64>, b: f64) {
        let a = a.expect("a value");
        assert!((a - b).abs() < 0.01, "{a} vs {b}");
    }

    #[test]
    fn the_daily_cap_sets_the_round_and_doubling_it_halves_it() {
        let f = forecast(&KNOBS, &UPGRADES, &no_upgrade_limit());
        assert_eq!(f.now.limited_by, Limit::DailySearchCap);
        assert_eq!(f.now.trend, Trend::Unknown);
        close(f.now.round_days, 40.0);
        close(Some(f.now.searches_per_day), 200.0);

        let daily = f.scenarios.iter().find(|s| s.setting == "daily_search_cap").unwrap();
        assert_eq!((daily.from, daily.to), (200, 400));
        close(daily.projection.round_days, 20.0);
        assert_eq!(daily.projection.limited_by, Limit::DailySearchCap);
    }

    #[test]
    fn a_doubled_limit_that_holds_nothing_changes_nothing_and_the_next_one_takes_over() {
        let f = forecast(&Knobs { daily_search_cap: 400, ..KNOBS }, &UPGRADES, &no_upgrade_limit());
        let hourly = f.scenarios.iter().find(|s| s.setting == "hourly_search_cap").unwrap();
        assert_eq!(hourly.projection.round_days, f.now.round_days, "the daily cap still holds");

        // 400 → 800 a day runs into 20 an hour, 480 a day.
        let daily = f.scenarios.iter().find(|s| s.setting == "daily_search_cap").unwrap();
        close(daily.projection.round_days, 8000.0 / 480.0);
        assert_eq!(daily.projection.limited_by, Limit::HourlySearchCap);
    }

    #[test]
    fn a_short_window_cuts_hourly_and_batch_limits_but_not_the_daily_one() {
        let k = Knobs { active_share: 0.25, daily_search_cap: 1000, ..KNOBS };
        let f = forecast(&k, &UPGRADES, &no_upgrade_limit());
        assert_eq!(f.now.limited_by, Limit::HourlySearchCap);
        close(Some(f.now.searches_per_day), 120.0);
    }

    #[test]
    fn season_searches_cover_more_items_per_unit() {
        let m = Measured { units: 100, items: 500, ..no_upgrade_limit() };
        close(forecast(&KNOBS, &UPGRADES, &m).now.round_days, 8.0);
    }

    #[test]
    fn the_upgrade_limit_counts_grabs_not_searches() {
        // One search in ten grabs: 50 upgrades a day take 500 searches.
        let mut m = Measured { upgrade_items: 1000, upgrade_grabs: 100, ..Measured::default() };
        let k = Knobs { batch_upgrade: 100, hourly_search_cap: 1000, daily_search_cap: 10_000, ..KNOBS };
        let f = forecast(&k, &UPGRADES, &m);
        assert_eq!(f.now.limited_by, Limit::DailyUpgradeCap);
        close(Some(f.now.searches_per_day), 500.0);

        // On too few searches to tell, every one might grab.
        m.upgrade_items = 3;
        assert_eq!(forecast(&k, &UPGRADES, &m).now.limited_by, Limit::DailyUpgradeCap);
        close(Some(forecast(&k, &UPGRADES, &m).now.searches_per_day), 50.0);
    }

    #[test]
    fn missing_items_go_first_and_upgrades_speed_up_after_them() {
        let b = Backlog { missing: 1000, upgrades: 1000 };
        // 100 a day, all to missing items for 10 days, then to upgrades for 10 more.
        let k = Knobs { daily_search_cap: 100, ..KNOBS };
        close(forecast(&k, &b, &no_upgrade_limit()).now.round_days, 20.0);
    }

    #[test]
    fn upgrades_use_what_missing_items_leave_of_the_shared_limit() {
        // 480 missing a day out of 480 per batch, 480 upgrades on their own batch, 700 shared.
        let k = Knobs { hourly_search_cap: 1000, daily_search_cap: 700, ..KNOBS };
        let b = Backlog { missing: 480, upgrades: 2200 };
        // Day one: 480 missing, 220 upgrades. Then 480 upgrades a day for the other 1980.
        close(forecast(&k, &b, &no_upgrade_limit()).now.round_days, 1.0 + 1980.0 / 480.0);
    }

    #[test]
    fn linked_indexers_with_a_day_limit_hold_the_searches() {
        let m = Measured { indexer_limit: Some(100), ..no_upgrade_limit() };
        let f = forecast(&KNOBS, &UPGRADES, &m);
        assert_eq!(f.now.limited_by, Limit::Indexers);
        close(f.now.round_days, 80.0);
        let daily = f.scenarios.iter().find(|s| s.setting == "daily_search_cap").unwrap();
        assert_eq!(daily.projection.round_days, f.now.round_days);
    }

    #[test]
    fn a_pace_far_below_the_limits_holds_them_and_no_cap_helps() {
        let m = Measured { peak_per_day: 50, ..no_upgrade_limit() };
        let f = forecast(&KNOBS, &UPGRADES, &m);
        assert_eq!(f.now.limited_by, Limit::Pace);
        close(f.now.round_days, 160.0);
        for s in &f.scenarios {
            if s.setting != "item_cooldown" {
                assert_eq!(s.projection.round_days, f.now.round_days, "{}", s.setting);
                assert_eq!(s.projection.limited_by, Limit::Pace, "{}", s.setting);
            }
        }
    }

    #[test]
    fn a_busy_day_near_the_limits_or_covering_the_backlog_is_no_limit() {
        let near = Measured { peak_per_day: 190, ..no_upgrade_limit() };
        assert_eq!(forecast(&KNOBS, &UPGRADES, &near).now.limited_by, Limit::DailySearchCap);

        let small = Backlog { missing: 0, upgrades: 40 };
        let k = Knobs { item_cooldown: 3600, ..KNOBS };
        let covered = Measured { peak_per_day: 40, ..no_upgrade_limit() };
        assert_eq!(forecast(&k, &small, &covered).now.limited_by, Limit::DailySearchCap);
    }

    #[test]
    fn with_the_cooldown_longer_than_a_round_no_search_limit_helps() {
        let m = Measured { units: 1000, items: 1000, hunt_fixes: 100, ..no_upgrade_limit() };
        let b = Backlog { missing: 0, upgrades: 1000 };
        let f = forecast(&KNOBS, &b, &m);
        assert_eq!(f.now.limited_by, Limit::Cooldown);
        // 10 searches per fix: a 5-day round, then 9 × 7 days of cooldown more.
        close(f.now.clear_days, 68.0);
        close(f.now.fixes_per_day, 1000.0 / 68.0);

        let daily = f.scenarios.iter().find(|s| s.setting == "daily_search_cap").unwrap();
        close(daily.projection.round_days, 2.5);
        close(daily.projection.clear_days, 65.5);
        let cooldown = f.scenarios.iter().find(|s| s.setting == "item_cooldown").unwrap();
        close(cooldown.projection.clear_days, 50.0);
        assert_eq!((cooldown.from, cooldown.to), (604_800, 302_400));
    }

    #[test]
    fn growing_waits_lengthen_the_backlog_up_to_the_cap() {
        let m = Measured { units: 1000, items: 1000, hunt_fixes: 100, ..no_upgrade_limit() };
        // A 1-day round, 10 searches per fix: 9 more searches after the first.
        let k = Knobs { daily_search_cap: 480, item_cooldown: 4 * 86_400, cooldown_max: Some(60 * 86_400), ..KNOBS };
        let f = forecast(&k, &Backlog { missing: 0, upgrades: 480 }, &m);
        close(f.now.round_days, 1.0);
        // Waits 4, 8, 16, 32, then 60 for the five left.
        close(f.now.clear_days, 1.0 + 4.0 + 8.0 + 16.0 + 32.0 + 5.0 * 60.0);
        // Without growth: 9 × 4 days.
        let flat = forecast(&Knobs { cooldown_max: None, ..k }, &Backlog { missing: 0, upgrades: 480 }, &m);
        close(flat.now.clear_days, 1.0 + 9.0 * 4.0);
        // A fraction of a search costs its share of the next wait.
        close(Some(k.later_searches_days(1.5, 1.0)), 4.0 + 0.5 * 8.0);
        assert_eq!(k.later_searches_days(0.0, 1.0), 0.0);
    }

    #[test]
    fn halving_the_cooldown_helps_once_rounds_are_shorter_than_it() {
        let m = Measured { units: 1000, items: 1000, hunt_fixes: 100, ..no_upgrade_limit() };
        let k = Knobs { daily_search_cap: 480, ..KNOBS };
        let f = forecast(&k, &Backlog { missing: 0, upgrades: 480 }, &m);
        close(f.now.round_days, 1.0);
        close(f.now.clear_days, 1.0 + 9.0 * 7.0);
        let cooldown = f.scenarios.iter().find(|s| s.setting == "item_cooldown").unwrap();
        close(cooldown.projection.clear_days, 1.0 + 9.0 * 3.5);
    }

    #[test]
    fn new_findings_and_other_fixes_change_when_the_backlog_ends() {
        let base = Measured { units: 1000, items: 1000, hunt_fixes: 100, ..no_upgrade_limit() };
        let b = Backlog { missing: 0, upgrades: 1400 };
        let with = Measured { other_fixes_per_day: 5.0, new_per_day: 15.0, ..base };
        let f = forecast(&KNOBS, &b, &with);
        assert_eq!(f.now.trend, Trend::Shrinking);
        close(f.now.clear_days, 140.0);

        let more = Measured { new_per_day: 30.0, ..base };
        let f = forecast(&KNOBS, &b, &more);
        assert_eq!(f.now.trend, Trend::Growing);
        assert_eq!(f.now.clear_days, None);
        close(f.now.round_days, 7.0);
    }

    #[test]
    fn a_few_fixes_say_nothing_about_what_a_fix_costs() {
        let m = Measured { units: 100, items: 100, hunt_fixes: 4, ..no_upgrade_limit() };
        let f = forecast(&KNOBS, &UPGRADES, &m);
        assert_eq!((f.now.trend, f.now.clear_days, f.now.fixes_per_day), (Trend::Unknown, None, None));
        assert!(f.now.round_days.is_some());
    }

    #[test]
    fn an_empty_backlog_and_a_stopped_hunt_have_no_scenarios() {
        let m = no_upgrade_limit();
        let clear = forecast(&KNOBS, &Backlog::default(), &m);
        assert_eq!((clear.now.trend, clear.now.round_days), (Trend::Clear, Some(0.0)));
        assert!(clear.scenarios.is_empty());

        for k in [Knobs { active_share: 0.0, ..KNOBS }, Knobs { batch_upgrade: 0, ..KNOBS }] {
            let off = forecast(&k, &UPGRADES, &m);
            assert_eq!((off.now.trend, off.now.round_days), (Trend::Off, None));
            assert_eq!(off.now.limited_by, Limit::Nothing);
            assert!(off.scenarios.is_empty());
        }
    }

    #[test]
    fn levers_stay_in_range_and_skip_what_cannot_move() {
        let k = Knobs {
            cycle_interval: 300,
            batch_missing: 100,
            batch_upgrade: 60,
            hourly_search_cap: 1000,
            daily_search_cap: 9000,
            daily_upgrade_cap: 50,
            item_cooldown: 3600,
            cooldown_max: None,
            active_share: 1.0,
        };
        let names: Vec<_> = levers(&k, &UPGRADES).into_iter().map(|(n, from, to, _)| (n, from, to)).collect();
        assert_eq!(
            names,
            [("daily_search_cap", 9000, 10_000), ("batch", 160, 200), ("daily_upgrade_cap", 50, 100)],
            "the hourly cap, cycle and cooldown are at their ends"
        );
        let missing_only = Backlog { missing: 3, upgrades: 0 };
        assert!(levers(&KNOBS, &missing_only).iter().all(|l| l.0 != "daily_upgrade_cap"));
    }

    #[test]
    fn the_usual_day_ignores_a_burst_and_counts_quiet_days() {
        assert_eq!(usual_per_day(&[], 30), 0.0);
        assert_eq!(usual_per_day(&[40_000, 3, 4], 30), 0.0, "most days opened nothing");
        assert_eq!(usual_per_day(&[40_000, 3, 4, 5, 2], 5), 4.0);
        assert_eq!(usual_per_day(&[7], 0), 7.0);
    }
}
