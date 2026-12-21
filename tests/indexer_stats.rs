//! Indexer statistics (docs/specs/indexer-proxy.md §8.3): every upstream call is counted with its
//! kind, outcome and response time, and `GET /api/v1/indexers/stats` summarises them per indexer.

use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

fn q(n: u32) -> String {
    format!("{SEARCH}&tmdbid={n}")
}

fn download_path(xml: &str) -> String {
    let start = xml.find("/torznab/").unwrap();
    let rest = &xml[start..];
    rest[..rest.find('<').unwrap()].to_owned()
}

fn kind<'a>(ix: &'a Value, k: &str) -> &'a Value {
    ix["by_kind"].as_array().unwrap().iter().find(|e| e["kind"] == k).unwrap_or_else(|| panic!("no {k}: {ix}"))
}

#[tokio::test]
async fn upstream_calls_are_counted_with_their_response_times_and_outcomes() {
    let s = setup().await;
    // tmdbid 50 answers slowly and with nothing; tmdbid 7 fails.
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("tmdbid", "50"))
        .respond_with(xml(results(&s.upstream.uri(), 0)).set_delay(Duration::from_millis(400)))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("tmdbid", "7"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&s.upstream)
        .await;

    let first = s.api(&q(1)).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.raw);
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "hit");
    assert_eq!(s.api(&q(2)).await.status, StatusCode::OK);
    assert_eq!(s.api(&q(50)).await.status, StatusCode::OK);
    let file = s.app.send(get(&download_path(&first.raw))).await;
    assert_eq!(file.status, StatusCode::OK);
    // Last, because a failure backs the indexer off.
    assert_eq!(s.api(&q(7)).await.headers["x-predatarr-cache"], "error");

    let r = s.app.send(get("/api/v1/indexers/stats?days=7").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["days"], json!(7));
    let ix = &r.body["indexers"][0];
    assert_eq!(ix["id"], json!(s.indexer));
    assert_eq!(ix["name"], json!("mock"));
    assert_eq!(ix["cache_hits"], json!(1));
    assert_eq!(ix["grabs"], json!(1));
    let search = kind(ix, "search");
    assert_eq!((search["ok"].clone(), search["failed"].clone()), (json!(3), json!(1)), "{ix}");
    assert!(search["latency"]["max_ms"].as_i64().unwrap() >= 400, "{search}");
    assert_eq!(kind(ix, "grab")["ok"], json!(1));
    assert!(ix["searches_ok"].as_i64().unwrap() >= 3);
    assert_eq!(ix["searches_failed"], json!(1));
    let lat = &ix["latency"];
    let (avg, p50, p95, max) = (
        lat["avg_ms"].as_i64().unwrap(),
        lat["p50_ms"].as_i64().unwrap(),
        lat["p95_ms"].as_i64().unwrap(),
        lat["max_ms"].as_i64().unwrap(),
    );
    assert!(avg > 0 && p50 <= p95 && p95 <= max && avg <= max, "{lat}");
    // Two releases each from tmdbid 1 and 2, none from 50.
    assert_eq!(
        (ix["results"].clone(), ix["answers"].clone(), ix["empty_answers"].clone()),
        (json!(4), json!(3), json!(1))
    );
    assert_eq!(ix["errors"], json!([{ "code": "indexer_error", "count": 1 }]));
    // One entry per day, today last, holding today's numbers.
    let days = ix["days"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    let today = days.last().unwrap();
    assert_eq!(today["failed"], json!(1));
    assert_eq!(today["cache_hits"], json!(1));
    assert!(today["avg_ms"].as_i64().is_some());
    assert!(days[0]["avg_ms"].is_null());
    assert!(days.windows(2).all(|w| w[0]["date"].as_str() < w[1]["date"].as_str()));
}

#[tokio::test]
async fn an_indexer_without_calls_has_zeros_and_no_times() {
    let s = setup().await;
    let r = s.app.send(get("/api/v1/indexers/stats").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["days"], json!(30));
    let ix = &r.body["indexers"][0];
    assert_eq!(ix["searches_ok"], json!(0));
    assert_eq!(ix["latency"], json!({ "avg_ms": null, "p50_ms": null, "p95_ms": null, "max_ms": null }));
    assert_eq!(ix["days"].as_array().unwrap().len(), 30);
}

