//! Dates in UTC, and the two timestamp formats the outside world sends: RFC 3339 from the *arr and
//! metadata sources, RFC 2822 from indexers. Everything parsed here is untrusted, so a parser reads
//! bytes, allocates nothing, recurses a bounded depth, and answers `None` for what it cannot read.
//! Years stay within ±9999.

use std::fmt;
use std::ops::{Add, Sub};
use std::time::{SystemTime, UNIX_EPOCH};

const SECS_PER_DAY: i64 = 86_400;
const MIN_YEAR: i32 = -9999;
const MAX_YEAR: i32 = 9999;
/// Deepest nesting of RFC 2822 comments read; deeper ones are refused.
const COMMENT_DEPTH: u8 = 32;

/// The days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let (era, year_of_era) = (y.div_euclid(400), y.rem_euclid(400));
    let shifted_month = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let (era, day_of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u8;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 } as u8;
    ((year_of_era + era * 400 + i64::from(month <= 2)) as i32, month, day)
}

pub fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days in `month` (1–12) of `year`; 0 for any other month.
pub fn month_length(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// A calendar day, ordered in time. `+` and `-` take days; the result can leave the range `new`
/// accepts, which only matters to someone adding millions of days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i64);

impl Date {
    /// `None` for a day that does not exist.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        let valid = (MIN_YEAR..=MAX_YEAR).contains(&year) && day >= 1 && day <= month_length(year, month);
        valid.then(|| Self(days_from_civil(year, month, day)))
    }

    /// The day `days` after 1970-01-01.
    pub fn from_unix_day(days: i64) -> Option<Self> {
        let (min, max) = (days_from_civil(MIN_YEAR, 1, 1), days_from_civil(MAX_YEAR, 12, 31));
        (min..=max).contains(&days).then_some(Self(days))
    }

    pub fn today() -> Self {
        Self(now().div_euclid(SECS_PER_DAY))
    }

    pub fn year(self) -> i32 {
        civil_from_days(self.0).0
    }

    /// 1–12.
    pub fn month(self) -> u8 {
        civil_from_days(self.0).1
    }

    pub fn day(self) -> u8 {
        civil_from_days(self.0).2
    }

    /// Unix seconds of this day at the given UTC time.
    pub fn at(self, hour: u8, minute: u8, second: u8) -> i64 {
        self.0 * SECS_PER_DAY + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
    }
}

impl Add<i64> for Date {
    type Output = Self;

    fn add(self, days: i64) -> Self {
        Self(self.0 + days)
    }
}

impl Sub<i64> for Date {
    type Output = Self;

    fn sub(self, days: i64) -> Self {
        Self(self.0 - days)
    }
}

/// `YYYY-MM-DD`; a year before 0 starts with a minus sign and keeps its four digits.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = civil_from_days(self.0);
        let sign = if year < 0 { "-" } else { "" };
        write!(f, "{sign}{:04}-{month:02}-{day:02}", year.unsigned_abs())
    }
}

/// A moment in UTC, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    /// `None` outside the years a [`Date`] can hold.
    pub fn from_unix(ts: i64) -> Option<Self> {
        let date = Date::from_unix_day(ts.div_euclid(SECS_PER_DAY))?;
        let secs = ts.rem_euclid(SECS_PER_DAY);
        Some(Self { date, hour: (secs / 3600) as u8, minute: (secs / 60 % 60) as u8, second: (secs % 60) as u8 })
    }
}

/// The current Unix time in seconds; a clock before 1970 reads as 1970.
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// RFC 3339 in UTC without fractions (`2026-10-29T12:30:05Z`). `None` for a year RFC 3339 cannot
/// write.
pub fn format_rfc3339(ts: i64) -> Option<String> {
    let t = DateTime::from_unix(ts)?;
    (0..=MAX_YEAR)
        .contains(&t.date.year())
        .then(|| format!("{}T{:02}:{:02}:{:02}Z", t.date, t.hour, t.minute, t.second))
}

fn digit(input: &[u8]) -> Option<(u32, &[u8])> {
    match input {
        [d @ b'0'..=b'9', rest @ ..] => Some((u32::from(d - b'0'), rest)),
        _ => None,
    }
}

/// Exactly `n` digits.
fn digits(mut input: &[u8], n: usize) -> Option<(u32, &[u8])> {
    let mut value = 0;
    for _ in 0..n {
        let (d, rest) = digit(input)?;
        value = value * 10 + d;
        input = rest;
    }
    Some((value, input))
}

fn byte(input: &[u8], want: u8) -> Option<&[u8]> {
    input.strip_prefix(&[want])
}

