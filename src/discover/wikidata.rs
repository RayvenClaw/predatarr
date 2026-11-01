//! Upcoming films from Wikidata (docs/specs/discovery-catalogs.md §3): every film with a future
//! release date and a TMDB id, which is what Radarr adds by. TMDB itself needs an API key; this
//! needs none. Anime films are left to AniList.

use std::time::Duration;

use reqwest::header::{ACCEPT, USER_AGENT};

use super::model::{
    AiringStatus, Candidate, Catalog, Format, MAX_GENRES, MOVIE_ID_BASE, PartialDate, Source, TITLE_MAX, clean_opt,
    clean_url, opt_id,
};
use super::net::{self, Endpoints, LIST_CAP, LIST_TIMEOUT, SourceError};
use crate::arr::HttpClient;

/// More tries after a 429, each after the wait it named.
const LIMITED_RETRIES: u32 = 2;
/// The wait when a 429 names none. Wikimedia asks for at least 5 s.
const LIMITED_WAIT: u64 = 30;
/// A longer wait is left to the retry an hour later (spec §3).
const LIMITED_WAIT_MAX: u64 = 300;

pub struct Listed {
    pub candidates: Vec<Candidate>,
    pub skipped: usize,
}

/// A window edge (`YYYYMMDD`, its day possibly 0 or past the month's end) as the first of its month.
fn iso_month(key: i64) -> String {
    format!("{:04}-{:02}-01T00:00:00Z", key / 10_000, ((key / 100) % 100).clamp(1, 12))
}

/// Built from two dates formatted here, nothing else. The order is forced, and matters: dated items
/// with a TMDB id first (a second, some 600), then the joins. Left to its optimizer the service runs
/// those joins on everything released in the window, albums and books too, and passes its 60 seconds
/// (spec §3). A film with a release before the window is not upcoming, whatever else is planned for
/// it. Films are wd:Q11424 or a subclass; anime films are wd:Q20650540. `sitelinks` is how many
/// wikis describe the film: what popularity is here.
pub fn query(from: i64, to: i64) -> String {
    let (from, to) = (iso_month(from), iso_month(to));
    format!(
        r#"SELECT ?film ?tmdb ?title (MIN(?date) AS ?first) ?links (SAMPLE(?code) AS ?iso) (SAMPLE(?languageName) AS ?lang) (GROUP_CONCAT(DISTINCT ?genreName; SEPARATOR="|") AS ?genres) WITH {{
  SELECT DISTINCT ?film WHERE {{
    ?film wdt:P577 ?released. hint:Prior hint:rangeSafe true.
    FILTER(?released >= "{from}"^^xsd:dateTime && ?released < "{to}"^^xsd:dateTime)
    ?film wdt:P4947 ?id.
  }}
}} AS %dated WHERE {{
  hint:Query hint:optimizer "None".
  INCLUDE %dated
  ?film wdt:P4947 ?tmdb; wdt:P31/wdt:P279* wd:Q11424; wdt:P577 ?date; wikibase:sitelinks ?links; rdfs:label ?title.
  FILTER(LANG(?title) = "en")
  FILTER NOT EXISTS {{ ?film wdt:P31 wd:Q20650540 }}
  FILTER NOT EXISTS {{ ?film wdt:P577 ?earlier. FILTER(?earlier < "{from}"^^xsd:dateTime) }}
  OPTIONAL {{ ?film wdt:P495/wdt:P297 ?code }}
  OPTIONAL {{ ?film wdt:P364/rdfs:label ?languageName. FILTER(LANG(?languageName) = "en") }}
  OPTIONAL {{ ?film wdt:P136/rdfs:label ?genreName. FILTER(LANG(?genreName) = "en") }}
}} GROUP BY ?film ?tmdb ?title ?links LIMIT 5000"#
    )
}

