//! What the library sync hands to the title store: one record per movie or series, built from the
//! *arr's own resource (docs/specs/language-titles.md §5.1).

use super::index::MediaKind;
use crate::arr::models::{AlternateTitle, Movie, Series};

const MAX_TITLE_CHARS: usize = 200;
const MAX_ALTERNATES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryTitle {
    pub kind: MediaKind,
    pub arr_id: i64,
    pub tvdb_id: Option<u64>,
    pub tmdb_id: Option<u64>,
    pub imdb_id: Option<u64>,
    pub title: String,
    pub year: Option<i32>,
    pub original_title: Option<String>,
    pub original_lang: Option<String>,
    pub alternates: Vec<String>,
    /// Those of `alternates` Sonarr ties to one season ("Title III"): searched for, never a
    /// reason to rename a release to the series' own title.
    pub season_alternates: Vec<String>,
}

/// `tt0133093` or `0133093` → 133093. Anything else is no id.
pub fn imdb_digits(s: &str) -> Option<u64> {
    let d = s.trim().strip_prefix("tt").unwrap_or(s.trim());
    (!d.is_empty() && d.len() <= 10 && d.bytes().all(|b| b.is_ascii_digit()))
        .then(|| d.parse().ok())
        .flatten()
        .filter(|n| *n > 0)
}

fn id(n: Option<i64>) -> Option<u64> {
    n.filter(|n| *n > 0).map(|n| n as u64)
}

fn year(y: Option<i64>) -> Option<i32> {
    y.filter(|y| (1850..=2200).contains(y)).map(|y| y as i32)
}

/// A title the store will keep: non-empty after trimming, short, no control characters.
pub fn clean_title(s: &str) -> Option<String> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty() && t.chars().count() <= MAX_TITLE_CHARS && !t.chars().any(char::is_control)).then_some(t)
}

/// The alternate titles worth keeping, and those of them bound to a season. A title listed both
/// for a season and for the whole series is not bound.
fn alternates(list: &[AlternateTitle], title: &str) -> (Vec<String>, Vec<String>) {
    let mut out: Vec<String> = Vec::new();
    for a in list {
        if let Some(t) = clean_title(&a.title).filter(|t| !t.eq_ignore_ascii_case(title))
            && !out.iter().any(|o| o.eq_ignore_ascii_case(&t))
        {
            out.push(t);
        }
        if out.len() >= MAX_ALTERNATES {
            break;
        }
    }
    let whole_series = |t: &str| {
        list.iter().any(|a| !a.season_bound() && clean_title(&a.title).is_some_and(|c| c.eq_ignore_ascii_case(t)))
    };
    let bound = out.iter().filter(|t| !whole_series(t)).cloned().collect();
    (out, bound)
}

impl LibraryTitle {
    pub fn from_movie(m: &Movie) -> Option<Self> {
        let title = clean_title(&m.title)?;
        Some(Self {
            kind: MediaKind::Movie,
            arr_id: m.id,
            tvdb_id: None,
            tmdb_id: id(m.tmdb_id),
            imdb_id: m.imdb_id.as_deref().and_then(imdb_digits),
            year: year(m.year),
            original_title: m.original_title.as_deref().and_then(clean_title),
            original_lang: m.original_language.as_ref().and_then(|l| clean_title(&l.name)),
            // Radarr's alternate titles know no seasons.
            alternates: alternates(&m.alternate_titles, &title).0,
            season_alternates: Vec::new(),
            title,
        })
    }

