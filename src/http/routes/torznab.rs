//! `/torznab/{instance}/{indexer}/…`: the Newznab/Torznab endpoint the *arr talk to
//! (docs/specs/indexer-proxy.md §5). Not part of the JSON API: its own credential (a per-instance
//! proxy key, or the unguessable download token), XML errors, never a session or predatarr API key.

use std::net::IpAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, HOST, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use subtle::ConstantTimeEq;

use crate::db::indexers::{self as db, IndexerRow, LinkRow, RequestAdd};
use crate::filter::service::Feed;
use crate::http::AppState;
use crate::http::auth::PeerIp;
use crate::http::error::RawResponse;
use crate::indexers::params::{Kind, Mode, ParamError, Query};
use crate::indexers::service::Answered;
use crate::indexers::stats;
use crate::indexers::upstream::{self, NZB_RULES, TORRENT_RULES};
use crate::indexers::xml::{self, Page};
use crate::indexers::{Origin, ProxyError};
use crate::settings::FilterMode;
use crate::titles::index::{Ctx as TitleCtx, Verdict as TitleVerdict};
use crate::titles::normalize::Scratch;
use crate::titles::plan;

const MAX_QUERY: usize = 4096;
/// Release files are kept this long, up to this size, so a retried grab is not a second grab.
const FILE_CACHE_SECS: i64 = 600;
const FILE_CACHE_MAX: usize = 8 * 1024 * 1024;
/// The *arr stops paging a search after this many results (release-filter spec §13 P2).
const ARR_MAX_RESULTS: u32 = 1000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/torznab/{instance}/{indexer}/api", get(api))
        .route("/torznab/{instance}/{indexer}/dl/{token}", get(download))
}

fn reply(status: StatusCode, body: String, extra: &[(&'static str, String)]) -> Response {
    let mut resp = (status, body).into_response();
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml; charset=utf-8"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    for (k, v) in extra {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(*k, v);
        }
    }
    resp.extensions_mut().insert(RawResponse);
    resp
}

fn xml_error(status: StatusCode, code: u16, description: &str) -> Response {
    reply(status, xml::error_xml(code, description), &[])
}

fn retry_error(status: StatusCode, description: &str, retry_after: u64) -> Response {
    reply(status, xml::error_xml(900, description), &[(RETRY_AFTER.as_str(), retry_after.max(1).to_string())])
}

/// Unknown instance, unknown or unlinked indexer and a wrong key all look the same.
fn denied() -> Response {
    xml_error(StatusCode::UNAUTHORIZED, 100, "Incorrect user credentials")
}

fn param_error(e: ParamError) -> Response {
    xml_error(StatusCode::BAD_REQUEST, e.code(), e.text())
}

/// What the *arr gets when predatarr cannot answer from the indexer: a valid, empty page. An error
/// would make the *arr mark the indexer failed and stop using it for minutes to hours (spec §12.4);
/// predatarr keeps the indexer's health itself (backoff, stale answers, the hunt's indexer gate).
fn unavailable(e: &ProxyError, ix: &IndexerRow, torrent: bool) -> Response {
    tracing::debug!(indexer = ix.id, error = ?e, "the indexer could not answer; the *arr gets an empty page");
    reply(StatusCode::OK, xml::page_xml(&Page::default(), torrent, |_| String::new()), &[stand_in()])
}

/// Marks an answer that stands in for one the indexer could not give.
fn stand_in() -> (&'static str, String) {
    ("x-predatarr-cache", "error".to_owned())
}