/// Wikidata names thousands of genres; rules pick from these.
pub const GENRES: &[(&str, &str)] = &[
    ("action", "Action"),
    ("adventure", "Adventure"),
    ("animat", "Animation"),
    ("comedy", "Comedy"),
    ("crime", "Crime"),
    ("documentary", "Documentary"),
    ("drama", "Drama"),
    ("family", "Family"),
    ("children", "Family"),
    ("fantasy", "Fantasy"),
    ("histor", "History"),
    ("horror", "Horror"),
    ("music", "Music"),
    ("mystery", "Mystery"),
    ("roman", "Romance"),
    ("science fiction", "Science Fiction"),
    ("thriller", "Thriller"),
    ("war film", "War"),
    ("western", "Western"),
];

fn genres(names: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in names.split('|').map(str::to_ascii_lowercase) {
        for (needle, genre) in GENRES {
            if name.contains(needle) && !found.iter().any(|g| g == genre) {
                found.push((*genre).to_owned());
            }
        }
    }
    found.truncate(MAX_GENRES);
    found
}

fn value<'a>(row: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    row[key]["value"].as_str()
}

fn candidate(row: &serde_json::Value) -> Result<Candidate, &'static str> {
    let tmdb = opt_id(value(row, "tmdb").and_then(|t| t.parse().ok())).ok_or("no TMDB id")?;
    let title = clean_opt(value(row, "title"), TITLE_MAX)?.ok_or("no title")?;
    let date = value(row, "first").ok_or("no date")?;
    Ok(Candidate {
        anilist_id: MOVIE_ID_BASE + tmdb,
        mal_id: None,
        source: Source::Wikidata,
        catalog: Catalog::Movies,
        title_romaji: None,
        title_english: Some(title),
        title_native: None,
        synonyms: vec![],
        format: Format::Movie,
        status: AiringStatus::NotYetReleased,
        country: value(row, "iso").filter(|c| c.len() == 2 && c.is_ascii()).map(str::to_ascii_uppercase),
        language: clean_opt(value(row, "lang"), 64)?,
        is_adult: false,
        origin: None,
        genres: genres(value(row, "genres").unwrap_or("")),
        tags: vec![],
        studios: vec![],
        start: PartialDate::parse_iso(date)?,
        episodes: None,
        popularity: value(row, "links").and_then(|l| l.parse().ok()).unwrap_or(0),
        cover_url: None,
        site_url: clean_url(value(row, "film").map(|f| f.replacen("http://", "https://", 1)).as_deref()),
        prequels: vec![],
        listed_tvdb: None,
        listed_season: None,
        listed_tmdb: Some(tmdb),
    })
}

/// One candidate per film. A film with two countries is two rows of an answer: the first counts.
pub fn parse_answer(body: &[u8]) -> Result<Listed, SourceError> {
    let doc: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| SourceError::Invalid("not a query result".into()))?;
    let rows = doc["results"]["bindings"].as_array().ok_or_else(|| SourceError::Invalid("no result rows".into()))?;
    let mut candidates: Vec<Candidate> = Vec::with_capacity(rows.len());
    let mut skipped = 0;
    for row in rows {
        match candidate(row) {
            Ok(c) if candidates.iter().any(|known| known.anilist_id == c.anilist_id) => {}
            Ok(c) => candidates.push(c),
            Err(_) => skipped += 1,
        }
    }
    candidates.sort_by_key(|c| (c.start.key(), c.anilist_id));
    Ok(Listed { candidates, skipped })
}

/// How long to wait for a 429 before asking again, or None when a run should not sit it out: its
/// lock holds everything else in discovery back. Asking before the time named risks a ban.
fn limited_wait(after: Option<u64>) -> Option<Duration> {
    let secs = after.unwrap_or(LIMITED_WAIT);
    (secs <= LIMITED_WAIT_MAX).then(|| Duration::from_secs(secs))
}