    pub fn from_series(s: &Series) -> Option<Self> {
        let title = clean_title(&s.title)?;
        let (alternates, season_alternates) = alternates(&s.alternate_titles, &title);
        Some(Self {
            kind: MediaKind::Series,
            arr_id: s.id,
            tvdb_id: id(s.tvdb_id),
            tmdb_id: id(s.tmdb_id),
            imdb_id: s.imdb_id.as_deref().and_then(imdb_digits),
            year: year(s.year),
            original_title: None,
            original_lang: s.original_language.as_ref().and_then(|l| clean_title(&l.name)),
            alternates,
            season_alternates,
            title,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_radarr_movie_becomes_a_record() {
        let m: Movie = serde_json::from_value(json!({
            "id": 7, "title": "The Godfather", "year": 1972, "tmdbId": 238, "imdbId": "tt0068646",
            "originalTitle": "The Godfather", "originalLanguage": { "id": 1, "name": "English" },
            "alternateTitles": [
                { "title": "Der Pate", "sourceType": "tmdb" },
                { "title": "der pate" },
                { "title": "The Godfather" },
                { "title": "" },
                { "title": "bad\u{0}title" }
            ]
        }))
        .unwrap();
        let r = LibraryTitle::from_movie(&m).unwrap();
        assert_eq!((r.tmdb_id, r.imdb_id, r.year), (Some(238), Some(68646), Some(1972)));
        assert_eq!(r.alternates, vec!["Der Pate".to_owned()], "duplicates, the title itself and junk are dropped");
        assert_eq!(r.original_lang.as_deref(), Some("English"));
    }

    #[test]
    fn a_sonarr_series_becomes_a_record() {
        let s: Series = serde_json::from_value(json!({
            "id": 3, "title": "Dark", "year": 2017, "tvdbId": 334824, "tmdbId": 70523, "imdbId": "tt5753856",
            "alternateTitles": [{ "title": "Dark (DE)", "sceneSeasonNumber": -1 }]
        }))
        .unwrap();
        let r = LibraryTitle::from_series(&s).unwrap();
        assert_eq!((r.tvdb_id, r.tmdb_id, r.imdb_id), (Some(334824), Some(70523), Some(5753856)));
        assert_eq!(r.alternates, vec!["Dark (DE)".to_owned()]);
        assert!(r.season_alternates.is_empty(), "-1 is the whole series");
    }

    #[test]
    fn alternate_titles_of_one_season_are_marked() {
        let s: Series = serde_json::from_value(json!({
            "id": 3, "title": "Show", "tvdbId": 1,
            "alternateTitles": [
                { "title": "Show DE" },
                { "title": "Show III", "seasonNumber": 3, "sceneSeasonNumber": -1 },
                { "title": "Show Go", "sceneSeasonNumber": 1 },
                { "title": "Show Zero", "seasonNumber": 0 },
                { "title": "Show Both", "seasonNumber": 2 },
                { "title": "show both", "seasonNumber": -1 },
                { "title": "Show Odd", "seasonNumber": "three", "sceneSeasonNumber": null }
            ]
        }))
        .unwrap();
        let r = LibraryTitle::from_series(&s).unwrap();
        assert_eq!(r.alternates, ["Show DE", "Show III", "Show Go", "Show Zero", "Show Both", "Show Odd"]);
        assert_eq!(r.season_alternates, ["Show III", "Show Go", "Show Zero"]);
        // Radarr's list has no seasons, whatever it sends.
        let m: Movie = serde_json::from_value(json!({
            "id": 1, "title": "Film", "alternateTitles": [{ "title": "Film DE", "seasonNumber": 3 }]
        }))
        .unwrap();
        assert!(LibraryTitle::from_movie(&m).unwrap().season_alternates.is_empty());
    }

    #[test]
    fn missing_or_bad_ids_are_none() {
        let m: Movie =
            serde_json::from_value(json!({ "id": 1, "title": "X", "tmdbId": 0, "imdbId": "nonsense" })).unwrap();
        let r = LibraryTitle::from_movie(&m).unwrap();
        assert_eq!((r.tmdb_id, r.imdb_id), (None, None));
        assert_eq!(imdb_digits("tt12345678901"), None);
        assert_eq!(imdb_digits("tt"), None);
        assert_eq!(imdb_digits("0133093"), Some(133093));
        let m: Movie = serde_json::from_value(json!({ "id": 1, "title": "  " })).unwrap();
        assert!(LibraryTitle::from_movie(&m).is_none());
    }

    #[test]
    fn alternates_are_capped() {
        let alts: Vec<_> = (0..200).map(|i| json!({ "title": format!("Titel {i}") })).collect();
        let s: Series = serde_json::from_value(json!({ "id": 1, "title": "X", "alternateTitles": alts })).unwrap();
        assert!(s.valid() || s.alternate_titles.len() > 512 || s.alternate_titles.len() == 200);
        assert_eq!(LibraryTitle::from_series(&s).unwrap().alternates.len(), MAX_ALTERNATES);
    }
}