/// Caps when the indexer cannot be asked and nothing is cached: the last ones it gave, else plain
/// text search in the link's categories (what the *arr assumes of an indexer without caps).
fn fallback_caps(ix: &IndexerRow, allowed: &[u32]) -> xml::Caps {
    if let Some(caps) = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok()) {
        return caps;
    }
    let mode = |name: &str, params: &[&str]| xml::Mode {
        name: name.to_owned(),
        params: params.iter().map(|p| (*p).to_owned()).collect(),
    };
    xml::Caps {
        max: 100,
        default: 100,
        modes: vec![mode("search", &["q"]), mode("tv-search", &["q", "season", "ep"]), mode("movie-search", &["q"])],
        categories: allowed
            .iter()
            .map(|id| xml::Category { id: *id, name: id.to_string(), subs: Vec::new() })
            .collect(),
    }
}

/// The key must match the instance's proxy key. Constant time; a missing key compares against a
/// dummy so the answer does not reveal which instance ids exist.
fn key_matches(entry: Option<&crate::indexers::service::AuthEntry>, presented: &str) -> bool {
    let dummy = [0u8; 64];
    let exp: &[u8] = entry.map_or(&dummy[..], |e| e.key.as_slice());
    let equal: bool = exp.ct_eq(presented.as_bytes()).into();
    equal && entry.is_some()
}

async fn authorize(
    st: &AppState,
    instance_id: i64,
    indexer_id: i64,
    presented: Option<&str>,
    ip: IpAddr,
) -> Result<(IndexerRow, LinkRow), Response> {
    let user = format!("torznab:{instance_id}");
    let now = crate::now();
    let entry = match st.indexers.proxy_auth(instance_id, indexer_id).await {
        Ok(e) => e,
        Err(_) => return Err(xml_error(StatusCode::INTERNAL_SERVER_ERROR, 900, "Internal error")),
    };
    if !key_matches(entry.as_deref(), presented.unwrap_or("")) {
        let locked = st.throttle.is_locked(&user, ip, now);
        st.throttle.record_failure(&user, ip, now);
        return Err(if locked {
            retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900)
        } else {
            denied()
        });
    }
    let (ix, link) =
        entry.and_then(|e| e.pair.clone()).filter(|(ix, link)| ix.enabled && link.enabled).ok_or_else(denied)?;
    st.indexers.touch_proxy_key(instance_id, now);
    Ok((ix, link))
}

async fn load_pair(st: &AppState, instance_id: i64, indexer_id: i64) -> Option<(IndexerRow, LinkRow)> {
    if instance_id < 1 || indexer_id < 1 {
        return None;
    }
    let ix = db::get(&st.db, indexer_id).await.ok().flatten()?;
    let link = db::get_link(&st.db, indexer_id, instance_id).await.ok().flatten()?;
    (ix.enabled && link.enabled).then_some((ix, link))
}

/// `scheme://host` the *arr used to reach us, for the download links in the answer: the scheme
/// is the one of the connection (plain http on the shared port, otherwise what the server speaks).
fn origin(st: &AppState, headers: &HeaderMap, clear: bool) -> Option<String> {
    let host = headers.get(HOST)?.to_str().ok()?;
    let scheme = if st.cfg.tls.enabled() && !clear { "https" } else { "http" };
    let url = url::Url::parse(&format!("{scheme}://{host}")).ok()?;
    (url.path() == "/" && url.query().is_none() && url.username().is_empty()).then(|| format!("{scheme}://{host}"))
}

fn x_cache(origin: Origin) -> (&'static str, String) {
    ("x-predatarr-cache", origin.as_str().to_owned())
}

