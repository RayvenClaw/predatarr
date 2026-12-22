//! Is a release surely another film than the one it is grabbed for (indexer-proxy spec §5.7.1)? An
//! indexer may attach a film's id to a release of another film of the same year, and nothing in the
//! name says so: `Station.S.O.Natuerliche.Wetterfahne.die.Schoener.ist.2022` sent as "Dusk" (2022).
//! It could be a title the library does not know. Radarr's own lookup knows the titles of every
//! film, so it is asked at the grab, and only a clear answer counts: a film of that year whose
//! title is the release's, letter for letter once folded, and no sign of the film grabbed for.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::Value;

use super::belongs::strip_tags;
use super::index::{ends_title, release_year};
use super::normalize::{self, Scratch};

/// How long an answer is remembered.
const REMEMBER_SECS: i64 = 6 * 3600;
const REMEMBER_MAX: usize = 2000;
/// Longest title asked for; a longer one is no title.
const TITLE_MAX: usize = 150;
/// Films of an answer, and titles of a film, that are looked at.
const FOUND_MAX: usize = 50;
const TITLES_MAX: usize = 512;

/// The film a release is grabbed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub tmdb: Option<i64>,
    pub imdb: Option<i64>,
}

/// A release's own title, normalised (`station s o natuerliche …`), and the year right after it.
/// `None` without a year: a title alone says too little.
pub fn title_and_year(release: &str) -> Option<(String, i32)> {
    let mut sc = Scratch::default();
    normalize::tokenize(strip_tags(release), &mut sc);
    // The last year before the first other marker (`Blade.Runner.2049.2017.1080p`).
    let at = (1..sc.len())
        .take_while(|&i| {
            release_year(sc.token(i)).is_some() || !ends_title(sc.token(i), (i + 1 < sc.len()).then(|| sc.token(i + 1)))
        })
        .filter(|&i| release_year(sc.token(i)).is_some())
        .last()?;
    let title = sc.prefix(at);
    (title.len() <= TITLE_MAX).then(|| Some((title.to_owned(), release_year(sc.token(at))?)))?
}

/// What to ask Radarr's lookup for, best first: it finds no title spelled `Schoener`, so the
/// umlauts a German release writes out are put back; then the title as it stands.
pub fn terms(title: &str, year: i32) -> Vec<String> {
    let mut out = vec![format!("{} {year}", with_umlauts(title)), format!("{title} {year}")];
    out.dedup();
    out
}

/// `ae`, `oe`, `ue` as umlauts, but not where they are likely two sounds (`neue`, `quer`, `bauer`).
fn with_umlauts(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut before = ' ';
    while let Some(c) = chars.next() {
        let umlaut = match c {
            'a' => 'ä',
            'o' => 'ö',
            'u' => 'ü',
            _ => c,
        };
        if umlaut != c && chars.peek() == Some(&'e') && !matches!(before, 'a' | 'e' | 'o' | 'q') {
            chars.next();
            out.push(umlaut);
            before = 'e';
        } else {
            out.push(c);
            before = c;
        }
    }
    out
}

/// What a lookup's answer says: `Some(true)` for surely another film, `Some(false)` when the film
/// grabbed for is among those found, `None` when it tells nothing.
pub fn another(title: &str, year: i32, wanted: Wanted, found: &[Value]) -> Option<bool> {
    let imdb = |m: &Value| m["imdbId"].as_str().and_then(|i| i.trim_start_matches("tt").parse::<i64>().ok());
    let is_wanted = |m: &Value| {
        (wanted.tmdb.is_some() && m["tmdbId"].as_i64() == wanted.tmdb)
            || (wanted.imdb.is_some() && imdb(m) == wanted.imdb)
    };
    let found = &found[..found.len().min(FOUND_MAX)];
    if found.iter().any(is_wanted) {
        return Some(false);
    }
    let same_title = |t: &str| {
        normalize::normalize_name(t).is_some_and(|n| normalize::spellings(&n, None).iter().any(|s| s == title))
    };
    let named = |m: &Value| {
        let others = m["alternateTitles"].as_array().into_iter().flatten().take(TITLES_MAX);
        [m["title"].as_str(), m["originalTitle"].as_str()]
            .into_iter()
            .chain(others.map(|a| a["title"].as_str()))
            .flatten()
            .any(same_title)
    };
    let of_the_year = |m: &Value| m["year"].as_i64().is_some_and(|y| (y - i64::from(year)).abs() <= 1);
    let known = |m: &Value| m["tmdbId"].as_i64().is_some_and(|t| t > 0);
    found.iter().any(|m| known(m) && of_the_year(m) && named(m)).then_some(true)
}