#[tokio::test]
async fn the_range_is_validated_and_the_stats_need_a_session() {
    let s = setup().await;
    for bad in ["0", "366", "-1", "x"] {
        let r = s.app.send(get(&format!("/api/v1/indexers/stats?days={bad}")).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let r = s.app.send(get("/api/v1/indexers/stats?days=7&extra=1").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let anon = s.app.send(get("/api/v1/indexers/stats")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_hourly_range_has_one_entry_per_hour_ending_with_this_one() {
    let s = setup().await;
    assert_eq!(s.api(&q(1)).await.status, StatusCode::OK);
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "hit");
    let file = s.app.send(get(&download_path(&s.api(&q(2)).await.raw))).await;
    assert_eq!(file.status, StatusCode::OK);

    let r = s.app.send(get("/api/v1/indexers/stats?hours=24").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["granularity"].clone(), r.body["hours"].clone(), r.body["days"].clone()),
        (json!("hour"), json!(24), json!(1))
    );
    let ix = &r.body["indexers"][0];
    let hours = ix["days"].as_array().unwrap();
    assert_eq!(hours.len(), 24);
    let now = hours.last().unwrap();
    assert_eq!(now["date"].as_str().unwrap().len(), "2026-10-25T14".len(), "{now}");
    assert!(hours.windows(2).all(|w| w[0]["date"].as_str() < w[1]["date"].as_str()));
    // At least the two searches reached the indexer; the repeated one was answered from the cache.
    assert!(now["queries"].as_i64().unwrap() >= 2, "{now}");
    assert_eq!((now["cache_hits"].clone(), now["grabs"].clone()), (json!(1), json!(1)));
    assert!(now["avg_ms"].as_i64().is_some());
    assert_eq!(ix["queries"], now["queries"]);
    assert_eq!(ix["grabs"], json!(1));
    // The daily view counts the same calls.
    let d = s.app.send(get("/api/v1/indexers/stats?days=1").cookie(&s.cookie)).await;
    let today = &d.body["indexers"][0]["days"][0];
    assert_eq!((today["queries"].clone(), today["grabs"].clone()), (now["queries"].clone(), json!(1)));
    assert_eq!(d.body["granularity"], json!("day"));
}

#[tokio::test]
async fn the_24_hour_limits_are_estimated_from_when_the_indexer_refused() {
    let s = setup().await;
    let first = s.api(&q(1)).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(s.api(&q(2)).await.status, StatusCode::OK);
    let ok_file = s.app.send(get(&download_path(&first.raw))).await;
    assert_eq!(ok_file.status, StatusCode::OK);
    let before = s.app.send(get("/api/v1/indexers/stats?hours=1").cookie(&s.cookie)).await;
    let reached = before.body["indexers"][0]["queries"].as_i64().unwrap();
    let limits = &before.body["indexers"][0]["limits"];
    assert_eq!(limits["searches"]["hits"], json!(0));
    assert_eq!(limits["searches"]["estimate"], Value::Null);
    assert_eq!(limits["searches"]["peak_24h"], json!(reached), "never limited: at least what it allowed");

    // The search limit runs out (Newznab 500 in a 200), then the download limit (501).
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("tmdbid", "3"))
        .respond_with(xml(r#"<error code="500" description="Request limit reached"/>"#.into()))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    assert_eq!(s.api(&q(3)).await.headers["x-predatarr-cache"], "error", "the *arr got an empty page");
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(xml(r#"<error code="501" description="Download limit reached"/>"#.into()))
        .mount(&s.upstream)
        .await;
    let second_link = first.raw.split("<link>").nth(2).unwrap().split("</link>").next().unwrap().to_owned();
    let refused = s.app.send(get(second_link.split("predatarr.test").nth(1).unwrap())).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.raw);

    let r = s.app.send(get("/api/v1/indexers/stats").cookie(&s.cookie)).await;
    assert_eq!(r.body["limit_days"], json!(30));
    let l = &r.body["indexers"][0]["limits"];
    let searches = &l["searches"];
    assert_eq!(searches["hits"], json!(1), "{l}");
    assert_eq!(searches["estimate"], json!(reached), "the refused search does not count");
    assert_eq!((searches["low"].clone(), searches["high"].clone()), (json!(reached), json!(reached)));
    let at = searches["last_hit_at"].as_i64().unwrap();
    assert_eq!(at % 3600, 0);
    assert!((now() - 3600..=now()).contains(&at), "{at}");
    assert_eq!(searches["configured"], Value::Null);
    let downloads = &l["downloads"];
    assert_eq!((downloads["hits"].clone(), downloads["estimate"].clone()), (json!(1), json!(1)), "{l}");
}

#[tokio::test]
async fn an_hourly_range_is_validated() {
    let s = setup().await;
    for bad in ["hours=0", "hours=169", "hours=x", "days=7&hours=24"] {
        let r = s.app.send(get(&format!("/api/v1/indexers/stats?{bad}")).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}
