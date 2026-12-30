//! Searches timed by release dates (SPEC §5.4.1): an item is first searched a while after it came
//! out, whatever wait an earlier search left, and one that is still missing then is searched again
//! every few hours for a while. Also takes note of what came out since the last full sync.

use std::collections::{HashMap, HashSet};

use super::policy::TargetPolicies;
use super::sync::SyncError;
use super::{Deps, cycle, evaluate};
use crate::arr::ArrClient;
use crate::db::hunts::state;
use crate::db::library::InstanceRow;
use crate::db::releases::{self as rdb, Recent};
use crate::rules::kinds;
use crate::settings::InstanceSettings;

/// How long ago an item may have come out for its date to matter. More than the longest
/// `release_wait` and `release_retry_for` together.
pub const LOOKBACK: i64 = 30 * 86_400;

/// When an item that came out is searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub released_at: i64,
    /// The first search goes out from here on.
    pub search_at: i64,
    /// Searches in quick succession end here (`search_at` without any).
    pub retry_until: i64,
}

impl Timing {
    /// `None` while the timing is switched off.
    pub fn new(released_at: i64, s: &InstanceSettings) -> Option<Self> {
        let search_at = released_at + i64::from(s.release_wait);
        s.release_timing.then(|| Self {
            released_at,
            search_at,
            retry_until: search_at + i64::from(s.release_retry_for),
        })
    }

    /// When a missing item is searched again after a search that ended at `now` and brought nothing;
    /// `None` when its usual wait applies.
    pub fn next(&self, now: i64, s: &InstanceSettings) -> Option<i64> {
        let at = (now + i64::from(s.release_retry)).max(self.search_at);
        (s.release_retry_for > 0 && at <= self.retry_until).then_some(at)
    }

    /// The item may be searched, and the searches in quick succession are not over.
    pub fn open(&self, now: i64) -> bool {
        (self.search_at..=self.retry_until).contains(&now)
    }
}

/// The timing of every item of the instance that came out lately, by item id.
pub async fn timings(
    deps: &Deps,
    instance_id: i64,
    s: &InstanceSettings,
    now: i64,
) -> Result<HashMap<i64, Timing>, sqlx::Error> {
    if !s.release_timing {
        return Ok(HashMap::new());
    }
    let recent = rdb::recent(&deps.db, instance_id, now - LOOKBACK, now).await?;
    Ok(recent.iter().filter_map(|r| Some((r.item_id, Timing::new(r.released_at(now)?, s)?))).collect())
}

/// What the plan of a cycle needs to know about releases.
#[derive(Debug, Default)]
pub struct Fresh {
    /// Missing items in their time of quick searches: they go first.
    pub first: HashSet<i64>,
    /// Items whose release check says nothing any more, because it is from before the release or
    /// because an answer of "nothing there" does not last while releases are still turning up.
    pub unchecked: HashSet<i64>,
}

/// What an item's hunt row becomes.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Not searched before then.
    HoldUntil(i64),
    /// Its wait is from before the release: it is due.
    Due,
}

fn step(r: &Recent, released_at: i64, s: &InstanceSettings, now: i64) -> Option<Step> {
    if !matches!(r.state.as_str(), state::IDLE | state::COOLDOWN | state::STALLED | state::RESOLVED) {
        return None;
    }
    let missing = r.kinds as u8 & kinds::MISSING != 0;
    let waiting = r.cooldown_until.is_some_and(|t| t > now);
    let Some(t) = Timing::new(released_at, s) else {
        // Switched off: what never was searched waits for nothing but the hold.
        return (missing && waiting && r.last_searched_at.is_none()).then_some(Step::Due);
    };
    let searched = r.last_searched_at.unwrap_or(i64::MIN);
    if now < t.search_at {
        let hold = missing && searched < released_at && r.cooldown_until != Some(t.search_at);
        return hold.then_some(Step::HoldUntil(t.search_at));
    }
    (waiting && searched < t.search_at).then_some(Step::Due)
}

/// Time the searches of what came out lately; call before a cycle's candidates are read.
pub async fn apply(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    policies: &TargetPolicies,
    now: i64,
) -> Result<Fresh, sqlx::Error> {
    let mut fresh = Fresh::default();
    let (mut hold, mut due) = (Vec::new(), Vec::new());
    for r in rdb::recent(&deps.db, inst.id, now - LOOKBACK, now).await? {
        let Some(released_at) = r.released_at(now) else { continue };
        if r.kinds as u8 & policies.hunted_kinds(r.target_id, settings) == 0 {
            continue;
        }
        match step(&r, released_at, settings, now) {
            Some(Step::HoldUntil(t)) => hold.push((r.item_id, t)),
            Some(Step::Due) => due.push(r.item_id),
            None => {}
        }
        if let Some(t) = Timing::new(released_at, settings) {
            let first = r.kinds as u8 & kinds::MISSING != 0 && settings.release_retry_for > 0 && t.open(now);
            if first {
                fresh.first.insert(r.item_id);
            }
            if first || now >= t.search_at && r.checked_at.is_some_and(|c| c < t.search_at) {
                fresh.unchecked.insert(r.item_id);
            }
        }
    }
    rdb::hold(&deps.db, &hold, now).await?;
    rdb::due(&deps.db, &due, now).await?;
    Ok(fresh)
}

