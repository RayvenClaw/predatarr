//! AniList GraphQL: the primary discovery source (spec §3.1, §4.1).
//!
//! The query documents are constants; only typed `variables` change.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::model::{
    self, AiringStatus, Candidate, Catalog, Format, MAX_GENRES, MAX_PREQUELS, MAX_STUDIOS, MAX_SYNONYMS, MAX_TAGS,
    PartialDate, Source, TITLE_MAX, TagRank,
};
use super::net::{self, Endpoints, PAGE_CAP, Pacer, REQUEST_TIMEOUT, SourceError};
use crate::arr::HttpClient;

pub const UPCOMING_QUERY: &str = "query Upcoming($page: Int!, $from: FuzzyDateInt!, $to: FuzzyDateInt!) {
  Page(page: $page, perPage: 50) {
    pageInfo { hasNextPage }
    media(type: ANIME, isAdult: false, status_in: [NOT_YET_RELEASED, RELEASING],
          startDate_greater: $from, startDate_lesser: $to,
          format_in: [TV, TV_SHORT, ONA, OVA, SPECIAL, MOVIE], sort: [START_DATE, ID]) {
      id idMal title { romaji english native } synonyms format status(version: 2)
      countryOfOrigin isAdult source(version: 3) genres tags { name rank isAdult }
      studios(isMain: true) { nodes { name } } startDate { year month day }
      season seasonYear episodes popularity coverImage { large } siteUrl
      relations { edges { relationType(version: 2) node { id type format } } }
    }
  }
}";

pub const RELATIONS_QUERY: &str = "query Relations($ids: [Int]) {
  Page(page: 1, perPage: 50) {
    media(id_in: $ids, type: ANIME) {
      id
      relations { edges { relationType(version: 2) node { id type format } } }
    }
  }
}";

/// More 429s than this in one run end the run early as `partial`.
const MAX_RATE_LIMITS: u32 = 3;

pub struct AniList<'a> {
    http: &'a HttpClient,
    endpoints: &'a Endpoints,
    pacer: Pacer,
    rate_limits: u32,
}

/// One run's fetch result.
#[derive(Debug, Default)]
pub struct WindowFetch {
    pub candidates: Vec<Candidate>,
    /// Records that failed validation.
    pub skipped: usize,
    /// Stopped at `max_pages` with more pages left.
    pub truncated: bool,
    /// Stopped early by rate limiting or errors after some pages.
    pub partial: bool,
    pub pages: u32,
}

impl<'a> AniList<'a> {
    pub fn new(http: &'a HttpClient, endpoints: &'a Endpoints, per_minute: u32) -> Self {
        Self { http, endpoints, pacer: Pacer::per_minute(per_minute, endpoints.pace), rate_limits: 0 }
    }

    /// POST one GraphQL request; waits out 429s (bounded), retries transient errors.
    async fn query(&mut self, query: &str, variables: Value) -> Result<Value, SourceError> {
        let body = json!({ "query": query, "variables": variables });
        loop {
            self.pacer.wait().await;
            let result = net::with_retries(self.endpoints.pace, || {
                net::send(
                    self.http,
                    Method::POST,
                    self.endpoints.anilist.clone(),
                    Some(&body),
                    None,
                    PAGE_CAP,
                    REQUEST_TIMEOUT,
                )
            })
            .await;
            match result {
                Err(SourceError::RateLimited(after)) => {
                    self.rate_limits += 1;
                    if self.rate_limits >= MAX_RATE_LIMITS {
                        return Err(SourceError::RateLimited(after));
                    }
                    let wait = after.unwrap_or(60).clamp(1, 300);
                    tracing::info!(wait_secs = wait, "AniList rate limit; waiting");
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                Err(e) => return Err(e),
                Ok(resp) => return parse_graphql(&resp.body),
            }
        }
    }

    /// Every candidate starting inside `(from, to)`, at most `max_pages` pages.
    pub async fn fetch_window(&mut self, from: i64, to: i64, max_pages: u32) -> Result<WindowFetch, SourceError> {
        let mut out = WindowFetch::default();
        for page in 1..=max_pages {
            let data = match self.query(UPCOMING_QUERY, json!({ "page": page, "from": from, "to": to })).await {
                Ok(d) => d,
                Err(e) if out.pages > 0 => {
                    tracing::warn!(page, error = %e, "AniList page failed; keeping the pages fetched so far");
                    out.partial = true;
                    return Ok(out);
                }
                Err(e) => return Err(e),
            };
            let page_data = &data["Page"];
            let media = page_data["media"].as_array().ok_or_else(|| SourceError::Invalid("no media list".into()))?;
            out.pages += 1;
            for raw in media {
                match normalize(raw) {
                    Ok(c) => out.candidates.push(c),
                    Err(reason) => {
                        tracing::debug!(reason, "skipping an AniList record");
                        out.skipped += 1;
                    }
                }
            }
            if page_data["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
                return Ok(out);
            }
        }
        out.truncated = true;
        Ok(out)
    }

    /// Direct anime prequels of up to 50 AniList ids.
    pub async fn fetch_prequels(&mut self, ids: &[i64]) -> Result<HashMap<i64, Vec<i64>>, SourceError> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(50) {
            let data = self.query(RELATIONS_QUERY, json!({ "ids": chunk })).await?;
            let media = data["Page"]["media"].as_array().ok_or_else(|| SourceError::Invalid("no media list".into()))?;
            for m in media {
                let Some(id) = m["id"].as_i64().and_then(|i| model::valid_id(i).ok()) else { continue };
                if chunk.contains(&id) {
                    out.insert(id, prequels(&m["relations"]));
                }
            }
        }
        Ok(out)
    }
}

