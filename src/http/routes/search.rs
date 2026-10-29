//! `/search`: a manual search of every enabled indexer at once, for the signed-in user. Nothing is
//! sent to Radarr or Sonarr; no instance link, tag or category restriction applies. The searches go
//! through the proxy's cache and per-indexer budgets like any other, and land in the request log as
//! source `manual`. A release file is fetched through `/search/download/…`, never by the browser
//! from the indexer, so the indexer's key stays inside predatarr.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::torznab::{file_ext, grab, served};
use super::valid_id;
use crate::db::indexers::{self as db, IndexerRow, RequestAdd};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::params::Query;
use crate::indexers::xml::{Caps, Release};
use crate::indexers::{combine, stats};

const MAX_Q: usize = 256;
const MAX_CATEGORIES: usize = 32;
const MAX_INDEXERS: usize = 200;
/// An indexer that has not answered by then is reported as timed out, so the whole search stays
/// inside the API's 30 s request limit.
const INDEXER_DEADLINE: Duration = Duration::from_secs(25);
/// Longest file name a download gets (the release title, cleaned).
const FILE_NAME_MAX: usize = 150;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    /// Plain text search.
    #[default]
    Search,
    /// Movie search (`t=movie`); an indexer without it gets a plain text search.
    Movie,
    /// TV search (`t=tvsearch`) with optional season and episode; an indexer without it gets a
    /// plain text search.
    Tv,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchIn {
    /// The text to search for, 1–256 characters.
    pub q: String,
    #[serde(default)]
    pub kind: SearchKind,
    /// Newznab category ids (at most 32); empty = every category.
    #[serde(default)]
    pub categories: Vec<u32>,
    /// The indexers to ask (at most 200); empty = every enabled indexer.
    #[serde(default)]
    pub indexers: Vec<i64>,
    /// TV search only: 0–9999.
    pub season: Option<u32>,
    /// TV search only, with a season: 0–9999.
    pub ep: Option<u32>,
}

#[derive(Serialize, ToSchema)]
pub struct SearchOut {
    /// Every indexer's releases, newest first.
    pub releases: Vec<SearchRelease>,
    /// How each indexer asked fared, in indexer name order.
    pub indexers: Vec<SearchIndexer>,
}

#[derive(Serialize, ToSchema)]
pub struct SearchIndexer {
    pub id: i64,
    pub name: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    /// `hit`, `miss`, `coalesced` or `stale` when it answered; `null` when it failed.
    pub origin: Option<String>,
    /// Why it gave nothing: `not_supported` (it cannot search this way), `timeout`, or the request
    /// log's error code (`indexer_rate_limited`, `indexer_backing_off`, `indexer_disabled`, …).
    pub error: Option<String>,
    pub releases: usize,
    pub ms: i64,
}

#[derive(Serialize, ToSchema)]
pub struct SearchRelease {
    pub indexer_id: i64,
    pub title: String,
    pub size: u64,
    /// Unix seconds; `null` when the indexer gave no usable date.
    pub published: Option<i64>,
    pub categories: Vec<u32>,
    /// Torrents: seeders and peers (seeders included), when the indexer says.
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    /// How often the release was downloaded, when the indexer says.
    pub grabs: Option<i64>,
    /// The indexer's page for the release (http or https).
    pub info_url: Option<String>,
    /// `magnet:?…` when the indexer gives one.
    pub magnet_url: Option<String>,
    /// Path of `/api/v1/search/download/{indexer}/{token}` for the release file, valid 24 h;
    /// `null` when no link could be made.
    pub download: Option<String>,
}

fn attr<'a>(r: &'a Release, name: &str) -> Option<&'a str> {
    r.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn count(r: &Release, name: &str) -> Option<i64> {
    attr(r, name).and_then(|v| v.parse::<i64>().ok()).filter(|n| *n >= 0)
}

/// The validated search as a Newznab query.
fn to_query(req: &SearchIn) -> Result<Query, ApiError> {
    let q = req.q.split_whitespace().collect::<Vec<_>>().join(" ");
    if q.is_empty() || q.chars().count() > MAX_Q || q.chars().any(char::is_control) {
        return Err(ApiError::invalid("Search for 1–256 characters of text."));
    }
    if req.categories.len() > MAX_CATEGORIES || req.categories.iter().any(|c| !(1..=999_999).contains(c)) {
        return Err(ApiError::invalid("Pick at most 32 categories (Newznab category ids)."));
    }
    let tv = req.kind == SearchKind::Tv;
    if (!tv && (req.season.is_some() || req.ep.is_some())) || (req.ep.is_some() && req.season.is_none()) {
        return Err(ApiError::invalid("A season (and an episode with it) needs a TV search."));
    }
    if req.season.is_some_and(|s| s > 9999) || req.ep.is_some_and(|e| e > 9999) {
        return Err(ApiError::invalid("Season and episode must be 0–9999."));
    }
    let t = match req.kind {
        SearchKind::Search => "search",
        SearchKind::Movie => "movie",
        SearchKind::Tv => "tvsearch",
    };
    let mut pairs = vec![
        ("t".to_owned(), t.to_owned()),
        ("q".to_owned(), q),
        ("extended".to_owned(), "1".to_owned()),
        ("offset".to_owned(), "0".to_owned()),
        ("limit".to_owned(), "100".to_owned()),
    ];
    if !req.categories.is_empty() {
        let cats: Vec<String> = req.categories.iter().map(u32::to_string).collect();
        pairs.push(("cat".to_owned(), cats.join(",")));
    }
    if let Some(s) = req.season {
        pairs.push(("season".to_owned(), s.to_string()));
    }
    if let Some(e) = req.ep {
        pairs.push(("ep".to_owned(), e.to_string()));
    }
    Query::parse(&pairs).map_err(|_| ApiError::INVALID_REQUEST)
}

