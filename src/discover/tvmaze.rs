//! Upcoming series from TVmaze (docs/specs/discovery-catalogs.md §3): its full schedule, cut down to
//! season premieres. Free, keyless, and it carries the TVDB id Sonarr adds by. Anime is left to
//! AniList: one title must not be two candidates.

use std::collections::HashMap;

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

use super::model::{
    AiringStatus, Candidate, Catalog, Format, MAX_GENRES, PartialDate, SERIES_ID_BASE, Source, TITLE_MAX, clean_names,
    clean_opt, clean_url, opt_id,
};
use super::net::{self, Endpoints, LIST_CAP, LIST_TIMEOUT, SourceError};
use crate::arr::HttpClient;

/// Seasons a show id leaves room for in a candidate id. Yearly shows number theirs by the year.
const SEASONS: i64 = 10_000;

/// A field of the wrong type drops that field, not the whole schedule.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).ok())
}

#[derive(Deserialize)]
struct Episode {
    #[serde(default, deserialize_with = "lenient")]
    season: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    number: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    airdate: Option<String>,
    #[serde(default, rename = "_embedded", deserialize_with = "lenient")]
    embedded: Option<Embedded>,
}

#[derive(Deserialize)]
struct Embedded {
    show: Show,
}

#[derive(Deserialize)]
struct Show {
    id: i64,
    name: String,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    weight: Option<u32>,
    #[serde(default)]
    network: Option<Outlet>,
    #[serde(default, rename = "webChannel")]
    web_channel: Option<Outlet>,
    #[serde(default)]
    externals: Externals,
    #[serde(default)]
    image: Option<Image>,
}

#[derive(Deserialize)]
struct Outlet {
    #[serde(default)]
    country: Option<Country>,
}

#[derive(Deserialize)]
struct Country {
    #[serde(default)]
    code: Option<String>,
}

#[derive(Default, Deserialize)]
struct Externals {
    #[serde(default)]
    thetvdb: Option<i64>,
}

#[derive(Deserialize)]
struct Image {
    #[serde(default)]
    medium: Option<String>,
}

fn is_anime(show: &Show) -> bool {
    let genre = |g: &str| show.genres.iter().any(|x| x.eq_ignore_ascii_case(g));
    genre("Anime")
        || (show.kind.as_deref() == Some("Animation")
            && show.language.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("Japanese")))
}

/// The id of a season's candidate: anime keeps AniList's ids, far below this.
pub fn candidate_id(show: i64, season: i64) -> Option<i64> {
    let id = opt_id(Some(show))?;
    (1..SEASONS).contains(&season).then(|| SERIES_ID_BASE + id * SEASONS + season)
}

fn candidate(show: Show, season: i64, airdate: &str) -> Result<Candidate, &'static str> {
    let id = candidate_id(show.id, season).ok_or("show id out of range")?;
    let start = PartialDate::parse_iso(airdate)?;
    let name = clean_opt(Some(&show.name), TITLE_MAX)?.ok_or("no title")?;
    let country = [show.network.as_ref(), show.web_channel.as_ref()]
        .into_iter()
        .flatten()
        .find_map(|o| o.country.as_ref()?.code.as_deref())
        .filter(|c| c.len() == 2 && c.is_ascii())
        .map(str::to_ascii_uppercase);
    Ok(Candidate {
        anilist_id: id,
        mal_id: None,
        kitsu_id: None,
        source: Source::Tvmaze,
        catalog: Catalog::Series,
        title_romaji: None,
        title_english: Some(if season > 1 { format!("{name} (Season {season})") } else { name }),
        title_native: None,
        synonyms: vec![],
        format: Format::Tv,
        status: AiringStatus::NotYetReleased,
        country,
        language: clean_opt(show.language.as_deref(), 64)?,
        is_adult: show.genres.iter().any(|g| g.eq_ignore_ascii_case("Adult")),
        origin: clean_opt(show.kind.as_deref(), 64)?,
        genres: clean_names(show.genres.iter().map(String::as_str), MAX_GENRES),
        tags: vec![],
        studios: vec![],
        start,
        episodes: None,
        popularity: show.weight.unwrap_or(0).min(100),
        cover_url: clean_url(show.image.and_then(|i| i.medium).as_deref()),
        site_url: clean_url(show.url.as_deref()),
        prequels: vec![],
        listed_tvdb: opt_id(show.externals.thetvdb),
        listed_season: Some(season),
        listed_tmdb: None,
    })
}

/// What a schedule held between `from` and `to` (`YYYYMMDD`, exclusive): one candidate per season
/// that starts, the rest dropped. `skipped` counts records that could not be used.
pub fn parse_schedule(body: &[u8], from: i64, to: i64) -> Result<Listed, SourceError> {
    let episodes: Vec<Episode> =
        serde_json::from_slice(body).map_err(|_| SourceError::Invalid("not a schedule".into()))?;
    let mut seasons: HashMap<(i64, i64), Candidate> = HashMap::new();
    let mut skipped = 0;
    for episode in episodes {
        if episode.number != Some(1) {
            continue;
        }
        let (Some(season), Some(airdate), Some(embedded)) = (episode.season, episode.airdate, episode.embedded) else {
            continue;
        };
        if is_anime(&embedded.show) {
            continue;
        }
        let show = embedded.show.id;
        match candidate(embedded.show, season, &airdate) {
            Ok(c) if (from + 1..to).contains(&c.start.key()) => {
                let earlier = seasons.get(&(show, season)).is_some_and(|known| known.start.key() <= c.start.key());
                if !earlier {
                    seasons.insert((show, season), c);
                }
            }
            Ok(_) => {}
            Err(_) => skipped += 1,
        }
    }
    let mut candidates: Vec<Candidate> = seasons.into_values().collect();
    candidates.sort_by_key(|c| (c.start.key(), c.anilist_id));
    Ok(Listed { candidates, skipped })
}