/// `data` of a GraphQL response; a non-empty `errors` array fails even with HTTP 200.
fn parse_graphql(body: &[u8]) -> Result<Value, SourceError> {
    let v: Value = serde_json::from_slice(body).map_err(|e| SourceError::Invalid(e.to_string()))?;
    if v["errors"].as_array().is_some_and(|e| !e.is_empty()) {
        let first = v["errors"][0]["message"].as_str().unwrap_or("").chars().take(200).collect::<String>();
        return Err(SourceError::Invalid(format!("GraphQL error: {first}")));
    }
    match v.get("data") {
        Some(d) if d.is_object() => Ok(d.clone()),
        _ => Err(SourceError::Invalid("no data".into())),
    }
}

fn prequels(relations: &Value) -> Vec<i64> {
    let mut ids: Vec<i64> = relations["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["relationType"] == "PREQUEL" && e["node"]["type"] == "ANIME")
        .filter_map(|e| e["node"]["id"].as_i64())
        .filter_map(|i| model::valid_id(i).ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(MAX_PREQUELS);
    ids
}

#[derive(Deserialize)]
struct RawTag {
    name: String,
    #[serde(default)]
    rank: Option<i64>,
    #[serde(default, rename = "isAdult")]
    is_adult: Option<bool>,
}

/// One AniList `Media` → `Candidate` (spec §4.2).
pub fn normalize(raw: &Value) -> Result<Candidate, &'static str> {
    let anilist_id = model::valid_id(raw["id"].as_i64().ok_or("no id")?)?;
    let title = &raw["title"];
    let text = |v: &Value| model::clean_opt(v.as_str(), TITLE_MAX);
    let synonyms = raw["synonyms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| model::clean_text(s.as_str()?, TITLE_MAX).ok())
        .filter(|s| !s.is_empty())
        .take(MAX_SYNONYMS)
        .collect();
    let format: Format = serde_json::from_value(raw["format"].clone()).unwrap_or(Format::Other);
    let status: AiringStatus = serde_json::from_value(raw["status"].clone()).unwrap_or(AiringStatus::Other);
    let origin = raw["source"]
        .as_str()
        .filter(|s| s.len() <= 32 && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
        .map(str::to_owned);
    let genres =
        model::clean_names(raw["genres"].as_array().into_iter().flatten().filter_map(Value::as_str), MAX_GENRES);
    let tags = raw["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| serde_json::from_value::<RawTag>(t.clone()).ok())
        .filter_map(|t| {
            let name = model::clean_text(&t.name, model::NAME_MAX).ok().filter(|n| !n.is_empty())?;
            Some(TagRank { name, rank: t.rank.unwrap_or(0).clamp(0, 100) as u8, adult: t.is_adult.unwrap_or(false) })
        })
        .take(MAX_TAGS)
        .collect();
    let studios = model::clean_names(
        raw["studios"]["nodes"].as_array().into_iter().flatten().filter_map(|n| n["name"].as_str()),
        MAX_STUDIOS,
    );
    let sd = &raw["startDate"];
    let start = PartialDate::new(sd["year"].as_i64(), sd["month"].as_i64(), sd["day"].as_i64())?;
    let episodes = raw["episodes"].as_i64().filter(|e| (1..=100_000).contains(e)).map(|e| e as u32);
    let popularity = raw["popularity"].as_i64().unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
    Ok(Candidate {
        anilist_id,
        mal_id: model::opt_id(raw["idMal"].as_i64()),
        kitsu_id: None,
        source: Source::Anilist,
        title_romaji: text(&title["romaji"])?,
        title_english: text(&title["english"])?,
        title_native: text(&title["native"])?,
        synonyms,
        format,
        status,
        country: model::clean_country(raw["countryOfOrigin"].as_str()),
        is_adult: raw["isAdult"].as_bool().unwrap_or(false),
        origin,
        genres,
        tags,
        studios,
        start,
        episodes,
        popularity,
        cover_url: model::clean_url(raw["coverImage"]["large"].as_str()),
        site_url: model::clean_url(raw["siteUrl"].as_str()),
        prequels: prequels(&raw["relations"]),
        catalog: Catalog::Anime,
        language: None,
        listed_tvdb: None,
        listed_season: None,
        listed_tmdb: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frieren_s3() -> Value {
        json!({
            "id": 209939, "idMal": 63816,
            "title": { "romaji": "Sousou no Frieren 3rd Season", "english": null, "native": "葬送のフリーレン 第3期" },
            "synonyms": ["Frieren S3", ""], "format": "TV", "status": "NOT_YET_RELEASED",
            "countryOfOrigin": "JP", "isAdult": false, "source": "MANGA",
            "genres": ["Adventure", "Drama", "Fantasy"],
            "tags": [{ "name": "Elf", "rank": 90, "isAdult": false }, { "name": "Nudity", "rank": 10, "isAdult": true }],
            "studios": { "nodes": [{ "name": "Madhouse" }] },
            "startDate": { "year": 2027, "month": 10, "day": null },
            "season": "FALL", "seasonYear": 2027, "episodes": null, "popularity": 46763,
            "coverImage": { "large": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/bx209939.jpg" },
            "siteUrl": "https://anilist.co/anime/209939",
            "relations": { "edges": [
                { "relationType": "PREQUEL", "node": { "id": 182255, "type": "ANIME", "format": "TV" } },
                { "relationType": "SOURCE", "node": { "id": 118586, "type": "MANGA", "format": "MANGA" } },
                { "relationType": "PREQUEL", "node": { "id": 1, "type": "MANGA", "format": "MANGA" } },
                { "relationType": "SIDE_STORY", "node": { "id": 170068, "type": "ANIME", "format": "ONA" } }
            ] }
        })
    }

    #[test]
    fn normalizes_a_real_shaped_record() {
        let c = normalize(&frieren_s3()).unwrap();
        assert_eq!(c.anilist_id, 209939);
        assert_eq!(c.mal_id, Some(63816));
        assert_eq!(c.title(), "Sousou no Frieren 3rd Season");
        assert_eq!(c.synonyms, ["Frieren S3"]);
        assert_eq!((c.format, c.status), (Format::Tv, AiringStatus::NotYetReleased));
        assert_eq!(c.country.as_deref(), Some("JP"));
        assert_eq!(c.start.key(), 20271000);
        assert_eq!(c.prequels, [182255]);
        assert_eq!(c.tags.iter().filter(|t| t.adult).count(), 1);
        assert_eq!(c.studios, ["Madhouse"]);
        assert!(c.cover_url.unwrap().starts_with("https://s4.anilist.co/"));
    }

    #[test]
    fn rejects_bad_records_and_bounds_lists() {
        let mut r = frieren_s3();
        r["id"] = json!(0);
        assert!(normalize(&r).is_err());
        let mut r = frieren_s3();
        r["startDate"]["month"] = json!(13);
        assert!(normalize(&r).is_err());
        let mut r = frieren_s3();
        r["title"]["english"] = json!("x".repeat(513));
        assert!(normalize(&r).is_err());
        let mut r = frieren_s3();
        r["synonyms"] = json!((0..100).map(|i| format!("s{i}")).collect::<Vec<_>>());
        r["format"] = json!("BRAND_NEW");
        r["source"] = json!("<script>");
        r["coverImage"]["large"] = json!("http://insecure.example/a.jpg");
        let c = normalize(&r).unwrap();
        assert_eq!(c.synonyms.len(), MAX_SYNONYMS);
        assert_eq!(c.format, Format::Other);
        assert_eq!(c.origin, None);
        assert_eq!(c.cover_url, None);
    }

    #[test]
    fn graphql_errors_fail_even_with_data() {
        assert!(parse_graphql(br#"{"data":{"Page":{}},"errors":[{"message":"Too complex"}]}"#).is_err());
        assert!(parse_graphql(br#"{"data":null}"#).is_err());
        assert!(parse_graphql(b"<html>").is_err());
        assert!(parse_graphql(br#"{"data":{"Page":{}},"errors":[]}"#).is_ok());
    }
}