/// The indexers to ask: the ones named (enabled or not: the proxy refuses a disabled one itself),
/// else every enabled one.
async fn chosen(st: &AppState, ids: &[i64]) -> Result<Vec<IndexerRow>, ApiError> {
    if ids.len() > MAX_INDEXERS {
        return Err(ApiError::invalid("Pick at most 200 indexers."));
    }
    let all = db::list(&st.db).await?;
    if ids.is_empty() {
        return Ok(all.into_iter().filter(|ix| ix.enabled).collect());
    }
    let wanted: HashSet<i64> = ids.iter().copied().collect();
    let found: Vec<IndexerRow> = all.into_iter().filter(|ix| wanted.contains(&ix.id)).collect();
    if found.len() != wanted.len() {
        return Err(ApiError::invalid("One of the indexers does not exist."));
    }
    Ok(found)
}

/// Search every chosen indexer at once. Each answer comes through the proxy's cache and the
/// indexer's budgets; an indexer that fails or cannot search this way is reported, not fatal.
#[utoipa::path(
    post, path = "/api/v1/search", tag = "indexers", request_body = SearchIn,
    responses((status = 200, body = SearchOut), (status = 400, body = ErrorBody)),
)]
pub async fn manual_search(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<SearchIn>,
) -> Result<Json<SearchOut>, ApiError> {
    let query = to_query(&req)?;
    let indexers = chosen(&st, &req.indexers).await?;
    let (st_ref, query_ref) = (&st, &query);
    let asked = indexers.iter().map(|ix| async move {
        let (st, query) = (st_ref, query_ref);
        let started = Instant::now();
        let caps = ix
            .caps_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<Caps>(j).ok())
            .map(|c| combine::effective(c, ix.ignores_ids));
        let result = match combine::fit(query, caps.as_ref(), None) {
            None => Err("not_supported"),
            Some(fitted) => match tokio::time::timeout(INDEXER_DEADLINE, st.indexers.search(ix, &fitted)).await {
                Ok(Ok(answer)) => Ok((fitted, answer)),
                Ok(Err(e)) => Err(e.code()),
                Err(_) => Err("timeout"),
            },
        };
        (ix, started.elapsed(), result)
    });
    let answers = futures_util::future::join_all(asked).await;

    let mut releases = Vec::new();
    let mut out = Vec::with_capacity(answers.len());
    for (ix, elapsed, result) in answers {
        let ms = stats::millis(elapsed);
        let mut log = RequestAdd {
            at: crate::now(),
            instance_id: None,
            indexer_id: ix.id,
            kind: query.kind().as_str(),
            source: "manual",
            query: Some(query.canonical()),
            title: None,
            origin: "error",
            error: None,
            ms,
            releases: 0,
            filtered: 0,
            extras: 0,
        };
        let row = match result {
            Ok((fitted, (page, origin))) => {
                log.query = Some(fitted.canonical());
                log.origin = origin.as_str();
                log.releases = i64::try_from(page.releases.len()).unwrap_or(i64::MAX);
                let n = page.releases.len();
                releases.extend(page.releases.into_iter().map(|r| to_release(&st, ix.id, r)));
                SearchIndexer {
                    id: ix.id,
                    name: ix.name.clone(),
                    protocol: ix.protocol.clone(),
                    origin: Some(origin.as_str().to_owned()),
                    error: None,
                    releases: n,
                    ms,
                }
            }
            Err(code) => {
                log.error = Some(code);
                SearchIndexer {
                    id: ix.id,
                    name: ix.name.clone(),
                    protocol: ix.protocol.clone(),
                    origin: None,
                    error: Some(code.to_owned()),
                    releases: 0,
                    ms,
                }
            }
        };
        // "not supported" asked nothing: it stays out of the request log.
        if log.error != Some("not_supported") {
            st.indexers.log_request(log);
        }
        out.push(row);
    }
    releases.sort_by_key(|r| std::cmp::Reverse(r.published));
    Ok(Json(SearchOut { releases, indexers: out }))
}

