//! The manual search (docs/specs/indexer-proxy.md §8.7): `POST /api/v1/search` starts a search that
//! pages through every enabled indexer in the background; its status and its releases (sorted,
//! filtered, faceted, paginated) are read from `/api/v1/search/{id}`, and a release file is fetched
//! through predatarr without the indexer's key.

use crate::common;

use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use common::indexer::*;
use common::*;
use predatarr::http::search_store::CollectLimits;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

async fn add_indexer(s: &Setup, name: &str, upstream: &MockServer, enabled: bool) -> i64 {
    let created = s
        .app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": name, "protocol": "torrent", "base_url": upstream.uri(), "allow_http": true,
                        "api_key": UPSTREAM_KEY, "enabled": enabled }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    created.body["id"].as_i64().unwrap()
}

async fn search(s: &Setup, body: Value) -> Resp {
    run_search(&s.app, &s.cookie, body).await
}

async fn start(s: &Setup, body: Value) -> String {
    let r = s.app.send(post("/api/v1/search", body).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    r.body["id"].as_str().unwrap().to_owned()
}

async fn status(s: &Setup, id: &str) -> Resp {
    s.app.send(get(&format!("/api/v1/search/{id}")).cookie(&s.cookie)).await
}

/// One page, with the view written like a query string for short.
async fn releases(s: &Setup, id: &str, view: &str) -> Resp {
    const NUMBERS: [&str; 7] = ["offset", "limit", "min_size", "max_size", "max_age", "min_seeders", "min_grabs"];
    let mut body = serde_json::Map::new();
    for (k, v) in view.split('&').filter_map(|p| p.split_once('=')) {
        let number = NUMBERS.contains(&k).then(|| v.parse::<i64>().ok()).flatten();
        body.insert(k.to_owned(), number.map_or_else(|| json!(v.replace('+', " ")), |n| json!(n)));
    }
    s.app.send(post(&format!("/api/v1/search/{id}/releases"), json!(body)).cookie(&s.cookie)).await
}

// ---- a mock indexer that has `total` releases and gives them page by page ------------------------

#[derive(Clone)]
struct Paged {
    total: usize,
    /// From this offset on the answer is this status.
    fail_from: Option<(usize, u16)>,
    delay: Duration,
}

impl Paged {
    fn new(total: usize) -> Self {
        Paged { total, fail_from: None, delay: Duration::ZERO }
    }
}

impl Respond for Paged {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let get = |k: &str| req.url.query_pairs().find(|(n, _)| n == k).and_then(|(_, v)| v.parse::<usize>().ok());
        let (offset, limit) = (get("offset").unwrap_or(0), get("limit").unwrap_or(100));
        if let Some((from, status)) = self.fail_from
            && offset >= from
        {
            return ResponseTemplate::new(status).set_delay(self.delay);
        }
        let host = format!("http://{}:{}", req.url.host_str().unwrap_or("localhost"), req.url.port().unwrap_or(80));
        let n = limit.min(self.total.saturating_sub(offset));
        let mut items = String::new();
        for i in offset..offset + n {
            items += &format!(
                r#"<item><title>Some.Movie.2020.1080p.BluRay.x264-GRP{i:04}</title><guid>paged-{i}</guid>
<link>{host}/files/{i}.torrent?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate>
<size>{size}</size><category>2040</category>
<torznab:attr name="category" value="2040"/><torznab:attr name="seeders" value="{i}"/></item>"#,
                size = 1_000_000 + i
            );
        }
        let body = format!(
            r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="{offset}" total="{total}"/>{items}</channel></rss>"#,
            total = self.total
        );
        xml(body).set_delay(self.delay)
    }
}

async fn paged_indexer(s: &Setup, name: &str, p: Paged) -> (i64, MockServer) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    for t in ["search", "tvsearch", "movie"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .respond_with(p.clone())
            .mount(&server)
            .await;
    }
    let id = add_indexer(s, name, &server, true).await;
    (id, server)
}

/// The `offset` of each search request the server got, in order.
async fn offsets(server: &MockServer) -> Vec<usize> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v != "caps"))
        .filter_map(|r| r.url.query_pairs().find(|(k, _)| k == "offset").and_then(|(_, v)| v.parse().ok()))
        .collect()
}

