//! Smart indexing statistics (docs/specs/indexer-proxy.md §8.4): every answer predatarr gives the
//! *arr on its Torznab endpoint is counted per hour with where it came from and how long it took,
//! and `GET /api/v1/indexers/answers` summarises them.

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

fn origin<'a>(body: &'a Value, o: &str) -> &'a Value {
    body["by_origin"].as_array().unwrap().iter().find(|e| e["origin"] == o).unwrap_or_else(|| panic!("no {o}: {body}"))
}

#[tokio::test]
async fn answers_are_counted_by_origin_with_predatarrs_answer_time() {
    let s = setup().await;
    // tmdbid 50 answers slowly; tmdbid 7 fails.
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("tmdbid", "50"))
        .respond_with(xml(results(&s.upstream.uri(), 1)).set_delay(Duration::from_millis(400)))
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

    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "miss");
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "hit");
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "hit");
    assert_eq!(s.api(&q(50)).await.headers["x-predatarr-cache"], "miss");
    assert_eq!(s.api("t=caps").await.status, StatusCode::OK);
    // Last, because a failure backs the indexer off.
    assert_eq!(s.api(&q(7)).await.headers["x-predatarr-cache"], "error", "an empty page stands in");
    // A wrong key or a bad parameter is not an answer worth counting: anyone can send those.
    let wrong = format!("/torznab/{}/{}/api?{}&apikey=nope", s.instance, s.indexer, q(1));
    assert_eq!(s.app.send(get(&wrong)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.api("t=bogus").await.status, StatusCode::BAD_REQUEST);

    let r = s.app.send(get("/api/v1/indexers/answers").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let b = &r.body;
    assert_eq!(b["hours"], json!(24));
    let t = &b["totals"];
    assert_eq!(t["answers"], json!(6), "{t}");
    assert_eq!(t["errors"], json!(1), "{t}");
    let searches = b["by_kind"].as_array().unwrap().iter().find(|k| k["kind"] == "search").unwrap();
    assert_eq!((searches["answers"].clone(), searches["hits"].clone()), (json!(5), json!(2)), "{searches}");
    assert_eq!(searches["misses"], json!(2));
    assert_eq!(b["by_kind"].as_array().unwrap().iter().find(|k| k["kind"] == "caps").unwrap()["answers"], json!(1));
    // Two releases each from three answers for tmdbid 1, one from tmdbid 50.
    assert_eq!(searches["releases"], json!(7), "{searches}");
    // The slow indexer answer shows in predatarr's time; the cache's answers are quicker.
    let upstream = &t["upstream_latency"];
    assert!(upstream["max_ms"].as_i64().unwrap() >= 400, "{upstream}");
    let cached = t["cached_latency"]["avg_ms"].as_i64().unwrap();
    assert!(cached < upstream["avg_ms"].as_i64().unwrap(), "{t}");
    assert_eq!(origin(b, "error")["answers"], json!(1));
    assert!(origin(b, "hit")["latency"]["p95_ms"].as_i64().is_some());
    // One entry per hour, the current hour last and holding every answer.
    let series = b["series"].as_array().unwrap();
    assert_eq!(series.len(), 24);
    let now = series.last().unwrap();
    assert_eq!(now["errors"], json!(1));
    assert!(now["hits"].as_i64().unwrap() >= 2, "{now}");
    assert!(now["avg_ms"].as_i64().is_some() && now["upstream_avg_ms"].as_i64().is_some(), "{now}");
    assert!(series[0]["avg_ms"].is_null());
    assert!(series.windows(2).all(|w| w[0]["date"].as_str() < w[1]["date"].as_str()));
    assert_eq!(b["by_instance"][0]["id"], json!(s.instance));
    assert_eq!(b["by_instance"][0]["answers"], json!(6));
    assert_eq!(b["by_indexer"][0]["name"], json!("mock"));

    // Narrowed to the instance and indexer, the same; to an indexer without answers, nothing.
    let one = s
        .app
        .send(
            get(&format!("/api/v1/indexers/answers?hours=168&instance={}&indexer={}", s.instance, s.indexer))
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.raw);
    assert_eq!(one.body["totals"]["answers"], json!(6));
    assert_eq!(one.body["series"].as_array().unwrap().len(), 168);
}

#[tokio::test]
async fn without_answers_there_are_zeros_and_no_times() {
    let s = setup().await;
    let r = s.app.send(get("/api/v1/indexers/answers?hours=720").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["totals"]["answers"], json!(0));
    assert_eq!(r.body["totals"]["latency"], json!({ "avg_ms": null, "p50_ms": null, "p95_ms": null, "max_ms": null }));
    assert_eq!(r.body["series"].as_array().unwrap().len(), 720);
    assert_eq!(r.body["by_origin"], json!([]));
    assert_eq!(r.body["by_instance"], json!([]));
}

#[tokio::test]
async fn the_range_and_filters_are_validated_and_a_session_is_needed() {
    let s = setup().await;
    for bad in ["hours=0", "hours=721", "hours=-1", "hours=x", "instance=0", "indexer=x", "extra=1"] {
        let r = s.app.send(get(&format!("/api/v1/indexers/answers?{bad}")).cookie(&s.cookie)).await;
        assert!(matches!(r.status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND), "{bad}: {}", r.raw);
    }
    for missing in ["instance=999", &format!("indexer={}", s.indexer + 100)] {
        let r = s.app.send(get(&format!("/api/v1/indexers/answers?{missing}")).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{missing}: {}", r.raw);
    }
    let anon = s.app.send(get("/api/v1/indexers/answers")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}
