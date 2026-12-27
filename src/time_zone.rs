//! Local time for the schedules a person sets (quiet hours, snapshots). The container has no time
//! zone database, so the binary carries `time_zones.txt`: every IANA zone name with the POSIX TZ
//! rule its database entry ends with, which is the rule for the years to come. That is all a
//! schedule needs; past offsets are not known here, nor one-off changes already announced for a
//! single year (Cuba until March 2027, Gaza and Hebron from 2036 in tzdata 2026f).

use crate::date::{Date, DateTime, month_length};
use std::collections::HashMap;
use std::sync::OnceLock;

const DAY: i64 = 86_400;

/// When clocks change: weekday `weekday` (0 Sunday) of week `week` (5 is the last) of `month`,
/// `seconds` after that day's local midnight (can be negative or past the day).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    month: u8,
    week: u8,
    weekday: u8,
    seconds: i64,
}

/// A time zone: an offset from UTC, and maybe another for part of the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    /// Seconds east of UTC.
    standard: i64,
    summer: Option<Summer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Summer {
    offset: i64,
    start: Change,
    end: Change,
}

impl Zone {
    /// The same offset all year, `minutes` east of UTC.
    pub fn fixed(minutes: i32) -> Self {
        Self { standard: i64::from(minutes) * 60, summer: None }
    }

    /// The zone with this IANA name (`Europe/Berlin`), spelled exactly.
    pub fn named(name: &str) -> Option<Self> {
        static ZONES: OnceLock<HashMap<&'static str, Zone>> = OnceLock::new();
        ZONES.get_or_init(|| table().filter_map(|(rule, name)| Some((name, parse(rule)?))).collect()).get(name).copied()
    }

    /// What a schedule's two settings mean: the named zone, or the fixed offset without a name.
    pub fn of(name: &str, offset_minutes: i32) -> Self {
        Self::named(name).unwrap_or_else(|| Self::fixed(offset_minutes))
    }

    /// Seconds east of UTC at `at` (Unix seconds).
    fn offset(&self, at: i64) -> i64 {
        let Some(summer) = self.summer else { return self.standard };
        let Some((start, end)) = self.changes(at) else { return self.standard };
        // South of the equator summer runs over the new year.
        let is_summer = if start < end { (start..end).contains(&at) } else { !(end..start).contains(&at) };
        if is_summer { summer.offset } else { self.standard }
    }

    /// When summer time starts and ends in the year `at` is in.
    fn changes(&self, at: i64) -> Option<(i64, i64)> {
        let summer = self.summer?;
        let year = DateTime::from_unix(at + self.standard)?.date.year();
        Some((summer.start.local(year)? - self.standard, summer.end.local(year)? - summer.offset))
    }

    /// The wall clock at `at`, as if it were UTC: seconds since 1970-01-01 00:00 local time.
    pub fn local(&self, at: i64) -> i64 {
        at + self.offset(at)
    }

    /// When the wall clock shows `local` (as [`Zone::local`] gives it). Of a time that comes twice,
    /// the first; a time the clocks skip is as long after the change as it is past the skipped
    /// hour's start (02:30 becomes 03:30).
    pub fn at(&self, local: i64) -> i64 {
        let both = self.either(local);
        both.into_iter().filter(|&t| self.local(t) == local).min().unwrap_or(both[0])
    }

    /// `local` read with the standard offset, then with the summer one.
    fn either(&self, local: i64) -> [i64; 2] {
        [local - self.standard, local - self.summer.map_or(self.standard, |s| s.offset)]
    }

    /// Every moment after `now` when something that follows the wall clock can change, given the
    /// `edges` where it does in local time: those edges, and the clock changes themselves.
    pub fn moments(&self, now: i64, edges: impl Iterator<Item = i64>) -> Vec<i64> {
        let clock_changes = self.changes(now).map_or([now; 2], |(start, end)| [start, end]);
        let mut all: Vec<i64> =
            edges.flat_map(|local| self.either(local)).chain(clock_changes).filter(|&t| t > now).collect();
        all.sort_unstable();
        all
    }
}

impl Change {
    /// The change in `year`, on the wall clock that runs until then.
    fn local(self, year: i32) -> Option<i64> {
        let first = Date::new(year, self.month, 1)?.at(0, 0, 0) / DAY;
        // 1970-01-01 was a Thursday; Sunday is 0.
        let to_weekday = (i64::from(self.weekday) - (first + 4)).rem_euclid(7);
        let mut day = to_weekday + (i64::from(self.week) - 1) * 7;
        if day >= i64::from(month_length(year, self.month)) {
            day -= 7;
        }
        Some((first + day) * DAY + self.seconds)
    }
}

/// Each rule of the table with each of its names.
fn table() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("time_zones.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .flat_map(|(rule, names)| names.split(' ').map(move |n| (rule, n)))
}

/// A POSIX TZ rule as the database writes it: `CET-1CEST,M3.5.0,M10.5.0/3`, `<+0530>-5:30`.
fn parse(rule: &str) -> Option<Zone> {
    let mut parts = rule.split(',');
    let (standard, rest) = offset(abbreviation(parts.next()?)?)?;
    // POSIX counts west of UTC, everyone else east.
    let standard = -standard;
    if rest.is_empty() {
        return Some(Zone { standard, summer: None });
    }
    let summer = match abbreviation(rest)? {
        "" => standard + 3600,
        own => -offset(own)?.0,
    };
    let (start, end) = (change(parts.next()?)?, change(parts.next()?)?);
    Some(Zone { standard, summer: Some(Summer { offset: summer, start, end }) })
}

