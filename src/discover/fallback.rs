//! Fallback sources used only while AniList is down (spec §3.1, §4.1):
//! Kitsu (on by default) and Jikan (opt-in). Their records carry a Kitsu or
//! MAL id; the service resolves the AniList id through ARM or the id lists
//! and drops what it can't resolve. Status and dates are re-checked here,
//! because Kitsu's `filter[status]` was seen returning other statuses.

use reqwest::Method;
use serde_json::Value;

use super::model::{
    self, AiringStatus, Candidate, Catalog, Format, MAX_GENRES, MAX_STUDIOS, MAX_TAGS, PartialDate, Source, TITLE_MAX,
    TagRank,
};
use super::net::{self, Endpoints, PAGE_CAP, Pacer, REQUEST_TIMEOUT, SourceError, int};
use crate::arr::HttpClient;

/// A fallback record; `candidate.anilist_id` is 0 until resolved.
#[derive(Debug, Clone)]
pub struct Partial {
    pub candidate: Candidate,
}

#[derive(Debug, Default)]
pub struct FallbackFetch {
    pub items: Vec<Partial>,
    pub skipped: usize,
    pub truncated: bool,
    pub partial: bool,
}

fn in_window(start: &PartialDate, from: i64, to: i64) -> bool {
    let k = start.key();
    k > from && k < to
}

fn blank(source: Source, start: PartialDate) -> Candidate {
    Candidate {
        anilist_id: 0,
        mal_id: None,
        kitsu_id: None,
        source,
        title_romaji: None,
        title_english: None,
        title_native: None,
        synonyms: vec![],
        format: Format::Other,
        status: AiringStatus::NotYetReleased,
        country: None,
        is_adult: false,
        origin: None,
        genres: vec![],
        tags: vec![],
        studios: vec![],
        start,
        episodes: None,
        popularity: 0,
        cover_url: None,
        site_url: None,
        prequels: vec![],
        catalog: Catalog::Anime,
        language: None,
        listed_tvdb: None,
        listed_season: None,
        listed_tmdb: None,
    }
}

/// One Kitsu `anime` resource.
pub fn kitsu_item(raw: &Value, from: i64, to: i64) -> Result<Option<Partial>, &'static str> {
    let id = model::valid_id(int(raw.get("id")).ok_or("no id")?)?;
    let a = &raw["attributes"];
    let status = match a["status"].as_str() {
        Some("upcoming" | "unreleased") => AiringStatus::NotYetReleased,
        Some("current") => AiringStatus::Releasing,
        _ => return Ok(None),
    };
    let start = PartialDate::parse_iso(a["startDate"].as_str().unwrap_or(""))?;
    if !in_window(&start, from, to) {
        return Ok(None);
    }
    let mut c = blank(Source::Kitsu, start);
    c.kitsu_id = Some(id);
    c.status = status;
    c.title_english = model::clean_opt(a["titles"]["en"].as_str(), TITLE_MAX)?;
    c.title_romaji = model::clean_opt(a["titles"]["en_jp"].as_str().or(a["canonicalTitle"].as_str()), TITLE_MAX)?;
    c.title_native = model::clean_opt(a["titles"]["ja_jp"].as_str(), TITLE_MAX)?;
    c.format = match a["subtype"].as_str().unwrap_or("") {
        "TV" => Format::Tv,
        "ONA" => Format::Ona,
        "OVA" => Format::Ova,
        "special" => Format::Special,
        "movie" => Format::Movie,
        "music" => Format::Music,
        _ => Format::Other,
    };
    c.is_adult = a["nsfw"].as_bool().unwrap_or(false) || a["ageRating"].as_str() == Some("R18");
    c.episodes = a["episodeCount"].as_i64().filter(|e| (1..=100_000).contains(e)).map(|e| e as u32);
    c.popularity = a["userCount"].as_i64().unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
    c.cover_url = model::clean_url(a["posterImage"]["small"].as_str());
    c.site_url = a["slug"]
        .as_str()
        .filter(|s| s.len() <= 200 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .map(|s| format!("https://kitsu.app/anime/{s}"));
    Ok(Some(Partial { candidate: c }))
}

