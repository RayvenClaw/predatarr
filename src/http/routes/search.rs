//! `/search`: a manual search of every enabled indexer at once, for the signed-in user. Nothing is
//! sent to Radarr or Sonarr; no instance link, tag or category restriction applies. The searches go
//! through the proxy's cache and per-indexer budgets like any other, and land in the request log as
//! source `manual`. A release file is fetched through `/search/download/…`, never by the browser
//! from the indexer, so the indexer's key stays inside predatarr.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::torznab::{file_ext, grab, served};
use super::valid_id;
use crate::db::indexers::{self as db, IndexerRow, RequestAdd};
use crate::http::auth::Principal;
use crate::http::search_store::{self, CreateError, IndexerMeta, Job, Params, Search, page_size};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::params::Query;
use crate::indexers::relinfo::ParsedRelease;
use crate::indexers::xml::Caps;
use crate::indexers::{combine, stats};

const MAX_Q: usize = 256;
const MAX_CATEGORIES: usize = 32;
const MAX_INDEXERS: usize = 200;
/// An indexer that has not answered by then is reported as timed out, so the whole search stays
/// inside the API's 30 s request limit.
#[allow(dead_code)]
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

/// Where a search stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchState {
    Running,
    Done,
    Cancelled,
}

/// Where one indexer stands within a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexerState {
    Waiting,
    Running,
    Done,
    Failed,
    /// It cannot search this way (`error: "not_supported"`).
    Skipped,
}

/// `202` answer of `POST /search`.
#[derive(Serialize, ToSchema)]
pub struct SearchStarted {
    /// 32 hex digits.
    pub id: String,
}

#[derive(Serialize, ToSchema)]
pub struct SearchStatus {
    pub id: String,
    pub state: SearchState,
    /// Unix seconds.
    pub started: i64,
    pub finished: Option<i64>,
    /// Releases collected so far, over all indexers.
    pub total: usize,
    /// In indexer name order.
    pub indexers: Vec<IndexerProgress>,
}

#[derive(Serialize, ToSchema)]
pub struct IndexerProgress {
    pub id: i64,
    pub name: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    pub state: IndexerState,
    /// `hit`, `miss`, `coalesced` or `stale` for the last page that came; `null` before one did.
    pub origin: Option<String>,
    /// Why it stopped early or gave nothing: `not_supported`, `timeout`, or the request log's codes
    /// (`indexer_rate_limited`, `indexer_backing_off`, `indexer_disabled`, …).
    pub error: Option<String>,
    /// Pages fetched.
    pub pages: u32,
    pub releases: usize,
    /// What the indexer says it has for the query.
    pub reported_total: Option<u64>,
    /// The search stopped at its page or release cap while the indexer had more.
    pub more: bool,
    /// How long this indexer has been working, milliseconds.
    pub ms: i64,
}

/// One release of a search.
#[derive(Serialize, ToSchema)]
pub struct SearchRelease {
    /// The row's number within the search.
    pub id: u32,
    pub indexer_id: i64,
    pub indexer: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    pub title: String,
    pub size: u64,
    /// Unix seconds; `null` when the indexer gave no usable date.
    pub published: Option<i64>,
    pub categories: Vec<u32>,
    /// `movies`, `tv`, `audio`, `pc`, `console`, `xxx`, `books` or `other`, from the main category.
    pub category: Option<String>,
    /// Torrents: seeders and peers (seeders included), when the indexer says.
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    /// How often the release was downloaded, when the indexer says.
    pub grabs: Option<i64>,
    /// How many files the release has, when the indexer says.
    pub files: Option<i64>,
    /// The indexer flags the release as password protected.
    pub passworded: Option<bool>,
    /// The indexer's page for the release (http or https).
    pub info_url: Option<String>,
    /// `magnet:?…` when the indexer gives one.
    pub magnet_url: Option<String>,
    /// Path of `/api/v1/search/download/{indexer}/{token}` for the release file, valid 24 h;
    /// `null` when no link could be made.
    pub download: Option<String>,
    /// What the title says.
    pub parsed: ParsedRelease,
}

/// One choice of a facet and how many releases have it.
#[derive(Serialize, ToSchema)]
pub struct FacetValue {
    /// What to send back as the filter (an indexer id, `1080`, `bluray`, …).
    pub value: String,
    /// What to show.
    pub label: String,
    pub count: usize,
}

