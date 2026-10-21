//! Indexer statistics (docs/specs/indexer-proxy.md §8.3): every upstream call is counted with its
//! kind, outcome and response time, and `GET /api/v1/indexers/stats` summarises them per indexer.

mod common;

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
    assert_ne!(s.api(&q(7)).await.status, StatusCode::OK);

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
