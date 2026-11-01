//! The discovery window in AniList `FuzzyDateInt` terms (spec §4.1).
//!
//! Broadcast quarters (Jan–Mar, Apr–Jun, Jul–Sep, Oct–Dec) are used, not
//! AniList's `MediaSeason` months, and the window filters on `startDate`.

use crate::date::Date;

/// `(from, to)` for `startDate_greater` / `startDate_lesser` (both exclusive).
///
/// `from` sits just below the first day of the month `lookback_days` ago, so
/// entries whose start day is unknown (`YYYYMM00`) are included. `to` sits
/// just above the last month of the quarter `seasons_ahead` quarters ahead.
pub fn window(today: Date, seasons_ahead: u32, lookback_days: u32) -> (i64, i64) {
    let back = today - i64::from(lookback_days);
    let from = i64::from(back.year()) * 10_000 + i64::from(back.month()) * 100 - 1;
    let quarter = (u32::from(today.month()) - 1) / 3 + seasons_ahead;
    let year = i64::from(today.year()) + i64::from(quarter / 4);
    let last_month = i64::from(quarter % 4) * 3 + 3;
    let to = year * 10_000 + last_month * 100 + 32;
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn quarters_and_boundaries() {
        // Mid-October, next season: Oct 2026 … Mar 2027.
        assert_eq!(window(date(2026, 10, 18), 1, 14), (20261000 - 1, 20270332));
        // Lookback crosses into September.
        assert_eq!(window(date(2026, 10, 5), 0, 14), (20260900 - 1, 20261232));
        // Two quarters ahead from Q4 wraps the year.
        assert_eq!(window(date(2026, 12, 31), 2, 0), (20261200 - 1, 20270632));
        assert_eq!(window(date(2027, 1, 1), 4, 60), (20261100 - 1, 20280332));
        // A year-only announcement for next year falls inside a window reaching it.
        let (from, to) = window(date(2026, 10, 18), 1, 14);
        assert!(20270000 > from && 20270000 < to);
        // A month-only entry in the first month is inside too.
        assert!(20261000 > from);
    }
}
