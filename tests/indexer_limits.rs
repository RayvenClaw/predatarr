//! Hourly and rolling limits, and the limits an indexer reports itself (indexer-proxy spec §8.1).

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use predatarr::db::indexers::{self as idb, LimitUnit};
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer};

const HOUR: i64 = 3_600;

async fn put_limits(s: &Setup, body: serde_json::Value) -> Resp {
    let mut b = json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true });
    b.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    s.app.send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(b.to_string()).cookie(&s.cookie)).await
}

#[tokio::test]
async fn a_rolling_window_counts_the_last_24_hours_and_an_hourly_one_the_current_hour() {
    let s = setup().await;
    let db = &s.app.state.db;
    let id = s.indexer;
    let t0 = 1_900_000_000 - 1_900_000_000 % HOUR + 600; // ten minutes into an hour

    // Rolling, 3 per 24 hours: two taken 23 hours ago, one now: full; the oldest leaves an hour later.
    for at in [t0 - 23 * HOUR, t0 - 23 * HOUR + 60, t0] {
        assert!(idb::take_in(db, id, at, "grabs", Some(3), LimitUnit::Rolling).await.unwrap(), "{at}");
    }
    assert!(!idb::take_in(db, id, t0 + 1, "grabs", Some(3), LimitUnit::Rolling).await.unwrap(), "window full");
    assert_eq!(idb::used_in(db, id, t0 + 1, "grabs", LimitUnit::Rolling).await.unwrap(), 3);
    // The hour the first two were taken in is out of the window an hour later: room for two more.
    assert!(idb::take_in(db, id, t0 + HOUR, "grabs", Some(3), LimitUnit::Rolling).await.unwrap());
    assert!(idb::take_in(db, id, t0 + HOUR, "grabs", Some(3), LimitUnit::Rolling).await.unwrap());
    assert!(!idb::take_in(db, id, t0 + HOUR, "grabs", Some(3), LimitUnit::Rolling).await.unwrap());

    // Hourly: the current hour only; the next hour starts at zero.
    for _ in 0..2 {
        assert!(idb::take_in(db, id, t0 + 30 * HOUR, "queries", Some(2), LimitUnit::Hour).await.unwrap());
    }
    assert!(!idb::take_in(db, id, t0 + 30 * HOUR + 5, "queries", Some(2), LimitUnit::Hour).await.unwrap());
    assert!(idb::take_in(db, id, t0 + 31 * HOUR, "queries", Some(2), LimitUnit::Hour).await.unwrap());
    assert_eq!(LimitUnit::Hour.retry_secs(t0), 3_000);

    // Calendar days stay as they were, and the window units still feed the day's statistics.
    let day = idb::day_of(t0 + 30 * HOUR);
    assert!(idb::usage_day(db, id, day).await.unwrap().queries >= 2);
    assert!(idb::take_in(db, id, t0 + 100 * HOUR, "queries", Some(1), LimitUnit::Day).await.unwrap());
    assert!(!idb::take_in(db, id, t0 + 100 * HOUR, "queries", Some(1), LimitUnit::Day).await.unwrap());
    // A window unit without a limit only counts.
    assert!(idb::take_in(db, id, t0, "queries", None, LimitUnit::Rolling).await.unwrap());
}

#[tokio::test]
async fn an_hourly_query_limit_holds_the_proxy_back_and_is_shown() {
    let s = setup().await;
    let r = put_limits(&s, json!({ "queries_per_day": 1, "queries_unit": "hour" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["queries_unit"].as_str(), r.body["grabs_unit"].as_str()), (Some("hour"), Some("day")));

    let first = s.api("t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=0133093").await;
    assert!(first.raw.contains("<item>"), "{}", first.raw);
    let second = s.api("t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=0111161").await;
    assert_eq!(second.headers.get("x-predatarr-cache").and_then(|v| v.to_str().ok()), Some("error"), "{}", second.raw);
    assert!(!second.raw.contains("<item>"));

    let one = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!((one.body["queries_used"].as_i64(), one.body["queries_per_day"].as_i64()), (Some(1), Some(1)));

    let bad = put_limits(&s, json!({ "queries_unit": "fortnight" })).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
    // Omitted: the stored choice stays.
    let kept = put_limits(&s, json!({ "queries_per_day": 5 })).await;
    assert_eq!(kept.body["queries_unit"], "hour");
}

#[tokio::test]
async fn the_limits_an_indexer_reports_apply_only_when_asked_for() {
    let s = setup().await;
    // Caps that say 1 API hit per day, in either letter case.
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.replace(
            r#"<limits max="100" default="100"/>"#,
            r#"<limits max="100" default="100" apiMax="1" GRABMAX="7"/>"#,
        )))
        .mount(&upstream)
        .await;
    mount_ok(&upstream).await;
    sqlx::query("UPDATE indexer SET base_url = ? WHERE id = ?")
        .bind(format!("{}/", upstream.uri()))
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.invalidate_auth();
    let q = |n: u32| format!("t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=01{n:05}");
    assert!(s.api("t=caps").await.raw.contains("<caps"));
    assert!(s.api(&q(1)).await.raw.contains("<item>"));
    let shown = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(
        (shown.body["reported"]["api_max"].as_i64(), shown.body["reported"]["grab_max"].as_i64()),
        (Some(1), Some(7)),
        "{}",
        shown.raw
    );
    // Off: reported only. A second search still goes through.
    assert!(s.api(&q(2)).await.raw.contains("<item>"));

    // On: its one per day is the limit; today's two are already over it.
    let on = put_limits(&s, json!({ "use_reported_limits": true, "base_url": format!("{}/", upstream.uri()) })).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.raw);
    s.app.state.indexers.invalidate_auth();
    let blocked = s.api(&q(3)).await;
    assert!(!blocked.raw.contains("<item>"), "{}", blocked.raw);
}

#[tokio::test]
async fn an_answer_with_nothing_left_in_its_rate_headers_holds_the_indexer_back() {
    let s = setup().await;
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(
            xml(results(&upstream.uri(), 2))
                .insert_header("X-RateLimit-Limit", "10")
                .insert_header("X-RateLimit-Remaining", "0")
                .insert_header("X-RateLimit-Reset", "120"),
        )
        .mount(&upstream)
        .await;
    sqlx::query("UPDATE indexer SET base_url = ?, use_reported_limits = 1 WHERE id = ?")
        .bind(format!("{}/", upstream.uri()))
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.invalidate_auth();
    let q = |n: u32| format!("t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=02{n:05}");
    assert!(s.api(&q(1)).await.raw.contains("<item>"));
    let asked = upstream
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v == "movie"))
        .count();
    let held = s.api(&q(2)).await;
    assert!(!held.raw.contains("<item>"), "held back until the window resets: {}", held.raw);
    let after = upstream
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v == "movie"))
        .count();
    assert_eq!(asked, after, "no second call reached the indexer");
    let shown = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(
        (shown.body["reported"]["rate_limit"].as_i64(), shown.body["reported"]["rate_remaining"].as_i64()),
        (Some(10), Some(0))
    );
}