/// One Jikan (MAL) anime record.
pub fn jikan_item(raw: &Value, from: i64, to: i64) -> Result<Option<Partial>, &'static str> {
    let mal_id = model::valid_id(raw["mal_id"].as_i64().ok_or("no id")?)?;
    let status = match raw["status"].as_str() {
        Some("Not yet aired") => AiringStatus::NotYetReleased,
        Some("Currently Airing") => AiringStatus::Releasing,
        _ => return Ok(None),
    };
    let p = &raw["aired"]["prop"]["from"];
    let start = PartialDate::new(p["year"].as_i64(), p["month"].as_i64(), p["day"].as_i64())?;
    if !in_window(&start, from, to) {
        return Ok(None);
    }
    let mut c = blank(Source::Jikan, start);
    c.mal_id = Some(mal_id);
    c.status = status;
    c.title_romaji = model::clean_opt(raw["title"].as_str(), TITLE_MAX)?;
    c.title_english = model::clean_opt(raw["title_english"].as_str(), TITLE_MAX)?;
    c.title_native = model::clean_opt(raw["title_japanese"].as_str(), TITLE_MAX)?;
    c.format = match raw["type"].as_str().unwrap_or("") {
        "TV" => Format::Tv,
        "ONA" => Format::Ona,
        "OVA" => Format::Ova,
        "Special" | "TV Special" => Format::Special,
        "Movie" => Format::Movie,
        "Music" => Format::Music,
        _ => Format::Other,
    };
    let names = |key: &str| -> Vec<String> {
        model::clean_names(raw[key].as_array().into_iter().flatten().filter_map(|g| g["name"].as_str()), MAX_GENRES)
    };
    let explicit = names("explicit_genres");
    c.is_adult = raw["rating"].as_str().is_some_and(|r| r.starts_with("Rx")) || !explicit.is_empty();
    c.genres = names("genres");
    c.tags = names("themes").into_iter().take(MAX_TAGS).map(|name| TagRank { name, rank: 100, adult: false }).collect();
    c.studios = names("studios").into_iter().take(MAX_STUDIOS).collect();
    c.origin = raw["source"]
        .as_str()
        .filter(|s| s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' '))
        .map(|s| s.to_ascii_uppercase().replace(' ', "_"));
    c.episodes = raw["episodes"].as_i64().filter(|e| (1..=100_000).contains(e)).map(|e| e as u32);
    c.popularity = raw["members"].as_i64().unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
    c.cover_url = model::clean_url(raw["images"]["jpg"]["image_url"].as_str());
    c.site_url = Some(format!("https://myanimelist.net/anime/{mal_id}"));
    Ok(Some(Partial { candidate: c }))
}

async fn get_page(
    http: &HttpClient,
    url: reqwest::Url,
    pace: bool,
    accept: &'static str,
) -> Result<Value, SourceError> {
    let resp = net::with_retries(pace, || {
        net::send_accepting(accept, http, Method::GET, url.clone(), None, None, PAGE_CAP, REQUEST_TIMEOUT)
    })
    .await?;
    serde_json::from_slice(&resp.body).map_err(|e| SourceError::Invalid(e.to_string()))
}

/// Kitsu upcoming + current anime, 20 per page.
pub async fn kitsu(
    http: &HttpClient,
    e: &Endpoints,
    from: i64,
    to: i64,
    max_pages: u32,
) -> Result<FallbackFetch, SourceError> {
    let pacer = Pacer::per_minute(60, e.pace);
    let mut out = FallbackFetch::default();
    let mut seen = std::collections::HashSet::new();
    for status in ["upcoming", "current"] {
        for page in 0..max_pages {
            let mut url = e.kitsu.clone();
            url.query_pairs_mut()
                .append_pair("filter[status]", status)
                .append_pair("page[limit]", "20")
                .append_pair("page[offset]", &(page * 20).to_string())
                .append_pair("sort", "startDate");
            pacer.wait().await;
            let v = match get_page(http, url, e.pace, "application/vnd.api+json").await {
                Ok(v) => v,
                Err(err) if !out.items.is_empty() => {
                    tracing::warn!(error = %err, "Kitsu page failed; keeping the pages fetched so far");
                    out.partial = true;
                    return Ok(out);
                }
                Err(err) => return Err(err),
            };
            let data = v["data"].as_array().ok_or_else(|| SourceError::Invalid("no data array".into()))?;
            for raw in data {
                match kitsu_item(raw, from, to) {
                    // The same show can come back under both status filters.
                    Ok(Some(p)) if seen.insert(p.candidate.kitsu_id) => out.items.push(p),
                    Ok(Some(_)) => {}
                    Ok(None) => {}
                    Err(_) => out.skipped += 1,
                }
            }
            if data.len() < 20 || v["links"]["next"].as_str().is_none() {
                break;
            }
            if page + 1 == max_pages {
                out.truncated = true;
            }
        }
    }
    Ok(out)
}