/// A timestamp's fields as written, not yet checked against the calendar.
struct Stamp {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    /// Seconds east of UTC.
    offset: i64,
}

impl Stamp {
    /// The Unix time. A leap second counts as the second before it, and exists only at the end of a
    /// month in UTC.
    fn unix(self) -> Option<i64> {
        let leap = self.second == 60;
        let second = if leap { 59 } else { self.second };
        if self.hour > 23 || self.minute > 59 || second > 59 {
            return None;
        }
        let ts = Date::new(self.year, self.month, self.day)?.at(self.hour, self.minute, second) - self.offset;
        if leap {
            let (year, month, day) = civil_from_days(ts.div_euclid(SECS_PER_DAY));
            if ts.rem_euclid(SECS_PER_DAY) != SECS_PER_DAY - 1 || day != month_length(year, month) {
                return None;
            }
        }
        Some(ts)
    }
}

/// An RFC 3339 timestamp as Unix seconds; fractions are dropped. The separator between date and time
/// is any one byte, because the RFC lets applications pick one.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let (year, input) = digits(s.as_bytes(), 4)?;
    let (month, input) = digits(byte(input, b'-')?, 2)?;
    let (day, input) = digits(byte(input, b'-')?, 2)?;
    let (hour, input) = digits(input.get(1..)?, 2)?;
    let (minute, input) = digits(byte(input, b':')?, 2)?;
    let (second, mut input) = digits(byte(input, b':')?, 2)?;
    if let Some(fraction) = byte(input, b'.') {
        input = digit(fraction)?.1;
        while let Some((_, rest)) = digit(input) {
            input = rest;
        }
    }
    let offset = match input {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), rest @ ..] => {
            let (hours, rest) = digits(rest, 2)?;
            let (minutes, rest) = digits(byte(rest, b':')?, 2)?;
            if hours > 23 || minutes > 59 || !rest.is_empty() {
                return None;
            }
            let secs = i64::from(hours) * 3600 + i64::from(minutes) * 60;
            if *sign == b'-' { -secs } else { secs }
        }
        _ => return None,
    };
    Stamp {
        year: year as i32,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        offset,
    }
    .unix()
}

/// `YYYY-MM-DD` at UTC midnight, as Unix seconds. The year may carry a sign.
pub fn parse_ymd(s: &str) -> Option<i64> {
    let (negative, input) = match s.as_bytes() {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        input => (false, input),
    };
    let (year, input) = digits(input, 4)?;
    let (month, input) = digits(byte(input, b'-')?, 2)?;
    let (day, input) = digits(byte(input, b'-')?, 2)?;
    if !input.is_empty() || (negative && year == 0) {
        return None;
    }
    let year = if negative { -(year as i32) } else { year as i32 };
    Some(Date::new(year, month as u8, day as u8)?.at(0, 0, 0))
}

fn wsp(input: &[u8]) -> Option<&[u8]> {
    match input {
        [b' ' | b'\t', rest @ ..] => Some(rest),
        _ => None,
    }
}

fn some_wsp(input: &[u8]) -> Option<&[u8]> {
    let mut input = wsp(input)?;
    while let Some(rest) = wsp(input) {
        input = rest;
    }
    Some(input)
}

/// Folding white space. A lone carriage return followed by anything else counts, as does one blank.
fn fws(input: &[u8]) -> Option<&[u8]> {
    if !matches!(input.first(), Some(b'\r' | b' ' | b'\t')) {
        return None;
    }
    if !matches!(input.get(1), Some(b' ' | b'\r' | b'\n' | b'\t')) {
        return Some(&input[1..]);
    }
    if let [b'\r', b'\n', rest @ ..] = input {
        return some_wsp(rest);
    }
    let mut input = some_wsp(input)?;
    while let [b'\r', b'\n', rest @ ..] = input {
        input = some_wsp(rest)?;
    }
    Some(input)
}

fn many_fws(mut input: &[u8]) -> &[u8] {
    while let Some(rest) = fws(input) {
        input = rest;
    }
    input
}

/// A backslash and what it quotes: one ordinary byte, or else obsolete text up to the next `)` or a
/// byte that text cannot hold.
fn quoted_pair(input: &[u8]) -> Option<&[u8]> {
    let input = byte(input, b'\\')?;
    if let [1..=9 | 11..=12 | 14..=127, rest @ ..] = input {
        return Some(rest);
    }
    fn line_ends(mut input: &[u8]) -> &[u8] {
        while let [b'\n', rest @ ..] = input {
            input = rest;
        }
        while let [b'\r', rest @ ..] = input {
            input = rest;
        }
        input
    }
    let mut input = line_ends(input);
    loop {
        match input {
            [b')', ..] => return Some(input),
            [0..=9 | 11..=12 | 14..=127, rest @ ..] => input = line_ends(rest),
            _ => return Some(input),
        }
    }
}

