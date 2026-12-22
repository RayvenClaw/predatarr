//! How likely a search is to fix an upgrade, from what the hunt's own searches brought (SPEC
//! §5.2.1). Pure: `db::hunts::chance_rows` reads the past, `cycle::plan` acts on it.
//!
//! Every search of an item is a try, every finding a hunt fixed a success. A season is judged by
//! its own tries, a season with few by its series', and a series with few by all titles of the same
//! target and original language: the fewer tries, the closer to the wider group.

use std::collections::HashMap;

/// Tries below this over the whole instance say nothing yet: every item is then equal.
const MIN_SEARCHES: i64 = 200;
/// The same for fixes.
const MIN_FIXES: i64 = 5;
/// How many tries the wider group's rate counts for, at least.
const WEIGHT: f64 = 20.0;
/// And per item of the narrower group: one season search tries every episode at once, so a season
/// of 24 takes about two empty rounds to halve its chance, not one.
const WEIGHT_PER_ITEM: f64 = 2.0;
/// An item under this share of the instance's average is a long shot.
const LONG_SHOT: f64 = 0.5;
/// Long shots searched a day when there is hardly anything else to search.
pub const MIN_LONG_SHOTS: i64 = 24;
/// Outcomes that ended longer ago than this no longer count.
pub const WINDOW: i64 = 180 * 86_400;

/// Past upgrade searches of one season (of a series) or one movie.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct ChanceRow {
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    /// The movie; `None` for episodes.
    pub item_id: Option<i64>,
    pub target_id: Option<i64>,
    pub original_lang: Option<String>,
    pub items: i64,
    pub searches: i64,
    pub fixes: i64,
}

/// What an item is judged by.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    pub item_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub target_id: Option<i64>,
    pub original_lang: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Tally {
    items: i64,
    searches: i64,
    fixes: i64,
}

impl Tally {
    fn add(&mut self, r: &ChanceRow) {
        self.items += r.items;
        self.searches += r.searches;
        self.fixes += r.fixes;
    }

    /// What is left without `part`, so the same tries never count twice.
    fn without(self, part: Self) -> Self {
        Self {
            items: (self.items - part.items).max(0),
            searches: (self.searches - part.searches).max(0),
            fixes: (self.fixes - part.fixes).max(0),
        }
    }

    /// The rate of this group, pulled towards `wider` while it has few tries.
    fn rate(self, wider: f64) -> f64 {
        let weight = (WEIGHT_PER_ITEM * self.items as f64).max(WEIGHT);
        ((self.fixes as f64 + weight * wider) / (self.searches as f64 + weight)).min(1.0)
    }
}

/// The past of one instance, ready to judge its items by.
#[derive(Debug, Clone, Default)]
pub struct Chances {
    all: Tally,
    /// Per target and original language.
    groups: HashMap<(Option<i64>, String), Tally>,
    series: HashMap<i64, Tally>,
    seasons: HashMap<(i64, i64), Tally>,
    movies: HashMap<i64, Tally>,
}

/// How likely one search is to fix an item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chance {
    /// 0 – 1.
    pub per_search: f64,
    /// The instance's average.
    pub average: f64,
}

impl Chance {
    pub fn long_shot(self) -> bool {
        self.per_search < self.average * LONG_SHOT
    }

    /// Steps above or below the average, each twice or half as likely: coarse, so a small
    /// difference does not outrank how much an upgrade would improve.
    pub fn step(self) -> i8 {
        (self.per_search / self.average).log2().round().clamp(-6.0, 6.0) as i8
    }
}

impl Chances {
    pub fn new(rows: &[ChanceRow]) -> Self {
        let mut c = Self::default();
        for r in rows {
            c.all.add(r);
            let lang = r.original_lang.clone().unwrap_or_default();
            c.groups.entry((r.target_id, lang)).or_default().add(r);
            if let Some(series) = r.series_arr_id {
                c.series.entry(series).or_default().add(r);
                if let Some(season) = r.season {
                    c.seasons.entry((series, season)).or_default().add(r);
                }
            } else if let Some(item) = r.item_id {
                c.movies.entry(item).or_default().add(r);
            }
        }
        c
    }