pub async fn fetch(http: &HttpClient, e: &Endpoints, from: i64, to: i64) -> Result<Listed, SourceError> {
    let text = query(from, to);
    let mut limited = 0;
    loop {
        let answer = net::with_retries(e.pace, || async {
            let request = http
                .reqwest()
                .get(e.wikidata.clone())
                .query(&[("query", text.as_str()), ("format", "json")])
                .header(ACCEPT, "application/sparql-results+json")
                .header(USER_AGENT, e.agent.as_str())
                .timeout(LIST_TIMEOUT);
            net::read_capped(request, LIST_CAP).await
        })
        .await;
        let wait = match &answer {
            Err(SourceError::RateLimited(after)) if limited < LIMITED_RETRIES => limited_wait(*after),
            _ => None,
        };
        let Some(wait) = wait else {
            return parse_answer(&answer?);
        };
        limited += 1;
        tracing::info!(attempt = limited, wait_secs = wait.as_secs(), "Wikidata is rate limiting us; waiting");
        if e.pace {
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn cell(value: &str) -> Value {
        json!({ "type": "literal", "value": value })
    }

    fn row(tmdb: &str, title: &str) -> Value {
        json!({
            "film": cell("http://www.wikidata.org/entity/Q1"), "tmdb": cell(tmdb), "title": cell(title),
            "first": cell("2027-03-05T00:00:00Z"), "links": cell("41"), "iso": cell("us"), "lang": cell("English"),
            "genres": cell("science fiction film|action film|comedy-drama"),
        })
    }

    fn answer(rows: Vec<Value>) -> Vec<u8> {
        json!({ "results": { "bindings": rows } }).to_string().into_bytes()
    }

    #[test]
    fn a_row_becomes_a_movie_candidate() {
        let c = parse_answer(&answer(vec![row("603", "The Matrix 5")])).unwrap().candidates.remove(0);
        assert_eq!(c.anilist_id, MOVIE_ID_BASE + 603);
        assert_eq!((c.catalog, c.source, c.format), (Catalog::Movies, Source::Wikidata, Format::Movie));
        assert_eq!(c.listed_tmdb, Some(603));
        assert_eq!(c.start.key(), 20270305);
        assert_eq!(c.country.as_deref(), Some("US"));
        assert_eq!(c.popularity, 41);
        assert_eq!(c.genres, ["Science Fiction", "Action", "Comedy", "Drama"]);
        assert_eq!(c.site_url.as_deref(), Some("https://www.wikidata.org/entity/Q1"));
    }

    #[test]
    fn a_film_in_two_rows_is_one_candidate_and_bad_rows_are_counted() {
        let found = parse_answer(&answer(vec![row("603", "A"), row("603", "A"), row("x", "B"), row("9", "")])).unwrap();
        assert_eq!((found.candidates.len(), found.skipped), (1, 2));
        assert!(parse_answer(b"{}").is_err());
        assert!(parse_answer(b"<html>").is_err());
    }

    #[test]
    fn a_limit_is_waited_out_only_when_it_is_short() {
        assert_eq!(limited_wait(None), Some(Duration::from_secs(LIMITED_WAIT)));
        assert_eq!(limited_wait(Some(0)), Some(Duration::ZERO));
        assert_eq!(limited_wait(Some(LIMITED_WAIT_MAX)), Some(Duration::from_secs(LIMITED_WAIT_MAX)));
        assert_eq!(limited_wait(Some(LIMITED_WAIT_MAX + 1)), None);
    }

    #[test]
    fn the_query_holds_only_dates_it_made() {
        let q = query(20260999, 20270332);
        assert!(q.contains(r#""2026-09-01T00:00:00Z"^^xsd:dateTime"#));
        assert!(q.contains(r#""2027-03-01T00:00:00Z"^^xsd:dateTime"#));
        assert!(q.contains("wd:Q20650540"), "anime films stay out");
        assert!(q.contains(r#"hint:optimizer "None""#), "the order is what keeps it under the service's limit");
        assert!(q.find("wdt:P4947 ?id").unwrap() < q.find("wdt:P31/wdt:P279*").unwrap());
    }
}