/// The facets, each counted over the releases that pass every filter except its own.
#[derive(Serialize, ToSchema, Default)]
pub struct SearchFacets {
    pub indexers: Vec<FacetValue>,
    pub protocols: Vec<FacetValue>,
    pub resolutions: Vec<FacetValue>,
    pub sources: Vec<FacetValue>,
    pub codecs: Vec<FacetValue>,
    pub audios: Vec<FacetValue>,
    pub hdrs: Vec<FacetValue>,
    pub categories: Vec<FacetValue>,
    pub languages: Vec<FacetValue>,
    /// The 30 most common groups.
    pub groups: Vec<FacetValue>,
}

/// One page of a search's releases.
#[derive(Serialize, ToSchema)]
pub struct SearchPage {
    /// Every release of the search.
    pub total: usize,
    /// The ones that pass the filters.
    pub matched: usize,
    pub offset: usize,
    pub limit: usize,
    pub releases: Vec<SearchRelease>,
    pub facets: SearchFacets,
}

/// Columns the releases can be sorted by (the `sort` parameter, in snake case).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Published,
    Title,
    Indexer,
    Protocol,
    Size,
    Grabs,
    Seeders,
    Peers,
    Files,
    Resolution,
    Source,
    Codec,
    Audio,
    Group,
    Year,
    Category,
}

/// The `dir` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Asc,
    Desc,
}

/// Whether password protected releases pass (the `password` parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordFilter {
    #[default]
    Any,
    No,
    Yes,
}

impl SortKey {
    /// The column named by a `sort` parameter.
    pub fn parse(s: &str) -> Option<SortKey> {
        Some(match s {
            "published" => SortKey::Published,
            "title" => SortKey::Title,
            "indexer" => SortKey::Indexer,
            "protocol" => SortKey::Protocol,
            "size" => SortKey::Size,
            "grabs" => SortKey::Grabs,
            "seeders" => SortKey::Seeders,
            "peers" => SortKey::Peers,
            "files" => SortKey::Files,
            "resolution" => SortKey::Resolution,
            "source" => SortKey::Source,
            "codec" => SortKey::Codec,
            "audio" => SortKey::Audio,
            "group" => SortKey::Group,
            "year" => SortKey::Year,
            "category" => SortKey::Category,
            _ => return None,
        })
    }
}

impl Dir {
    pub fn parse(s: &str) -> Option<Dir> {
        match s {
            "asc" => Some(Dir::Asc),
            "desc" => Some(Dir::Desc),
            _ => None,
        }
    }
}

impl PasswordFilter {
    pub fn parse(s: &str) -> Option<PasswordFilter> {
        match s {
            "any" => Some(PasswordFilter::Any),
            "no" => Some(PasswordFilter::No),
            "yes" => Some(PasswordFilter::Yes),
            _ => None,
        }
    }
}

/// The view of `POST /search/{id}/releases` (docs/specs/indexer-proxy.md §8.7). Lists are comma
/// separated. A body, not a query string: the words of a manual search would land in the access
/// log of any proxy in front (the same reason the NZB library filters in the browser).
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReleasesQuery {
    /// Words that must all be in the title; `"phrases"` and `-word` work.
    pub q: Option<String>,
    /// `published` (default), `title`, `indexer`, `protocol`, `size`, `grabs`, `seeders`, `peers`,
    /// `files`, `resolution`, `source`, `codec`, `audio`, `group`, `year` or `category`.
    pub sort: Option<String>,
    /// `asc` or `desc`.
    pub dir: Option<String>,
    pub offset: Option<usize>,
    /// 1–500, default 50.
    pub limit: Option<usize>,
    /// Indexer ids.
    pub indexer: Option<String>,
    pub protocol: Option<String>,
    pub resolution: Option<String>,
    pub source: Option<String>,
    pub codec: Option<String>,
    pub audio: Option<String>,
    pub hdr: Option<String>,
    pub group: Option<String>,
    pub category: Option<String>,
    pub language: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Days.
    pub max_age: Option<u32>,
    pub min_seeders: Option<i64>,
    pub min_grabs: Option<i64>,
    /// `any` (default), `no` or `yes`.
    pub password: Option<String>,
    /// `true`: only releases with a Play button (Usenet with a download link).
    pub playable: Option<bool>,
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

/// A search id is 32 lowercase hex digits; anything else is not one.
fn valid_search_id(id: &str) -> bool {
    crate::secrets::is_lower_hex(id, 32)
}

/// Starts a search of every chosen indexer; they are paged through in the background until each has
/// given everything it has for the query (docs/specs/indexer-proxy.md §8.7).
#[utoipa::path(
    post, path = "/api/v1/search", tag = "indexers", request_body = SearchIn,
    responses((status = 202, body = SearchStarted), (status = 400, body = ErrorBody), (status = 429, body = ErrorBody)),
)]
pub async fn manual_search(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<SearchIn>,
) -> Result<(StatusCode, Json<SearchStarted>), ApiError> {
    let query = to_query(&req)?;
    let mut indexers = chosen(&st, &req.indexers).await?;
    indexers.sort_by_key(|ix| (ix.name.to_lowercase(), ix.id));

    // What each indexer will be asked: the query fitted to its caps, or nothing when it cannot search
    // this way.
    let mut metas = Vec::with_capacity(indexers.len());
    let mut skipped = Vec::with_capacity(indexers.len());
    let mut jobs = Vec::new();
    for (idx, ix) in indexers.into_iter().enumerate() {
        metas.push(IndexerMeta::new(ix.id, &ix.name, &ix.protocol));
        let caps = ix
            .caps_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<Caps>(j).ok())
            .map(|c| combine::effective(c, ix.ignores_ids));
        match combine::fit(&query, caps.as_ref(), None) {
            None => skipped.push(true),
            Some(fitted) => {
                skipped.push(false);
                jobs.push(Job { page_size: page_size(caps.as_ref().map(|c| c.max)), query: fitted, idx, ix });
            }
        }
    }
    let search = st.searches.create(metas, &skipped).map_err(|CreateError::Busy| {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "searches_busy",
            "Six searches are already running. Stop one or wait for it to finish.",
        )
    })?;
    search_store::spawn(&search, &st.indexers, jobs, st.searches.limits());
    Ok((StatusCode::ACCEPTED, Json(SearchStarted { id: search.id.clone() })))
}

