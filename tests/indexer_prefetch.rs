//! RSS prefetch (docs/specs/indexer-proxy.md §7.6): predatarr fetches the RSS feeds Radarr and
//! Sonarr poll on its own timer, so their polls are answered from the cache and the indexer sees
//! one fetch per feed and interval however many instances poll it.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

async fn set_indexer(s: &Setup, extra: Value) -> Resp {
    let mut body = json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.app
        .send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(body.to_string()).cookie(&s.cookie))
        .await
}

async fn prefetch_every(s: &Setup, minutes: i64) {
    let r = set_indexer(s, json!({ "rss_prefetch_minutes": minutes })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["rss_prefetch_minutes"], json!(minutes));
}

/// One *arr RSS poll, written out so the prefetch knows the feed.
async fn poll(s: &Setup) -> String {
    let r = s.api(RSS).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    s.app.state.indexers.flush().await;
    r.headers["x-predatarr-cache"].to_str().unwrap().to_owned()
}

async fn tick(s: &Setup, at: i64) -> usize {
    let n = s.app.state.indexers.prefetch_tick(at).await;
    s.app.state.indexers.flush().await;
    n
}

#[tokio::test]
async fn polled_feeds_are_fetched_ahead_so_the_arr_always_hits_the_cache() {
    let s = setup().await;
    prefetch_every(&s, 15).await;
    assert_eq!(poll(&s).await, "miss");
    assert_eq!(searches(&s.upstream).await, 1);
    let now = predatarr::now();

    // The answer was just fetched: nothing is due.
    assert_eq!(tick(&s, now).await, 0);
    assert_eq!(searches(&s.upstream).await, 1);
    // Shortly before the interval is over, predatarr fetches the feed again by itself.
    assert_eq!(tick(&s, now + 15 * 60 - 20).await, 1);
    assert_eq!(searches(&s.upstream).await, 2);
    // ... and the *arr's next poll is a hit, fresh until the next prefetch is due.
    assert_eq!(poll(&s).await, "hit");
    assert_eq!(searches(&s.upstream).await, 2);
    let (fresh_until, created_at): (i64, i64) =
        sqlx::query_as("SELECT fresh_until, created_at FROM cache_entry WHERE kind = 'rss'")
            .fetch_one(&s.app.state.db)
            .await
            .unwrap();
    assert_eq!(fresh_until - created_at, 15 * 60 + 120, "the interval plus a grace for a late prefetch");

    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["rss_feeds"], json!(1));
    let log = s.app.send(get("/api/v1/indexers/requests?source=prefetch").cookie(&s.cookie)).await;
    let rows = log.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{}", log.raw);
    assert_eq!(rows[0]["instance_id"], Value::Null, "predatarr's own request");
    assert_eq!((rows[0]["kind"].clone(), rows[0]["origin"].clone()), (json!("rss"), json!("miss")));
    assert_eq!(rows[0]["query"], "t=movie&cat=2000,2040&extended=1");
    assert_eq!(rows[0]["releases"], json!(2));
}

#[tokio::test]
async fn nothing_is_prefetched_while_it_is_off_or_once_nobody_polls() {
    let s = setup().await;
    poll(&s).await;
    let now = predatarr::now();
    assert_eq!(tick(&s, now + 3600).await, 0, "prefetch is off by default");
    prefetch_every(&s, 15).await;
    assert_eq!(tick(&s, now + 4 * 3600).await, 0, "no *arr polled the feed for hours");
    assert_eq!(searches(&s.upstream).await, 1);
    // RSS answers of an indexer without prefetch stay fresh for five minutes, as before.
    let fresh: i64 = sqlx::query_scalar("SELECT fresh_until - created_at FROM cache_entry WHERE kind = 'rss'")
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert_eq!(fresh, 300);
}

#[tokio::test]
async fn only_first_rss_pages_are_prefetched() {
    let s = setup().await;
    prefetch_every(&s, 15).await;
    for q in ["t=movie&cat=2000&tmdbid=603", "t=movie&cat=2000,2040&extended=1&offset=100&limit=100"] {
        assert_eq!(s.api(q).await.status, StatusCode::OK);
    }
    s.app.state.indexers.flush().await;
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["rss_feeds"], json!(0), "a search and a later page are not feeds");
    assert_eq!(tick(&s, predatarr::now() + 3600).await, 0);
}

#[tokio::test]
async fn the_prefetch_leaves_the_last_fifth_of_the_days_queries_to_the_arr() {
    let s = setup().await;
    let r = set_indexer(&s, json!({ "rss_prefetch_minutes": 15, "queries_per_day": 10 })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    poll(&s).await;
    sqlx::query("UPDATE indexer_usage SET queries = 9").execute(&s.app.state.db).await.unwrap();
    assert_eq!(tick(&s, predatarr::now() + 3600).await, 0);
    sqlx::query("UPDATE indexer_usage SET queries = 8").execute(&s.app.state.db).await.unwrap();
    assert_eq!(tick(&s, predatarr::now() + 3600).await, 1);
}

#[tokio::test]
async fn a_failed_prefetch_is_logged_and_backs_the_indexer_off() {
    let s = setup().await;
    prefetch_every(&s, 15).await;
    poll(&s).await;
    s.upstream.reset().await;
    Mock::given(method("GET")).and(path("/api")).respond_with(ResponseTemplate::new(503)).mount(&s.upstream).await;
    let later = predatarr::now() + 3600;
    assert_eq!(tick(&s, later).await, 0);
    assert_eq!(upstream_requests(&s.upstream).await, 1);
    // The breaker holds it back: the next ticks do not ask again.
    assert_eq!(tick(&s, later + 20).await, 0);
    assert_eq!(tick(&s, later + 120).await, 0);
    assert_eq!(upstream_requests(&s.upstream).await, 1);
    let log = s.app.send(get("/api/v1/indexers/requests?source=prefetch").cookie(&s.cookie)).await;
    let rows = log.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{}", log.raw);
    assert_eq!((rows[0]["origin"].clone(), rows[0]["error"].clone()), (json!("error"), json!("indexer_error")));
    // The *arr's poll still gets the older answer.
    assert_eq!(poll(&s).await, "hit");
}

#[tokio::test]
async fn the_interval_is_checked() {
    let s = setup().await;
    for bad in [0, 4, 121, -1] {
        let r = set_indexer(&s, json!({ "rss_prefetch_minutes": bad })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    prefetch_every(&s, 5).await;
    prefetch_every(&s, 120).await;
    let off = set_indexer(&s, json!({ "rss_prefetch_minutes": null })).await;
    assert_eq!(off.body["rss_prefetch_minutes"], Value::Null);
}
