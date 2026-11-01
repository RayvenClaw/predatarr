//! Normalized upcoming-anime candidates (anime-discovery spec §4.2).
//!
//! Every source (AniList, Kitsu, Jikan) is turned into a `Candidate`. Values
//! are bounded here, at the trust boundary: a record with an out-of-range id
//! or date is rejected; over-long lists are cut to their limit.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::date::{Date, month_length};

pub const TITLE_MAX: usize = 512;
pub const MAX_SYNONYMS: usize = 32;
pub const MAX_GENRES: usize = 32;
pub const MAX_TAGS: usize = 64;
pub const MAX_STUDIOS: usize = 8;
pub const MAX_PREQUELS: usize = 16;
pub const NAME_MAX: usize = 64;
const ID_MAX: i64 = i32::MAX as i64;
/// Candidates are keyed by one number, and anime keeps AniList's ids. A season of a series counts
/// up from here, a film from `MOVIE_ID_BASE`: both are far above any id a source sends, within what
/// JSON numbers hold exactly.
pub const SERIES_ID_BASE: i64 = 1 << 41;
pub const MOVIE_ID_BASE: i64 = 1 << 46;
/// The largest candidate id of any catalog: the highest movie. Series end far below `MOVIE_ID_BASE`, as
/// `SERIES_ID_BASE + ID_MAX × 10000 + 9999` shows, so this bounds them too.
pub const CANDIDATE_ID_MAX: i64 = MOVIE_ID_BASE + ID_MAX;
const _: () = assert!(SERIES_ID_BASE + ID_MAX * 10_000 + 9_999 < MOVIE_ID_BASE);

/// AniList `MediaFormat`. Kitsu and Jikan types are mapped onto it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Format {
    Tv,
    TvShort,
    Ona,
    Ova,
    Special,
    Movie,
    Music,
    #[serde(other)]
    Other,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tv => "TV",
            Self::TvShort => "TV_SHORT",
            Self::Ona => "ONA",
            Self::Ova => "OVA",
            Self::Special => "SPECIAL",
            Self::Movie => "MOVIE",
            Self::Music => "MUSIC",
            Self::Other => "OTHER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_owned())).ok().filter(|f| *f != Self::Other)
    }

    /// Formats a discovery rule may select (they go to Sonarr).
    pub fn is_series(self) -> bool {
        matches!(self, Self::Tv | Self::TvShort | Self::Ona | Self::Ova | Self::Special)
    }
}

/// AniList `MediaStatus` (version 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiringStatus {
    NotYetReleased,
    Releasing,
    Finished,
    Cancelled,
    Hiatus,
    #[serde(other)]
    Other,
}

/// What a candidate or rule is about. Each has its own sources and its own vocabulary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Catalog {
    /// From AniList: shows go to Sonarr as `anime`, films to Radarr.
    #[default]
    Anime,
    /// From TVmaze, to Sonarr as `standard`.
    Series,
    /// From Wikidata, to Radarr.
    Movies,
}

impl Catalog {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anime => "anime",
            Self::Series => "series",
            Self::Movies => "movies",
        }
    }

    /// Sonarr's `seriesType` for what this catalog adds.
    pub fn series_type(self) -> &'static str {
        if self == Self::Anime { "anime" } else { "standard" }
    }
}

/// Where a candidate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Anilist,
    Kitsu,
    Jikan,
    Tvmaze,
    Wikidata,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anilist => "anilist",
            Self::Kitsu => "kitsu",
            Self::Jikan => "jikan",
            Self::Tvmaze => "tvmaze",
            Self::Wikidata => "wikidata",
        }
    }
}

/// A date where month and day may be unknown ("2027", "Jan 2027").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PartialDate {
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