/// A release's title and year, and the film it was taken for.
type Asked = (String, i32, Wanted);

/// Decided answers, so a grab the *arr tries again asks nothing.
#[derive(Default)]
pub struct Memory {
    /// Until when an answer counts, and whether it was another film.
    map: Mutex<HashMap<Asked, (i64, bool)>>,
}

impl Memory {
    pub fn get(&self, title: &str, year: i32, wanted: Wanted, now: i64) -> Option<bool> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&(title.to_owned(), year, wanted)).filter(|(until, _)| *until > now).map(|(_, v)| *v)
    }

    pub fn put(&self, title: &str, year: i32, wanted: Wanted, another: bool, now: i64) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= REMEMBER_MAX {
            map.retain(|_, (until, _)| *until > now);
            if map.len() >= REMEMBER_MAX {
                map.clear();
            }
        }
        map.insert((title.to_owned(), year, wanted), (now.saturating_add(REMEMBER_SECS), another));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const STATION: &str =
        "Station.S.O.Natuerliche.Wetterfahne.die.Schoener.ist.2022.German.DL.1080p.BluRay.AVC-SOMEGROUP";
    const DUSK: Wanted = Wanted { tmdb: Some(900_003), imdb: Some(90_000_003) };

    #[test]
    fn a_release_gives_its_title_and_year() {
        for (release, title, year) in [
            (STATION, "station s o natuerliche wetterfahne die schoener ist", 2022),
            ("[Grp] Runner (2026) 1080p", "runner", 2026),
            ("Blade.Runner.2049.2017.1080p.BluRay.x264-GRP", "blade runner 2049", 2017),
            ("2012.2009.1080p.BluRay.x264-GRP", "2012", 2009),
        ] {
            assert_eq!(title_and_year(release), Some((title.to_owned(), year)), "{release}");
        }
        for release in ["Some.Film.German.1080p.BluRay.x264-GRP", "2012", ""] {
            assert_eq!(title_and_year(release), None, "{release}");
        }
    }

    #[test]
    fn umlauts_are_put_back_for_the_lookup() {
        assert_eq!(
            terms("station s o natuerliche wetterfahne die schoener ist", 2022),
            [
                "station s o natürliche wetterfahne die schöner ist 2022",
                "station s o natuerliche wetterfahne die schoener ist 2022"
            ]
        );
        assert_eq!(terms("die neue quelle", 2020), ["die neue quelle 2020"]);
        assert_eq!(with_umlauts("der schlaechter"), "der schlächter");
    }

    #[test]
    fn only_a_film_of_that_title_and_year_makes_it_another() {
        let (title, year) = title_and_year(STATION).unwrap();
        // Radarr 6.4.4's answer to the lookup, cut to what is read.
        let chalk = json!({ "title": "Chalk", "originalTitle": "Chalk", "year": 2022, "tmdbId": 900004, "imdbId": "tt9000004",
            "alternateTitles": [{ "title": "Station S.O. - Natürliche Wetterfahne, die schöner ist" }] });
        let dusk = json!({ "title": "Dusk", "year": 2022, "tmdbId": 900003, "imdbId": "tt90000003" });
        let ask = |found: &[Value]| another(&title, year, DUSK, found);
        assert_eq!(ask(std::slice::from_ref(&chalk)), Some(true));
        // The film itself is found too: its German title may just be missing.
        assert_eq!(ask(&[chalk.clone(), dusk.clone()]), Some(false));
        assert_eq!(another(&title, year, Wanted { tmdb: None, ..DUSK }, &[chalk.clone(), dusk]), Some(false));
        // Nothing found, another year, or a title that is only alike: no answer.
        assert_eq!(ask(&[]), None);
        let mut old = chalk.clone();
        old["year"] = json!(2019);
        assert_eq!(ask(&[old]), None);
        let mut alike = chalk;
        alike["alternateTitles"] = json!([{ "title": "Station S.O." }]);
        assert_eq!(ask(&[alike]), None);
        assert_eq!(ask(&[json!({ "title": 5, "alternateTitles": "x" }), json!(null)]), None);
    }

    #[test]
    fn answers_are_remembered_for_a_while() {
        let m = Memory::default();
        m.put("runner", 2026, DUSK, true, 100);
        assert_eq!(m.get("runner", 2026, DUSK, 101), Some(true));
        assert_eq!(m.get("runner", 2026, Wanted { tmdb: Some(1), imdb: None }, 101), None);
        assert_eq!(m.get("runner", 2026, DUSK, 100 + REMEMBER_SECS), None);
    }
}