fn to_release(st: &AppState, indexer_id: i64, r: Release) -> SearchRelease {
    let published = Some(combine::published(&r)).filter(|t| *t > 0);
    let download = st
        .indexers
        .mint_manual_link(indexer_id, &r.link, &r.title)
        .map(|token| format!("/api/v1/search/download/{indexer_id}/{token}"));
    SearchRelease {
        indexer_id,
        seeders: count(&r, "seeders"),
        peers: count(&r, "peers"),
        grabs: count(&r, "grabs"),
        magnet_url: attr(&r, "magneturl").map(str::to_owned),
        info_url: r.comments.clone(),
        published,
        categories: r.categories,
        size: r.size,
        title: r.title,
        download,
    }
}

/// The release title as a file name: ASCII letters, digits, `.`, `-` and `_`, other runs as `_`.
fn file_name(title: Option<&str>, ext: &str) -> String {
    let mut name = String::new();
    for c in title.unwrap_or("").chars() {
        if name.len() >= FILE_NAME_MAX {
            break;
        }
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
            name.push(c);
        } else if !name.ends_with('_') {
            name.push('_');
        }
    }
    let name = name.trim_matches(|c| c == '_' || c == '.');
    if name.is_empty() { format!("release.{ext}") } else { format!("{name}.{ext}") }
}

/// The release file behind a link from `/search`, as an attachment. Counts against the indexer's
/// grab budget like a grab by the *arr.
#[utoipa::path(
    get, path = "/api/v1/search/download/{indexer}/{token}", tag = "indexers",
    params(("indexer" = i64, Path), ("token" = String, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", description = "The .torrent or .nzb file"),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn manual_download(
    State(st): State<AppState>,
    _: Principal,
    Path((indexer_id, token)): Path<(i64, String)>,
) -> Result<Response, ApiError> {
    let indexer_id = valid_id(indexer_id)?;
    let (url, title) = st.indexers.open_manual_link(indexer_id, &token).ok_or(ApiError::NOT_FOUND)?;
    let ix = db::get(&st.db, indexer_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let started = Instant::now();
    let fetched = grab(&st, &ix, &url).await;
    st.indexers.log_request(RequestAdd {
        at: crate::now(),
        instance_id: None,
        indexer_id,
        kind: "grab",
        source: "manual",
        query: None,
        title: title.clone(),
        origin: fetched.as_ref().map_or("error", |f| f.origin),
        error: fetched.as_ref().err().copied(),
        ms: stats::millis(started.elapsed()),
        releases: 0,
        filtered: 0,
        extras: 0,
    });
    match fetched {
        Ok(file) => Ok(served(file.body, &file.content_type, &file_name(title.as_deref(), file_ext(&ix)))),
        Err("grab_limit_reached") => Err(ApiError::invalid("The indexer's download limit for today is spent.")),
        Err(_) => Err(ApiError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "indexer_failed",
            "The indexer did not hand out the release file.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_keep_only_safe_characters() {
        assert_eq!(file_name(Some("Some Movie (2020) 1080p/GRP"), "torrent"), "Some_Movie_2020_1080p_GRP.torrent");
        assert_eq!(file_name(Some("..\\..\\etc\"passwd"), "nzb"), "etc_passwd.nzb");
        assert_eq!(file_name(None, "nzb"), "release.nzb");
        assert_eq!(file_name(Some("ÄÖÜ"), "nzb"), "release.nzb");
        assert!(file_name(Some(&"a".repeat(400)), "torrent").len() <= FILE_NAME_MAX + 8);
    }

    fn input(q: &str) -> SearchIn {
        SearchIn {
            q: q.to_owned(),
            kind: SearchKind::Search,
            categories: vec![],
            indexers: vec![],
            season: None,
            ep: None,
        }
    }

    #[test]
    fn queries_are_validated() {
        assert_eq!(to_query(&input("  the   matrix ")).unwrap().q.as_deref(), Some("the matrix"));
        assert!(to_query(&input("  ")).is_err());
        assert!(to_query(&input(&"x".repeat(257))).is_err());
        assert!(to_query(&input("a\u{7}b")).is_err());
        let mut season_without_tv = input("x");
        season_without_tv.season = Some(1);
        assert!(to_query(&season_without_tv).is_err());
        let mut ep_without_season = input("x");
        ep_without_season.kind = SearchKind::Tv;
        ep_without_season.ep = Some(1);
        assert!(to_query(&ep_without_season).is_err());
        let mut tv = input("x");
        tv.kind = SearchKind::Tv;
        tv.season = Some(2);
        tv.ep = Some(3);
        tv.categories = vec![5000, 5040];
        let q = to_query(&tv).unwrap();
        assert_eq!((q.season.as_deref(), q.ep.as_deref(), q.cat.as_slice()), (Some("2"), Some("3"), &[5000, 5040][..]));
        let mut too_many = input("x");
        too_many.categories = (1..=33).collect();
        assert!(to_query(&too_many).is_err());
    }
}