pub struct Listed {
    pub candidates: Vec<Candidate>,
    pub skipped: usize,
}

pub async fn fetch(http: &HttpClient, e: &Endpoints, from: i64, to: i64) -> Result<Listed, SourceError> {
    let url = e.tvmaze.clone();
    let body = net::with_retries(e.pace, || async {
        Ok(net::send(http, Method::GET, url.clone(), None, None, LIST_CAP, LIST_TIMEOUT).await?.body)
    })
    .await?;
    tokio::task::spawn_blocking(move || parse_schedule(&body, from, to))
        .await
        .map_err(|_| SourceError::Invalid("parsing stopped".into()))?
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn episode(id: i64, season: i64, number: i64, date: &str, patch: Value) -> Value {
        let mut show = json!({
            "id": id, "name": "Harbour", "type": "Scripted", "language": "English", "genres": ["Drama", "Crime"],
            "url": "https://www.tvmaze.com/shows/1/harbour", "weight": 91,
            "network": { "country": { "code": "gb" } }, "externals": { "thetvdb": 77 },
            "image": { "medium": "https://static.tvmaze.com/uploads/1.jpg" },
        });
        for (k, v) in patch.as_object().unwrap() {
            show[k] = v.clone();
        }
        json!({ "season": season, "number": number, "airdate": date, "_embedded": { "show": show } })
    }

    fn parse(list: Value) -> Listed {
        parse_schedule(list.to_string().as_bytes(), 20261100, 20270401).unwrap()
    }

    #[test]
    fn a_season_premiere_becomes_a_candidate() {
        let c = parse(json!([episode(5, 2, 1, "2026-12-03", json!({}))])).candidates.remove(0);
        assert_eq!(c.anilist_id, SERIES_ID_BASE + 50_002);
        assert_eq!((c.catalog, c.source, c.format), (Catalog::Series, Source::Tvmaze, Format::Tv));
        assert_eq!((c.listed_tvdb, c.listed_season), (Some(77), Some(2)));
        assert_eq!(c.title(), "Harbour (Season 2)");
        assert_eq!(c.country.as_deref(), Some("GB"));
        assert_eq!(c.language.as_deref(), Some("English"));
        assert_eq!(c.origin.as_deref(), Some("Scripted"));
        assert_eq!(c.popularity, 91);
        assert!(c.is_sequel(), "a later season follows the first");
    }

    #[test]
    fn only_season_starts_inside_the_window_count() {
        let found = parse(json!([
            episode(1, 1, 1, "2026-12-03", json!({})),
            episode(1, 1, 2, "2026-12-10", json!({})),
            episode(2, 1, 1, "2026-10-01", json!({})),
            episode(3, 1, 1, "2027-05-01", json!({})),
        ]));
        assert_eq!(found.candidates.len(), 1);
    }

    #[test]
    fn a_season_shown_twice_starts_at_its_first_date() {
        let found =
            parse(json!([episode(1, 1, 1, "2027-01-03", json!({})), episode(1, 1, 1, "2026-12-03", json!({})),]));
        assert_eq!(found.candidates[0].start.key(), 20261203);
    }

    #[test]
    fn anime_stays_with_anilist_and_adult_is_marked() {
        let found = parse(json!([
            episode(1, 1, 1, "2026-12-03", json!({ "genres": ["Anime", "Action"] })),
            episode(2, 1, 1, "2026-12-03", json!({ "type": "Animation", "language": "Japanese" })),
            episode(3, 1, 1, "2026-12-03", json!({ "type": "Animation" })),
            episode(4, 1, 1, "2026-12-03", json!({ "genres": ["Adult"] })),
        ]));
        assert_eq!(found.candidates.len(), 2);
        assert!(!found.candidates[0].is_adult);
        assert!(found.candidates[1].is_adult);
    }

    #[test]
    fn bad_records_are_dropped_not_fatal() {
        let found = parse(json!([
            { "season": "x", "number": 1, "airdate": "2026-12-03" },
            { "season": 1, "number": 1, "airdate": "2026-12-03", "_embedded": { "show": { "id": "x" } } },
            episode(1, 1, 1, "not a date", json!({})),
            episode(2, 1, 1, "2026-12-03", json!({ "image": null, "externals": {}, "network": null })),
        ]));
        assert_eq!((found.candidates.len(), found.skipped), (1, 0));
        assert_eq!(found.candidates[0].listed_tvdb, None, "waits for a mapping");
        assert!(parse_schedule(b"{}", 0, 1).is_err());
        assert_eq!(candidate_id(5, 0), None);
        assert_eq!(candidate_id(-5, 1), None);
        assert!(candidate_id(5, 2026).is_some(), "a season named after its year");
    }
}
