//! Five-field cron expressions (`minute hour day-of-month month day-of-week`) for the snapshot
//! schedule, in local time like the quiet hours (`time_zone.rs`). Fields take `*`, numbers, `a-b` ranges, `/step`s and comma lists; months and
//! weekdays also take their English three-letter names, and weekday 7 is Sunday like 0. When both
//! day fields are restricted, a day matching either one runs (as in every cron). `@yearly`,
//! `@monthly`, `@weekly`, `@daily` / `@midnight` and `@hourly` stand for their usual expressions.

use crate::time_zone::Zone;

const DAY: i64 = 86_400;
/// A pattern that matches no day within this many days never matches (Feb 30, or Feb 29 on a
/// weekday that keeps missing it, repeats within 28 years).
const SEARCH_DAYS: i64 = 366 * 29;
const MAX_LEN: usize = 100;
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    /// Bits 1–31.
    days: u32,
    /// Bits 1–12.
    months: u16,
    /// Bits 0–6, Sunday = 0.
    weekdays: u8,
    days_any: bool,
    weekdays_any: bool,
}

impl Cron {
    /// Parse `expr`, refusing anything that would run more than once an hour or never at all.
    pub fn parse(expr: &str) -> Result<Self, &'static str> {
        let expr = expr.trim();
        if expr.is_empty() || expr.len() > MAX_LEN || !expr.is_ascii() {
            return Err("The schedule must be a cron expression of at most 100 characters.");
        }
        let lower = expr.to_ascii_lowercase();
        let expr = match lower.as_str() {
            "@yearly" | "@annually" => "0 0 1 1 *",
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" | "@midnight" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            e if e.starts_with('@') => {
                return Err("Unknown schedule shortcut; use @daily, @weekly, @monthly, @yearly or @hourly.");
            }
            e => e,
        };
        let fields: Vec<&str> = expr.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err("The schedule needs five fields: minute hour day-of-month month day-of-week.");
        };
        let minutes = field(minute, 0, 59, &[]).ok_or("The minute field is not valid (0–59).")?;
        if minutes.count_ones() != 1 {
            return Err("Pick one minute: snapshots run at most once an hour.");
        }
        let weekdays = field(weekday, 0, 7, &WEEKDAYS).ok_or("The day-of-week field is not valid (0–7 or sun–sat).")?;
        let cron = Self {
            minutes,
            hours: field(hour, 0, 23, &[]).ok_or("The hour field is not valid (0–23).")? as u32,
            days: field(day, 1, 31, &[]).ok_or("The day-of-month field is not valid (1–31).")? as u32,
            months: field(month, 1, 12, &MONTHS).ok_or("The month field is not valid (1–12 or jan–dec).")? as u16,
            // 7 is Sunday too.
            weekdays: ((weekdays | (weekdays >> 7)) & 0x7f) as u8,
            days_any: day == "*",
            weekdays_any: weekday == "*",
        };
        if cron.next_after(0, Zone::fixed(0)).is_none() {
            return Err("This schedule never runs.");
        }
        Ok(cron)
    }

    fn day_matches(&self, unix_day: i64) -> bool {
        let Some(date) = crate::date::Date::from_unix_day(unix_day) else { return false };
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let by_day = self.days & (1 << date.day()) != 0;
        let by_weekday = self.weekdays & (1 << (unix_day + 4).rem_euclid(7)) != 0;
        match (self.days_any, self.weekdays_any) {
            (false, false) => by_day || by_weekday,
            _ => by_day && by_weekday,
        }
    }

    /// The first run strictly after `after` (Unix seconds), in the local time of `zone`; `None` if
    /// there is none in the next 29 years. Where the clocks go back, a time that comes twice runs
    /// once; where they skip it, it still runs ([`Zone::at`]).
    pub fn next_after(&self, after: i64, zone: Zone) -> Option<i64> {
        // The first whole local minute after `after`.
        let from = zone.local(after).div_euclid(60) * 60 + 60;
        let first_day = from.div_euclid(DAY);
        for day in first_day..first_day + SEARCH_DAYS {
            if !self.day_matches(day) {
                continue;
            }
            let start = if day == first_day { from.rem_euclid(DAY) / 60 } else { 0 };
            for minute_of_day in start..24 * 60 {
                let (h, m) = (minute_of_day / 60, minute_of_day % 60);
                if self.hours & (1 << h) != 0 && self.minutes & (1 << m) != 0 {
                    let at = zone.at(day * DAY + minute_of_day * 60);
                    // In the hour that comes twice, the first pass may be over.
                    if at > after {
                        return Some(at);
                    }
                }
            }
        }
        None
    }
}