async fn api(
    State(st): State<AppState>,
    Path((instance_id, indexer_id)): Path<(i64, i64)>,
    RawQuery(raw): RawQuery,
    PeerIp(ip): PeerIp,
    parts: axum::http::request::Parts,
) -> Response {
    let started = std::time::Instant::now();
    let headers = &parts.headers;
    let clear = crate::http::arrived_in_clear(&st, &parts.extensions);
    let raw = raw.unwrap_or_default();
    if raw.len() > MAX_QUERY {
        return param_error(ParamError::Invalid);
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes()).into_owned().collect();
    let presented = pairs.iter().find(|(k, _)| k == "apikey").map(|(_, v)| v.as_str());
    let (ix, link) = match authorize(&st, instance_id, indexer_id, presented, ip).await {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let mut query = match Query::parse(&pairs) {
        Ok(q) => q,
        Err(e) => return param_error(e),
    };
    let allowed: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
    // Smart indexing statistics (spec §8.4) and the request log (§8.5): what predatarr answered,
    // timed from arrival to reply. Refused credentials and parameters are not counted: anyone can
    // send those.
    let kind = query.kind();
    let answered = |origin: Option<Origin>, releases: usize, filtered: usize, extras: usize| Answered {
        instance_id,
        indexer_id,
        kind,
        origin,
        elapsed: started.elapsed(),
        releases,
        filtered,
        extras,
    };
    let finish = |a: &Answered, query: &Query, error: Option<&ProxyError>| {
        st.indexers.record_answer(a);
        st.indexers.log_request(logged(a, query, error));
    };

    if query.mode == Mode::Caps {
        let (resp, origin, error) = match st.indexers.caps(&ix).await {
            Ok((caps, origin)) => {
                (reply(StatusCode::OK, xml::caps_xml(&caps, &allowed), &[x_cache(origin)]), Some(origin), None)
            }
            Err(e) => {
                tracing::debug!(indexer = ix.id, error = ?e, "the indexer could not give its caps; the last known are served");
                let resp = reply(StatusCode::OK, xml::caps_xml(&fallback_caps(&ix, &allowed), &allowed), &[stand_in()]);
                (resp, None, Some(e))
            }
        };
        finish(&answered(origin, 0, 0, 0), &query, error.as_ref());
        return resp;
    }
    let torrent = ix.protocol == "torrent";
    if query.restrict_categories(&allowed).is_none() {
        // Only categories this instance was not given: nothing to ask, nothing to cache.
        return reply(StatusCode::OK, xml::page_xml(&Page::default(), torrent, |_| String::new()), &[]);
    }
    // Language titles (docs/specs/language-titles.md): resolve the item, search by its other titles
    // too, rename what comes back. Off for an instance that did not ask for it.
    let titles = st.titles.snapshot();
    let local = titles.instances.get(&instance_id).copied().filter(|_| crate::titles::Titles::applies(&query));
    let item = local
        .filter(|_| crate::titles::Titles::expands(&query))
        .and_then(|_| titles.resolve(instance_id, &query, &mut Scratch::default()));
    let extras = match (local, item) {
        (Some(inst), Some(i)) if inst.expand => {
            let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok());
            plan::extra_queries(titles.index.item(i), &query, caps.as_ref(), inst.max_extra)
        }
        _ => Vec::new(),
    };
    // Release filter (docs/specs/release-filter.md §3.2): in `on` mode a search answers every page
    // at once, filtered, so the *arr's paging cannot stop early on a short page.
    let filter = st.filter.instance(instance_id);
    let walk = filter.as_ref().is_some_and(|f| f.mode == FilterMode::On) && query.kind() == Kind::Search;
    if walk && query.offset > 0 {
        return reply(StatusCode::OK, xml::page_xml(&Page::default(), torrent, |_| String::new()), &[]);
    }
    st.indexers.note_feed(&ix, &query);
    let (mut page, origin, ran, base_len) = match st.indexers.search_with_extras(&ix, &query, extras).await {
        Ok(p) => p,
        Err(e) => {
            finish(&answered(None, 0, 0, 0), &query, Some(&e));
            return unavailable(&e, &ix, torrent);
        }
    };
    if walk {
        walk_pages(&st, &ix, &query, base_len, &mut page).await;
    }
    if local.is_some() {
        if ran > 0 {
            st.titles.note_expansion(instance_id, indexer_id, ran);
        }
        st.titles.rewrite_page(&titles, instance_id, indexer_id, item, &mut page);
    }
    let before_filter = page.releases.len();
    if let Some(f) = &filter {
        // The library item a release names, for the facts that need it (release-filter §6.5):
        // only a release that carries the *arr's own title of exactly one item.
        let mut sc = Scratch::default();
        let mut media_of = |title: &str| {
            local?;
            match titles.index.find(instance_id, title, TitleCtx { searched: item }, &mut sc) {
                TitleVerdict::Own { item } => Some(titles.index.item(item).media_id),
                _ => None,
            }
        };
        // A release title the filter cannot cope with lets the page through unjudged: a 500 would
        // count against the indexer in the *arr (spec §5.5).
        let judged = crate::panics::catch(|| {
            st.filter.apply(f, instance_id, indexer_id, &query, &mut page, Feed { torrent, media_of: &mut media_of })
        });
        if judged.is_none() {
            tracing::warn!(indexer = indexer_id, "the release filter failed on a page; it is served unjudged");
        }
    }
    let filtered = before_filter - page.releases.len();
    let Some(base) = origin_base(&st, headers, clear, instance_id, indexer_id) else {
        return param_error(ParamError::Invalid);
    };
    page.releases.retain_mut(|r| match st.indexers.mint_link(instance_id, indexer_id, &r.link, &r.title) {
        Some(token) => {
            r.link = format!("{base}/dl/{token}");
            true
        }
        None => false,
    });
    let resp = reply(StatusCode::OK, xml::page_xml(&page, torrent, |r| r.link.clone()), &[x_cache(origin)]);
    finish(&answered(Some(origin), page.releases.len(), filtered, ran), &query, None);
    resp
}

