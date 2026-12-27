//! `/indexers`, `/instances/{id}/indexers`, `/instances/{id}/proxy-key`, `/cache`: managing the
//! indexer proxy (docs/specs/indexer-proxy.md §10). The upstream API key is write-only.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

use super::instances::{audit, load, url_error, validate_key};
use super::proxies::saved_endpoint;
use super::usenet::present;
use super::valid_id;
use crate::arr::validate_base_url;
use crate::db::indexers::{self as db, IndexerRow, NewIndexer};
use crate::http::auth::Principal;
use crate::http::routes::history::{date_of, hour_of};
use crate::http::{ApiError, ApiJson, ApiJsonOrDefault, AppState, ErrorBody};
use crate::indexers::service::{FEED_ACTIVE_SECS, MAX_CACHE_BYTES, PREFETCH_MINUTES};
use crate::indexers::stats;
use crate::indexers::sync::{Action, Level};
use crate::indexers::syncer::{SyncError, valid_proxy_url};
use crate::indexers::upstream::{Caller, FetchError, Identity, Target};
use crate::indexers::xml::Caps;
use crate::rules::LangRef;
use crate::secrets::SecretString;

const NAME_MAX: usize = 64;
const MAX_LINK_CATEGORIES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Usenet,
    Torrent,
}

impl Protocol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Usenet => "usenet",
            Self::Torrent => "torrent",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "torrent" { Self::Torrent } else { Self::Usenet }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SubCategoryOut {
    pub id: u32,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct CategoryOut {
    pub id: u32,
    pub name: String,
    pub subs: Vec<SubCategoryOut>,
}

/// The limits an indexer reports itself (spec §8.1): per day in its caps, and the last rate-limit
/// headers of an answer.
#[derive(Serialize, ToSchema, Default)]
pub struct ReportedOut {
    /// API hits per day (caps `apimax`).
    pub api_max: Option<u32>,
    /// Release downloads per day (caps `grabmax`).
    pub grab_max: Option<u32>,
    /// `X-RateLimit-Limit`, `-Remaining` of the last answer, and when the window resets (Unix seconds).
    pub rate_limit: Option<i64>,
    pub rate_remaining: Option<i64>,
    pub rate_reset_at: Option<i64>,
    /// When that answer came (Unix seconds).
    pub rate_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct CapsOut {
    /// `search`, `tv-search`, `movie-search`, ...
    pub modes: Vec<String>,
    pub categories: Vec<CategoryOut>,
}

impl CapsOut {
    fn from(c: &Caps) -> Self {
        Self {
            modes: c.modes.iter().map(|m| m.name.clone()).collect(),
            categories: c
                .categories
                .iter()
                .map(|c| CategoryOut {
                    id: c.id,
                    name: c.name.clone(),
                    subs: c.subs.iter().map(|s| SubCategoryOut { id: s.id, name: s.name.clone() }).collect(),
                })
                .collect(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct LinkOut {
    pub indexer_id: i64,
    pub instance_id: i64,
    pub enabled: bool,
    /// Empty = every category.
    pub categories: Vec<u32>,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    /// Torrent indexers only.
    pub min_seeders: i64,
    /// Overrides the indexer's priority in this instance.
    pub priority: Option<i64>,
    /// Tag labels the synced entry carries (created in the instance when missing).
    pub tags: Vec<String>,
    /// Language titles may add text searches here, if the instance has them on.
    pub titles_expand: bool,
    /// The *arr's id of the entry sync created, if any.
    pub arr_indexer_id: Option<i64>,
    pub last_synced_at: Option<i64>,
    /// Why the last sync of this link failed (the *arr's reason, without keys).
    pub last_sync_error: Option<String>,
    /// Path of this one indexer under predatarr's origin (API path `/api`). Sync gives the *arr the
    /// combined entry of the indexer's protocol instead (`/torznab/<instance>/torrent` or `usenet`).
    pub proxy_path: String,
}

fn link_out(l: db::LinkRow) -> LinkOut {
    LinkOut {
        proxy_path: format!("/torznab/{}/{}", l.instance_id, l.indexer_id),
        categories: serde_json::from_str(&l.categories_json).unwrap_or_default(),
        indexer_id: l.indexer_id,
        instance_id: l.instance_id,
        enabled: l.enabled,
        enable_rss: l.enable_rss,
        enable_auto: l.enable_auto,
        enable_interactive: l.enable_interactive,
        min_seeders: l.min_seeders,
        priority: l.priority,
        tags: serde_json::from_str(&l.tags_json).unwrap_or_default(),
        titles_expand: l.titles_expand,
        arr_indexer_id: l.arr_indexer_id,
        last_synced_at: l.last_synced_at,
        last_sync_error: l.last_sync_error,
    }
}

#[derive(Serialize, ToSchema)]
pub struct IndexerOut {
    pub id: i64,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub api_path: String,
    /// The API key itself is never returned.
    pub api_key_set: bool,
    pub allow_http: bool,
    pub enabled: bool,
    pub priority: i64,
    pub timeout_s: i64,
    /// Upstream queries allowed per UTC day; `null` = unlimited.
    pub queries_per_day: Option<i64>,
    /// Release files (grabs) allowed per UTC day; `null` = unlimited.
    pub grabs_per_day: Option<i64>,
    /// Least time between two upstream calls.
    pub min_interval_ms: i64,
    /// Most upstream calls at once.
    pub max_concurrent: i64,
    /// The saved proxy this indexer goes through (`/proxies`); `null` = direct.
    pub proxy_id: Option<i64>,
    /// Minutes between predatarr's own fetches of the RSS feeds the *arr poll; `null` = off.
    pub rss_prefetch_minutes: Option<i64>,
    /// A cached search or RSS answer older than this many minutes is not served: the indexer is asked
    /// again; `null` = the usual freshness of each kind.
    pub cache_max_age_minutes: Option<i64>,
    /// The indexer announces id search (tvdbid, imdbid, …) but ignores the ids: predatarr leaves
    /// them out and searches it by the library item's title.
    pub ignores_ids: bool,
    /// RSS feeds an *arr polled in the last 3 hours: what the prefetch keeps fresh.
    pub rss_feeds: i64,
    /// Upstream queries and grabs spent today (UTC).
    pub queries_today: i64,
    pub grabs_today: i64,
    /// What `queries_per_day` and `grabs_per_day` count over: `day` (the UTC calendar day), `rolling` (the
    /// last 24 hours) or `hour` (the current UTC hour).
    pub queries_unit: String,
    pub grabs_unit: String,
    /// Queries and grabs spent in the unit's window (the same as the `_today` figures for `day`).
    pub queries_used: i64,
    pub grabs_used: i64,
    /// Let the limits the indexer reports itself apply when stricter.
    pub use_reported_limits: bool,
    /// The last day the paid account works (`YYYY-MM-DD`), as typed; `null` = not stated.
    pub account_ends_on: Option<String>,
    /// Name predatarr Sonarr to this indexer (its `User-Agent` and `Accept`), for an indexer that
    /// answers only the programs on its list.
    pub identify_as_sonarr: bool,
    /// What MULTi in a release name means on this indexer: language codes, `$original` for the title's
    /// own. Empty when not set.
    #[schema(value_type = Vec<String>)]
    pub multi_languages: Vec<LangRef>,
    /// What the indexer says about its own limits, when it does.
    pub reported: ReportedOut,
    /// The daily query limit learned from the indexer's own rate limiting (spec §8.2); `null` when
    /// none. It applies beside a per-day unit, when lower than `queries_per_day`.
    pub learned_queries_per_day: Option<i64>,
    pub learned_at: Option<i64>,
    /// Why it answers nothing new now although `state` may be `ok`: `limit_reached` (the day's
    /// queries are spent), `learned_limit_reached` (the learned limit is), `window_limit_reached`
    /// (a rolling or hourly limit is), `rate_limited` (the indexer said so and predatarr waits);
    /// `null` otherwise.
    pub limited: Option<String>,
    /// `ok`, `degraded` (backing off) or `disabled` (the indexer refused the key).
    pub state: String,
    pub failures: i64,
    pub backoff_until: Option<i64>,
    pub last_error: Option<String>,
    pub last_ok_at: Option<i64>,
    pub caps: Option<CapsOut>,
    pub caps_fetched_at: Option<i64>,
    pub links: Vec<LinkOut>,
    pub created_at: i64,
    pub updated_at: i64,
}

async fn to_out(st: &AppState, r: IndexerRow) -> Result<IndexerOut, ApiError> {
    let links = db::links_for_indexer(&st.db, r.id).await?.into_iter().map(link_out).collect();
    let caps_raw = r.caps_json.as_deref().and_then(|j| serde_json::from_str::<Caps>(j).ok());
    let caps = caps_raw.as_ref().map(CapsOut::from);
    let now = crate::now();
    let today = db::usage_day(&st.db, r.id, db::day_of(now)).await?;
    let (qu, gu) = (
        db::LimitUnit::parse(&r.queries_unit).unwrap_or_default(),
        db::LimitUnit::parse(&r.grabs_unit).unwrap_or_default(),
    );
    let queries_used = db::used_in(&st.db, r.id, now, "queries", qu).await?;
    let grabs_used = db::used_in(&st.db, r.id, now, "grabs", gu).await?;
    let rated = st.indexers.rated(r.id);
    let reported = ReportedOut {
        api_max: caps_raw.as_ref().and_then(|c| c.api_max),
        grab_max: caps_raw.as_ref().and_then(|c| c.grab_max),
        rate_limit: rated.and_then(|x| x.limit),
        rate_remaining: rated.and_then(|x| x.remaining),
        rate_reset_at: rated.and_then(|x| x.reset_at),
        rate_at: rated.map(|x| x.at),
    };
    let rss_feeds = db::feeds_count(&st.db, r.id, now - FEED_ACTIVE_SECS).await?;
    let limited = limited(&r, queries_used, now).map(str::to_owned);
    Ok(IndexerOut {
        learned_queries_per_day: r.learned_queries_per_day,
        learned_at: r.learned_at,
        account_ends_on: r.account_ends_on.and_then(crate::accounts::format),
        identify_as_sonarr: r.identify_as_sonarr,
        multi_languages: crate::indexers::multi::parse(&r.multi_languages_json),
        limited,
        id: r.id,
        name: r.name,
        protocol: Protocol::parse(&r.protocol),
        base_url: r.base_url,
        api_path: r.api_path,
        api_key_set: !r.api_key_enc.is_empty(),
        allow_http: r.allow_http,
        enabled: r.enabled,
        priority: r.priority,
        timeout_s: r.timeout_s,
        queries_per_day: r.queries_per_day,
        grabs_per_day: r.grabs_per_day,
        min_interval_ms: r.min_interval_ms,
        max_concurrent: r.max_concurrent,
        proxy_id: r.proxy_id,
        rss_prefetch_minutes: r.rss_prefetch_minutes,
        cache_max_age_minutes: r.cache_max_age_minutes,
        ignores_ids: r.ignores_ids,
        rss_feeds,
        queries_today: today.queries,
        grabs_today: today.grabs,
        queries_unit: r.queries_unit,
        grabs_unit: r.grabs_unit,
        queries_used,
        grabs_used,
        use_reported_limits: r.use_reported_limits,
        reported,
        state: r.state,
        failures: r.failures,
        backoff_until: r.backoff_until,
        last_error: r.last_error,
        last_ok_at: r.last_ok_at,
        caps,
        caps_fetched_at: r.caps_fetched_at,
        links,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

/// Why an indexer answers nothing new now (`IndexerOut::limited`).
fn limited(r: &IndexerRow, queries_used: i64, now: i64) -> Option<&'static str> {
    if r.last_error.as_deref() == Some(crate::indexers::stats::LIMITED) && r.backoff_until.is_some_and(|u| u > now) {
        return Some("rate_limited");
    }
    r.spent(queries_used)
}

/// Forget the daily query limit learned from the indexer's rate limiting (spec §8.2).
#[utoipa::path(
    delete, path = "/api/v1/indexers/{id}/learned-limit", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = IndexerOut), (status = 404, body = ErrorBody)),
)]
pub async fn reset_learned_limit(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<IndexerOut>, ApiError> {
    let row = load_ix(&st, id).await?;
    if db::reset_learned_limit(&st.db, row.id).await? {
        audit_ix(&st, &principal, "indexer_learned_limit_reset", row.id, json!({ "was": row.learned_queries_per_day }))
            .await?;
        st.indexers.invalidate_auth();
    }
    Ok(Json(to_out(&st, load_ix(&st, row.id).await?).await?))
}

fn default_api_path() -> String {
    "/api".to_owned()
}

fn default_true() -> bool {
    true
}

fn default_priority() -> i64 {
    25
}

fn default_timeout() -> i64 {
    20
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexerIn {
    pub name: String,
    /// On create only: link the new indexer to every instance at once, with the default link settings.
    #[serde(default)]
    pub link_all: bool,
    pub protocol: Protocol,
    pub base_url: String,
    #[serde(default = "default_api_path")]
    pub api_path: String,
    /// Write-only. Required for a new indexer, whenever the URL, API path or protocol changes, and for a new saved proxy under `allow_http`. A proxy over https or going direct needs none.
    pub api_key: Option<String>,
    #[serde(default)]
    pub allow_http: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 1–50, lower is preferred (the *arr's indexer priority).
    #[serde(default = "default_priority")]
    pub priority: i64,
    /// Seconds to wait for the indexer, 5–25.
    #[serde(default = "default_timeout")]
    pub timeout_s: i64,
    /// Upstream queries per UTC day (1–1000000); omit for no limit. Usenet indexers cap API hits.
    pub queries_per_day: Option<i64>,
    /// Release files per UTC day (1–1000000); omit for no limit.
    pub grabs_per_day: Option<i64>,
    /// What the two limits count over: `day` (default: the UTC calendar day), `rolling` (the last 24
    /// hours) or `hour` (the current UTC hour). Omit to keep the stored choice.
    pub queries_unit: Option<String>,
    pub grabs_unit: Option<String>,
    /// Let the limits the indexer reports itself (caps `apimax`/`grabmax`, rate-limit headers) apply
    /// when stricter. Omit to keep the stored choice (default off).
    pub use_reported_limits: Option<bool>,
    /// Least milliseconds between two upstream calls (0–60000).
    #[serde(default)]
    pub min_interval_ms: i64,
    /// Most upstream calls at once (1–10).
    #[serde(default = "default_concurrent")]
    pub max_concurrent: i64,
    /// The saved proxy to reach the indexer through. Omit to keep the stored one; `null` goes direct.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub proxy_id: Option<Option<i64>>,
    /// Fetch the RSS feeds the *arr poll every this many minutes (5–120), so their polls are
    /// answered from the cache; omit or `null` for off.
    pub rss_prefetch_minutes: Option<i64>,
    /// Serve a cached search or RSS answer only while it is younger than this many minutes (1–43200);
    /// an older one is replaced by asking the indexer. Omit or `null` for the usual freshness.
    pub cache_max_age_minutes: Option<i64>,
    /// The indexer ignores the ids it announces (its id searches bring other titles): leave the ids
    /// out and search it by the library item's title instead. Default `false`.
    #[serde(default)]
    pub ignores_ids: bool,
    /// The last day the paid account works, `YYYY-MM-DD` (2000–2199): predatarr reminds 14 and 3 days
    /// before it and when it has passed. Omit to keep the stored date; `null` removes it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub account_ends_on: Option<Option<String>>,
    /// Name predatarr Sonarr to this indexer (its `User-Agent` and `Accept`), for an indexer that
    /// answers only the programs on its list. Omit to keep the stored choice (default off).
    pub identify_as_sonarr: Option<bool>,
    /// What MULTi in a release name means on this indexer: up to 8 language codes, `$original` for the
    /// title's own and at least one other. Sonarr and Radarr are told so for each such release. Omit to
    /// keep the stored list; empty says nothing.
    #[schema(value_type = Option<Vec<String>>)]
    pub multi_languages: Option<Vec<LangRef>>,
}

/// The date of `account_ends_on` as a day number: `None` keeps the stored one, `Some(None)` removes it.
pub(super) fn account_end(req: &Option<Option<String>>) -> Result<Option<Option<i64>>, ApiError> {
    match req {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(text)) => crate::accounts::parse(text)
            .map(|day| Some(Some(day)))
            .ok_or(ApiError::invalid("The account's end date must be a day as YYYY-MM-DD, from 2000 to 2199.")),
    }
}

fn default_concurrent() -> i64 {
    2
}

struct Checked {
    name: String,
    base_url: String,
    api_path: String,
    /// `Some(None)`: remove the proxy; `None`: leave it.
    proxy: Option<Option<i64>>,
}

fn check(req: &IndexerIn) -> Result<Checked, ApiError> {
    if req.multi_languages.as_deref().is_some_and(|l| !crate::indexers::multi::valid(l)) {
        return Err(ApiError::invalid(
            "What MULTi means takes up to 8 different languages, at least one of them not the original.",
        ));
    }
    let name = req.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("The name must be 1–64 characters without control characters."));
    }
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    let p = &req.api_path;
    if !p.starts_with('/') || p.len() > 64 || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b)) {
        return Err(ApiError::invalid("The API path must start with / and use letters, digits and / _ . - only."));
    }
    if !(1..=50).contains(&req.priority) {
        return Err(ApiError::invalid("The priority must be 1–50."));
    }
    if !(5..=25).contains(&req.timeout_s) {
        return Err(ApiError::invalid("The timeout must be 5–25 seconds."));
    }
    for limit in [req.queries_per_day, req.grabs_per_day].into_iter().flatten() {
        if !(1..=1_000_000).contains(&limit) {
            return Err(ApiError::invalid("The daily limits are 1–1000000, or empty for no limit."));
        }
    }
    for unit in [&req.queries_unit, &req.grabs_unit].into_iter().flatten() {
        if db::LimitUnit::parse(unit).is_none() {
            return Err(ApiError::invalid("A limit counts per day, rolling (24 hours) or hour."));
        }
    }
    if !(0..=60_000).contains(&req.min_interval_ms) {
        return Err(ApiError::invalid("The minimum interval is 0–60000 milliseconds."));
    }
    if !(1..=10).contains(&req.max_concurrent) {
        return Err(ApiError::invalid("The concurrency limit is 1–10."));
    }
    if req.rss_prefetch_minutes.is_some_and(|m| !PREFETCH_MINUTES.contains(&m)) {
        return Err(ApiError::invalid("The RSS prefetch interval is 5–120 minutes, or empty for off."));
    }
    if req.cache_max_age_minutes.is_some_and(|m| !CACHE_MAX_AGE_MINUTES.contains(&m)) {
        return Err(ApiError::invalid("The cache age is 1–43200 minutes (30 days), or empty for the usual."));
    }
    Ok(Checked { name, base_url: url.to_string(), api_path: p.clone(), proxy: req.proxy_id })
}

async fn known_proxy(st: &AppState, c: &Checked) -> Result<(), ApiError> {
    if let Some(Some(id)) = c.proxy {
        saved_endpoint(st, id).await?;
    }
    Ok(())
}

fn key_required() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "api_key_required",
        "Enter the indexer's API key (it is needed for a new indexer, when the address changes, and for a new proxy with plain HTTP allowed).",
    )
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "An indexer with this name exists.")
}