/// Jikan `seasons/upcoming`, 25 per page; 1 request/s (limit: 3/s, 60/min).
pub async fn jikan(
    http: &HttpClient,
    e: &Endpoints,
    from: i64,
    to: i64,
    max_pages: u32,
) -> Result<FallbackFetch, SourceError> {
    let pacer = Pacer::per_minute(50, e.pace);
    let mut out = FallbackFetch::default();
    for page in 1..=max_pages {
        let mut url = e.jikan.clone();
        url.query_pairs_mut().append_pair("page", &page.to_string());
        pacer.wait().await;
        let v = match get_page(http, url, e.pace, "application/json").await {
            Ok(v) => v,
            Err(err) if !out.items.is_empty() => {
                tracing::warn!(error = %err, "Jikan page failed; keeping the pages fetched so far");
                out.partial = true;
                return Ok(out);
            }
            Err(err) => return Err(err),
        };
        let data = v["data"].as_array().ok_or_else(|| SourceError::Invalid("no data array".into()))?;
        for raw in data {
            match jikan_item(raw, from, to) {
                Ok(Some(p)) => out.items.push(p),
                Ok(None) => {}
                Err(_) => out.skipped += 1,
            }
        }
        if v["pagination"]["has_next_page"].as_bool() != Some(true) {
            return Ok(out);
        }
    }
    out.truncated = true;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FROM: i64 = 20261000 - 1;
    const TO: i64 = 20270332;

    #[test]
    fn kitsu_records() {
        let raw = json!({ "id": "49217", "type": "anime", "attributes": {
            "canonicalTitle": "Tokidoki Bosotto Russiago de Dereru Tonari no Alya-san Season 2",
            "titles": { "en": "Alya Sometimes Hides Her Feelings in Russian Season 2", "en_jp": "Roshidere 2", "ja_jp": "ロシデレ2" },
            "startDate": "2026-12-31", "subtype": "TV", "status": "upcoming", "ageRating": "PG",
            "nsfw": false, "episodeCount": null, "userCount": 4100,
            "posterImage": { "small": "https://media.kitsu.app/anime/49217/poster_image/small.jpg" }, "slug": "roshidere-2" } });
        let c = kitsu_item(&raw, FROM, TO).unwrap().unwrap().candidate;
        assert_eq!((c.kitsu_id, c.format, c.source, c.start.key()), (Some(49217), Format::Tv, Source::Kitsu, 20261231));
        assert_eq!(c.title(), "Alya Sometimes Hides Her Feelings in Russian Season 2");
        assert_eq!(c.site_url.as_deref(), Some("https://kitsu.app/anime/roshidere-2"));

        // The probe saw `filter[status]=upcoming` return a `current` row
        // that started before the window: dropped here.
        let mut stale = raw.clone();
        stale["attributes"]["status"] = json!("current");
        stale["attributes"]["startDate"] = json!("2026-07-01");
        assert!(kitsu_item(&stale, FROM, TO).unwrap().is_none());
        let mut finished = raw.clone();
        finished["attributes"]["status"] = json!("finished");
        assert!(kitsu_item(&finished, FROM, TO).unwrap().is_none());
        let mut adult = raw.clone();
        adult["attributes"]["ageRating"] = json!("R18");
        assert!(kitsu_item(&adult, FROM, TO).unwrap().unwrap().candidate.is_adult);
        let mut bad = raw;
        bad["id"] = json!("-1");
        assert!(kitsu_item(&bad, FROM, TO).is_err());
    }

    #[test]
    fn jikan_records() {
        let raw = json!({ "mal_id": 63816, "title": "Sousou no Frieren 3rd Season", "title_english": null,
            "title_japanese": "葬送のフリーレン 第3期", "type": "TV", "status": "Not yet aired",
            "aired": { "from": "2027-01-01T00:00:00+00:00", "prop": { "from": { "day": null, "month": 1, "year": 2027 } } },
            "episodes": null, "members": 120000, "rating": "PG-13 - Teens 13 or older", "source": "Manga",
            "genres": [{ "name": "Adventure" }], "explicit_genres": [], "themes": [{ "name": "Elf" }],
            "studios": [{ "name": "Madhouse" }], "images": { "jpg": { "image_url": "https://cdn.myanimelist.net/images/anime/1/1.jpg" } } });
        let c = jikan_item(&raw, FROM, TO).unwrap().unwrap().candidate;
        assert_eq!(
            (c.mal_id, c.format, c.start.key(), c.origin.as_deref()),
            (Some(63816), Format::Tv, 20270100, Some("MANGA"))
        );
        assert_eq!(c.tags[0].name, "Elf");
        let mut rx = raw.clone();
        rx["rating"] = json!("Rx - Hentai");
        assert!(jikan_item(&rx, FROM, TO).unwrap().unwrap().candidate.is_adult);
        let mut late = raw;
        late["aired"]["prop"]["from"] = json!({ "day": null, "month": 7, "year": 2027 });
        assert!(jikan_item(&late, FROM, TO).unwrap().is_none());
    }
}