impl PartialDate {
    /// Validate the parts: year 1940–2100, month 1–12, day valid for the month.
    /// A day without a month, or a month without a year, is dropped.
    pub fn new(year: Option<i64>, month: Option<i64>, day: Option<i64>) -> Result<Self, &'static str> {
        let Some(year) = year else { return Ok(Self::default()) };
        if !(1940..=2100).contains(&year) {
            return Err("start year out of range");
        }
        let year = year as i32;
        let Some(month) = month else { return Ok(Self { year: Some(year), month: None, day: None }) };
        if !(1..=12).contains(&month) {
            return Err("start month out of range");
        }
        let day = match day {
            None => None,
            Some(d) if d >= 1 && d <= i64::from(month_length(year, month as u8)) => Some(d as u8),
            Some(_) => return Err("start day out of range"),
        };
        Ok(Self { year: Some(year), month: Some(month as u8), day })
    }

    /// Parse `YYYY-MM-DD` (Kitsu, Jikan); anything else is an unknown date.
    pub fn parse_iso(s: &str) -> Result<Self, &'static str> {
        let s = s.get(..10).unwrap_or(s);
        let mut parts = s.split('-').map(|p| p.parse::<i64>().ok());
        let (y, m, d) = (parts.next().flatten(), parts.next().flatten(), parts.next().flatten());
        Self::new(y, m, d)
    }

    /// AniList `FuzzyDateInt`: `YYYYMMDD` with unknown parts as `00`; 0 if no year.
    pub fn key(&self) -> i64 {
        match self.year {
            None => 0,
            Some(y) => {
                i64::from(y) * 10_000 + i64::from(self.month.unwrap_or(0)) * 100 + i64::from(self.day.unwrap_or(0))
            }
        }
    }

    pub fn from_key(key: i64) -> Self {
        if key <= 0 {
            return Self::default();
        }
        let (y, m, d) = (key / 10_000, (key / 100) % 100, key % 100);
        Self::new(Some(y), (m > 0).then_some(m), (d > 0).then_some(d)).unwrap_or_default()
    }

    /// The latest day the date can mean (for "give up N days after start").
    pub fn latest_day(&self) -> Option<Date> {
        let year = self.year?;
        let month = self.month.unwrap_or(12);
        Date::new(year, month, self.day.unwrap_or(month_length(year, month)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TagRank {
    pub name: String,
    /// 0–100: how central the tag is to the show (AniList).
    pub rank: u8,
    /// Adult tags are used for filtering only and never shown.
    #[serde(default)]
    pub adult: bool,
}

/// One upcoming season or cour, normalized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub anilist_id: i64,
    pub mal_id: Option<i64>,
    pub kitsu_id: Option<i64>,
    pub source: Source,
    #[serde(default)]
    pub catalog: Catalog,
    pub title_romaji: Option<String>,
    pub title_english: Option<String>,
    pub title_native: Option<String>,
    pub synonyms: Vec<String>,
    pub format: Format,
    pub status: AiringStatus,
    /// ISO 3166-1 alpha-2; None if the source doesn't say.
    pub country: Option<String>,
    /// The original language by name (series and movies).
    #[serde(default)]
    pub language: Option<String>,
    pub is_adult: bool,
    /// Source material (AniList `MediaSource`, e.g. `MANGA`); for a series, TVmaze's type (`Scripted`).
    pub origin: Option<String>,
    pub genres: Vec<String>,
    pub tags: Vec<TagRank>,
    pub studios: Vec<String>,
    pub start: PartialDate,
    pub episodes: Option<u32>,
    /// AniList: users with the show on a list. Kitsu/Jikan: their member count.
    pub popularity: u32,
    pub cover_url: Option<String>,
    pub site_url: Option<String>,
    /// AniList ids of direct `PREQUEL` relations (anime only).
    pub prequels: Vec<i64>,
    /// The ids the source itself names (series and movies): no mapping needed.
    #[serde(default)]
    pub listed_tvdb: Option<i64>,
    #[serde(default)]
    pub listed_season: Option<i64>,
    #[serde(default)]
    pub listed_tmdb: Option<i64>,
}

impl Candidate {
    /// Display title: English, then romaji, then native.
    pub fn title(&self) -> String {
        [&self.title_english, &self.title_romaji, &self.title_native]
            .into_iter()
            .flatten()
            .find(|t| !t.is_empty())
            .cloned()
            .unwrap_or_else(|| format!("AniList {}", self.anilist_id))
    }

    /// Every title and synonym (for `title_exclude` and search).
    pub fn all_titles(&self) -> impl Iterator<Item = &str> {
        [&self.title_english, &self.title_romaji, &self.title_native]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .chain(self.synonyms.iter().map(String::as_str))
    }

    pub fn is_sequel(&self) -> bool {
        !self.prequels.is_empty() || self.listed_season.is_some_and(|s| s > 1)
    }
}

/// An id from a third-party response: 1 – 2³¹−1.
pub fn valid_id(id: i64) -> Result<i64, &'static str> {
    if (1..=ID_MAX).contains(&id) { Ok(id) } else { Err("id out of range") }
}

pub fn opt_id(id: Option<i64>) -> Option<i64> {
    id.and_then(|i| valid_id(i).ok())
}

/// Strip control characters; reject strings longer than `max` characters.
pub fn clean_text(s: &str, max: usize) -> Result<String, &'static str> {
    let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() > max {
        return Err("text too long");
    }
    Ok(cleaned.to_owned())
}