/// The bit set of one field, values `min..=max`; `names` (if any) stand for `min`, `min + 1`, ….
fn field(text: &str, min: u32, max: u32, names: &[&str]) -> Option<u64> {
    let value = |s: &str| -> Option<u32> {
        let n = match names.iter().position(|n| *n == s) {
            Some(i) => min + i as u32,
            None if !s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok()?,
            None => return None,
        };
        (min..=max).contains(&n).then_some(n)
    };
    let mut bits = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, Some(s)),
            None => (part, None),
        };
        let (lo, hi) = match range {
            "*" => (min, max),
            r => match r.split_once('-') {
                Some((a, b)) => (value(a)?, value(b)?),
                // `5/15` means from 5 to the end, every 15.
                None if step.is_some() => (value(r)?, max),
                None => (value(r)?, value(r)?),
            },
        };
        let step = match step {
            Some(s) => s.parse::<u32>().ok().filter(|n| (1..=max.max(1)).contains(n) && n.to_string() == s)?,
            None => 1,
        };
        if lo > hi {
            return None;
        }
        bits |= (lo..=hi).step_by(step as usize).fold(0, |b, n| b | 1 << n);
    }
    Some(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-29 00:00:00 UTC, a Thursday.
    const THU: i64 = 1_793_232_000;
    const H: i64 = 3600;
    const M: i64 = 60;

    fn next(expr: &str, after: i64, offset: i32) -> i64 {
        Cron::parse(expr).unwrap().next_after(after, Zone::fixed(offset)).unwrap()
    }

    #[test]
    fn the_reference_day_is_a_thursday() {
        let d = crate::date::DateTime::from_unix(THU).unwrap().date;
        assert_eq!((d.year(), d.month(), d.day()), (2026, 10, 29));
        assert_eq!((THU.div_euclid(86_400) + 4).rem_euclid(7), 4, "days since a Thursday");
    }

    #[test]
    fn daily_runs_today_then_tomorrow() {
        assert_eq!(next("17 3 * * *", THU, 0), THU + 3 * H + 17 * M);
        // Strictly after: the run that just happened is not the next one.
        assert_eq!(next("17 3 * * *", THU + 3 * H + 17 * M, 0), THU + 27 * H + 17 * M);
        assert_eq!(next("@daily", THU, 0), THU + 24 * H);
        assert_eq!(next("@hourly", THU + 10, 0), THU + H);
    }

    #[test]
    fn local_time_is_the_offset_from_utc() {
        // 03:00 at UTC+02:00 is 01:00 UTC.
        assert_eq!(next("0 3 * * *", THU, 120), THU + H);
        // 03:00 at UTC-05:00 is 08:00 UTC.
        assert_eq!(next("0 3 * * *", THU, -300), THU + 8 * H);
        // Late in the UTC day it is already tomorrow at UTC+14.
        assert_eq!(next("0 9 * * *", THU + 20 * H, 840), THU + 24 * H + 9 * H - 14 * H + 24 * H);
    }

    #[test]
    fn a_time_zone_keeps_the_hour_across_clock_changes_and_never_runs_twice() {
        let at = |s: &str| crate::date::parse_rfc3339(s).unwrap();
        let berlin = Zone::named("Europe/Berlin").unwrap();
        let runs = |expr: &str, from: &str| {
            let cron = Cron::parse(expr).unwrap();
            let first = cron.next_after(at(from), berlin).unwrap();
            [first, cron.next_after(first, berlin).unwrap()]
        };
        // 03:17 is 02:17 UTC in winter and 01:17 UTC in summer.
        assert_eq!(
            runs("17 3 * * *", "2027-03-27T00:00:00Z"),
            [at("2027-03-27T02:17:00Z"), at("2027-03-28T01:17:00Z")]
        );
        // 02:30 is skipped that night (03:30 instead) and comes twice in autumn.
        assert_eq!(
            runs("30 2 * * *", "2027-03-28T00:00:00Z"),
            [at("2027-03-28T01:30:00Z"), at("2027-03-29T00:30:00Z")]
        );
        assert_eq!(
            runs("30 2 * * *", "2027-10-31T00:00:00Z"),
            [at("2027-10-31T00:30:00Z"), at("2027-11-01T01:30:00Z")]
        );
        // Asked in the second pass, before 02:30 comes again: tomorrow.
        assert_eq!(runs("30 2 * * *", "2027-10-31T01:10:00Z")[0], at("2027-11-01T01:30:00Z"));
    }

    #[test]
    fn weekdays_months_lists_ranges_and_steps() {
        // Next Sunday 04:30 (Nov 1).
        assert_eq!(next("30 4 * * sun", THU, 0), THU + 3 * 24 * H + 4 * H + 30 * M);
        assert_eq!(next("30 4 * * 7", THU, 0), next("30 4 * * 0", THU, 0));
        // Monday to Friday: Friday is next after Thursday's 05:00.
        assert_eq!(next("0 5 * * mon-fri", THU + 6 * H, 0), THU + 24 * H + 5 * H);
        // Every six hours from 02:00: 02, 08, 14, 20.
        assert_eq!(next("0 2/6 * * *", THU + 9 * H, 0), THU + 14 * H);
        assert_eq!(next("0 */6 * * *", THU + 13 * H, 0), THU + 18 * H);
        assert_eq!(next("0 1,13 * * *", THU + 2 * H, 0), THU + 13 * H);
        // The first of next month, and January the first.
        assert_eq!(next("0 0 1 * *", THU, 0), THU + 3 * 24 * H);
        assert_eq!(next("0 0 1 JAN *", THU, 0), 1_798_761_600);
    }

    #[test]
    fn two_restricted_day_fields_match_either() {
        // The 15th or any Monday: Monday Nov 2 comes first.
        assert_eq!(next("0 0 15 * mon", THU, 0), THU + 4 * 24 * H);
        // With the weekday open, only the 15th.
        assert_eq!(next("0 0 15 * *", THU, 0), THU + 17 * 24 * H);
    }

    #[test]
    fn rare_days_are_found_and_impossible_ones_refused() {
        // Feb 29 2028.
        assert_eq!(next("0 0 29 2 *", THU, 0), 1_835_395_200);
        assert_eq!(Cron::parse("0 0 30 2 *"), Err("This schedule never runs."));
        assert_eq!(Cron::parse("0 0 31 4 *"), Err("This schedule never runs."));
    }

    #[test]
    fn more_than_hourly_and_malformed_expressions_are_refused() {
        for bad in ["* * * * *", "*/15 * * * *", "0,30 3 * * *", "0-1 3 * * *"] {
            assert_eq!(Cron::parse(bad), Err("Pick one minute: snapshots run at most once an hour."), "{bad}");
        }
        for bad in [
            "",
            "0 3 * *",
            "0 3 * * * *",
            "60 3 * * *",
            "0 24 * * *",
            "0 3 0 * *",
            "0 3 32 * *",
            "0 3 * 13 *",
            "0 3 * * 8",
            "0 5-3 * * *",
            "0 */0 * * *",
            "0 */x * * *",
            "0 3 * * monday",
            "0 +3 * * *",
            "0 003 * * *",
            "0 3 * * ,",
            "@reboot",
            "0 3 * * * ü",
        ] {
            assert!(Cron::parse(bad).is_err(), "{bad:?} parsed");
        }
        assert!(Cron::parse(&format!("0 3 * * {}", "1,".repeat(60))).is_err());
    }

    #[test]
    fn case_and_spacing_do_not_matter() {
        assert_eq!(Cron::parse("  17\t3 * * SUN  "), Cron::parse("17 3 * * sun"));
        assert_eq!(Cron::parse("@Weekly"), Cron::parse("0 0 * * 0"));
    }
}