/// The request log's row for an answer.
fn logged(a: &Answered, query: &Query, error: Option<&ProxyError>) -> RequestAdd {
    let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    RequestAdd {
        at: crate::now(),
        instance_id: Some(a.instance_id),
        indexer_id: a.indexer_id,
        kind: a.kind.as_str(),
        source: "arr",
        query: Some(query.canonical()),
        title: None,
        origin: a.origin.map_or("error", Origin::as_str),
        error: a.origin.is_none().then(|| error.map_or("internal_error", ProxyError::code)),
        ms: stats::millis(a.elapsed),
        releases: n(a.releases),
        filtered: n(a.filtered),
        extras: n(a.extras),
    }
}

/// Fetch the pages after the first while they are full, as the *arr itself would (spec §13 P2: up
/// to 1 000 results), and add their releases to `page`. Each page goes through the cache and the
/// budgets like any request; a failing page ends the walk with what came before it.
async fn walk_pages(st: &AppState, ix: &IndexerRow, query: &Query, base_len: usize, page: &mut Page) {
    let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok());
    let cap = caps.map(|c| c.max.max(c.default)).filter(|m| *m > 0).unwrap_or(query.limit);
    let step = query.limit.min(cap).max(1);
    let mut seen: std::collections::HashSet<String> = page.releases.iter().map(|r| r.guid.clone()).collect();
    let mut last = base_len;
    let mut offset = 0u32;
    while last >= step as usize && offset + step < ARR_MAX_RESULTS {
        offset += step;
        let mut next = query.clone();
        next.offset = offset;
        next.limit = step;
        let Ok((more, _)) = st.indexers.search(ix, &next).await else { break };
        last = more.releases.len();
        page.releases.extend(more.releases.into_iter().filter(|r| seen.insert(r.guid.clone())));
    }
    page.total = page.total.max(page.releases.len() as u64);
}

fn origin_base(st: &AppState, headers: &HeaderMap, clear: bool, instance_id: i64, indexer_id: i64) -> Option<String> {
    let base_path = st.cfg.base_path.trim_end_matches('/');
    Some(format!("{}{base_path}/torznab/{instance_id}/{indexer_id}", origin(st, headers, clear)?))
}