/// Optional text: empty becomes None; too long rejects the record.
pub fn clean_opt(s: Option<&str>, max: usize) -> Result<Option<String>, &'static str> {
    match s {
        None => Ok(None),
        Some(s) => clean_text(s, max).map(|c| (!c.is_empty()).then_some(c)),
    }
}

/// A list of short names: entries that are empty or too long are dropped,
/// the list is cut to `max_len` entries.
pub fn clean_names<'a>(names: impl IntoIterator<Item = &'a str>, max_len: usize) -> Vec<String> {
    names.into_iter().filter_map(|n| clean_text(n, NAME_MAX).ok()).filter(|n| !n.is_empty()).take(max_len).collect()
}

/// `https` URLs only, ≤ 1 KiB; anything else is dropped.
pub fn clean_url(s: Option<&str>) -> Option<String> {
    let s = s?;
    if s.len() > 1024 {
        return None;
    }
    let url = url::Url::parse(s).ok()?;
    (url.scheme() == "https" && url.host_str().is_some()).then(|| url.to_string())
}

pub fn clean_country(s: Option<&str>) -> Option<String> {
    let s = s?;
    (s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic())).then(|| s.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_dates() {
        let d = PartialDate::new(Some(2027), Some(1), None).unwrap();
        assert_eq!(d.key(), 20270100);
        assert_eq!(PartialDate::from_key(20270100), d);
        assert_eq!(PartialDate::new(Some(2027), None, Some(3)).unwrap().key(), 20270000);
        assert_eq!(PartialDate::new(None, Some(1), Some(1)).unwrap().key(), 0);
        assert!(PartialDate::new(Some(1900), None, None).is_err());
        assert!(PartialDate::new(Some(2027), Some(13), None).is_err());
        assert!(PartialDate::new(Some(2027), Some(2), Some(29)).is_err());
        assert!(PartialDate::new(Some(2028), Some(2), Some(29)).is_ok());
        assert_eq!(PartialDate::parse_iso("2026-12-31").unwrap().key(), 20261231);
        assert_eq!(PartialDate::parse_iso("2026-10-01T00:00:00+00:00").unwrap().key(), 20261001);
        assert_eq!(PartialDate::parse_iso("").unwrap().key(), 0);
        let latest = PartialDate::new(Some(2027), Some(2), None).unwrap().latest_day().unwrap();
        assert_eq!(latest, Date::new(2027, 2, 28).unwrap());
        assert_eq!(
            PartialDate::new(Some(2027), None, None).unwrap().latest_day().unwrap(),
            Date::new(2027, 12, 31).unwrap()
        );
    }

    #[test]
    fn text_and_ids_are_bounded() {
        assert_eq!(clean_text("Frieren\u{0}\u{7}", 512).unwrap(), "Frieren");
        assert!(clean_text(&"a".repeat(513), 512).is_err());
        assert_eq!(clean_opt(Some("  "), 10).unwrap(), None);
        assert!(valid_id(0).is_err() && valid_id(i64::from(i32::MAX) + 1).is_err() && valid_id(21).is_ok());
        let names = clean_names(["Action", "", &"x".repeat(65), "Drama"], 1);
        assert_eq!(names, ["Action"]);
        assert_eq!(clean_url(Some("http://s4.anilist.co/a.jpg")), None);
        assert_eq!(clean_url(Some("javascript:alert(1)")), None);
        assert!(clean_url(Some("https://s4.anilist.co/a.jpg")).is_some());
        assert_eq!(clean_country(Some("jp")).as_deref(), Some("JP"));
        assert_eq!(clean_country(Some("JPN")), None);
    }

    #[test]
    fn formats() {
        assert_eq!(Format::parse("TV_SHORT"), Some(Format::TvShort));
        assert_eq!(Format::parse("NOPE"), None);
        let f: Format = serde_json::from_str("\"SOMETHING_NEW\"").unwrap();
        assert_eq!(f, Format::Other);
        assert!(Format::Ona.is_series() && !Format::Movie.is_series());
    }
}