fn comment(input: &[u8], depth: u8) -> Option<&[u8]> {
    if depth == COMMENT_DEPTH {
        return None;
    }
    let mut input = many_fws(byte(input, b'(')?);
    loop {
        input = match input {
            [1..=8 | 11..=12 | 14..=31 | 33..=39 | 42..=91 | 93..=127, rest @ ..] => rest,
            [b'\\', ..] => quoted_pair(input)?,
            [b'(', ..] => match comment(input, depth + 1) {
                Some(rest) => rest,
                None => break,
            },
            _ => break,
        };
        input = many_fws(input);
    }
    byte(input, b')')
}

/// One or more of folding white space and comments.
fn cfws(input: &[u8]) -> Option<&[u8]> {
    let mut input = fws(input).or_else(|| comment(input, 1))?;
    while let Some(rest) = fws(input).or_else(|| comment(input, 1)) {
        input = rest;
    }
    Some(input)
}

fn opt_cfws(input: &[u8]) -> &[u8] {
    cfws(input).unwrap_or(input)
}

fn colon(input: &[u8]) -> Option<&[u8]> {
    byte(opt_cfws(input), b':').map(opt_cfws)
}

/// An old zone name and its offset in hours. Names are read only at the end of the text they fit,
/// so two-letter `UT` and the military letters count just when nothing but one blank can follow.
fn zone_name(input: &[u8]) -> Option<(i64, &[u8])> {
    let [first, second, third, rest @ ..] = input else {
        let [first, rest @ ..] = input else { return None };
        if let [second, rest @ ..] = rest
            && first.eq_ignore_ascii_case(&b'u')
            && second.eq_ignore_ascii_case(&b't')
        {
            return Some((0, rest));
        }
        return (!first.eq_ignore_ascii_case(&b'j') && first.is_ascii_alphabetic()).then_some((0, rest));
    };
    let hours = match [first.to_ascii_lowercase(), second.to_ascii_lowercase(), third.to_ascii_lowercase()] {
        [b'g', b'm', b't'] => 0,
        [b'e', b'd', b't'] => -4,
        [b'e', b's', b't'] | [b'c', b'd', b't'] => -5,
        [b'c', b's', b't'] | [b'm', b'd', b't'] => -6,
        [b'm', b's', b't'] | [b'p', b'd', b't'] => -7,
        [b'p', b's', b't'] => -8,
        _ => return None,
    };
    Some((hours, rest))
}

fn three_letters(input: &[u8]) -> Option<([u8; 3], &[u8])> {
    let ([a, b, c], rest) = input.split_first_chunk::<3>()?;
    Some(([a.to_ascii_uppercase(), b.to_ascii_lowercase(), c.to_ascii_lowercase()], rest))
}