fn indexer_status(st: &Value, id: i64) -> &Value {
    st["indexers"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap()
}

// ---- collecting ----------------------------------------------------------------------------------

#[tokio::test]
async fn searches_every_enabled_indexer_whether_linked_or_not() {
    let s = setup().await;
    // Not linked to any instance, so no *arr ever reaches it through the proxy.
    let other = MockServer::start().await;
    mount_ok(&other).await;
    let unlinked = add_indexer(&s, "unlinked", &other, true).await;
    let off_upstream = MockServer::start().await;
    mount_ok(&off_upstream).await;
    add_indexer(&s, "off", &off_upstream, false).await;

    let id = start(&s, json!({ "q": "Some Movie", "kind": "movie" })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    assert_eq!(st["state"], "done", "{st}");
    let asked: Vec<(i64, &str, &str)> = st["indexers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_i64().unwrap(), i["state"].as_str().unwrap(), i["origin"].as_str().unwrap_or("-")))
        .collect();
    assert_eq!(asked, [(s.indexer, "done", "miss"), (unlinked, "done", "miss")], "{st}");
    assert_eq!(st["total"], 4);
    let page = releases(&s, &id, "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.raw);
    let rel = page.body["releases"].as_array().unwrap();
    assert_eq!((page.body["total"].as_u64(), page.body["matched"].as_u64(), rel.len()), (Some(4), Some(4), 4));
    assert_eq!(rel[0]["seeders"], 12);
    assert_eq!(rel[0]["published"], 1_792_404_000);
    assert_eq!(rel[0]["protocol"], "torrent");
    assert!(!page.raw.contains(UPSTREAM_KEY), "the indexer's key never leaves predatarr: {}", page.raw);
    assert_eq!(searches(&off_upstream).await, 0, "a disabled indexer is not asked");
    assert_eq!(searches(&s.upstream).await, 1);

    // The same search again comes from the cache.
    let again = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "Some Movie", "kind": "movie" })).await).await;
    assert_eq!(again["indexers"][0]["origin"], "hit");
    assert_eq!(searches(&s.upstream).await, 1);

    // Only the indexers named.
    let one = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "Other", "indexers": [unlinked] })).await).await;
    assert_eq!(one["indexers"].as_array().unwrap().len(), 1);
    assert_eq!(searches(&s.upstream).await, 1);

    // Logged as manual searches, one row per page, without an instance.
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert_eq!(log.status, StatusCode::OK, "{}", log.raw);
    let rows = log.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{}", log.raw);
    assert!(rows.iter().all(|r| r["source"] == "manual" && r["instance_id"].is_null() && r["kind"] == "search"));
}

#[tokio::test]
async fn every_release_of_an_indexer_is_read_not_just_the_first_page() {
    let s = setup().await;
    let (big, server) = paged_indexer(&s, "big", Paged::new(350)).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [big, s.indexer] })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    assert_eq!(st["state"], "done", "{st}");
    assert!(st["finished"].as_i64().unwrap() >= st["started"].as_i64().unwrap());
    let b = indexer_status(&st, big);
    assert_eq!(
        (b["state"].as_str(), b["pages"].as_u64(), b["releases"].as_u64()),
        (Some("done"), Some(4), Some(350)),
        "{st}"
    );
    assert_eq!(
        (b["reported_total"].as_u64(), b["more"].as_bool(), b["error"].is_null()),
        (Some(350), Some(false), true)
    );
    assert_eq!(offsets(&server).await, [0, 100, 200, 300]);
    // The one that answered with a short first page and no real total is read once.
    let small = indexer_status(&st, s.indexer);
    assert_eq!((small["pages"].as_u64(), small["releases"].as_u64()), (Some(1), Some(2)));
    assert_eq!(st["total"], 352);

    // All of them can be read, 500 at a time, and nothing is missing or doubled.
    let first = releases(&s, &id, "limit=500&sort=title&dir=asc").await;
    assert_eq!((first.body["total"].as_u64(), first.body["matched"].as_u64()), (Some(352), Some(352)), "{}", first.raw);
    assert_eq!(first.body["releases"].as_array().unwrap().len(), 352);
    let mut ids: Vec<u64> =
        first.body["releases"].as_array().unwrap().iter().map(|r| r["id"].as_u64().unwrap()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 352);
    assert_eq!(
        first.body["releases"][0]["title"], "Some.Movie.2020.1080p.BluRay.x264-GRP0",
        "the short one sorts before GRP0000"
    );
    assert_eq!(first.body["releases"][1]["title"], "Some.Movie.2020.1080p.BluRay.x264-GRP0000");

    // One request-log row per page.
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert_eq!(log.body["requests"].as_array().unwrap().len(), 5, "{}", log.raw);
}

#[tokio::test]
async fn a_failing_page_keeps_what_came_before_it() {
    let s = setup().await;
    let (id_ix, _server) = paged_indexer(&s, "flaky", Paged { fail_from: Some((100, 500)), ..Paged::new(350) }).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [id_ix] })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    let i = indexer_status(&st, id_ix);
    assert_eq!(
        (i["state"].as_str(), i["pages"].as_u64(), i["releases"].as_u64()),
        (Some("failed"), Some(1), Some(100)),
        "{st}"
    );
    assert_eq!(i["error"], "indexer_error");
    assert_eq!(st["state"], "done", "the search itself finished");
    assert_eq!(releases(&s, &id, "").await.body["total"], 100);
    // The failed page is in the request log with its error.
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    let rows = log.body["requests"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["error"] == "indexer_error"), "{}", log.raw);
}

#[tokio::test]
async fn a_rate_limited_indexer_ends_with_its_error_code() {
    let s = setup().await;
    let (ix, _server) = paged_indexer(&s, "limited", Paged { fail_from: Some((200, 429)), ..Paged::new(500) }).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [ix] })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    let i = indexer_status(&st, ix);
    assert_eq!(
        (i["state"].as_str(), i["pages"].as_u64(), i["releases"].as_u64()),
        (Some("failed"), Some(2), Some(200)),
        "{st}"
    );
    assert_eq!(i["error"], "indexer_rate_limited");
}