fn open_search(st: &AppState, id: &str) -> Result<Arc<Search>, ApiError> {
    if !valid_search_id(id) {
        return Err(ApiError::NOT_FOUND);
    }
    st.searches.get(id).ok_or(ApiError::NOT_FOUND)
}

/// How a search is going: its state and, per indexer, the pages and releases so far.
#[utoipa::path(
    get, path = "/api/v1/search/{id}", tag = "indexers", params(("id" = String, Path)),
    responses((status = 200, body = SearchStatus), (status = 404, body = ErrorBody)),
)]
pub async fn search_status(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<String>,
) -> Result<Json<SearchStatus>, ApiError> {
    Ok(Json(open_search(&st, &id)?.status()))
}

/// One page of a search's releases, sorted, filtered and text-searched on the server, with the facet
/// counts.
#[utoipa::path(
    post, path = "/api/v1/search/{id}/releases", tag = "indexers", params(("id" = String, Path)), request_body = ReleasesQuery,
    responses((status = 200, body = SearchPage), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn search_releases(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<String>,
    ApiJson(q): ApiJson<ReleasesQuery>,
) -> Result<Json<SearchPage>, ApiError> {
    let search = open_search(&st, &id)?;
    let params = Params::from_query(&q, crate::now()).map_err(ApiError::invalid)?;
    let rows = search.rows();
    let out = search_store::run(&rows, &search.metas, &params);
    let releases = out
        .page
        .iter()
        .filter_map(|&i| rows.get(i as usize).map(|r| search_store::to_release(i, r, &search.metas)))
        .collect();
    Ok(Json(SearchPage {
        total: rows.len(),
        matched: out.matched,
        offset: params.offset,
        limit: params.limit,
        releases,
        facets: out.facets,
    }))
}

/// Stops a running search and keeps the releases it has collected (state `cancelled`); a search that
/// is already finished is left as it is.
#[utoipa::path(
    post, path = "/api/v1/search/{id}/stop", tag = "indexers", params(("id" = String, Path)),
    responses((status = 200, body = SearchStatus), (status = 404, body = ErrorBody)),
)]
pub async fn search_stop(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<String>,
) -> Result<Json<SearchStatus>, ApiError> {
    if !valid_search_id(&id) {
        return Err(ApiError::NOT_FOUND);
    }
    Ok(Json(st.searches.stop(&id).ok_or(ApiError::NOT_FOUND)?.status()))
}

/// Stops a running search and drops it.
#[utoipa::path(
    delete, path = "/api/v1/search/{id}", tag = "indexers", params(("id" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn search_cancel(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if valid_search_id(&id) && st.searches.remove(&id) { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::NOT_FOUND) }
}

/// The release title as a file name: ASCII letters, digits, `.`, `-` and `_`, other runs as `_`.
pub(super) fn file_name(title: Option<&str>, ext: &str) -> String {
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
    let link = st.indexers.open_manual_link(indexer_id, &token).ok_or(ApiError::NOT_FOUND)?;
    let (url, title) = (link.url, link.title);
    let ix = db::get(&st.db, indexer_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let started = Instant::now();
    let routed = super::proxies::usenet_route(&st, ix.clone()).await?;
    let fetched = grab(&st, &routed, &url, None).await;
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