const WEEKDAYS: [&[u8; 3]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
const MONTHS: [&[u8; 3]; 12] =
    [b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec"];

/// An RFC 2822 date as Unix seconds. The weekday, when present, is not compared with the date.
pub fn parse_rfc2822(s: &str) -> Option<i64> {
    let mut input = opt_cfws(s.as_bytes());
    if let Some((name, rest)) = three_letters(input)
        && WEEKDAYS.contains(&&name)
    {
        input = opt_cfws(byte(rest, b',')?);
    }
    let (first, rest) = digit(input)?;
    let (day, input) = digit(rest).map_or((first, rest), |(second, rest)| (first * 10 + second, rest));
    let input = cfws(input)?;
    let (name, input) = three_letters(input)?;
    let month = MONTHS.iter().position(|m| **m == name)? as u8 + 1;
    let input = cfws(input)?;
    let (year, input) = match digits(input, 4) {
        Some((year, rest)) if year >= 1900 => (year, fws(rest)?),
        Some(_) => return None,
        None => {
            let (year, rest) = digits(input, 2)?;
            (if year < 50 { year + 2000 } else { year + 1900 }, cfws(rest)?)
        }
    };
    let (hour, input) = digits(input, 2)?;
    let (minute, input) = digits(colon(input)?, 2)?;
    let (second, input) = match colon(input) {
        Some(rest) => digits(rest, 2)?,
        None => (0, input),
    };
    let input = cfws(input)?;
    let (offset, input) = match input {
        [sign @ (b'+' | b'-'), rest @ ..] => {
            let (hours, rest) = digits(rest, 2)?;
            let (minutes, rest) = digits(rest, 2)?;
            if hours > 25 || minutes > 59 {
                return None;
            }
            // Negative hours carry the minutes along, so `-0030` has no hours to carry them: it
            // reads as half an hour east, as the crate this replaced did.
            let secs = i64::from(hours) * 3600 + i64::from(minutes) * 60;
            (if *sign == b'-' && hours > 0 { -secs } else { secs }, rest)
        }
        _ => {
            let (hours, rest) = zone_name(input)?;
            (hours * 3600, rest)
        }
    };
    if !opt_cfws(input).is_empty() {
        return None;
    }
    Stamp {
        year: year as i32,
        month,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        offset,
    }
    .unix()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_conversion_round_trips_every_day_of_the_range() {
        let (first, last) = (days_from_civil(MIN_YEAR, 1, 1), days_from_civil(MAX_YEAR, 12, 31));
        let mut previous = civil_from_days(first - 1);
        for day in first..=last {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
            assert!(d >= 1 && d <= month_length(y, m), "{y}-{m}-{d}");
            assert!((y, m, d) > previous, "days run in order");
            previous = (y, m, d);
        }
    }

    #[test]
    fn the_calendar_holds_at_known_days() {
        assert_eq!(Date::new(1970, 1, 1).unwrap().at(0, 0, 0), 0);
        assert_eq!(Date::new(2000, 2, 29).unwrap().at(0, 0, 0), 951_782_400);
        assert_eq!(Date::new(2026, 10, 29).unwrap().at(12, 30, 5), 1_793_277_005);
        assert!(Date::new(1900, 2, 29).is_none(), "a century is no leap year");
        assert!(Date::new(2100, 2, 29).is_none());
        assert!(Date::new(2023, 13, 1).is_none());
        assert!(Date::new(2023, 0, 1).is_none());
        assert!(Date::new(2023, 4, 31).is_none());
        assert!(Date::new(2023, 1, 0).is_none());
        assert!(Date::new(10_000, 1, 1).is_none());
        assert_eq!(month_length(2024, 2), 29);
        assert_eq!(month_length(2024, 13), 0);
        assert!(Date::new(2024, 3, 1).unwrap() > Date::new(2024, 2, 29).unwrap());
        assert_eq!(Date::new(2024, 2, 28).unwrap() + 2, Date::new(2024, 3, 1).unwrap());
        assert_eq!(Date::new(2024, 1, 1).unwrap() - 1, Date::new(2023, 12, 31).unwrap());
    }

    #[test]
    fn dates_print_the_way_clients_read_them() {
        assert_eq!(Date::new(2026, 3, 7).unwrap().to_string(), "2026-03-07");
        assert_eq!(Date::new(33, 1, 2).unwrap().to_string(), "0033-01-02");
        assert_eq!(Date::new(-1, 1, 2).unwrap().to_string(), "-0001-01-02");
        assert_eq!(format_rfc3339(0).unwrap(), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(1_793_277_005).unwrap(), "2026-10-29T12:30:05Z");
        assert_eq!(format_rfc3339(-1).unwrap(), "1969-12-31T23:59:59Z");
        assert_eq!(format_rfc3339(Date::new(-1, 1, 1).unwrap().at(0, 0, 0)), None, "RFC 3339 has no such year");
        assert_eq!(format_rfc3339(i64::MAX), None);
    }

    #[test]
    fn moments_split_on_both_sides_of_the_epoch() {
        let t = DateTime::from_unix(-1).unwrap();
        assert_eq!((t.date.year(), t.date.month(), t.date.day()), (1969, 12, 31));
        assert_eq!((t.hour, t.minute, t.second), (23, 59, 59));
        assert!(DateTime::from_unix(i64::MIN).is_none());
        assert!(DateTime::from_unix(i64::MAX).is_none());
    }

    #[test]
    fn rfc3339_reads_offsets_fractions_and_leap_seconds() {
        let base = 1_793_277_005;
        assert_eq!(parse_rfc3339("2026-10-29T12:30:05Z"), Some(base));
        assert_eq!(parse_rfc3339("2026-10-29t12:30:05z"), Some(base));
        assert_eq!(parse_rfc3339("2026-10-29 12:30:05Z"), Some(base));
        assert_eq!(parse_rfc3339("2026-10-29T12:30:05.9999999999999Z"), Some(base), "fractions are dropped");
        assert_eq!(parse_rfc3339("2026-10-29T14:30:05+02:00"), Some(base));
        assert_eq!(parse_rfc3339("2026-10-29T07:00:05-05:30"), Some(base));
        assert_eq!(parse_rfc3339("2016-12-31T23:59:60Z"), parse_rfc3339("2016-12-31T23:59:59Z"));
        assert_eq!(parse_rfc3339("2017-01-01T00:59:60+01:00"), parse_rfc3339("2016-12-31T23:59:59Z"));
        for bad in [
            "",
            "2026-10-29",
            "2026-10-29T12:30:05",
            "2026-10-29T12:30:05Z ",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2026-10-29T24:00:00Z",
            "2026-10-29T12:60:00Z",
            "2026-10-29T12:30:61Z",
            "2026-10-29T12:30:60Z",
            "2026-10-29T12:30:05.Z",
            "2026-10-29T12:30:05+24:00",
            "2026-10-29T12:30:05+01:60",
            "2026-10-29T12:30:05+0100",
            "٢٠٢٦-10-29T12:30:05Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn ymd_is_midnight_utc() {
        assert_eq!(parse_ymd("1970-01-02"), Some(86_400));
        assert_eq!(parse_ymd("+1970-01-02"), Some(86_400));
        for bad in ["", "1970-1-2", "1970-01-02T00:00:00Z", "1970-02-30", "-0000-01-01", "19700102"] {
            assert_eq!(parse_ymd(bad), None, "{bad}");
        }
    }

    #[test]
    fn rfc2822_reads_what_indexers_send() {
        let base = 1_793_277_005;
        for good in [
            "Thu, 29 Oct 2026 12:30:05 +0000",
            "Thu, 29 Oct 2026 12:30:05 GMT",
            "Thu, 29 Oct 2026 12:30:05 UT",
            "Thu, 29 Oct 2026 12:30:05 Z",
            "29 Oct 2026 12:30:05 +0000",
            "Mon, 29 Oct 2026 12:30:05 +0000",
            "thu, 29 oCT 2026 12:30:05 gmt",
            "Thu, 29 Oct 26 12:30:05 +0000",
            "Thu, 29 Oct 2026 14:30:05 +0200",
            "Thu, 29 Oct 2026 08:30:05 EDT",
            "Thu, 29 Oct 2026 04:30:05 PST",
            "  Thu,  29  Oct  2026  12:30:05  +0000  ",
            "(sent) Thu, 29 (a (nested) one) Oct 2026 12 : 30 : 05 +0000 (UTC)",
        ] {
            assert_eq!(parse_rfc2822(good), Some(base), "{good}");
        }
        assert_eq!(parse_rfc2822("9 Oct 2026 12:30 +0000"), parse_rfc2822("09 Oct 2026 12:30:00 +0000"));
        assert_eq!(parse_rfc2822("1 Jan 49 00:00 +0000"), parse_rfc2822("1 Jan 2049 00:00 +0000"));
        assert_eq!(parse_rfc2822("1 Jan 50 00:00 +0000"), parse_rfc2822("1 Jan 1950 00:00 +0000"));
        assert_eq!(parse_rfc2822("31 Dec 2016 23:59:60 +0000"), parse_rfc2822("31 Dec 2016 23:59:59 +0000"));
        for bad in [
            "",
            "yesterday",
            "32 Oct 2026 12:30:05 +0000",
            "29 Foo 2026 12:30:05 +0000",
            "29 Oct 1899 12:30:05 +0000",
            "29 Oct 2026 12:30:05",
            "29 Oct 2026 12:30:05 +00",
            "29 Oct 2026 12:30:05 +2600",
            "29 Oct 2026 12:30:05 +0060",
            "29 Oct 2026 12:30:05 XYZ",
            "29 Oct 2026 12:30:05 +0000 trailing",
            "29 Oct 2026 24:00:00 +0000",
            "30 Oct 2026 23:59:60 +0000",
            "Thu 29 Oct 2026 12:30:05 +0000",
        ] {
            assert_eq!(parse_rfc2822(bad), None, "{bad}");
        }
    }

    #[test]
    fn nested_comments_end_at_the_depth_limit_without_a_stack_problem() {
        let nested = |n: usize| format!("{}{} 29 Oct 2026 12:30:05 +0000", "(".repeat(n), ")".repeat(n));
        assert!(parse_rfc2822(&nested(31)).is_some());
        assert!(parse_rfc2822(&nested(32)).is_none());
        assert!(parse_rfc2822(&nested(1_000_000)).is_none());
    }
}