#[tokio::test]
async fn a_search_stops_at_its_page_cap_and_says_there_is_more() {
    let s = setup().await;
    s.app.state.searches.configure(
        6,
        Duration::from_secs(1800),
        CollectLimits { pages: 2, ..CollectLimits::default() },
    );
    let (ix, server) = paged_indexer(&s, "big", Paged::new(1000)).await;
    let st = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "Some Movie", "indexers": [ix] })).await).await;
    let i = indexer_status(&st, ix);
    assert_eq!(
        (i["pages"].as_u64(), i["releases"].as_u64(), i["more"].as_bool()),
        (Some(2), Some(200), Some(true)),
        "{st}"
    );
    assert_eq!((i["state"].as_str(), i["reported_total"].as_u64()), (Some("done"), Some(1000)));
    assert_eq!(offsets(&server).await, [0, 100]);

    // The release cap per indexer and per search do the same.
    s.app.state.searches.configure(
        6,
        Duration::from_secs(1800),
        CollectLimits { per_indexer: 150, ..CollectLimits::default() },
    );
    let st = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "Other", "indexers": [ix] })).await).await;
    assert_eq!(
        (indexer_status(&st, ix)["releases"].as_u64(), indexer_status(&st, ix)["more"].as_bool()),
        (Some(200), Some(true)),
        "{st}"
    );
    s.app.state.searches.configure(
        6,
        Duration::from_secs(1800),
        CollectLimits { max_rows: 120, ..CollectLimits::default() },
    );
    let st = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "Third", "indexers": [ix] })).await).await;
    assert_eq!((st["total"].as_u64(), indexer_status(&st, ix)["more"].as_bool()), (Some(120), Some(true)), "{st}");
}

#[tokio::test]
async fn an_indexer_that_cannot_search_this_way_is_skipped() {
    let s = setup().await;
    let no_search = MockServer::start().await;
    let caps = r#"<?xml version="1.0"?><caps><server title="x"/><limits max="100" default="100"/><searching><search available="no"/></searching><categories/></caps>"#;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(caps.to_owned()))
        .mount(&no_search)
        .await;
    let id = add_indexer(&s, "mute", &no_search, true).await;
    // The caps are what tell predatarr it cannot search here; store them as a refresh would.
    let caps = predatarr::indexers::xml::Caps { max: 100, default: 100, ..Default::default() };
    predatarr::db::indexers::put_caps(&s.app.state.db, id, &serde_json::to_string(&caps).unwrap(), 1).await.unwrap();
    let st = wait_search(&s.app, &s.cookie, &start(&s, json!({ "q": "x", "indexers": [id] })).await).await;
    let i = indexer_status(&st, id);
    assert_eq!((i["state"].as_str(), i["error"].as_str()), (Some("skipped"), Some("not_supported")), "{st}");
    assert_eq!(st["state"], "done");
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert_eq!(log.body["requests"].as_array().unwrap().len(), 0, "not asked, not logged");
}

// ---- stopping, dropping, limits -------------------------------------------------------------------

async fn slow(s: &Setup, total: usize) -> (i64, MockServer) {
    paged_indexer(s, "slow", Paged { delay: Duration::from_millis(250), ..Paged::new(total) }).await
}

/// Waits until a search has fetched at least `pages` pages.
async fn until_pages(s: &Setup, id: &str, ix: i64, pages: u64) {
    for _ in 0..1200 {
        let st = status(s, id).await;
        if indexer_status(&st.body, ix)["pages"].as_u64().unwrap() >= pages {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no progress");
}

#[tokio::test]
async fn stop_keeps_the_releases_collected_so_far() {
    let s = setup().await;
    let (ix, server) = slow(&s, 2000).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [ix] })).await;
    until_pages(&s, &id, ix, 2).await;
    let stopped = s.app.send(req(Method::POST, &format!("/api/v1/search/{id}/stop")).cookie(&s.cookie)).await;
    assert_eq!(stopped.status, StatusCode::OK, "{}", stopped.raw);
    assert_eq!(stopped.body["state"], "cancelled");
    let kept = stopped.body["total"].as_u64().unwrap();
    assert!(kept >= 200, "{}", stopped.raw);
    let i = indexer_status(&stopped.body, ix);
    assert_eq!(
        (i["state"].as_str(), i["error"].as_str(), i["more"].as_bool()),
        (Some("done"), Some("cancelled"), Some(true))
    );
    // The releases stay readable; no more pages are fetched.
    let page = releases(&s, &id, "limit=500").await;
    assert_eq!((page.status, page.body["total"].as_u64()), (StatusCode::OK, Some(kept)), "{}", page.raw);
    let before = offsets(&server).await.len();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(offsets(&server).await.len(), before, "the work stopped");
    assert_eq!(status(&s, &id).await.body["total"].as_u64(), Some(kept));
    // Stopping again changes nothing.
    let again = s.app.send(req(Method::POST, &format!("/api/v1/search/{id}/stop")).cookie(&s.cookie)).await;
    assert_eq!((again.status, again.body["state"].clone()), (StatusCode::OK, json!("cancelled")));
}