async fn audit_ix(
    st: &AppState,
    p: &Principal,
    action: &str,
    id: i64,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    crate::db::auth::audit(&st.db, crate::now(), &p.actor(), action, Some(&format!("indexer:{id}")), detail).await
}

async fn load_ix(st: &AppState, id: i64) -> Result<IndexerRow, ApiError> {
    db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

#[utoipa::path(get, path = "/api/v1/indexers", tag = "indexers", responses((status = 200, body = [IndexerOut])))]
pub async fn list_indexers(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<IndexerOut>>, ApiError> {
    st.flush_indexers_for_read().await;
    let mut out = Vec::new();
    for r in db::list(&st.db).await? {
        out.push(to_out(&st, r).await?);
    }
    Ok(Json(out))
}

#[utoipa::path(
    get, path = "/api/v1/indexers/{id}", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = IndexerOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_indexer(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<IndexerOut>, ApiError> {
    st.flush_indexers_for_read().await;
    Ok(Json(to_out(&st, load_ix(&st, id).await?).await?))
}

#[utoipa::path(
    post, path = "/api/v1/indexers", tag = "indexers", request_body = IndexerIn,
    responses((status = 201, body = IndexerOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_indexer(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<IndexerIn>,
) -> Result<(StatusCode, Json<IndexerOut>), ApiError> {
    let c = check(&req)?;
    known_proxy(&st, &c).await?;
    let key = req.api_key.as_deref().ok_or_else(key_required)?;
    validate_key(key)?;
    let ends = account_end(&req.account_ends_on)?;
    if db::name_taken(&st.db, &c.name, None).await? {
        return Err(name_taken());
    }
    let new = NewIndexer {
        name: &c.name,
        protocol: req.protocol.as_str(),
        base_url: &c.base_url,
        api_path: &c.api_path,
        allow_http: req.allow_http,
        enabled: req.enabled,
        priority: req.priority,
        timeout_s: req.timeout_s,
        queries_per_day: req.queries_per_day,
        grabs_per_day: req.grabs_per_day,
        min_interval_ms: req.min_interval_ms,
        max_concurrent: req.max_concurrent,
        rss_prefetch_minutes: req.rss_prefetch_minutes,
        cache_max_age_minutes: req.cache_max_age_minutes,
        ignores_ids: req.ignores_ids,
    };
    let id =
        match db::insert(&st.db, &new, |id| st.key.encrypt(key.as_bytes(), &db::api_key_aad(id)), crate::now()).await {
            // Another save took the name since the check above (the name is the table's only UNIQUE).
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Err(name_taken()),
            r => r?.ok_or(ApiError::invalid("predatarr holds at most 200 indexers: delete one first."))?,
        };
    if let Some(Some(proxy)) = c.proxy {
        db::set_outbound_proxy(&st.db, id, Some(proxy)).await?;
    }
    db::set_limit_options(
        &st.db,
        id,
        req.queries_unit.as_deref().and_then(db::LimitUnit::parse),
        req.grabs_unit.as_deref().and_then(db::LimitUnit::parse),
        req.use_reported_limits,
    )
    .await?;
    if let Some(day) = ends.flatten() {
        crate::accounts::set(&st.db, crate::accounts::Account::Indexer, id, Some(day)).await?;
    }
    if let Some(on) = req.identify_as_sonarr {
        db::set_identify_as_sonarr(&st.db, id, on).await?;
    }
    if let Some(langs) = &req.multi_languages {
        db::set_multi_languages(&st.db, id, langs).await?;
    }
    if req.link_all {
        let instances = crate::db::library::list_instances(&st.db).await?;
        link_everywhere(&st, id, &instances, crate::now()).await?;
    }
    audit_ix(&st, &principal, "indexer_created", id, json!({ "name": c.name, "proxy": c.proxy.is_some() })).await?;
    st.indexers.request_sync();
    Ok((StatusCode::CREATED, Json(to_out(&st, load_ix(&st, id).await?).await?)))
}

#[utoipa::path(
    put, path = "/api/v1/indexers/{id}", tag = "indexers", params(("id" = i64, Path)), request_body = IndexerIn,
    responses((status = 200, body = IndexerOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_indexer(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<IndexerIn>,
) -> Result<Json<IndexerOut>, ApiError> {
    let id = valid_id(id)?;
    let c = check(&req)?;
    known_proxy(&st, &c).await?;
    // Read, checked and written in one transaction: a save that raced another one decided on a
    // row that was no longer there, and could keep the other save's key on its own (old) server.
    let ends = account_end(&req.account_ends_on)?;
    let mut tx = crate::db::begin_write(&st.db).await?;
    let row = db::get(&mut *tx, id).await?.ok_or(ApiError::NOT_FOUND)?;
    if db::name_taken(&mut *tx, &c.name, Some(row.id)).await? {
        return Err(name_taken());
    }
    let moved = row.base_url != c.base_url || row.api_path != c.api_path || row.protocol != req.protocol.as_str();
    // A proxy reads a plain-http request whole, the key included; over https it carries a verified
    // tunnel. `allow_http` decides, not the URL: with it an https indexer may still hand out a
    // link fetched in the clear. Only gaining a reader counts: going direct sends the key to no one new.
    let proxy = c.proxy.unwrap_or(row.proxy_id);
    let reproxied = req.allow_http && proxy.is_some() && (proxy != row.proxy_id || !row.allow_http);
    let enc = match req.api_key.as_deref() {
        Some(k) => {
            validate_key(k)?;
            Some(st.key.encrypt(k.as_bytes(), &db::api_key_aad(row.id)))
        }
        // A stored key never follows the connection to a different server.
        None if moved || reproxied => return Err(key_required()),
        None => None,
    };
    let new = NewIndexer {
        name: &c.name,
        protocol: req.protocol.as_str(),
        base_url: &c.base_url,
        api_path: &c.api_path,
        allow_http: req.allow_http,
        enabled: req.enabled,
        priority: req.priority,
        timeout_s: req.timeout_s,
        queries_per_day: req.queries_per_day,
        grabs_per_day: req.grabs_per_day,
        min_interval_ms: req.min_interval_ms,
        max_concurrent: req.max_concurrent,
        rss_prefetch_minutes: req.rss_prefetch_minutes,
        cache_max_age_minutes: req.cache_max_age_minutes,
        ignores_ids: req.ignores_ids,
    };
    // Saved again as it was, a proxy is no new connection: the caps, health and cache stay.
    let proxy_changed = c.proxy.is_some_and(|p| p != row.proxy_id);
    // An indexer that refused one name may answer the other: it starts over, as for a new proxy.
    let renamed = req.identify_as_sonarr.is_some_and(|on| on != row.identify_as_sonarr);
    let connection_changed = moved || enc.is_some() || proxy_changed || renamed;
    db::update_in(&mut tx, row.id, &new, enc.as_deref(), connection_changed, crate::now()).await?;
    if let Some(proxy) = c.proxy {
        db::set_outbound_proxy(&mut *tx, row.id, proxy).await?;
    }
    db::set_limit_options(
        &mut *tx,
        row.id,
        req.queries_unit.as_deref().and_then(db::LimitUnit::parse),
        req.grabs_unit.as_deref().and_then(db::LimitUnit::parse),
        req.use_reported_limits,
    )
    .await?;
    if let Some(day) = ends {
        crate::accounts::set(&mut *tx, crate::accounts::Account::Indexer, row.id, day).await?;
    }
    if let Some(on) = req.identify_as_sonarr {
        db::set_identify_as_sonarr(&mut *tx, row.id, on).await?;
    }
    if let Some(langs) = &req.multi_languages {
        db::set_multi_languages(&mut *tx, row.id, langs).await?;
    }
    tx.commit().await?;
    if connection_changed {
        db::connection_changed_after(&st.db, row.id).await;
        st.indexers.forget_backoff(row.id);
    } else if row.cache_max_age_minutes != req.cache_max_age_minutes {
        let global = db::cache_max_age(&st.db).await?;
        db::retime_cache(&st.db, row.id, req.cache_max_age_minutes, global, crate::now()).await?;
    }
    audit_ix(
        &st,
        &principal,
        "indexer_updated",
        row.id,
        json!({ "key_replaced": enc.is_some(), "moved": moved, "proxy_changed": proxy_changed,
            "identity_changed": renamed }),
    )
    .await?;
    st.indexers.request_sync();
    Ok(Json(to_out(&st, load_ix(&st, row.id).await?).await?))
}

#[utoipa::path(
    delete, path = "/api/v1/indexers/{id}", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_indexer(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load_ix(&st, id).await?;
    db::delete(&st.db, row.id).await?;
    audit_ix(&st, &principal, "indexer_deleted", row.id, json!({ "name": row.name })).await?;
    st.indexers.request_sync();
    Ok(StatusCode::NO_CONTENT)
}

// ---- bulk ----------------------------------------------------------------------------------

/// Most indexers one bulk request changes.
const BULK_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BulkAction {
    Enable,
    Disable,
    Delete,
    /// Apply `edit` to every indexer named.
    Edit,
    /// Link each indexer to every instance it is not linked to yet, with the default link settings.
    LinkAll,
}

/// The fields a bulk edit can set; absent ones stay. Same ranges as an indexer's own form.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BulkEdit {
    pub priority: Option<i64>,
    pub timeout_s: Option<i64>,
    pub min_interval_ms: Option<i64>,
    pub max_concurrent: Option<i64>,
    /// A number sets it, `null` removes the limit, absent keeps it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub queries_per_day: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub grabs_per_day: Option<Option<i64>>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexerBulk {
    /// 1–200 indexer ids; every one must exist.
    pub ids: Vec<i64>,
    pub action: BulkAction,
    /// Required for `edit`, refused otherwise.
    pub edit: Option<BulkEdit>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IndexerBulkResult {
    /// The indexers the action reached.
    pub changed: Vec<i64>,
    /// Links made by `link_all`.
    pub links_added: i64,
}

fn check_edit(e: &BulkEdit) -> Result<(), ApiError> {
    let limit = |v: &Option<Option<i64>>| v.flatten().is_some_and(|n| !(1..=1_000_000).contains(&n));
    if e.priority.is_some_and(|p| !(1..=50).contains(&p)) {
        return Err(ApiError::invalid("The priority must be 1–50."));
    }
    if e.timeout_s.is_some_and(|t| !(5..=25).contains(&t)) {
        return Err(ApiError::invalid("The timeout must be 5–25 seconds."));
    }
    if limit(&e.queries_per_day) || limit(&e.grabs_per_day) {
        return Err(ApiError::invalid("The daily limits are 1–1000000, or empty for no limit."));
    }
    if e.min_interval_ms.is_some_and(|m| !(0..=60_000).contains(&m)) {
        return Err(ApiError::invalid("The minimum interval is 0–60000 milliseconds."));
    }
    if e.max_concurrent.is_some_and(|m| !(1..=10).contains(&m)) {
        return Err(ApiError::invalid("The concurrency limit is 1–10."));
    }
    let empty = e.priority.is_none()
        && e.timeout_s.is_none()
        && e.min_interval_ms.is_none()
        && e.max_concurrent.is_none()
        && e.queries_per_day.is_none()
        && e.grabs_per_day.is_none();
    if empty {
        return Err(ApiError::invalid("Choose at least one field to change."));
    }
    Ok(())
}

/// Enable, disable, delete, edit or link several indexers at once (spec §10): one request, one
/// audit entry per indexer changed. Enable, disable and edit are one statement; deletes and links go
/// one indexer at a time, so a failure part-way still logs and syncs the ones done.
#[utoipa::path(
    post, path = "/api/v1/indexers/bulk", tag = "indexers", request_body = IndexerBulk,
    responses((status = 200, body = IndexerBulkResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn bulk_indexers(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<IndexerBulk>,
) -> Result<Json<IndexerBulkResult>, ApiError> {
    let mut ids = req.ids.clone();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() || ids.len() > BULK_MAX || ids.iter().any(|id| *id < 1) {
        return Err(ApiError::invalid("Choose 1–200 indexers."));
    }
    match (&req.action, &req.edit) {
        (BulkAction::Edit, Some(e)) => check_edit(e)?,
        (BulkAction::Edit, None) => return Err(ApiError::invalid("An edit needs the fields to change.")),
        (_, Some(_)) => return Err(ApiError::invalid("Only an edit takes fields.")),
        (_, None) => {}
    }
    let rows: HashMap<i64, IndexerRow> = db::list(&st.db).await?.into_iter().map(|r| (r.id, r)).collect();
    if ids.iter().any(|id| !rows.contains_key(id)) {
        return Err(ApiError::NOT_FOUND);
    }
    let now = crate::now();
    let mut links_added = 0i64;
    let mut done: Vec<i64> = Vec::new();
    let wrote: Result<(), ApiError> = async {
        match req.action {
            BulkAction::Enable | BulkAction::Disable => {
                db::set_enabled_many(&st.db, &ids, req.action == BulkAction::Enable, now).await?;
                done.extend(&ids);
            }
            BulkAction::Delete => {
                for id in &ids {
                    db::delete(&st.db, *id).await?;
                    done.push(*id);
                }
            }
            BulkAction::Edit => {
                if let Some(e) = &req.edit {
                    let edit = db::BulkEdit {
                        priority: e.priority,
                        timeout_s: e.timeout_s,
                        min_interval_ms: e.min_interval_ms,
                        max_concurrent: e.max_concurrent,
                        queries_per_day: e.queries_per_day,
                        grabs_per_day: e.grabs_per_day,
                    };
                    db::edit_many(&st.db, &ids, &edit, now).await?;
                    done.extend(&ids);
                }
            }
            BulkAction::LinkAll => {
                let instances = crate::db::library::list_instances(&st.db).await?;
                for id in &ids {
                    links_added += link_everywhere(&st, *id, &instances, now).await?;
                    done.push(*id);
                }
            }
        }
        Ok(())
    }
    .await;
    // What was done is logged and synced to the *arr even when a later write failed: a deleted
    // indexer must not stay in their lists until some other change asks for a sync.
    if !done.is_empty() {
        st.indexers.request_sync();
    }
    for id in &done {
        let name = rows.get(id).map(|r| r.name.as_str()).unwrap_or_default();
        audit_ix(&st, &principal, "indexer_bulk", *id, json!({ "action": req.action, "name": name })).await?;
    }
    wrote?;
    Ok(Json(IndexerBulkResult { changed: ids, links_added }))
}

/// Link indexer `id` to every one of `instances` it has no link to yet, with the defaults of a new
/// link. How many were made.
async fn link_everywhere(
    st: &AppState,
    id: i64,
    instances: &[crate::db::library::InstanceRow],
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut added = 0;
    // Insert-only: a link saved meanwhile from the Instances page keeps its own settings (an
    // upsert after a read of which links exist reset it to the defaults below).
    for inst in instances {
        let settings = db::LinkSettings {
            tags_json: "[]",
            enabled: true,
            categories_json: "[]",
            enable_rss: true,
            enable_auto: true,
            enable_interactive: true,
            min_seeders: default_min_seeders(),
            priority: None,
            titles_expand: true,
        };
        if db::add_link(&st.db, id, inst.id, &settings, now).await? {
            added += 1;
        }
    }
    Ok(added)
}

// ---- test ----------------------------------------------------------------------------------

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexerTest {
    pub base_url: String,
    #[serde(default = "default_api_path")]
    pub api_path: String,
    /// Omit to test with the stored key of `indexer_id` (same URL and API path, and no new proxy under `allow_http`).
    pub api_key: Option<String>,
    #[serde(default)]
    pub allow_http: bool,
    pub indexer_id: Option<i64>,
    #[serde(default = "default_timeout")]
    pub timeout_s: i64,
    /// Test through this saved proxy, `null` directly; omit to use the one stored for `indexer_id`.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub proxy_id: Option<Option<i64>>,
    /// Test under Sonarr's name or predatarr's own; omit to use the choice stored for `indexer_id`.
    pub identify_as_sonarr: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub struct IndexerTestResult {
    pub ok: bool,
    pub code: Option<String>,
    pub message: Option<String>,
    pub caps: Option<CapsOut>,
}

fn fetch_message(e: &FetchError) -> &'static str {
    match e {
        FetchError::Unreachable | FetchError::Timeout => "predatarr could not reach the indexer.",
        FetchError::RateLimited(_) => {
            "The indexer refused the request: too many in a short time, or its limit is reached."
        }
        FetchError::Auth => "The indexer refused the API key.",
        FetchError::Status(_) | FetchError::Api(_) => "The indexer answered with an error.",
        FetchError::TooLarge => "The indexer's answer is too large.",
        FetchError::Invalid => "The answer is not a Newznab/Torznab capabilities document.",
        FetchError::LinkRefused(_) => "The indexer's download link was refused.",
    }
}

/// Fetch the indexer's capabilities now (not from the cache), then run one search to check the key.
#[utoipa::path(
    post, path = "/api/v1/indexers/test", tag = "indexers", request_body = IndexerTest,
    responses((status = 200, body = IndexerTestResult), (status = 400, body = ErrorBody)),
)]
pub async fn test_indexer(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<IndexerTest>,
) -> Result<Json<IndexerTestResult>, ApiError> {
    let url = validate_base_url(&req.base_url, req.allow_http).map_err(url_error)?;
    if !req.api_path.starts_with('/') || req.api_path.len() > 64 {
        return Err(ApiError::invalid("The API path must start with / and be at most 64 characters."));
    }
    if !(5..=25).contains(&req.timeout_s) {
        return Err(ApiError::invalid("The timeout must be 5–25 seconds."));
    }
    let existing = match req.indexer_id {
        Some(id) => Some(load_ix(&st, id).await?),
        None => None,
    };
    // `stored` only when the saved key is the one tested: a typed key is not saved yet.
    let (key, stored): (SecretString, Option<&IndexerRow>) = match (&req.api_key, &existing) {
        (Some(k), _) => {
            validate_key(k)?;
            (k.clone().into(), None)
        }
        (None, Some(row)) if row.base_url == url.as_str() && row.api_path == req.api_path => {
            let plain = st.key.decrypt(&row.api_key_enc, &db::api_key_aad(row.id)).map_err(ApiError::internal)?;
            (String::from_utf8(plain.to_vec()).map(SecretString::from).map_err(ApiError::internal)?, Some(row))
        }
        (None, Some(_)) => return Err(key_required()),
        (None, None) => return Err(key_required()),
    };
    let saved_proxy = existing.as_ref().and_then(|r| r.proxy_id);
    // The saved key goes only where it went before: through a new proxy, which sees the whole request
    // of a plain-http indexer, it needs to be typed again (as a new URL does). Over https it cannot.
    if let Some(Some(new)) = req.proxy_id
        && req.allow_http
        && stored.is_some()
        && saved_proxy != Some(new)
    {
        return Err(key_required());
    }
    let endpoint = match req.proxy_id.unwrap_or(saved_proxy) {
        Some(id) => Some(saved_endpoint(&st, id).await?),
        None => None,
    };
    let saved_name = existing.as_ref().is_some_and(|r| r.identify_as_sonarr);
    let as_sonarr = req.identify_as_sonarr.unwrap_or(saved_name);
    let identity =
        if as_sonarr { Identity::sonarr(db::sonarr_version(&st.db).await?.as_deref()) } else { Identity::default() };
    let http = st
        .indexers
        .client_via(endpoint.as_ref().map(|e| e.url()))
        .ok_or_else(|| ApiError::invalid("The proxy is not usable."))?;
    let target = Target {
        client: Caller { http, identity },
        base: url.clone(),
        api_path: req.api_path.clone(),
        key,
        timeout: std::time::Duration::from_secs(req.timeout_s as u64),
    };
    Ok(Json(match st.indexers.probe(&target).await {
        Ok(caps) => {
            // A good answer from the stored connection (saved key, saved proxy, saved name) clears
            // its backoff and a refused key.
            if req.proxy_id.is_none()
                && as_sonarr == saved_name
                && let Some(row) = stored.filter(|r| r.base_url == url.as_str() && r.api_path == req.api_path)
            {
                let now = crate::now();
                if let Ok(json) = serde_json::to_string(&caps) {
                    db::put_caps(&st.db, row.id, &json, now).await?;
                }
                db::record_ok(&st.db, row.id, now).await?;
                st.indexers.forget_backoff(row.id);
                st.indexers.invalidate_auth();
            }
            IndexerTestResult { ok: true, code: None, message: None, caps: Some(CapsOut::from(&caps)) }
        }
        Err(e) => IndexerTestResult {
            ok: false,
            code: Some(e.code().to_owned()),
            message: Some(fetch_message(&e).to_owned()),
            caps: None,
        },
    }))
}

// ---- links ---------------------------------------------------------------------------------

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkIn {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Newznab category ids the instance may search; empty = all of the indexer's.
    #[serde(default)]
    pub categories: Vec<u32>,
    #[serde(default = "default_true")]
    pub enable_rss: bool,
    #[serde(default = "default_true")]
    pub enable_auto: bool,
    #[serde(default = "default_true")]
    pub enable_interactive: bool,
    /// 0–1000, torrent indexers only.
    #[serde(default = "default_min_seeders")]
    pub min_seeders: i64,
    /// 1–50; omit to use the indexer's priority.
    pub priority: Option<i64>,
    /// Up to 10 tag labels: lowercase letters, digits and hyphens.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Let language titles add text searches here, if the instance has them on.
    #[serde(default = "default_true")]
    pub titles_expand: bool,
}

fn default_min_seeders() -> i64 {
    1
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/indexers", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = [LinkOut]), (status = 404, body = ErrorBody)),
)]
pub async fn list_links(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<Vec<LinkOut>>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(db::links_for_instance(&st.db, inst.id).await?.into_iter().map(link_out).collect()))
}

#[utoipa::path(
    put, path = "/api/v1/instances/{id}/indexers/{indexer_id}", tag = "indexers",
    params(("id" = i64, Path), ("indexer_id" = i64, Path)), request_body = LinkIn,
    responses((status = 200, body = LinkOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_link(
    State(st): State<AppState>,
    principal: Principal,
    Path((id, indexer_id)): Path<(i64, i64)>,
    ApiJson(req): ApiJson<LinkIn>,
) -> Result<Json<LinkOut>, ApiError> {
    let inst = load(&st, id).await?;
    let ix = load_ix(&st, indexer_id).await?;
    if req.categories.len() > MAX_LINK_CATEGORIES || req.categories.iter().any(|c| *c == 0 || *c > 999_999) {
        return Err(ApiError::invalid("Give at most 64 category ids between 1 and 999999."));
    }
    let mut cats = req.categories.clone();
    cats.sort_unstable();
    cats.dedup();
    let json = serde_json::to_string(&cats).map_err(ApiError::internal)?;
    if !(0..=1000).contains(&req.min_seeders) || req.priority.is_some_and(|p| !(1..=50).contains(&p)) {
        return Err(ApiError::invalid("Minimum seeders is 0–1000 and the priority 1–50."));
    }
    if req.tags.len() > 10
        || req.tags.iter().any(|t| {
            t.is_empty()
                || t.len() > 32
                || !t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err(ApiError::invalid("Tags are up to 10 labels of lowercase letters, digits and hyphens."));
    }
    let mut tags = req.tags.clone();
    tags.sort();
    tags.dedup();
    let tags_json = serde_json::to_string(&tags).map_err(ApiError::internal)?;
    let settings = db::LinkSettings {
        tags_json: &tags_json,
        enabled: req.enabled,
        categories_json: &json,
        enable_rss: req.enable_rss,
        enable_auto: req.enable_auto,
        enable_interactive: req.enable_interactive,
        min_seeders: req.min_seeders,
        priority: req.priority,
        titles_expand: req.titles_expand,
    };
    db::put_link(&st.db, ix.id, inst.id, &settings, crate::now()).await?;
    audit(&st, &principal, "indexer_linked", inst.id, json!({ "indexer": ix.id, "enabled": req.enabled })).await?;
    st.indexers.request_sync();
    let link = db::get_link(&st.db, ix.id, inst.id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(Json(link_out(link)))
}

#[utoipa::path(
    delete, path = "/api/v1/instances/{id}/indexers/{indexer_id}", tag = "indexers",
    params(("id" = i64, Path), ("indexer_id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_link(
    State(st): State<AppState>,
    principal: Principal,
    Path((id, indexer_id)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    let inst = load(&st, id).await?;
    if !db::delete_link(&st.db, valid_id(indexer_id)?, inst.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(&st, &principal, "indexer_unlinked", inst.id, json!({ "indexer": indexer_id })).await?;
    st.indexers.request_sync();
    Ok(StatusCode::NO_CONTENT)
}

// ---- proxy key -----------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct ProxyKeyStatus {
    pub configured: bool,
    pub rotated_at: Option<i64>,
    pub last_used_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct ProxyKeyOut {
    /// Shown once. Enter it as the API key of the Torznab/Newznab indexer in the *arr.
    pub proxy_key: String,
    pub rotated_at: i64,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/proxy-key", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = ProxyKeyStatus), (status = 404, body = ErrorBody)),
)]
pub async fn proxy_key_status(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ProxyKeyStatus>, ApiError> {
    let inst = load(&st, id).await?;
    let row = db::get_proxy_key(&st.db, inst.id).await?;
    Ok(Json(ProxyKeyStatus {
        configured: row.is_some(),
        rotated_at: row.as_ref().map(|r| r.rotated_at),
        last_used_at: row.and_then(|r| r.last_used_at),
    }))
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ProxyKeyRotate {
    /// Only create a first key: when the instance has one already (a sync makes it when there is
    /// none), answer 409 `key_exists` and leave that key alone.
    #[serde(default)]
    pub create_only: bool,
}

/// Create or replace the key this instance presents to `/torznab`. The old key stops working at
/// once. Without a body, or with `null`, it does what `{"create_only": false}` does.
#[utoipa::path(
    post, path = "/api/v1/instances/{id}/proxy-key/rotate", tag = "indexers", params(("id" = i64, Path)),
    request_body = Option<ProxyKeyRotate>,
    responses((status = 200, body = ProxyKeyOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn rotate_proxy_key(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJsonOrDefault(req): ApiJsonOrDefault<ProxyKeyRotate>,
) -> Result<Json<ProxyKeyOut>, ApiError> {
    let inst = load(&st, id).await?;
    let key = crate::secrets::random_token();
    let key_enc = st.key.encrypt(key.as_bytes(), &db::proxy_key_aad(inst.id));
    let now = crate::now();
    if req.create_only {
        if !db::add_proxy_key(&st.db, inst.id, &key_enc, now).await? {
            return Err(ApiError::new(StatusCode::CONFLICT, "key_exists", "This instance has a key already."));
        }
        audit(&st, &principal, "proxy_key_created", inst.id, json!({})).await?;
    } else {
        db::put_proxy_key(&st.db, inst.id, &key_enc, now).await?;
        audit(&st, &principal, "proxy_key_rotated", inst.id, json!({})).await?;
    }
    st.indexers.request_sync();
    Ok(Json(ProxyKeyOut { proxy_key: key, rotated_at: now }))
}

// ---- index sync ----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SyncLevel {
    Off,
    AddRemove,
    Full,
}

impl From<SyncLevel> for Level {
    fn from(l: SyncLevel) -> Self {
        match l {
            SyncLevel::Off => Level::Off,
            SyncLevel::AddRemove => Level::AddRemove,
            SyncLevel::Full => Level::Full,
        }
    }
}

impl From<Level> for SyncLevel {
    fn from(l: Level) -> Self {
        match l {
            Level::Off => SyncLevel::Off,
            Level::AddRemove => SyncLevel::AddRemove,
            Level::Full => SyncLevel::Full,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SyncSettingsOut {
    pub level: SyncLevel,
    /// The origin the *arr reaches predatarr at, e.g. `https://predatarr:9797`.
    pub proxy_url: Option<String>,
    pub drift_check_hours: i64,
    /// Clear cached searches for an item right before a hunt searches for it.
    pub purge_before_hunt: bool,
    pub last_run_at: Option<i64>,
    pub last_result: Option<Value>,
}

impl SyncSettingsOut {
    fn from_row(r: Option<db::SyncRow>) -> Self {
        match r {
            Some(r) => Self {
                level: Level::parse(&r.level).into(),
                proxy_url: r.proxy_url,
                drift_check_hours: r.drift_check_hours,
                purge_before_hunt: r.purge_before_hunt,
                last_run_at: r.last_run_at,
                last_result: r.last_result_json.and_then(|j| serde_json::from_str(&j).ok()),
            },
            None => Self {
                level: SyncLevel::Off,
                proxy_url: None,
                drift_check_hours: 6,
                purge_before_hunt: true,
                last_run_at: None,
                last_result: None,
            },
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SyncSettingsIn {
    pub level: SyncLevel,
    /// Required unless the level is `off`.
    pub proxy_url: Option<String>,
    #[serde(default = "default_drift")]
    pub drift_check_hours: i64,
    #[serde(default = "default_true")]
    pub purge_before_hunt: bool,
}

fn default_drift() -> i64 {
    6
}

fn sync_error(e: SyncError) -> ApiError {
    match e {
        SyncError::NotFound => ApiError::NOT_FOUND,
        SyncError::ProxyUrl => ApiError::new(
            StatusCode::BAD_REQUEST,
            "proxy_url_required",
            "Set the address the *arr reaches predatarr at (for example https://predatarr:9797).",
        ),
        SyncError::Off => ApiError::new(StatusCode::CONFLICT, "sync_off", "Index sync is off for this instance."),
        SyncError::ConfirmRequired { .. } => ApiError::new(
            StatusCode::CONFLICT,
            "sync_confirm_required",
            "This sync would delete many entries. Review the preview and confirm.",
        ),
        SyncError::Arr(code) => {
            ApiError::new(StatusCode::BAD_GATEWAY, code, "The instance could not be read or written.")
        }
        SyncError::Internal => ApiError::INTERNAL,
    }
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/indexer-sync", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = SyncSettingsOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_sync_settings(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<SyncSettingsOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(SyncSettingsOut::from_row(db::get_sync(&st.db, inst.id).await?)))
}

#[utoipa::path(
    put, path = "/api/v1/instances/{id}/indexer-sync", tag = "indexers", params(("id" = i64, Path)),
    request_body = SyncSettingsIn,
    responses((status = 200, body = SyncSettingsOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_sync_settings(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<SyncSettingsIn>,
) -> Result<Json<SyncSettingsOut>, ApiError> {
    let inst = load(&st, id).await?;
    if !(1..=168).contains(&req.drift_check_hours) {
        return Err(ApiError::invalid("The drift check interval is 1–168 hours."));
    }
    let level: Level = req.level.into();
    let proxy_url = match req.proxy_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => Some(valid_proxy_url(u).ok_or_else(|| {
            ApiError::invalid("The address is not a valid http(s) URL without credentials or query.")
        })?),
        None if level != Level::Off => return Err(sync_error(SyncError::ProxyUrl)),
        None => None,
    };
    db::put_sync(
        &st.db,
        inst.id,
        level.as_str(),
        proxy_url.as_deref(),
        req.drift_check_hours,
        req.purge_before_hunt,
        crate::now(),
    )
    .await?;
    audit(&st, &principal, "indexer_sync_configured", inst.id, json!({ "level": level.as_str() })).await?;
    st.indexers.request_sync();
    Ok(Json(SyncSettingsOut::from_row(db::get_sync(&st.db, inst.id).await?)))
}

#[derive(Serialize, ToSchema)]
pub struct PlannedAction {
    /// `create`, `update` or `delete`.
    pub action: String,
    pub name: String,
    /// The protocol of the combined entry (`torrent` or `usenet`); empty for an old per-indexer
    /// entry that a combined one replaces or that is no longer wanted.
    pub entry: String,
    /// The indexers the entry stands for (create, update).
    pub indexer_ids: Vec<i64>,
    /// The *arr's id of the entry (update, delete).
    pub arr_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct SyncPreview {
    /// The instance's level; at `off` the actions show what `full` would do.
    pub level: SyncLevel,
    pub actions: Vec<PlannedAction>,
    /// Entries predatarr manages that already are as wanted.
    pub in_sync: usize,
    /// Names of the *arr's entries predatarr did not create. It never touches them.
    pub unmanaged: Vec<String>,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/indexer-sync/preview", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = SyncPreview), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn sync_preview(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<SyncPreview>, ApiError> {
    let inst = load(&st, id).await?;
    let p = st.indexers.sync_preview(inst.id).await.map_err(sync_error)?;
    let actions = p
        .plan
        .actions
        .iter()
        .map(|a| match a {
            Action::Create { spec } => PlannedAction {
                action: "create".into(),
                name: spec.name.clone(),
                entry: spec.key.clone(),
                indexer_ids: spec.indexer_ids.clone(),
                arr_id: None,
            },
            Action::Update { id, spec } => PlannedAction {
                action: "update".into(),
                name: spec.name.clone(),
                entry: spec.key.clone(),
                indexer_ids: spec.indexer_ids.clone(),
                arr_id: Some(*id),
            },
            Action::Delete { id, name, .. } => PlannedAction {
                action: "delete".into(),
                name: name.clone(),
                entry: String::new(),
                indexer_ids: Vec::new(),
                arr_id: Some(*id),
            },
        })
        .collect();
    Ok(Json(SyncPreview { level: p.level.into(), actions, in_sync: p.plan.in_sync, unmanaged: p.plan.unmanaged }))
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SyncRun {
    /// Needed when the sync would delete more than half of the managed entries.
    #[serde(default)]
    pub confirm_deletes: bool,
}

#[derive(Serialize, ToSchema)]
pub struct SyncEntryOut {
    pub name: String,
    pub action: String,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct SyncResultOut {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    pub failed: usize,
    pub entries: Vec<SyncEntryOut>,
}

#[utoipa::path(
    post, path = "/api/v1/instances/{id}/indexer-sync", tag = "indexers", params(("id" = i64, Path)),
    request_body = SyncRun,
    responses((status = 200, body = SyncResultOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn run_sync(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<SyncRun>,
) -> Result<Json<SyncResultOut>, ApiError> {
    let inst = load(&st, id).await?;
    let r = st.indexers.sync_apply(inst.id, req.confirm_deletes).await.map_err(sync_error)?;
    audit(
        &st,
        &principal,
        "indexer_sync_run",
        inst.id,
        json!({ "created": r.created, "updated": r.updated, "deleted": r.deleted, "failed": r.failed }),
    )
    .await?;
    Ok(Json(SyncResultOut {
        created: r.created,
        updated: r.updated,
        deleted: r.deleted,
        failed: r.failed,
        entries: r
            .entries
            .into_iter()
            .map(|e| SyncEntryOut { name: e.name, action: e.action.to_owned(), ok: e.ok, error: e.error })
            .collect(),
    }))
}

// ---- usage ---------------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct UsageQuery {
    /// How many days back, 1–365 (default 30).
    pub days: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct UsageDay {
    /// Start of the UTC day (Unix seconds).
    pub day_start: i64,
    /// Queries that reached the indexer.
    pub queries: i64,
    /// Answers served from the cache.
    pub cache_hits: i64,
    /// Older answers served because the indexer failed.
    pub stale_served: i64,
    /// Release files fetched from the indexer.
    pub grabs: i64,
    pub errors: i64,
    /// Usenet releases checked for completeness before the *arr got them, refused as incomplete, and
    /// let through unchecked (spec §5.8).
    pub grab_checks: i64,
    pub grab_incomplete: i64,
    pub grab_unchecked: i64,
    /// Grabs refused for the download limit that another linked indexer served (spec §5.9).
    pub grab_elsewhere: i64,
}

#[derive(Serialize, ToSchema)]
pub struct UsageOut {
    pub queries_per_day: Option<i64>,
    pub grabs_per_day: Option<i64>,
    pub days: Vec<UsageDay>,
}

#[utoipa::path(
    get, path = "/api/v1/indexers/{id}/usage", tag = "indexers", params(("id" = i64, Path), UsageQuery),
    responses((status = 200, body = UsageOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn indexer_usage(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<UsageOut>, ApiError> {
    let row = load_ix(&st, id).await?;
    st.flush_indexers_for_read().await;
    let days = q.days.unwrap_or(30);
    if !(1..=365).contains(&days) {
        return Err(ApiError::invalid("days must be 1–365."));
    }
    let from = db::day_of(crate::now()) - days + 1;
    let rows = db::usage_since(&st.db, row.id, from).await?;
    Ok(Json(UsageOut {
        queries_per_day: row.queries_per_day,
        grabs_per_day: row.grabs_per_day,
        days: rows
            .into_iter()
            .map(|u| UsageDay {
                day_start: u.day * 86_400,
                queries: u.queries,
                cache_hits: u.cache_hits,
                stale_served: u.stale_served,
                grabs: u.grabs,
                errors: u.errors,
                grab_checks: u.grab_checks,
                grab_incomplete: u.grab_incomplete,
                grab_unchecked: u.grab_unchecked,
                grab_elsewhere: u.grab_elsewhere,
            })
            .collect(),
    }))
}

// ---- what each indexer alone brought --------------------------------------------------------

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct OverlapQuery {
    /// Days to cover, ending now: 1–365, default 30.
    pub days: Option<i64>,
    /// Only downloads of this instance; default all.
    pub instance: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct OverlapWithOut {
    pub indexer_id: i64,
    /// `null` for an indexer deleted since.
    pub name: Option<String>,
    /// Downloads of the row's indexer this one offered too.
    pub grabs: i64,
}

#[derive(Serialize, ToSchema)]
pub struct IndexerOverlapOut {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    /// Releases the *arr downloaded from this indexer.
    pub grabs: i64,
    /// Of those, releases no other indexer offered in the same answer.
    pub only_here: i64,
    /// Releases another indexer offered too.
    pub elsewhere: i64,
    /// Releases no kept answer named, so who else had them is not known.
    pub unknown: i64,
    /// Downloads of a hunt that fixed their item.
    pub fixed: i64,
    /// Of those, releases no other indexer offered.
    pub fixed_only_here: i64,
    /// The other indexers that had the most of these downloads too, at most three.
    pub with: Vec<OverlapWithOut>,
}

#[derive(Serialize, ToSchema)]
pub struct OverlapOut {
    pub days: i64,
    /// When the first download on record was made (unix seconds); `null` while there is none.
    /// Later than the start of the range means the range is not covered whole.
    pub since: Option<i64>,
    pub indexers: Vec<IndexerOverlapOut>,
}

/// What each indexer alone brought (indexer-proxy spec §8.3.1).
#[utoipa::path(
    get, path = "/api/v1/indexers/overlap", tag = "indexers", params(OverlapQuery),
    responses((status = 200, body = OverlapOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn indexer_overlap(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<OverlapQuery>,
) -> Result<Json<OverlapOut>, ApiError> {
    use crate::db::grab_offers as odb;
    use crate::indexers::overlap;
    let days = q.days.unwrap_or(30);
    if !(1..=365).contains(&days) {
        return Err(ApiError::invalid("days must be 1–365."));
    }
    if let Some(id) = q.instance
        && crate::db::library::get_instance(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    st.flush_indexers_for_read().await;
    let now = crate::now();
    odb::settle(&st.db, now, &mut odb::Looked::default()).await?;
    let (from, to) = (now - days * 86_400, now + 1);
    let offers: Vec<overlap::Offer> = odb::between(&st.db, from, to, q.instance)
        .await?
        .into_iter()
        .map(|r| overlap::Offer {
            at: r.at,
            instance_id: r.instance_id,
            indexer_id: r.indexer_id,
            title: r.title,
            sent_title: r.sent_title,
            seen: r.seen,
            others: serde_json::from_str(&r.others).unwrap_or_default(),
        })
        .collect();
    let near = overlap::SAME_DOWNLOAD_SECS;
    let grabs: Vec<overlap::HuntGrab> = odb::hunt_grabs(&st.db, from - near, to + near, q.instance)
        .await?
        .into_iter()
        .map(|(instance_id, at, release, fixed)| overlap::HuntGrab { instance_id, at, release, fixed })
        .collect();
    let mut rows = overlap::summarize(&offers, &grabs);
    let list = db::list(&st.db).await?;
    let names: HashMap<i64, String> = list.iter().map(|r| (r.id, r.name.clone())).collect();
    let indexers = list
        .into_iter()
        .map(|r| {
            let o = rows.remove(&r.id).unwrap_or_default();
            IndexerOverlapOut {
                id: r.id,
                name: r.name,
                enabled: r.enabled,
                grabs: o.grabs,
                only_here: o.only_here,
                elsewhere: o.elsewhere,
                unknown: o.unknown,
                fixed: o.fixed,
                fixed_only_here: o.fixed_only_here,
                with: o
                    .with
                    .into_iter()
                    .map(|(indexer_id, grabs)| OverlapWithOut {
                        indexer_id,
                        name: names.get(&indexer_id).cloned(),
                        grabs,
                    })
                    .collect(),
            }
        })
        .collect();
    Ok(Json(OverlapOut { days, since: odb::recorded_since(&st.db, q.instance).await?, indexers }))
}

// ---- statistics ----------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct StatsQuery {
    /// How many days back, 1–365 (default 30).
    pub days: Option<i64>,
    /// Hours to cover instead of days, ending with the current hour (UTC): 1–168. Each entry of
    /// `days` is then one hour.
    pub hours: Option<i64>,
}

/// The hourly view reaches back a week; hourly rows are kept 31 days, for the limit estimates.
const STATS_MAX_HOURS: i64 = 168;
/// The limit estimates look at this many days of hourly rows, whatever the range.
const LIMIT_DAYS: i64 = 30;

/// Response times of successful calls, in milliseconds; `null` when there were none.
#[derive(Serialize, ToSchema)]
pub struct LatencyOut {
    pub avg_ms: Option<i64>,
    /// Estimated from a histogram, within the bucket the value falls in.
    pub p50_ms: Option<i64>,
    pub p95_ms: Option<i64>,
    pub max_ms: Option<i64>,
}

impl From<stats::Latency> for LatencyOut {
    fn from(l: stats::Latency) -> Self {
        Self { avg_ms: l.avg_ms, p50_ms: l.p50_ms, p95_ms: l.p95_ms, max_ms: l.max_ms }
    }
}

#[derive(Serialize, ToSchema)]
pub struct KindStatsOut {
    /// `caps`, `rss`, `search` or `grab` (a release file download).
    pub kind: String,
    /// Upstream calls that worked, and that failed.
    pub ok: i64,
    pub failed: i64,
    pub latency: LatencyOut,
}

#[derive(Serialize, ToSchema)]
pub struct ErrorCountOut {
    /// `timeout`, `indexer_unreachable`, `indexer_rate_limited`, `indexer_auth_failed`, ...
    pub code: String,
    pub count: i64,
}

#[derive(Serialize, ToSchema)]
pub struct StatsDayOut {
    /// The UTC day, `YYYY-MM-DD`; `YYYY-MM-DDTHH` for an hour.
    pub date: String,
    /// Queries that reached the indexer, and answers served from the cache instead.
    pub queries: i64,
    pub cache_hits: i64,
    pub stale_served: i64,
    pub grabs: i64,
    /// Searches (not grabs) that failed upstream.
    pub failed: i64,
    /// Response times of that day's (or hour's) successful searches.
    pub avg_ms: Option<i64>,
    pub p95_ms: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct IndexerStatsOut {
    pub id: i64,
    pub name: String,
    pub protocol: Protocol,
    pub enabled: bool,
    /// `ok`, `degraded` or `disabled`, now.
    pub state: String,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    /// Totals over the range, from the usage counters.
    pub queries: i64,
    pub cache_hits: i64,
    pub stale_served: i64,
    pub grabs: i64,
    /// Upstream searches (caps, RSS, search) that worked and that failed.
    pub searches_ok: i64,
    pub searches_failed: i64,
    /// Response times of the successful searches.
    pub latency: LatencyOut,
    /// Releases in successful RSS and search answers, how many such answers, and how many were empty.
    pub results: i64,
    pub answers: i64,
    pub empty_answers: i64,
    pub by_kind: Vec<KindStatsOut>,
    /// Failed calls by reason, most frequent first.
    pub errors: Vec<ErrorCountOut>,
    /// One entry per day (or hour) in the range, oldest first, the current one last.
    pub days: Vec<StatsDayOut>,
    /// The completeness check of Usenet grabs (spec §5.8) over the range, counted per UTC day (an
    /// hourly range counts the days it touches).
    pub grab_check: GrabCheckOut,
    /// Grabs refused for this indexer's download limit that another linked indexer served
    /// (spec §5.9), counted per UTC day like `grab_check`.
    pub grabs_elsewhere: i64,
    /// The indexer's 24-hour limits as its answers suggest, over the last `limit_days`.
    pub limits: IndexerLimitsOut,
}

/// Usenet releases checked before the *arr got them (spec §5.8).
#[derive(Serialize, ToSchema, Default)]
pub struct GrabCheckOut {
    /// Releases whose articles were asked about and decided.
    pub checked: i64,
    /// Releases refused as incomplete (a repeat inside the remembered time counts again).
    pub incomplete: i64,
    /// Releases that went through unchecked: the providers did not answer in time or could not be used.
    pub unchecked: i64,
}

/// One 24-hour limit, estimated from the times the indexer said it was reached (spec §8.3).
#[derive(Serialize, ToSchema)]
pub struct IndexerLimitOut {
    /// predatarr's own daily cap for these calls, if one is set.
    pub configured: Option<i64>,
    /// Times the indexer said the limit was reached; consecutive limited hours count once.
    pub hits: i64,
    /// Calls predatarr made in the 24 hours up to a hit: the median, the fewest and the most.
    /// `null` without a hit whose 24 hours lie in the data.
    pub estimate: Option<i64>,
    pub low: Option<i64>,
    pub high: Option<i64>,
    /// Unix time of the start of the hour of the latest hit.
    pub last_hit_at: Option<i64>,
    /// The most calls in any 24 hours: never limited, the limit is at least this.
    pub peak_24h: i64,
}

impl IndexerLimitOut {
    fn new(e: stats::LimitEstimate, configured: Option<i64>) -> Self {
        Self {
            configured,
            hits: e.hits,
            estimate: e.estimate,
            low: e.low,
            high: e.high,
            last_hit_at: e.last_hit_hour.map(|h| h * 3_600),
            peak_24h: e.peak_24h,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct IndexerLimitsOut {
    /// API calls: caps, RSS and searches.
    pub searches: IndexerLimitOut,
    /// Release file downloads.
    pub downloads: IndexerLimitOut,
}

#[derive(Serialize, ToSchema)]
pub struct StatsOut {
    /// Days covered; an hourly range is rounded up to whole days.
    pub days: i64,
    /// The hours covered when asked for hours.
    pub hours: Option<i64>,
    /// `day` or `hour`: the span of each entry of an indexer's `days`.
    pub granularity: String,
    /// Days of hourly rows the limit estimates look at.
    pub limit_days: i64,
    pub indexers: Vec<IndexerStatsOut>,
}

#[utoipa::path(
    get, path = "/api/v1/indexers/stats", tag = "indexers", params(StatsQuery),
    responses((status = 200, body = StatsOut), (status = 400, body = ErrorBody)),
)]
pub async fn indexer_stats(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<StatsQuery>,
) -> Result<Json<StatsOut>, ApiError> {
    let hours = match (q.days, q.hours) {
        (Some(_), Some(_)) => return Err(ApiError::invalid("Give days or hours, not both.")),
        (_, Some(h)) if !(1..=STATS_MAX_HOURS).contains(&h) => {
            return Err(ApiError::invalid("hours must be 1–168."));
        }
        (d, None) if !(1..=365).contains(&d.unwrap_or(30)) => return Err(ApiError::invalid("days must be 1–365.")),
        (_, h) => h,
    };
    st.flush_indexers_for_read().await;
    let now = crate::now();
    let this_hour = db::hour_of(now);
    let limit_from = this_hour - LIMIT_DAYS * 24 + 1;
    let hourly = db::calls_since_hour(&st.db, limit_from).await?;
    let mut limits = stats::limits(&hourly, limit_from);
    // The range: its first and last period, the call rows and the usage rows keyed by period.
    let (first, last, rows, usage_rows) = match hours {
        Some(h) => {
            let first = this_hour - h + 1;
            let rows: Vec<_> = hourly.into_iter().filter(|r| r.period >= first).collect();
            (first, this_hour, rows, db::usage_all_since_hour(&st.db, first).await?)
        }
        None => {
            let today = db::day_of(now);
            let first = today - q.days.unwrap_or(30) + 1;
            (first, today, db::calls_since(&st.db, first).await?, db::usage_all_since(&st.db, first).await?)
        }
    };
    let check_from = if hours.is_some() { first.div_euclid(24) } else { first };
    let mut checks = db::grab_checks_since(&st.db, check_from).await?;
    let mut calls = stats::summarize(&rows);
    let mut usage: HashMap<(i64, i64), db::IndexerUsageRow> =
        usage_rows.into_iter().map(|u| ((u.indexer_id, u.day), u)).collect();
    let indexers = db::list(&st.db)
        .await?
        .into_iter()
        .map(|r| {
            let c = calls.remove(&r.id).unwrap_or_default();
            let l = limits.remove(&r.id).unwrap_or_default();
            let (checked, incomplete, unchecked, elsewhere) = checks.remove(&r.id).unwrap_or_default();
            let mut total = db::IndexerUsageRow::default();
            let days = (first..=last)
                .map(|n| {
                    let mut u = usage.remove(&(r.id, n)).unwrap_or_default();
                    let d = c.by_period.get(&n).cloned().unwrap_or_default();
                    if hours.is_some() {
                        // Hourly queries and grabs are the calls that reached the indexer.
                        u.queries = d.ok.calls + d.failed;
                        u.grabs = d.grabs;
                    }
                    total.queries += u.queries;
                    total.cache_hits += u.cache_hits;
                    total.stale_served += u.stale_served;
                    total.grabs += u.grabs;
                    let lat = d.ok.summary();
                    StatsDayOut {
                        date: if hours.is_some() { hour_of(n) } else { date_of(n) },
                        queries: u.queries,
                        cache_hits: u.cache_hits,
                        stale_served: u.stale_served,
                        grabs: u.grabs,
                        failed: d.failed,
                        avg_ms: lat.avg_ms,
                        p95_ms: lat.p95_ms,
                    }
                })
                .collect();
            let mut errors: Vec<ErrorCountOut> =
                c.errors.into_iter().map(|(code, count)| ErrorCountOut { code, count }).collect();
            errors.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.code.cmp(&b.code)));
            IndexerStatsOut {
                id: r.id,
                name: r.name,
                protocol: Protocol::parse(&r.protocol),
                enabled: r.enabled,
                state: r.state,
                last_ok_at: r.last_ok_at,
                last_error: r.last_error,
                queries: total.queries,
                cache_hits: total.cache_hits,
                stale_served: total.stale_served,
                grabs: total.grabs,
                searches_ok: c.queries.calls,
                searches_failed: c.queries_failed,
                latency: c.queries.summary().into(),
                results: c.results,
                answers: c.answers,
                empty_answers: c.empty,
                by_kind: c
                    .by_kind
                    .into_iter()
                    .map(|(kind, k)| KindStatsOut {
                        kind: kind.to_owned(),
                        ok: k.ok.calls,
                        failed: k.failed,
                        latency: k.ok.summary().into(),
                    })
                    .collect(),
                errors,
                days,
                grab_check: GrabCheckOut { checked, incomplete, unchecked },
                grabs_elsewhere: elsewhere,
                limits: IndexerLimitsOut {
                    searches: IndexerLimitOut::new(l.searches, r.queries_per_day),
                    downloads: IndexerLimitOut::new(l.downloads, r.grabs_per_day),
                },
            }
        })
        .collect();
    Ok(Json(StatsOut {
        days: hours.map_or(q.days.unwrap_or(30), |h| (h + 23) / 24),
        hours,
        granularity: if hours.is_some() { "hour" } else { "day" }.to_owned(),
        limit_days: LIMIT_DAYS,
        indexers,
    }))
}

// ---- answer statistics -----------------------------------------------------------------------

/// The longest range of hourly answer statistics (they are kept a little longer).
const MAX_ANSWER_HOURS: i64 = 720;

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct AnswersQuery {
    /// Hours to cover, ending with the current hour (UTC): 1–720, default 24.
    pub hours: Option<i64>,
    /// Only answers to this instance; default all.
    pub instance: Option<i64>,
    /// Only answers for this indexer; default all.
    pub indexer: Option<i64>,
}

/// Answers predatarr gave Radarr and Sonarr, by where they came from.
#[derive(Serialize, ToSchema)]
pub struct AnswerCountsOut {
    pub answers: i64,
    /// From the cache.
    pub hits: i64,
    /// From the indexer, and from a call another request had already started.
    pub misses: i64,
    pub coalesced: i64,
    /// An older copy, because the indexer failed.
    pub stale: i64,
    /// An error (the indexer failed or was backing off, with nothing cached).
    pub errors: i64,
    /// Releases sent back, removed by the release filter, and extra title searches made.
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
    /// predatarr's answer time, from the request arriving to the answer leaving, every answer.
    pub latency: LatencyOut,
    /// The same for answers from the cache, and for those that waited for the indexer.
    pub cached_latency: LatencyOut,
    pub upstream_latency: LatencyOut,
}

impl From<&stats::AnswerAgg> for AnswerCountsOut {
    fn from(a: &stats::AnswerAgg) -> Self {
        Self {
            answers: a.all.calls,
            hits: a.hits,
            misses: a.misses,
            coalesced: a.coalesced,
            stale: a.stale,
            errors: a.errors,
            releases: a.releases,
            filtered: a.filtered,
            extras: a.extras,
            latency: a.all.summary().into(),
            cached_latency: a.cached.summary().into(),
            upstream_latency: a.upstream.summary().into(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct AnswerHourOut {
    /// The UTC hour, `YYYY-MM-DDTHH`.
    pub date: String,
    pub hits: i64,
    pub misses: i64,
    pub coalesced: i64,
    pub stale: i64,
    pub errors: i64,
    /// Answer times of every answer that hour, and of the cache's and the indexer's answers.
    pub avg_ms: Option<i64>,
    pub p95_ms: Option<i64>,
    pub cached_avg_ms: Option<i64>,
    pub upstream_avg_ms: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct AnswerOriginOut {
    /// `hit`, `miss`, `coalesced`, `stale` or `error`.
    pub origin: String,
    pub answers: i64,
    pub latency: LatencyOut,
}

#[derive(Serialize, ToSchema)]
pub struct AnswerKindOut {
    /// `caps`, `rss` or `search`.
    pub kind: String,
    #[serde(flatten)]
    pub counts: AnswerCountsOut,
}

/// One instance or indexer.
#[derive(Serialize, ToSchema)]
pub struct AnswerGroupOut {
    pub id: i64,
    pub name: String,
    #[serde(flatten)]
    pub counts: AnswerCountsOut,
}

#[derive(Serialize, ToSchema)]
pub struct AnswersOut {
    pub hours: i64,
    pub totals: AnswerCountsOut,
    /// One entry per hour in the range, oldest first, the current hour last.
    pub series: Vec<AnswerHourOut>,
    /// Only origins that occurred, in the order hit, miss, coalesced, stale, error.
    pub by_origin: Vec<AnswerOriginOut>,
    pub by_kind: Vec<AnswerKindOut>,
    /// Instances and indexers with answers in the range, most answers first.
    pub by_instance: Vec<AnswerGroupOut>,
    pub by_indexer: Vec<AnswerGroupOut>,
}

fn groups(
    map: &std::collections::BTreeMap<i64, stats::AnswerAgg>,
    names: &HashMap<i64, String>,
) -> Vec<AnswerGroupOut> {
    let mut out: Vec<AnswerGroupOut> = map
        .iter()
        .filter_map(|(id, a)| Some(AnswerGroupOut { id: *id, name: names.get(id)?.clone(), counts: a.into() }))
        .collect();
    out.sort_by(|a, b| b.counts.answers.cmp(&a.counts.answers).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Smart indexing statistics (spec §8.4): every answer predatarr gave the *arr, per UTC hour.
#[utoipa::path(
    get, path = "/api/v1/indexers/answers", tag = "indexers", params(AnswersQuery),
    responses((status = 200, body = AnswersOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn indexer_answers(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<AnswersQuery>,
) -> Result<Json<AnswersOut>, ApiError> {
    let hours = q.hours.unwrap_or(24);
    if !(1..=MAX_ANSWER_HOURS).contains(&hours) {
        return Err(ApiError::invalid("hours must be 1–720."));
    }
    if let Some(id) = q.instance
        && crate::db::library::get_instance(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    if let Some(id) = q.indexer
        && db::get(&st.db, valid_id(id)?).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    st.flush_indexers_for_read().await;
    let (first, last) = crate::db::history::last_hours(crate::now(), hours);
    let s = stats::summarize_answers(&db::answers_since(&st.db, first, q.instance, q.indexer).await?);
    let instances: HashMap<i64, String> =
        crate::db::library::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let indexers: HashMap<i64, String> = db::list(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let empty = stats::AnswerAgg::default();
    let series = (first..=last)
        .map(|h| {
            let a = s.by_hour.get(&h).unwrap_or(&empty);
            let all = a.all.summary();
            AnswerHourOut {
                date: crate::http::routes::history::hour_of(h),
                hits: a.hits,
                misses: a.misses,
                coalesced: a.coalesced,
                stale: a.stale,
                errors: a.errors,
                avg_ms: all.avg_ms,
                p95_ms: all.p95_ms,
                cached_avg_ms: a.cached.summary().avg_ms,
                upstream_avg_ms: a.upstream.summary().avg_ms,
            }
        })
        .collect();
    let by_origin = stats::ORIGINS
        .into_iter()
        .filter_map(|o| {
            let h = s.by_origin.get(o)?;
            Some(AnswerOriginOut { origin: o.to_owned(), answers: h.calls, latency: h.summary().into() })
        })
        .collect();
    let by_kind = stats::QUERY_KINDS
        .into_iter()
        .filter_map(|k| Some(AnswerKindOut { kind: k.to_owned(), counts: s.by_kind.get(k)?.into() }))
        .collect();
    Ok(Json(AnswersOut {
        hours,
        totals: (&s.total).into(),
        series,
        by_origin,
        by_kind,
        by_instance: groups(&s.by_instance, &instances),
        by_indexer: groups(&s.by_indexer, &indexers),
    }))
}

// ---- request log (spec §8.5) -----------------------------------------------------------------

const MAX_REQUESTS_PAGE: i64 = 500;

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct RequestsQuery {
    /// Only requests for this indexer.
    pub indexer: Option<i64>,
    /// Only requests from this instance.
    pub instance: Option<i64>,
    /// `caps`, `rss`, `search` or `grab`.
    pub kind: Option<String>,
    /// `arr` (Radarr or Sonarr asked), `prefetch` (predatarr's own RSS fetch) or `manual` (a
    /// search or download from the manual search page). `client` (a tool with a client key).
    pub source: Option<String>,
    /// `hit`, `miss`, `coalesced`, `stale` or `error`.
    pub origin: Option<String>,
    /// Only answers that brought a release with this text in its title, as the indexer named it or
    /// as the *arr got it (1–200 characters). Searches what each *arr request got (§8.6), which is
    /// kept for the newest 3 000 requests of the last 7 days.
    pub release: Option<String>,
    /// Only failed requests with one of these error codes, comma-separated (at most 8), e.g.
    /// `indexer_error,indexer_timeout`.
    pub error: Option<String>,
    /// Leaves out failed requests with one of these error codes, comma-separated (at most 8), e.g.
    /// `query_limit_reached`: one indexer out of budget otherwise fills `origin=error`.
    pub skip_error: Option<String>,
    /// Only requests from this Unix second on.
    pub since: Option<i64>,
    /// Only requests older than this id: pass the last page's `next_before`.
    pub before: Option<i64>,
    /// 1–500, default 100.
    pub limit: Option<i64>,
}

/// One request predatarr answered on its Torznab endpoint, or one RSS prefetch it made.
#[derive(Serialize, ToSchema)]
pub struct RequestOut {
    pub id: i64,
    /// Unix seconds.
    pub at: i64,
    /// The *arr that asked; `null` for a prefetch.
    pub instance_id: Option<i64>,
    pub instance_name: Option<String>,
    pub indexer_id: i64,
    pub indexer_name: String,
    /// `caps`, `rss`, `search` or `grab`.
    pub kind: String,
    /// `arr`, `prefetch`, `manual` or `client`.
    pub source: String,
    /// The client key that asked, for source `client`.
    pub client: Option<String>,
    /// The validated request as predatarr understood it (`t=movie&cat=2000&imdbid=…`), never with
    /// a key; `null` for a grab and for a manual search, which stays anonymous.
    pub query: Option<String>,
    /// A grab's release title, as the *arr saw it; `null` for a manual search or download.
    pub title: Option<String>,
    /// `hit` (the cache, or for a grab the copy of the last few minutes), `miss` (the indexer),
    /// `coalesced`, `stale` or `error`.
    pub origin: String,
    /// Why, when `origin` is `error`: `indexer_unreachable`, `indexer_rate_limited` (the indexer
    /// refused, or is waited for after it did), `query_limit_reached` (the limit set here is spent, the
    /// indexer was not asked), `indexer_backing_off`, `grab_limit_reached`, …
    pub error: Option<String>,
    /// predatarr's time from the request arriving to the answer leaving.
    pub ms: i64,
    pub releases: i64,
    /// Releases the release filter removed, and extra title searches made.
    pub filtered: i64,
    pub extras: i64,
    /// The *arr request this answer was part of, while what it got is kept
    /// (`GET /indexers/requests/arr/{id}`).
    pub arr_request_id: Option<i64>,
}

fn request_out(r: db::RequestRow) -> RequestOut {
    RequestOut {
        id: r.id,
        at: r.at,
        instance_id: r.instance_id,
        instance_name: r.instance_name,
        indexer_id: r.indexer_id,
        indexer_name: r.indexer_name,
        kind: r.kind,
        source: r.source,
        query: r.query,
        title: r.title,
        origin: r.origin,
        error: r.error,
        ms: r.ms,
        releases: r.releases,
        filtered: r.filtered,
        extras: r.extras,
        arr_request_id: r.arr_request_id,
        client: r.client_name,
    }
}

#[derive(Serialize, ToSchema)]
pub struct RequestsOut {
    /// Newest first.
    pub requests: Vec<RequestOut>,
    /// Pass as `before` for the next (older) page; `null` on the last page.
    pub next_before: Option<i64>,
}

fn positive(v: Option<i64>, what: &'static str) -> Result<Option<i64>, ApiError> {
    match v {
        Some(n) if n < 1 => Err(ApiError::invalid(what)),
        other => Ok(other),
    }
}

fn one_of<'a>(v: &'a Option<String>, allowed: &[&str], what: &'static str) -> Result<Option<&'a str>, ApiError> {
    match v.as_deref() {
        Some(x) if !allowed.contains(&x) => Err(ApiError::invalid(what)),
        other => Ok(other),
    }
}

/// A comma-separated list of 1–8 error codes (`indexer_rate_limited`); none when absent. Codes are
/// not a closed set (each failure path names its own), so only their shape is checked.
fn error_codes<'a>(v: Option<&'a str>, what: &'static str) -> Result<Vec<&'a str>, ApiError> {
    let Some(v) = v else { return Ok(Vec::new()) };
    let codes: Vec<&str> = v.split(',').map(str::trim).collect();
    let code = |c: &&str| {
        (1..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if codes.len() > 8 || !codes.iter().all(code) {
        return Err(ApiError::invalid(match what {
            "error" => "error takes 1–8 comma-separated error codes, e.g. indexer_error.",
            _ => "skip_error takes 1–8 comma-separated error codes, e.g. indexer_rate_limited.",
        }));
    }
    Ok(codes)
}

/// The request log (spec §8.5): every query and grab Radarr and Sonarr sent through predatarr and
/// every RSS prefetch, newest first, with where the answer came from and how long it took. Keeps
/// the newest 100 000 requests of the last 30 days.
#[utoipa::path(
    get, path = "/api/v1/indexers/requests", tag = "indexers", params(RequestsQuery),
    responses((status = 200, body = RequestsOut), (status = 400, body = ErrorBody)),
)]
pub async fn indexer_requests(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<RequestsQuery>,
) -> Result<Json<RequestsOut>, ApiError> {
    let limit = q.limit.unwrap_or(100);
    if !(1..=MAX_REQUESTS_PAGE).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–500."));
    }
    let filter = db::RequestFilter {
        indexer: positive(q.indexer, "indexer must be an id.")?,
        instance: positive(q.instance, "instance must be an id.")?,
        kind: one_of(&q.kind, &["caps", "rss", "search", "grab"], "kind must be caps, rss, search or grab.")?,
        source: one_of(
            &q.source,
            &["arr", "prefetch", "manual", "client"],
            "source must be arr, prefetch, manual or client.",
        )?,
        origin: one_of(&q.origin, &stats::ORIGINS, "origin must be hit, miss, coalesced, stale or error.")?,
        release: match q.release.as_deref() {
            Some(t) if t.trim().is_empty() || t.chars().count() > 200 || t.chars().any(char::is_control) => {
                return Err(ApiError::invalid("release must be 1–200 characters of text."));
            }
            other => other.map(str::trim),
        },
        errors: error_codes(q.error.as_deref(), "error")?,
        skip_errors: error_codes(q.skip_error.as_deref(), "skip_error")?,
        since: match q.since {
            Some(s) if s < 0 => return Err(ApiError::invalid("since must be a Unix time in seconds.")),
            other => other,
        },
        before: positive(q.before, "before must be an id.")?,
    };
    st.flush_indexers_for_read().await;
    let rows = db::requests_list(&st.db, &filter, limit + 1).await?;
    let more = rows.len() as i64 > limit;
    let requests: Vec<RequestOut> = rows.into_iter().take(limit as usize).map(request_out).collect();
    let next_before = if more { requests.last().map(|r| r.id) } else { None };
    Ok(Json(RequestsOut { requests, next_before }))
}

/// An indexer behind a combined entry that was not asked.
#[derive(Serialize, ToSchema)]
pub struct SkippedOut {
    pub indexer_id: i64,
    /// `null` once the indexer is deleted.
    pub indexer_name: Option<String>,
    /// `rss_off` (the link's RSS is off), `search_off` (its searches are off), `categories` (the
    /// link has none of the categories asked for), `unsupported` (the indexer offers no such search),
    /// `no_title` (it cannot search by the ids sent and the item is not in the library).
    pub reason: String,
}

/// One release an indexer brought, and what predatarr did with it.
#[derive(Serialize, ToSchema)]
pub struct ReleaseOut {
    pub indexer_id: i64,
    pub indexer_name: Option<String>,
    /// The title as the indexer named it.
    pub title: String,
    /// The title the *arr got, when predatarr renamed it (language titles).
    pub sent_title: Option<String>,
    /// The title predatarr would give it, when the instance only logs renames.
    pub would_title: Option<String>,
    /// The title fits several library items, so it was left alone.
    pub title_ambiguous: bool,
    pub size: i64,
    pub seeders: Option<i64>,
    /// `sent`, or why not: `filtered` (the release filter), `min_seeders` (below the link's
    /// minimum), `no_link` (no download link could be made).
    pub decision: String,
    /// The filter rule behind `filtered` or a note: `quality_not_allowed`, `below_min_format_score`,
    /// `not_an_upgrade`, `size_limit`, `release_profile`.
    pub rule: Option<String>,
    /// The quality profile the rule was judged with.
    pub profile_id: Option<i64>,
    pub profile_name: Option<String>,
    /// On a sent release: `would_filter` (the filter only logs), `kept_guard` (the RSS guard kept
    /// it), `unsure` (a rule could not be decided), `filter_failed` (the filter could not judge).
    pub note: Option<String>,
}

/// What one *arr request got (spec §8.6).
#[derive(Serialize, ToSchema)]
pub struct ArrRequestOut {
    pub id: i64,
    pub at: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// `torrent` or `usenet` (the combined entries), or the id of the indexer whose own entry it was.
    pub entry: String,
    pub entry_name: String,
    /// `caps`, `rss` or `search`.
    pub kind: String,
    /// The request as the *arr sent it, validated (`t=movie&cat=2000&imdbid=…`); never a key.
    pub query: String,
    pub ms: i64,
    /// Why nothing was asked: `later_page` (a search comes whole on its first page).
    pub note: Option<String>,
    pub received: i64,
    pub sent: i64,
    pub filtered: i64,
    pub renamed: i64,
    /// Below a seeder minimum, or without a download link.
    pub dropped: i64,
    pub skipped: Vec<SkippedOut>,
    /// What each indexer asked answered (the request log rows).
    pub answers: Vec<RequestOut>,
    /// Every release, in the order the indexers brought them; at most 500.
    pub releases: Vec<ReleaseOut>,
    /// More releases came back than are kept; the counts cover all of them.
    pub truncated: bool,
}

/// What one *arr request got (spec §8.6): the request, each indexer's answer, the indexers left
/// out and why, and every release with what predatarr did to it (sent, renamed, filtered out and
/// by which rule). Kept for the newest 3 000 requests of the last 7 days.
#[utoipa::path(
    get, path = "/api/v1/indexers/requests/arr/{id}", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = ArrRequestOut), (status = 404, body = ErrorBody)),
)]
pub async fn arr_request(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ArrRequestOut>, ApiError> {
    if id < 1 {
        return Err(ApiError::NOT_FOUND);
    }
    st.flush_indexers_for_read().await;
    let Some(a) = db::arr_request_get(&st.db, id).await? else { return Err(ApiError::NOT_FOUND) };
    let answers: Vec<RequestOut> = db::arr_request_legs(&st.db, id).await?.into_iter().map(request_out).collect();
    let releases = db::arr_request_releases(&st.db, id).await?;
    let names: HashMap<i64, String> = db::list(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let cache = crate::db::library::get_cache(&st.db, a.instance_id).await?;
    let profiles: HashMap<i64, String> =
        crate::hunt::sync::Meta::from_cache(cache.as_ref()).profiles.into_iter().map(|p| (p.id, p.name)).collect();
    let entry_name = match a.entry.as_str() {
        crate::indexers::sync::TORRENT => "Torrent indexers".to_owned(),
        crate::indexers::sync::USENET => "Usenet indexers".to_owned(),
        other => other.parse::<i64>().ok().and_then(|i| names.get(&i).cloned()).unwrap_or_else(|| other.to_owned()),
    };
    let skipped: Vec<serde_json::Value> = serde_json::from_str(&a.skipped).unwrap_or_default();
    let skipped = skipped
        .iter()
        .filter_map(|v| {
            let indexer_id = v.get("indexer_id")?.as_i64()?;
            Some(SkippedOut {
                indexer_id,
                indexer_name: names.get(&indexer_id).cloned(),
                reason: v.get("reason")?.as_str()?.to_owned(),
            })
        })
        .collect();
    Ok(Json(ArrRequestOut {
        id: a.id,
        at: a.at,
        instance_id: a.instance_id,
        instance_name: a.instance_name,
        entry: a.entry,
        entry_name,
        kind: a.kind,
        query: a.query,
        ms: a.ms,
        note: a.note,
        received: a.received,
        sent: a.sent,
        filtered: a.filtered,
        renamed: a.renamed,
        dropped: a.dropped,
        skipped,
        answers,
        releases: releases
            .into_iter()
            .map(|r| ReleaseOut {
                indexer_id: r.indexer_id,
                indexer_name: r.indexer_name,
                title: r.title,
                sent_title: r.sent_title,
                would_title: r.would_title,
                title_ambiguous: r.title_ambiguous,
                size: r.size,
                seeders: r.seeders,
                decision: r.decision,
                rule: r.rule,
                profile_name: r.profile_id.and_then(|p| profiles.get(&p).cloned()),
                profile_id: r.profile_id,
                note: r.note,
            })
            .collect(),
        truncated: a.truncated,
    }))
}

// ---- cache ---------------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct CacheOut {
    pub entries: i64,
    pub bytes: i64,
    pub max_bytes: i64,
    /// Times a cached answer was served, over the entries that exist now.
    pub hits: i64,
    /// Cached answers older than this are deleted; `null` = each kind's own freshness only.
    pub max_age_minutes: Option<i64>,
}

#[utoipa::path(get, path = "/api/v1/cache", tag = "indexers", responses((status = 200, body = CacheOut)))]
pub async fn cache_stats(State(st): State<AppState>, _: Principal) -> Result<Json<CacheOut>, ApiError> {
    st.flush_indexers_for_read().await;
    let s = db::cache_stats(&st.db).await?;
    let max_age = db::cache_max_age(&st.db).await?;
    Ok(Json(CacheOut {
        entries: s.entries,
        bytes: s.bytes,
        max_bytes: MAX_CACHE_BYTES,
        hits: s.hits,
        max_age_minutes: max_age.map(|s| s / 60),
    }))
}

/// Maximum cache ages the API accepts, in minutes: one minute to 30 days.
pub const CACHE_MAX_AGE_MINUTES: std::ops::RangeInclusive<i64> = 1..=30 * 24 * 60;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CacheSettingsIn {
    /// 1–43200 minutes, or `null` for no maximum age.
    pub max_age_minutes: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct CacheSettingsOut {
    pub max_age_minutes: Option<i64>,
    /// Cached answers deleted because they were already older than the new maximum age.
    pub removed: u64,
}

#[utoipa::path(
    put, path = "/api/v1/cache/settings", tag = "indexers", request_body = CacheSettingsIn,
    responses((status = 200, body = CacheSettingsOut), (status = 400, body = ErrorBody)),
)]
pub async fn put_cache_settings(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<CacheSettingsIn>,
) -> Result<Json<CacheSettingsOut>, ApiError> {
    if let Some(m) = req.max_age_minutes
        && !CACHE_MAX_AGE_MINUTES.contains(&m)
    {
        return Err(ApiError::invalid("The maximum cache age must be 1 to 43200 minutes (30 days)."));
    }
    let max_age = req.max_age_minutes.map(|m| m * 60);
    let removed = db::set_cache_max_age(&st.db, max_age, crate::now()).await?;
    st.indexers.set_max_age(max_age);
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "cache_settings_changed",
        None,
        json!({ "max_age_minutes": req.max_age_minutes, "removed": removed }),
    )
    .await?;
    Ok(Json(CacheSettingsOut { max_age_minutes: req.max_age_minutes, removed }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PurgeIn {
    pub indexer_id: Option<i64>,
    /// `caps`, `rss` or `search`.
    pub kind: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PurgeOut {
    pub removed: u64,
}

#[utoipa::path(
    post, path = "/api/v1/cache/purge", tag = "indexers", request_body = PurgeIn,
    responses((status = 200, body = PurgeOut), (status = 400, body = ErrorBody)),
)]
pub async fn purge_cache(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<PurgeIn>,
) -> Result<Json<PurgeOut>, ApiError> {
    if let Some(k) = &req.kind
        && !["caps", "rss", "search"].contains(&k.as_str())
    {
        return Err(ApiError::invalid("The kind must be caps, rss or search."));
    }
    // An indexer deleted meanwhile (the purge form's choice outlives it) is no "removed 0".
    if let Some(id) = req.indexer_id
        && (id < 1 || db::get(&st.db, id).await?.is_none())
    {
        return Err(ApiError::invalid("That indexer does not exist (any more)."));
    }
    let removed = db::cache_purge(&st.db, req.indexer_id, req.kind.as_deref()).await?;
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "cache_purged",
        None,
        json!({ "indexer": req.indexer_id, "kind": req.kind, "removed": removed }),
    )
    .await?;
    Ok(Json(PurgeOut { removed }))
}