/// What follows the abbreviation `text` starts with: letters, or anything in `<…>`.
fn abbreviation(text: &str) -> Option<&str> {
    match text.strip_prefix('<') {
        Some(quoted) => Some(quoted.split_once('>')?.1),
        None => Some(text.trim_start_matches(|c: char| c.is_ascii_alphabetic())),
    }
}

/// `[+-]h[h][:mm]` in seconds, and what follows it.
fn offset(text: &str) -> Option<(i64, &str)> {
    let end = text.find(|c: char| !matches!(c, '0'..='9' | '+' | '-' | ':')).unwrap_or(text.len());
    let (time, rest) = text.split_at(end);
    let (sign, time) = match time.strip_prefix('-') {
        Some(t) => (-1, t),
        None => (1, time),
    };
    let (hours, minutes) = time.split_once(':').unwrap_or((time, "0"));
    Some((sign * (hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60), rest))
}

/// `Mmonth.week.weekday[/time]`; 02:00 without a time.
fn change(text: &str) -> Option<Change> {
    let (day, time) = text.split_once('/').unwrap_or((text, "2"));
    let mut numbers = day.strip_prefix('M')?.split('.').map(|n| n.parse::<u8>().ok());
    let mut next = || numbers.next().flatten();
    Some(Change { month: next()?, week: next()?, weekday: next()?, seconds: offset(time)?.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date::parse_rfc3339;

    fn utc(s: &str) -> i64 {
        parse_rfc3339(s).unwrap()
    }

    /// The wall clock of `zone` at `at`, written like the arguments.
    fn clock(zone: &str, at: &str) -> String {
        let local = Zone::named(zone).unwrap().local(utc(at));
        crate::date::format_rfc3339(local).unwrap()[..16].to_owned()
    }

    #[test]
    fn every_zone_of_the_table_is_read() {
        let mut names = 0;
        for (rule, name) in table() {
            assert!(parse(rule).is_some(), "{name}: {rule}");
            assert!(Zone::named(name).is_some(), "{name}");
            names += 1;
        }
        assert!(names > 590, "{names}");
        for unknown in ["", "Europe/Nowhere", "europe/berlin", "#", "CET-1CEST,M3.5.0,M10.5.0/3"] {
            assert_eq!(Zone::named(unknown), None, "{unknown}");
        }
        // Browsers still give the old names of some zones.
        for (old, new) in [("Asia/Calcutta", "Asia/Kolkata"), ("Europe/Kiev", "Europe/Kyiv")] {
            assert_eq!(Zone::named(old), Zone::named(new));
        }
    }

    #[test]
    fn clocks_change_on_the_day_and_minute_they_should() {
        for (zone, at, local) in [
            ("Europe/Berlin", "2027-03-28T00:59:59Z", "2027-03-28T01:59"),
            ("Europe/Berlin", "2027-03-28T01:00:00Z", "2027-03-28T03:00"),
            ("Europe/Berlin", "2027-10-31T00:59:59Z", "2027-10-31T02:59"),
            ("Europe/Berlin", "2027-10-31T01:00:00Z", "2027-10-31T02:00"),
            ("America/New_York", "2027-03-14T06:59:59Z", "2027-03-14T01:59"),
            ("America/New_York", "2027-03-14T07:00:00Z", "2027-03-14T03:00"),
            ("America/New_York", "2027-11-07T06:00:00Z", "2027-11-07T01:00"),
            // Summer over the new year.
            ("Australia/Sydney", "2027-01-01T00:00:00Z", "2027-01-01T11:00"),
            ("Australia/Sydney", "2027-07-01T00:00:00Z", "2027-07-01T10:00"),
            ("Australia/Sydney", "2026-12-31T13:30:00Z", "2027-01-01T00:30"),
            // Half an hour of summer time, and a change at a negative local time.
            ("Australia/Lord_Howe", "2027-01-01T00:00:00Z", "2027-01-01T11:00"),
            ("Australia/Lord_Howe", "2027-07-01T00:00:00Z", "2027-07-01T10:30"),
            ("America/Nuuk", "2027-03-28T00:59:59Z", "2027-03-27T22:59"),
            ("America/Nuuk", "2027-03-28T01:00:00Z", "2027-03-28T00:00"),
            ("Asia/Kolkata", "2027-07-01T00:00:00Z", "2027-07-01T05:30"),
            ("UTC", "2027-07-01T00:00:00Z", "2027-07-01T00:00"),
        ] {
            assert_eq!(clock(zone, at), local, "{zone} at {at}");
        }
    }

    #[test]
    fn a_local_time_that_comes_twice_or_never_has_one_moment() {
        let berlin = Zone::named("Europe/Berlin").unwrap();
        for (local, at) in [
            ("2027-01-10T03:17:00Z", "2027-01-10T02:17:00Z"),
            ("2027-07-10T03:17:00Z", "2027-07-10T01:17:00Z"),
            // Twice: the first.
            ("2027-10-31T02:30:00Z", "2027-10-31T00:30:00Z"),
            // Never: 03:30 instead.
            ("2027-03-28T02:30:00Z", "2027-03-28T01:30:00Z"),
        ] {
            assert_eq!(berlin.at(utc(local)), utc(at), "{local}");
        }
    }

    #[test]
    fn without_a_name_the_fixed_offset_counts() {
        assert_eq!(Zone::of("", 120), Zone::fixed(120));
        assert_eq!(Zone::of("Europe/Berlin", 0), Zone::named("Europe/Berlin").unwrap());
        assert_eq!(Zone::fixed(-300).local(0), -5 * 3600);
        assert_eq!(Zone::fixed(-300).at(-5 * 3600), 0);
    }
}