#[tokio::test]
async fn stopping_a_finished_search_is_harmless_and_an_unknown_one_is_404() {
    let s = setup().await;
    let id = start(&s, json!({ "q": "Some Movie" })).await;
    let done = wait_search(&s.app, &s.cookie, &id).await;
    assert_eq!(done["state"], "done");
    let r = s.app.send(req(Method::POST, &format!("/api/v1/search/{id}/stop")).cookie(&s.cookie)).await;
    assert_eq!(
        (r.status, r.body["state"].clone(), r.body["total"].clone()),
        (StatusCode::OK, json!("done"), done["total"].clone()),
        "{}",
        r.raw
    );
    assert_eq!(releases(&s, &id, "").await.status, StatusCode::OK);
    for bad in ["f".repeat(32), "0".repeat(32), "not-hex".to_owned(), "F".repeat(32), "a".repeat(31)] {
        let r = s.app.send(req(Method::POST, &format!("/api/v1/search/{bad}/stop")).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{bad}: {}", r.raw);
    }
}

#[tokio::test]
async fn delete_stops_and_drops_a_search() {
    let s = setup().await;
    let (ix, server) = slow(&s, 2000).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [ix] })).await;
    until_pages(&s, &id, ix, 1).await;
    let gone = s.app.send(req(Method::DELETE, &format!("/api/v1/search/{id}")).cookie(&s.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.raw);
    assert_eq!(status(&s, &id).await.status, StatusCode::NOT_FOUND);
    assert_eq!(releases(&s, &id, "").await.status, StatusCode::NOT_FOUND);
    let again = s.app.send(req(Method::DELETE, &format!("/api/v1/search/{id}")).cookie(&s.cookie)).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let before = offsets(&server).await.len();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(offsets(&server).await.len(), before, "the work stopped");
}