    /// `None` while the instance has too few searches or fixes on record to tell.
    pub fn of(&self, s: Subject<'_>) -> Option<Chance> {
        if self.all.searches < MIN_SEARCHES || self.all.fixes < MIN_FIXES {
            return None;
        }
        let average = (self.all.fixes as f64 / self.all.searches as f64).min(1.0);
        let group = self
            .groups
            .get(&(s.target_id, s.original_lang.unwrap_or_default().to_owned()))
            .copied()
            .unwrap_or_default()
            .rate(average);
        let per_search = match s.series_arr_id {
            Some(series) => {
                let season = s.season.and_then(|n| self.seasons.get(&(series, n))).copied().unwrap_or_default();
                let rest = self.series.get(&series).copied().unwrap_or_default().without(season);
                season.rate(rest.rate(group))
            }
            None => self.movies.get(&s.item_id).copied().unwrap_or_default().rate(group),
        };
        Some(Chance { per_search, average })
    }
}

/// How many more long shots may be searched now: `share` percent of the automatic searches of the
/// last 24 hours (`units`, of which `long` were long shots), at least [`MIN_LONG_SHOTS`].
pub fn long_shot_room(share: u32, units: i64, long: i64) -> i64 {
    match share {
        0 => 0,
        100.. => i64::MAX,
        _ => {
            let other = (units - long).max(0);
            (other * i64::from(share) / i64::from(100 - share)).max(MIN_LONG_SHOTS) - long
        }
    }
    .max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(series: i64, season: i64, target: i64, items: i64, searches: i64, fixes: i64) -> ChanceRow {
        ChanceRow {
            series_arr_id: Some(series),
            season: Some(season),
            item_id: None,
            target_id: Some(target),
            original_lang: Some("jpn".into()),
            items,
            searches,
            fixes,
        }
    }

    fn at(c: &Chances, series: i64, season: i64, target: i64) -> Chance {
        c.of(Subject {
            item_id: 1,
            series_arr_id: Some(series),
            season: Some(season),
            target_id: Some(target),
            original_lang: Some("jpn"),
        })
        .expect("enough on record")
    }

    #[test]
    fn too_little_on_record_judges_nothing() {
        let s = Subject { item_id: 1, series_arr_id: None, season: None, target_id: None, original_lang: None };
        assert_eq!(Chances::default().of(s), None);
        assert_eq!(Chances::new(&[row(1, 1, 1, 10, 199, 50)]).of(s), None);
        assert_eq!(Chances::new(&[row(1, 1, 1, 10, 900, 4)]).of(s), None);
    }

    #[test]
    fn a_season_is_judged_by_itself_then_its_series_then_its_kind() {
        let c = Chances::new(&[
            row(1, 1, 1, 24, 240, 0),
            row(2, 1, 1, 24, 60, 20),
            row(3, 1, 2, 100, 1000, 4),
            row(4, 1, 1, 24, 24, 0),
        ]);
        let average = at(&c, 1, 1, 1).average;
        assert!((average - 24.0 / 1324.0).abs() < 1e-9);
        assert!(at(&c, 2, 1, 1).per_search > 0.2, "its own searches worked");
        assert!(at(&c, 2, 2, 1).per_search > 0.2, "a new season goes by its series");
        assert_eq!(at(&c, 1, 1, 1).per_search, at(&c, 1, 2, 1).per_search, "nor does one that never worked help it");
        let mixed = Chances::new(&[row(1, 1, 1, 24, 240, 0), row(1, 2, 1, 24, 60, 20)]);
        let (bad, new, good) = (at(&mixed, 1, 1, 1), at(&mixed, 1, 3, 1), at(&mixed, 1, 2, 1));
        assert!(bad.per_search < new.per_search && new.per_search < good.per_search, "{bad:?} {new:?} {good:?}");
        // Nothing known of the series: the target and language decide.
        let (likely, unlikely) = (at(&c, 9, 1, 1), at(&c, 9, 1, 2));
        assert!(!likely.long_shot() && unlikely.long_shot(), "{likely:?} {unlikely:?}");
        assert!(likely.step() > unlikely.step());
        // One empty season search is 24 tries at once, but not 24 separate lessons.
        let once = at(&c, 4, 1, 1).per_search / at(&c, 9, 1, 1).per_search;
        assert!((0.6..0.7).contains(&once), "{once}");
    }

    #[test]
    fn long_shots_get_their_share_of_the_day() {
        assert_eq!(long_shot_room(0, 500, 0), 0);
        assert_eq!(long_shot_room(100, 500, 500), i64::MAX);
        assert_eq!(long_shot_room(20, 400, 0), 100, "100 of 500 are 20 %");
        assert_eq!(long_shot_room(20, 500, 100), 0);
        assert_eq!(long_shot_room(20, 10, 10), MIN_LONG_SHOTS - 10, "a few a day go out whatever else does");
        assert_eq!(long_shot_room(20, 60, 60), 0);
    }
}