/// What came out since the last full sync is no longer unreleased. Episodes go by their air date;
/// for a movie Radarr decides, so one whose date passed since the last cycle is read again. True when
/// findings may have changed.
pub async fn came_out(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    now: i64,
) -> Result<bool, SyncError> {
    let aired = rdb::mark_aired(&deps.db, inst.id, now).await?;
    if !aired.is_empty() {
        evaluate::items(deps, inst.id, &aired)
            .await
            .map_err(|e| SyncError::Db(sqlx::Error::Protocol(e.to_string())))?;
    }
    let last = crate::db::hunts::hunt_checkpoint(&deps.db, inst.id).await?.last_cycle_at;
    let movies: HashSet<i64> = match last {
        Some(last) => rdb::movies_out(&deps.db, inst.id, last, now).await?.into_iter().collect(),
        None => HashSet::new(),
    };
    if !movies.is_empty() {
        let none = HashSet::new();
        cycle::refetch(deps, inst, client, settings, &movies, &none, now).await?;
        cycle::reevaluate(deps, inst, &movies, &none).await?;
    }
    Ok(!aired.is_empty() || !movies.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;
    const OUT: i64 = 1_000_000;

    fn missing() -> Recent {
        Recent {
            item_id: 1,
            kinds: i64::from(kinds::MISSING),
            target_id: None,
            state: state::IDLE.into(),
            cooldown_until: None,
            last_searched_at: None,
            checked_at: None,
            air_date: Some(OUT),
            digital_release: None,
            physical_release: None,
        }
    }

    fn at(r: &Recent, hours: i64) -> Option<Step> {
        step(r, OUT, &InstanceSettings::default(), OUT + hours * HOUR)
    }

    #[test]
    fn a_missing_item_waits_for_releases_to_turn_up() {
        let r = missing();
        let hold = Some(Step::HoldUntil(OUT + 6 * HOUR));
        assert_eq!(at(&r, 0), hold);
        assert_eq!(at(&r, 5), hold);
        let held = Recent { cooldown_until: Some(OUT + 6 * HOUR), state: state::COOLDOWN.into(), ..missing() };
        assert_eq!(at(&held, 5), None, "held already");
        assert_eq!(at(&held, 6), None, "the hold ends by itself");
        // A person's search since the release is not undone.
        let asked = Recent { last_searched_at: Some(OUT + HOUR), ..missing() };
        assert_eq!(at(&asked, 2), None);
    }

    #[test]
    fn a_wait_from_before_the_release_ends_with_it() {
        let long = Recent {
            last_searched_at: Some(OUT - 86_400),
            cooldown_until: Some(OUT + 60 * 86_400),
            state: state::COOLDOWN.into(),
            ..missing()
        };
        assert_eq!(at(&long, 1), Some(Step::HoldUntil(OUT + 6 * HOUR)), "not before the first search is due");
        assert_eq!(at(&long, 6), Some(Step::Due));
        // An upgrade is not held back, but it is due again too.
        let upgrade = Recent { kinds: i64::from(kinds::QUALITY), ..long.clone() };
        assert_eq!((at(&upgrade, 1), at(&upgrade, 6)), (None, Some(Step::Due)));
        let searched = Recent { last_searched_at: Some(OUT + 6 * HOUR), ..long.clone() };
        assert_eq!(at(&searched, 7), None, "searched since: its wait stands");
        for busy in [state::QUEUED, state::DISPATCHED, state::GRABBED, state::EXHAUSTED, state::LOOPING] {
            assert_eq!(at(&Recent { state: busy.into(), ..long.clone() }, 6), None, "{busy}");
        }
    }

    #[test]
    fn switching_it_off_lets_go_of_what_it_held() {
        let off = InstanceSettings { release_timing: false, ..InstanceSettings::default() };
        let held = Recent { cooldown_until: Some(OUT + 6 * HOUR), state: state::COOLDOWN.into(), ..missing() };
        assert_eq!(step(&held, OUT, &off, OUT + HOUR), Some(Step::Due));
        let searched = Recent { last_searched_at: Some(OUT - HOUR), ..held };
        assert_eq!(step(&searched, OUT, &off, OUT + HOUR), None, "a wait after a search stays");
    }

    #[test]
    fn quick_searches_end() {
        let s = InstanceSettings::default();
        let t = Timing::new(OUT, &s).unwrap();
        assert_eq!(t.next(OUT + 6 * HOUR, &s), Some(OUT + 8 * HOUR));
        assert_eq!(t.next(OUT + 28 * HOUR, &s), Some(OUT + 30 * HOUR), "the last one, a day after the first");
        assert_eq!(t.next(OUT + 28 * HOUR + 1, &s), None);
        assert_eq!(t.next(OUT, &s), Some(OUT + 6 * HOUR), "never before the first search is due");
        let once = InstanceSettings { release_retry_for: 0, ..s };
        assert_eq!(Timing::new(OUT, &once).unwrap().next(OUT + 6 * HOUR, &once), None);
    }

    #[test]
    fn the_newest_date_that_passed_counts() {
        let movie =
            Recent { air_date: None, digital_release: Some(OUT), physical_release: Some(OUT + 10 * HOUR), ..missing() };
        assert_eq!(movie.released_at(OUT - 1), None);
        assert_eq!(movie.released_at(OUT + HOUR), Some(OUT));
        assert_eq!(movie.released_at(OUT + 10 * HOUR), Some(OUT + 10 * HOUR));
    }
}