#[tokio::test]
async fn every_endpoint_needs_a_login_and_an_unknown_id_is_404() {
    let s = setup().await;
    let id = start(&s, json!({ "q": "x" })).await;
    for (m, p) in [
        (Method::GET, format!("/api/v1/search/{id}")),
        (Method::POST, format!("/api/v1/search/{id}/releases")),
        (Method::POST, format!("/api/v1/search/{id}/stop")),
        (Method::DELETE, format!("/api/v1/search/{id}")),
    ] {
        let r = s.app.send(req(m.clone(), &p)).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{m} {p}");
    }
    let unknown = "0123456789abcdef0123456789abcdef";
    for p in [format!("/api/v1/search/{unknown}"), "/api/v1/search/xyz".to_owned()] {
        let r = s.app.send(get(&p).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{p}: {}", r.raw);
    }
    assert_eq!(releases(&s, unknown, "").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn only_six_searches_run_at_once_and_a_finished_one_makes_room() {
    let s = setup().await;
    s.app.state.searches.configure(2, Duration::from_secs(1800), CollectLimits::default());
    let (ix, _server) = slow(&s, 5000).await;
    let a = start(&s, json!({ "q": "a", "indexers": [ix] })).await;
    let _b = start(&s, json!({ "q": "b", "indexers": [ix] })).await;
    let full = s.app.send(post("/api/v1/search", json!({ "q": "c", "indexers": [ix] })).cookie(&s.cookie)).await;
    assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS, "{}", full.raw);
    assert_eq!(full.code(), "searches_busy");
    // Stopping one leaves it readable but no longer running: it can be replaced.
    let stopped = s.app.send(req(Method::POST, &format!("/api/v1/search/{a}/stop")).cookie(&s.cookie)).await;
    assert_eq!(stopped.status, StatusCode::OK);
    let c = s.app.send(post("/api/v1/search", json!({ "q": "c", "indexers": [ix] })).cookie(&s.cookie)).await;
    assert_eq!(c.status, StatusCode::ACCEPTED, "{}", c.raw);
    assert_eq!(status(&s, &a).await.status, StatusCode::NOT_FOUND, "the stopped one made room");
}

#[tokio::test]
async fn a_search_nobody_asks_for_expires() {
    let s = setup().await;
    s.app.state.searches.configure(6, Duration::from_millis(300), CollectLimits::default());
    let id = start(&s, json!({ "q": "Some Movie" })).await;
    wait_search(&s.app, &s.cookie, &id).await;
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(status(&s, &id).await.status, StatusCode::OK, "a call keeps it alive");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(status(&s, &id).await.status, StatusCode::NOT_FOUND);
}

// ---- reading the releases ------------------------------------------------------------------------

#[tokio::test]
async fn the_releases_are_sorted_filtered_searched_and_paged_on_the_server() {
    let s = setup().await;
    let (big, _server) = paged_indexer(&s, "big", Paged::new(250)).await;
    let id = start(&s, json!({ "q": "Some Movie", "indexers": [big] })).await;
    wait_search(&s.app, &s.cookie, &id).await;

    let titles = |r: &Resp| -> Vec<String> {
        r.body["releases"].as_array().unwrap().iter().map(|x| x["title"].as_str().unwrap().to_owned()).collect()
    };
    // Paging: 250 rows, 100 at a time.
    let p3 = releases(&s, &id, "sort=title&dir=asc&offset=200&limit=100").await;
    assert_eq!(
        (p3.body["total"].as_u64(), p3.body["matched"].as_u64(), p3.body["offset"].as_u64(), p3.body["limit"].as_u64()),
        (Some(250), Some(250), Some(200), Some(100))
    );
    assert_eq!(titles(&p3).len(), 50);
    assert_eq!(titles(&p3)[0], "Some.Movie.2020.1080p.BluRay.x264-GRP0200");
    assert_eq!(releases(&s, &id, "offset=1000").await.body["releases"].as_array().unwrap().len(), 0);
    assert_eq!(releases(&s, &id, "").await.body["releases"].as_array().unwrap().len(), 50, "50 by default");

    // Sorting by a number, either way.
    let top = releases(&s, &id, "sort=seeders&dir=desc&limit=2").await;
    assert_eq!(top.body["releases"][0]["seeders"], 249);
    let low = releases(&s, &id, "sort=seeders&dir=asc&limit=2").await;
    assert_eq!(low.body["releases"][0]["seeders"], 0);
    // Text search and filters.
    let q = releases(&s, &id, "q=grp0007+-grp00070&sort=title&dir=asc").await;
    assert_eq!(titles(&q), ["Some.Movie.2020.1080p.BluRay.x264-GRP0007"]);
    assert_eq!(q.body["matched"], 1);
    assert_eq!(releases(&s, &id, "min_seeders=240").await.body["matched"], 10);
    assert_eq!(releases(&s, &id, "indexer=99999").await.body["matched"], 0);
    assert_eq!(
        releases(&s, &id, &format!("indexer={big}&protocol=torrent&min_size=1000200&max_size=1000209")).await.body["matched"],
        10
    );
    // The facets are there: the indexer facet counts the filtered set minus its own filter.
    let f = releases(&s, &id, "indexer=99999&q=grp001").await;
    assert_eq!(f.body["facets"]["indexers"][0]["count"], 10, "{}", f.raw);
    assert_eq!(f.body["facets"]["indexers"][0]["label"], "big");
    assert_eq!(
        f.body["facets"]["protocols"].as_array().unwrap().len(),
        0,
        "the indexer filter leaves nothing for the others"
    );

    // Bad parameters are refused with a message.
    for bad in [
        "sort=colour",
        "dir=up",
        "limit=0",
        "limit=501",
        "password=maybe",
        "min_size=abc",
        "offset=-1",
        "bogus=1",
        "max_age=x",
    ] {
        let r = releases(&s, &id, bad).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
        assert!(r.body["error"]["message"].is_string(), "{bad}: {}", r.raw);
    }
}

#[tokio::test]
async fn release_files_come_through_predatarr_for_the_signed_in_user_only() {
    let s = setup().await;
    let r = search(&s, json!({ "q": "Some Movie" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let link = r.body["releases"][0]["download"].as_str().unwrap().to_owned();
    assert!(link.starts_with(&format!("/api/v1/search/download/{}/", s.indexer)), "{link}");

    assert_eq!(s.app.send(get(&link)).await.status, StatusCode::UNAUTHORIZED);
    let file = s.app.send(get(&link).cookie(&s.cookie)).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    assert_eq!(file.raw, "d8:announce3:fooe");
    assert_eq!(
        file.headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"Some.Movie.2020.1080p.BluRay.x264-GRP0.torrent\""
    );

    // The token is bound to its indexer and to this endpoint.
    let token = link.rsplit('/').next().unwrap();
    let other_ix = format!("/api/v1/search/download/{}/{token}", s.indexer + 1);
    assert_eq!(s.app.send(get(&other_ix).cookie(&s.cookie)).await.status, StatusCode::NOT_FOUND);
    let forged = format!("/api/v1/search/download/{}/00ff", s.indexer);
    assert_eq!(s.app.send(get(&forged).cookie(&s.cookie)).await.status, StatusCode::NOT_FOUND);
    let on_torznab = format!("/torznab/{}/{}/dl/{token}", s.instance, s.indexer);
    assert_eq!(s.app.send(get(&on_torznab)).await.status, StatusCode::NOT_FOUND);

    // A proxy link handed to the *arr does not open here.
    let arr = s.api("t=search&q=Some&extended=1&offset=0&limit=100").await;
    let start = arr.raw.find("/dl/").unwrap() + 4;
    let arr_token: String = arr.raw[start..].chars().take_while(char::is_ascii_hexdigit).collect();
    let crossed = format!("/api/v1/search/download/{}/{arr_token}", s.indexer);
    assert_eq!(s.app.send(get(&crossed).cookie(&s.cookie)).await.status, StatusCode::NOT_FOUND);

    let log = s.app.send(get("/api/v1/indexers/requests?source=manual&kind=grab").cookie(&s.cookie)).await;
    let rows = log.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{}", log.raw);
    assert!(rows[0]["title"].is_null(), "a manual grab is anonymous: {}", log.raw);
    let all = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert!(all.body["requests"].as_array().unwrap().len() > 1, "{}", all.raw);
    assert!(!all.raw.contains("Some"), "a manual search leaves neither query nor release: {}", all.raw);
}

#[tokio::test]
async fn bad_searches_are_refused() {
    let s = setup().await;
    assert_eq!(s.app.send(post("/api/v1/search", json!({ "q": "x" }))).await.status, StatusCode::UNAUTHORIZED);
    for body in [
        json!({ "q": "x".repeat(257) }),
        json!({ "q": "{ImdbId:nope}", "kind": "movie" }),
        json!({ "q": "", "imdb_id": "tt0133093" }),
        json!({ "q": "", "kind": "movie", "tvdb_id": 81189 }),
        json!({ "q": "{TmdbId:1}", "kind": "movie", "tmdb_id": 2 }),
        json!({ "q": "", "kind": "movie", "tmdb_id": 0 }),
        json!({ "q": "x", "kind": "music" }),
        json!({ "q": "x", "season": 1 }),
        json!({ "q": "x", "kind": "tv", "ep": 1 }),
        json!({ "q": "x", "indexers": [9999] }),
        json!({ "q": "x", "categories": [0] }),
        json!({ "q": "x", "apikey": "y" }),
    ] {
        let r = s.app.send(post("/api/v1/search", body.clone()).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.raw);
    }
    assert_eq!(searches(&s.upstream).await, 0);
}

// ---- by id, browsing, the indexer's flags (spec §8.7) ---------------------------------------------

/// The `t=movie`/`t=tvsearch` requests an upstream got, as their query strings.
async fn asked(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api" && r.url.query_pairs().any(|(k, v)| k == "t" && v != "caps"))
        .map(|r| r.url.query().unwrap_or_default().to_owned())
        .collect()
}

#[tokio::test]
async fn a_search_by_id_goes_to_the_indexers_that_list_it_and_the_text_to_the_others() {
    let s = setup().await;
    // `setup`'s indexer lists imdbid and tmdbid for movies. This one lists only text.
    let plain = MockServer::start().await;
    mount_ok(&plain).await;
    let plain_id = add_indexer(&s, "plain", &plain, true).await;
    let caps = predatarr::indexers::xml::Caps {
        modes: vec![predatarr::indexers::xml::Mode { name: "movie-search".into(), params: vec!["q".into()] }],
        ..Default::default()
    };
    predatarr::db::indexers::put_caps(&s.app.state.db, plain_id, &serde_json::to_string(&caps).unwrap(), 1)
        .await
        .unwrap();
    let full = predatarr::indexers::xml::Caps {
        modes: vec![predatarr::indexers::xml::Mode {
            name: "movie-search".into(),
            params: vec!["q".into(), "imdbid".into(), "tmdbid".into()],
        }],
        ..Default::default()
    };
    predatarr::db::indexers::put_caps(&s.app.state.db, s.indexer, &serde_json::to_string(&full).unwrap(), 1)
        .await
        .unwrap();

    // Text and a token: the first gets the id, the second the text.
    let id = start(&s, json!({ "q": "The Matrix {ImdbId:tt0133093}", "kind": "movie" })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    assert_eq!(st["state"], "done", "{st}");
    let (a, b) = (asked(&s.upstream).await, asked(&plain).await);
    assert!(a.iter().any(|q| q.contains("imdbid=0133093") && q.contains("q=The+Matrix")), "{a:?}");
    assert!(b.iter().all(|q| !q.contains("imdbid")) && b.iter().any(|q| q.contains("q=The+Matrix")), "{b:?}");

    // Id alone: the one that cannot search by it is skipped, not asked for everything.
    let before = asked(&plain).await.len();
    let id = start(&s, json!({ "kind": "movie", "tmdb_id": 603 })).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    let skipped = indexer_status(&st, plain_id);
    assert_eq!(
        (skipped["state"].as_str(), skipped["error"].as_str()),
        (Some("skipped"), Some("not_supported")),
        "{st}"
    );
    assert_eq!(asked(&plain).await.len(), before);
    assert!(asked(&s.upstream).await.iter().any(|q| q.contains("tmdbid=603")));

    // Nothing of it in the request log (manual searches stay anonymous).
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert!(!log.raw.contains("0133093") && !says(&log.body, "603") && !log.raw.contains("Matrix"), "{}", log.raw);
}

#[tokio::test]
async fn no_text_and_no_id_lists_the_newest_releases_on_one_page() {
    let s = setup().await;
    let (ix, server) = paged_indexer(&s, "big", Paged::new(250)).await;
    let st = wait_search(&s.app, &s.cookie, &start(&s, json!({ "indexers": [ix] })).await).await;
    let i = indexer_status(&st, ix);
    assert_eq!(
        (st["total"].as_u64(), i["pages"].as_u64(), i["more"].as_bool()),
        (Some(100), Some(1), Some(true)),
        "{st}"
    );
    assert_eq!(offsets(&server).await, vec![0], "one request, the first page");
    let queries = asked(&server).await;
    assert!(queries.iter().all(|q| !q.contains("q=")), "{queries:?}");
}

#[tokio::test]
async fn the_indexers_flags_are_shown_filtered_and_counted() {
    let s = setup().await;
    let flags = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&flags)
        .await;
    let host = flags.uri();
    let item = |n: u32, extra: &str| {
        format!(
            r#"<item><title>Some.Movie.2020.1080p.BluRay.x264-GRP{n}</title><guid>f-{n}</guid>
<link>{host}/files/{n}.torrent</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{size}</size><category>2040</category>
<torznab:attr name="seeders" value="5"/>{extra}</item>"#,
            size = 1_000_000_000u64 + u64::from(n)
        )
    };
    let feed = format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>{}{}{}{}</channel></rss>"#,
        item(
            1,
            r#"<torznab:attr name="downloadvolumefactor" value="0"/><torznab:attr name="uploadvolumefactor" value="2"/><torznab:attr name="minimumratio" value="1.5"/><torznab:attr name="minimumseedtime" value="172800"/><torznab:attr name="tag" value="Internal"/>"#
        ),
        item(
            2,
            r#"<torznab:attr name="downloadvolumefactor" value="0.5"/><torznab:attr name="tag" value="scene"/><torznab:attr name="tag" value="internal"/>"#
        ),
        item(3, r#"<torznab:attr name="tag" value="FreeLeech"/>"#),
        item(
            4,
            r#"<torznab:attr name="downloadvolumefactor" value="banana"/><torznab:attr name="minimumratio" value="-3"/>"#
        ),
    );
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "search"))
        .respond_with(xml(feed))
        .mount(&flags)
        .await;
    let ix = add_indexer(&s, "tracker", &flags, true).await;
    let id = start(&s, json!({ "q": "some movie", "indexers": [ix] })).await;
    wait_search(&s.app, &s.cookie, &id).await;

    let view = |body: Value| {
        let (app, cookie, id) = (&s.app, &s.cookie, id.clone());
        async move { app.send(post(&format!("/api/v1/search/{id}/releases"), body).cookie(cookie)).await }
    };
    let all = view(json!({ "sort": "title", "dir": "asc" })).await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.raw);
    let rel = |n: usize| all.body["releases"][n].clone();
    assert_eq!(
        (
            rel(0)["freeleech"].clone(),
            rel(0)["download_factor"].as_f64(),
            rel(0)["upload_factor"].as_f64(),
            rel(0)["min_ratio"].as_f64(),
            rel(0)["min_seed_time"].as_i64()
        ),
        (json!(true), Some(0.0), Some(2.0), Some(1.5), Some(172_800))
    );
    assert_eq!(rel(0)["tags"], json!(["internal"]), "lower case");
    assert_eq!(
        (rel(1)["freeleech"].clone(), rel(1)["download_factor"].as_f64(), rel(1)["tags"].clone()),
        (json!(false), Some(0.5), json!(["scene", "internal"]))
    );
    assert_eq!(rel(2)["freeleech"], true, "tagged freeleech counts");
    assert_eq!(
        (rel(3)["download_factor"].clone(), rel(3)["min_ratio"].clone()),
        (Value::Null, Value::Null),
        "nonsense is not believed"
    );

    let titles = |r: &Resp| {
        r.body["releases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["title"].as_str().unwrap().chars().last().unwrap())
            .collect::<String>()
    };
    assert_eq!(titles(&view(json!({ "freeleech": true, "sort": "title", "dir": "asc" })).await), "13");
    assert_eq!(titles(&view(json!({ "max_download_factor": 0.5, "sort": "title", "dir": "asc" })).await), "12");
    assert_eq!(titles(&view(json!({ "tag": "scene,freeleech", "sort": "title", "dir": "asc" })).await), "23");
    // The tag facet counts over everything but its own filter.
    let facet = view(json!({ "tag": "scene" })).await;
    let tags: Vec<(String, u64)> = facet.body["facets"]["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["value"].as_str().unwrap().to_owned(), t["count"].as_u64().unwrap()))
        .collect();
    assert!(tags.contains(&("internal".to_owned(), 2)) && tags.contains(&("scene".to_owned(), 1)), "{tags:?}");
    let bad = view(json!({ "max_download_factor": 11 })).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
}

// ---- searching only the cache ---------------------------------------------------------------------

/// Four releases of different kinds, whatever is asked; links on the server at this address.
struct Mixed(String);

impl Respond for Mixed {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let host = &self.0;
        let mut items = String::new();
        for (i, (title, cat, imdb)) in [
            ("The.Matrix.1999.1080p.BluRay.x264-AAA", 2040, Some("tt0133093")),
            ("Other.Film.2001.720p.WEB-DL.x264-BBB", 2040, Some("tt0000042")),
            ("Some.Show.S02E03.1080p.WEB-DL.x264-CCC", 5040, None),
            ("Some.Show.S02.1080p.WEB-DL.x264-DDD", 5040, None),
        ]
        .into_iter()
        .enumerate()
        {
            let imdb = imdb.map(|v| format!(r#"<torznab:attr name="imdbid" value="{v}"/>"#)).unwrap_or_default();
            items += &format!(
                r#"<item><title>{title}</title><guid>mixed-{i}</guid>
<link>{host}/files/{i}.torrent?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate>
<size>{size}</size><category>{cat}</category><torznab:attr name="category" value="{cat}"/>{imdb}</item>"#,
                size = 1_000_000 + i
            );
        }
        xml(format!(
            r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="0" total="4"/>{items}</channel></rss>"#
        ))
    }
}

/// The titles a finished search found, sorted.
async fn titles(s: &Setup, body: Value) -> Vec<String> {
    let r = search(s, body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let mut t: Vec<String> =
        r.body["releases"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap().to_owned()).collect();
    t.sort();
    t
}

#[tokio::test]
async fn a_cache_only_search_reads_the_cached_answers_and_asks_no_indexer() {
    let s = setup().await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    for t in ["search", "tvsearch", "movie"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .respond_with(Mixed(server.uri()))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex(r"^/files/\d+\.torrent$"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/x-bittorrent")
                .set_body_bytes(b"d8:announce3:fooe".to_vec()),
        )
        .mount(&server)
        .await;
    let ix = add_indexer(&s, "mixed", &server, true).await;
    let only = |extra: Value| {
        let mut body = json!({ "indexers": [ix], "cache_only": true });
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };

    // Nothing cached yet: nothing found, and the indexer is not asked.
    assert!(titles(&s, only(json!({ "q": "matrix" }))).await.is_empty());
    assert_eq!(searches(&server).await, 0);

    // Two live searches fill the cache with the same four releases twice.
    search(&s, json!({ "q": "first", "indexers": [ix] })).await;
    search(&s, json!({ "q": "second", "kind": "movie", "imdb_id": "tt0133093", "indexers": [ix] })).await;
    let asked = searches(&server).await;
    assert_eq!(asked, 2);
    let logged = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    let logged = logged.body["requests"].as_array().unwrap().len();

    // Words that are in no live query are matched in the cached titles.
    let id = start(&s, only(json!({ "q": "matrix 1080p" }))).await;
    let st = wait_search(&s.app, &s.cookie, &id).await;
    let i = indexer_status(&st, ix);
    assert_eq!(
        (
            st["cache_only"].as_bool(),
            i["state"].as_str(),
            i["origin"].as_str(),
            i["pages"].as_u64(),
            st["total"].as_u64()
        ),
        (Some(true), Some("done"), Some("cache"), Some(2), Some(1)),
        "{st}"
    );
    let page = releases(&s, &id, "").await;
    let link = page.body["releases"][0]["download"].as_str().unwrap().to_owned();
    assert!(!page.raw.contains(UPSTREAM_KEY), "{}", page.raw);

    // Each release once, however many answers hold it; the kinds pick their main category.
    assert_eq!(titles(&s, only(json!({}))).await.len(), 4);
    assert_eq!(
        titles(&s, only(json!({ "kind": "movie" }))).await,
        ["Other.Film.2001.720p.WEB-DL.x264-BBB", "The.Matrix.1999.1080p.BluRay.x264-AAA"]
    );
    assert_eq!(
        titles(&s, only(json!({ "q": "-matrix", "categories": [2000] }))).await,
        ["Other.Film.2001.720p.WEB-DL.x264-BBB"]
    );
    assert_eq!(titles(&s, only(json!({ "q": "\"some show\"", "kind": "tv", "season": 2 }))).await.len(), 2);
    assert_eq!(
        titles(&s, only(json!({ "kind": "tv", "season": 2, "ep": 3 }))).await,
        ["Some.Show.S02E03.1080p.WEB-DL.x264-CCC"]
    );
    // By id: the release's own id, not the words.
    assert_eq!(
        titles(&s, only(json!({ "kind": "movie", "q": "{ImdbId:133093}" }))).await,
        ["The.Matrix.1999.1080p.BluRay.x264-AAA"]
    );
    assert_eq!(titles(&s, only(json!({ "kind": "movie", "tmdb_id": 603 }))).await.len(), 0);

    // None of it asked the indexer or landed in the request log.
    assert_eq!(searches(&server).await, asked);
    let after = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert_eq!(after.body["requests"].as_array().unwrap().len(), logged, "{}", after.raw);

    // A release found in the cache downloads like any other.
    let file = s.app.send(get(&link).cookie(&s.cookie)).await;
    assert_eq!((file.status, file.raw.as_str()), (StatusCode::OK, "d8:announce3:fooe"));

    // An answer past its stale time is no longer served, so it is not searched either.
    sqlx::query("UPDATE cache_entry SET stale_until = 1").execute(&s.app.state.db).await.unwrap();
    assert!(titles(&s, only(json!({}))).await.is_empty());
}

#[tokio::test]
async fn a_cache_only_search_is_validated_like_any_other() {
    let s = setup().await;
    for body in [
        json!({ "q": "x", "cache_only": "yes" }),
        json!({ "q": "{ImdbId:tt0133093}", "cache_only": true }),
        json!({ "q": "x", "season": 1, "cache_only": true }),
    ] {
        let r = s.app.send(post("/api/v1/search", body.clone()).cookie(&s.cookie)).await;
        assert!(r.status.is_client_error(), "{body}: {}", r.raw);
    }
    assert_eq!(searches(&s.upstream).await, 0);
}