async fn download(
    State(st): State<AppState>,
    Path((instance_id, indexer_id, token)): Path<(i64, i64, String)>,
    PeerIp(ip): PeerIp,
) -> Response {
    let user = format!("torznab-dl:{instance_id}");
    let now = crate::now();
    if st.throttle.is_locked(&user, ip, now) {
        return retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900);
    }
    // Any failure past the token is also "no such item": the *arr takes a 404 for a release that is
    // gone and tries the next one, where any other error marks the indexer failed (spec §5.5).
    let gone = || xml_error(StatusCode::NOT_FOUND, 300, "No such item");
    let Some((url, title)) = st.indexers.open_link(instance_id, indexer_id, &token) else {
        st.throttle.record_failure(&user, ip, now);
        return gone();
    };
    let Some((ix, _)) = load_pair(&st, instance_id, indexer_id).await else { return gone() };
    // The request log (spec §8.5): every grab of a genuine link, with the release it named.
    let started = std::time::Instant::now();
    let log = |origin: &'static str, error: Option<&'static str>| {
        st.indexers.log_request(RequestAdd {
            at: crate::now(),
            instance_id: Some(instance_id),
            indexer_id,
            kind: "grab",
            source: "arr",
            query: None,
            title: title.clone(),
            origin,
            error,
            ms: stats::millis(started.elapsed()),
            releases: 0,
            filtered: 0,
            extras: 0,
        });
    };
    let (rules, ext) = if ix.protocol == "torrent" { (&TORRENT_RULES, "torrent") } else { (&NZB_RULES, "nzb") };
    let timeout = std::time::Duration::from_secs(ix.timeout_s.clamp(5, 25) as u64);
    let file_key = {
        let mut h = <sha2::Sha256 as sha2::Digest>::new();
        sha2::Digest::update(&mut h, ix.id.to_be_bytes());
        sha2::Digest::update(&mut h, url.as_bytes());
        sha2::Digest::finalize(h)
    };
    let served = |body: Vec<u8>, content_type: &str| {
        let mut resp = Response::new(Body::from(body));
        let h = resp.headers_mut();
        if let Ok(v) = HeaderValue::from_str(content_type) {
            h.insert(CONTENT_TYPE, v);
        }
        h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"release.{ext}\"")) {
            h.insert(CONTENT_DISPOSITION, v);
        }
        resp.extensions_mut().insert(RawResponse);
        resp
    };
    // A retried grab is served from the last few minutes' copy and costs no second grab.
    if let Ok(Some((content_type, body))) = db::file_get(&st.db, &file_key, now).await {
        log("hit", None);
        return served(body, &content_type);
    }
    match db::take_grab(&st.db, ix.id, db::day_of(now), ix.grabs_per_day).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::info!(indexer = ix.id, "the day's grab limit is spent; a release download was refused");
            log("error", Some("grab_limit_reached"));
            return gone();
        }
        Err(_) => {
            log("error", Some("internal_error"));
            return gone();
        }
    }
    let Some(client) = st.indexers.client_for(&ix) else {
        log("error", Some("internal_error"));
        return gone();
    };
    let upstream_started = std::time::Instant::now();
    let fetched = upstream::download(&client, &url, ix.allow_http, timeout, rules).await;
    let outcome = fetched.as_ref().map_or_else(stats::outcome_of, |_| "ok");
    st.indexers.record_call(ix.id, "grab", outcome, upstream_started.elapsed(), None);
    match fetched {
        Ok(file) => {
            log("miss", None);
            if file.body.len() <= FILE_CACHE_MAX {
                let _ =
                    db::file_put(&st.db, &file_key, ix.id, file.content_type, &file.body, now + FILE_CACHE_SECS).await;
            }
            served(file.body, file.content_type)
        }
        Err(e) => {
            tracing::warn!(indexer = ix.id, error = %e, code = e.code(), "a release download failed");
            log("error", Some(e.code()));
            gone()
        }
    }
}
