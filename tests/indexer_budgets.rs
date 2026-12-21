//! Indexer budgets, the release-file cache, content checks and the outbound proxy
//! (docs/specs/indexer-proxy.md §8, §5.4, §9.3).

use crate::common;

use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

fn q(n: u32) -> String {
    format!("{SEARCH}&tmdbid={n}")
}

async fn edit(s: &Setup, extra: serde_json::Value) -> Resp {
    let mut body = json!({
        "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true,
    });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    s.app
        .send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(body.to_string()).cookie(&s.cookie))
        .await
}

fn download_path(xml: &str) -> String {
    let start = xml.find("/torznab/").unwrap();
    let rest = &xml[start..];
    rest[..rest.find('<').unwrap()].to_owned()
}

#[tokio::test]
async fn the_daily_query_limit_stops_upstream_calls_and_serves_what_is_cached() {
    let s = setup().await;
    let r = edit(&s, json!({ "queries_per_day": 2 })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["queries_per_day"], json!(2));
    assert_eq!(s.api(&q(1)).await.status, StatusCode::OK);
    assert_eq!(s.api(&q(2)).await.status, StatusCode::OK);
    // Spent: a new search gets an empty page, not a 429 the *arr would hold against the indexer.
    let third = s.api(&q(3)).await;
    assert_eq!(third.status, StatusCode::OK, "{}", third.raw);
    assert_eq!(third.headers["x-predatarr-cache"], "error");
    assert!(!third.headers.contains_key("retry-after") && !third.raw.contains("<item>"), "{}", third.raw);
    assert_eq!(searches(&s.upstream).await, 2, "nothing more reached the indexer");
    // The request log says whose limit it was: the one set here, not the indexer's word.
    let log = s.app.send(get("/api/v1/indexers/requests?origin=error").cookie(&s.cookie)).await;
    let errors: Vec<_> = log.body["requests"].as_array().unwrap().iter().map(|r| r["error"].clone()).collect();
    assert_eq!(errors, vec![json!("query_limit_reached")], "{}", log.raw);
    // What is cached is still served, and an expired answer stands in for a refused one.
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "hit");
    sqlx::query("UPDATE cache_entry SET fresh_until = fresh_until - 7200 WHERE kind = 'search'")
        .execute(&s.app.state.db)
        .await
        .unwrap();
    predatarr::indexers::service::cache_changed();
    let stale = s.api(&q(1)).await;
    assert_eq!((stale.status, stale.headers["x-predatarr-cache"].to_str().unwrap()), (StatusCode::OK, "stale"));
    // The numbers are visible, per indexer and per day.
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["queries_today"], json!(2));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let usage = s.app.send(get(&format!("/api/v1/indexers/{}/usage?days=7", s.indexer)).cookie(&s.cookie)).await;
    let today = &usage.body["days"][0];
    assert_eq!(
        (today["queries"].clone(), today["cache_hits"].clone(), today["stale_served"].clone()),
        (json!(2), json!(1), json!(1))
    );
    assert_eq!(usage.body["queries_per_day"], json!(2));
    // A refused call is not an indexer failure: it does not back the indexer off.
    let state = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(state.body["state"], json!("ok"));
}

#[tokio::test]
async fn the_limits_are_validated() {
    let s = setup().await;
    for bad in [
        json!({ "queries_per_day": 0 }),
        json!({ "grabs_per_day": 2_000_000 }),
        json!({ "min_interval_ms": -1 }),
        json!({ "min_interval_ms": 60_001 }),
        json!({ "max_concurrent": 0 }),
        json!({ "max_concurrent": 11 }),
    ] {
        assert_eq!(edit(&s, bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    for bad in ["0", "366", "x"] {
        let r = s.app.send(get(&format!("/api/v1/indexers/{}/usage?days={bad}", s.indexer)).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(s.app.send(get("/api/v1/indexers/999/usage").cookie(&s.cookie)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        s.app.send(get(&format!("/api/v1/indexers/{}/usage", s.indexer))).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn calls_to_one_indexer_are_spaced_and_limited_in_number() {
    let s = setup().await;
    assert_eq!(edit(&s, json!({ "min_interval_ms": 400 })).await.status, StatusCode::OK);
    let started = Instant::now();
    let (q1, q2) = (q(1), q(2));
    let (a, b) = tokio::join!(s.api(&q1), s.api(&q2));
    assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK));
    assert!(
        started.elapsed() >= Duration::from_millis(380),
        "the second call waited its turn: {:?}",
        started.elapsed()
    );

    // A turn too far away is not waited for: that search gets an empty page, never an error.
    assert_eq!(edit(&s, json!({ "min_interval_ms": 3000 })).await.status, StatusCode::OK);
    let url = |n| s.url(&q(n));
    let all = futures_util::future::join_all((10..16).map(|n| s.app.send(get(&url(n))))).await;
    assert!(all.iter().all(|r| r.status == StatusCode::OK && !r.headers.contains_key("retry-after")));
    assert!(all.iter().any(|r| r.headers["x-predatarr-cache"] == "error"));
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["state"], json!("ok"), "waiting for one's turn is not a failure");
}

#[tokio::test]
async fn at_most_max_concurrent_calls_run_at_once() {
    let s = setup().await;
    assert_eq!(edit(&s, json!({ "max_concurrent": 1 })).await.status, StatusCode::OK);
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(results(&s.upstream.uri(), 1)).set_delay(Duration::from_millis(300)))
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&s.upstream)
        .await;
    let started = Instant::now();
    let url = |n| s.url(&q(n));
    let all = futures_util::future::join_all((1..=3).map(|n| s.app.send(get(&url(n))))).await;
    assert!(all.iter().all(|r| r.status == StatusCode::OK));
    assert!(started.elapsed() >= Duration::from_millis(880), "serialised: {:?}", started.elapsed());
}

#[tokio::test]
async fn a_retried_grab_is_served_from_the_file_cache_and_counts_once() {
    let s = setup().await;
    assert_eq!(edit(&s, json!({ "grabs_per_day": 1 })).await.status, StatusCode::OK);
    let r = s.api(&q(1)).await;
    let first = download_path(&r.raw);
    let file = s.app.send(get(&first)).await;
    assert_eq!(file.status, StatusCode::OK);
    let again = s.app.send(get(&first)).await;
    assert_eq!((again.status, again.bytes.clone()), (StatusCode::OK, b"d8:announce3:fooe".to_vec()));
    let fetched =
        s.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with("/files/")).count();
    assert_eq!(fetched, 1, "the second download came from the cache");
    // A new token for the same release (a repeated search) is still the same file.
    let same = s.app.send(get(&download_path(&s.api(&q(1)).await.raw))).await;
    assert_eq!(same.status, StatusCode::OK);
    // A different release is a second grab, and the day allows one.
    let second_release = s.api(&q(1)).await.raw;
    let second_link = second_release.split("<link>").nth(2).unwrap().split("</link>").next().unwrap().to_owned();
    let path_only = second_link.split("predatarr.test").nth(1).unwrap().to_owned();
    let refused = s.app.send(get(&path_only)).await;
    // "No such item": the *arr moves on to another release instead of marking the indexer failed.
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.raw);
    assert!(!refused.headers.contains_key("retry-after"));
    let usage = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(usage.body["grabs_today"], json!(1));
}

#[tokio::test]
async fn a_spent_download_limit_is_counted_but_the_arr_only_sees_the_release_gone() {
    let s = setup().await;
    let dl = download_path(&s.api(&q(1)).await.raw);
    s.upstream.reset().await;
    // Newznab indexers answer a spent download limit with HTTP 200 and an error document.
    Mock::given(method("GET"))
        .respond_with(xml(r#"<?xml version="1.0"?><error code="501" description="Download limit reached"/>"#.into()))
        .mount(&s.upstream)
        .await;
    let file = s.app.send(get(&dl)).await;
    assert_eq!(file.status, StatusCode::NOT_FOUND, "{}", file.raw);
    assert!(!file.headers.contains_key("retry-after"));
    let stats = s.app.send(get("/api/v1/indexers/stats?days=1").cookie(&s.cookie)).await;
    assert_eq!(stats.body["indexers"][0]["errors"], json!([{ "code": "indexer_rate_limited", "count": 1 }]));
}

#[tokio::test]
async fn release_files_are_judged_by_what_they_are() {
    let s = setup().await;
    let r = s.api(&q(1)).await;
    let dl = download_path(&r.raw);
    for (ctype, body, ok) in [
        ("application/octet-stream", b"d8:announce3:fooe".to_vec(), true),
        ("", b"d4:infod4:name1:xee".to_vec(), true),
        ("text/html", b"<html>login</html>".to_vec(), false),
        ("application/json", br#"{"error":"key"}"#.to_vec(), false),
        ("application/octet-stream", b"<html>please log in</html>".to_vec(), false),
        ("application/x-bittorrent", b"not a torrent".to_vec(), false),
    ] {
        s.upstream.reset().await;
        let mut t = ResponseTemplate::new(200).set_body_bytes(body.clone());
        if !ctype.is_empty() {
            t = t.insert_header("content-type", ctype);
        }
        Mock::given(method("GET")).respond_with(t).mount(&s.upstream).await;
        sqlx::query("DELETE FROM file_cache").execute(&s.app.state.db).await.unwrap();
        let file = s.app.send(get(&dl)).await;
        assert_eq!(file.status == StatusCode::OK, ok, "{ctype} {:?}", String::from_utf8_lossy(&body));
        if !ok {
            assert_eq!(file.status, StatusCode::NOT_FOUND);
        }
    }
}

#[tokio::test]
async fn nzb_files_must_look_like_nzb() {
    let app = app_with_user(&[]).await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let upstream = MockServer::start().await;
    let cookie = app.login().await;
    let c = app.send(post("/api/v1/indexers", json!({ "name": "u", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": "k" })).cookie(&cookie)).await;
    let ix = c.body["id"].as_i64().unwrap();
    app.send(
        req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{ix}")).body("{}".into()).cookie(&cookie),
    )
    .await;
    let key =
        app.send(post(&format!("/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie)).await.body
            ["proxy_key"]
            .as_str()
            .unwrap()
            .to_owned();
    Mock::given(method("GET")).and(path("/api")).respond_with(xml(results(&upstream.uri(), 1))).mount(&upstream).await;
    let page = app.send(get(&format!("/torznab/{instance}/{ix}/api?{SEARCH}&tmdbid=1&apikey={key}"))).await;
    let dl = download_path(&page.raw);
    for (body, ok) in [
        (r#"<?xml version="1.0"?><!DOCTYPE nzb><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file/></nzb>"#, true),
        ("\u{feff}<nzb><file/></nzb>", true),
        ("<html>error</html>", false),
        ("<?xml version=\"1.0\"?><error code=\"100\"/>", false),
    ] {
        upstream.reset().await;
        sqlx::query("DELETE FROM file_cache").execute(&app.state.db).await.unwrap();
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(body),
            )
            .mount(&upstream)
            .await;
        let file = app.send(get(&dl)).await;
        assert_eq!(file.status == StatusCode::OK, ok, "{body}");
        if ok {
            assert_eq!(file.headers[header::CONTENT_TYPE], "application/x-nzb");
        }
    }
}

use axum::http::header;

#[tokio::test]
async fn an_indexer_can_be_reached_through_an_outbound_proxy() {
    let s = setup().await;
    // The "proxy" is a mock server: an http proxy receives absolute-form requests for the real host.
    let proxy = MockServer::start().await;
    mount_ok(&proxy).await;
    let gone = edit(&s, json!({ "proxy_id": 999 })).await;
    assert_eq!(gone.status, StatusCode::BAD_REQUEST, "a proxy that is not saved: {}", gone.raw);
    let saved = s.app.add_proxy(&s.cookie, "out", &proxy.uri()).await;
    let r = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer))
                .body(json!({ "name": "mock", "protocol": "torrent", "base_url": "http://indexer.invalid:8080", "allow_http": true, "api_key": UPSTREAM_KEY, "proxy_id": saved }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["proxy_id"], json!(saved));
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT url_enc FROM proxy_server").fetch_one(&s.app.state.db).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains("127.0.0.1"), "encrypted at rest");

    // The host does not exist: only the proxy can have answered.
    let page = s.api(&q(1)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.raw);
    assert_eq!(page.raw.matches("<item>").count(), 2);
    let seen = proxy.received_requests().await.unwrap();
    assert!(
        seen.iter().any(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v == "movie")),
        "the search went through the proxy"
    );
    // Testing uses the stored proxy.
    let t = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": "http://indexer.invalid:8080", "allow_http": true, "indexer_id": s.indexer }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(t.body["ok"], json!(true), "{}", t.raw);

    // Updating without proxy_id keeps it; null removes it.
    let keep = edit_with(&s, "http://indexer.invalid:8080", json!({})).await;
    assert_eq!(keep.body["proxy_id"], json!(saved));
    let gone = edit_with(&s, "http://indexer.invalid:8080", json!({ "proxy_id": null })).await;
    assert_eq!(gone.body["proxy_id"], json!(null), "{}", gone.raw);
}

async fn edit_with(s: &Setup, base: &str, extra: serde_json::Value) -> Resp {
    let mut body = json!({ "name": "mock", "protocol": "torrent", "base_url": base, "allow_http": true });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    s.app
        .send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(body.to_string()).cookie(&s.cookie))
        .await
}

#[tokio::test]
async fn link_tags_are_validated_and_sorted() {
    let s = setup().await;
    let put = |body: serde_json::Value| {
        s.app.send(
            req(Method::PUT, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer))
                .body(body.to_string())
                .cookie(&s.cookie),
        )
    };
    let ok = put(json!({ "tags": ["usenet", "fast", "fast"] })).await;
    assert_eq!(ok.body["tags"], json!(["fast", "usenet"]));
    for bad in [
        json!(["Upper"]),
        json!(["with space"]),
        json!([""]),
        json!(["a".repeat(33)]),
        json!((0..11).map(|i| format!("t{i}")).collect::<Vec<_>>()),
    ] {
        assert_eq!(put(json!({ "tags": bad.clone() })).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn each_counter_is_one_upsert_that_honours_its_limit() {
    use predatarr::db::indexers as idx;
    let s = setup().await;
    let db = &s.app.state.db;
    let today = idx::day_of(predatarr::now());
    // A zero limit refuses even before the day has a row.
    assert!(!idx::take_query(db, s.indexer, today + 1, Some(0)).await.unwrap());
    assert_eq!(idx::usage_day(db, s.indexer, today + 1).await.unwrap().queries, 0);
    // No limit always counts; a limit counts up to itself.
    assert!(idx::take_query(db, s.indexer, today + 1, None).await.unwrap());
    assert!(idx::take_query(db, s.indexer, today + 1, Some(2)).await.unwrap());
    assert!(!idx::take_query(db, s.indexer, today + 1, Some(2)).await.unwrap());
    assert!(idx::take_grab(db, s.indexer, today + 1, Some(1)).await.unwrap());
    assert!(!idx::take_grab(db, s.indexer, today + 1, Some(1)).await.unwrap());
    idx::bump(db, s.indexer, today + 1, "cache_hits").await.unwrap();
    idx::bump(db, s.indexer, today + 1, "errors").await.unwrap();
    idx::bump(db, s.indexer, today + 1, "not_a_column").await.unwrap();
    idx::bump(db, s.indexer, today + 2, "stale_served").await.unwrap();
    let u = idx::usage_day(db, s.indexer, today + 1).await.unwrap();
    assert_eq!((u.queries, u.grabs, u.cache_hits, u.errors, u.stale_served), (2, 1, 1, 1, 0));
    let next = idx::usage_day(db, s.indexer, today + 2).await.unwrap();
    assert_eq!((next.queries, next.stale_served), (0, 1));
}

#[tokio::test]
async fn a_spent_daily_limit_is_shown_as_limited_and_listed_as_a_problem() {
    let s = setup().await;
    edit(&s, json!({ "queries_per_day": 1 })).await;
    s.api(&q(1)).await;
    s.api(&q(2)).await;
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!((ix.body["state"].clone(), ix.body["limited"].clone()), (json!("ok"), json!("limit_reached")));
    let problems = s.app.send(get("/api/v1/system/problems").cookie(&s.cookie)).await;
    assert!(problems.raw.contains("indexer_limited") && problems.raw.contains("limit_reached"), "{}", problems.raw);
}

#[tokio::test]
async fn an_indexer_that_rate_limits_below_the_limit_teaches_predatarr_its_real_one() {
    let s = setup().await;
    edit(&s, json!({ "queries_per_day": 1000 })).await;
    // It lets 25 searches through, then refuses for two hours.
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "7200"))
        .with_priority(5)
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(results(&s.upstream.uri(), 1)))
        .up_to_n_times(25)
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    mount_ok(&s.upstream).await;
    for n in 1..=26 {
        s.api(&q(n)).await;
    }
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["learned_queries_per_day"], json!(25), "{}", ix.raw);
    assert_eq!(ix.body["limited"], json!("rate_limited"), "{}", ix.raw);

    // Once the wait is over it keeps to what it learned: no call past 25 today.
    sqlx::query("UPDATE indexer SET backoff_until = NULL, state = 'ok', last_error = NULL WHERE id = ?")
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.forget_backoff(s.indexer);
    s.app.state.indexers.invalidate_auth();
    let before = searches(&s.upstream).await;
    s.api(&q(40)).await;
    assert_eq!(searches(&s.upstream).await, before, "the learned limit holds");
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["limited"], json!("learned_limit_reached"), "{}", ix.raw);

    // A person can forget it; it is audit-logged.
    let path = format!("/api/v1/indexers/{}/learned-limit", s.indexer);
    let reset = s.app.send(req(Method::DELETE, &path).cookie(&s.cookie)).await;
    assert_eq!(reset.status, StatusCode::OK, "{}", reset.raw);
    assert_eq!(reset.body["learned_queries_per_day"], json!(null));
    assert_eq!(reset.body["limited"], json!(null));
    let audit = s.app.send(get("/api/v1/audit?action=indexer_learned_limit_reset").cookie(&s.cookie)).await;
    assert!(audit.raw.contains("indexer_learned_limit_reset"), "{}", audit.raw);
}

/// Only the calendar day was looked at: an indexer out of its rolling 24 hours answered nothing
/// new for hours, and no problem was listed.
#[tokio::test]
async fn a_spent_rolling_limit_is_a_problem_too_and_says_it_is_no_calendar_day() {
    let s = setup().await;
    edit(&s, json!({ "queries_per_day": 1, "queries_unit": "rolling" })).await;
    s.api(&q(1)).await;
    s.api(&q(2)).await;
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(
        (ix.body["state"].clone(), ix.body["limited"].clone()),
        (json!("ok"), json!("window_limit_reached")),
        "{}",
        ix.raw
    );
    let problems = s.app.send(get("/api/v1/system/problems").cookie(&s.cookie)).await;
    let listed: Vec<(&str, &str)> = problems
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["kind"].as_str().unwrap(), p["detail"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(listed, [("indexer_limited", "window_limit_reached")], "{}", problems.raw);
    // With room again it is gone.
    edit(&s, json!({ "queries_per_day": 5, "queries_unit": "rolling" })).await;
    let problems = s.app.send(get("/api/v1/system/problems").cookie(&s.cookie)).await;
    assert_eq!(problems.body, json!([]), "{}", problems.raw);
}

#[tokio::test]
async fn a_short_rate_limit_is_a_burst_and_teaches_nothing() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "60"))
        .with_priority(5)
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(results(&s.upstream.uri(), 1)))
        .up_to_n_times(25)
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    mount_ok(&s.upstream).await;
    for n in 1..=26 {
        s.api(&q(n)).await;
    }
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["learned_queries_per_day"], json!(null), "{}", ix.raw);
}

/// Refuse the next `times` movie searches with a 429 that asks for `after` seconds, then answer.
async fn refuse_bursts(s: &Setup, after: &str, times: u64) {
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", after))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    mount_ok(&s.upstream).await;
}

/// A burst limit ("too many requests, retry in a second") used to cost the search and block the
/// indexer for a minute, shown as a spent request limit.
#[tokio::test]
async fn a_burst_refusal_that_asks_for_seconds_is_waited_out_and_asked_again() {
    let s = setup().await;
    refuse_bursts(&s, "1", 1).await;
    let started = Instant::now();
    let r = s.api(&q(1)).await;
    assert!(r.raw.contains("<item>"), "the search got its answer: {}", r.raw);
    assert_eq!(r.headers["x-predatarr-cache"], "miss");
    assert!(started.elapsed() >= Duration::from_millis(950), "it waited what the indexer asked");
    assert_eq!(searches(&s.upstream).await, 2, "refused once, then answered");
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!((ix.body["state"].clone(), ix.body["limited"].clone()), (json!("ok"), json!(null)), "{}", ix.raw);
    assert_eq!(ix.body["queries_today"], json!(2), "both calls count: {}", ix.raw);

    // Its calls are kept apart from then on, so the burst does not come again.
    let started = Instant::now();
    let (q2, q3, q4) = (q(2), q(3), q(4));
    let (a, b, c) = tokio::join!(s.api(&q2), s.api(&q3), s.api(&q4));
    assert!([&a, &b, &c].iter().all(|r| r.raw.contains("<item>")));
    assert!(
        started.elapsed() >= Duration::from_millis(950),
        "three calls, half a second apart: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_short_rate_limit_waits_what_the_indexer_asked_not_a_minute() {
    let s = setup().await;
    refuse_bursts(&s, "20", 100).await;
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "error");
    assert_eq!(s.api(&q(2)).await.headers["x-predatarr-cache"], "error");
    assert_eq!(searches(&s.upstream).await, 1, "too long to wait out, and not asked again meanwhile");
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    let wait = ix.body["backoff_until"].as_i64().unwrap() - predatarr::now();
    assert!((15..=20).contains(&wait), "the indexer's own 20 seconds: {}", ix.raw);
    assert_eq!(ix.body["limited"], json!("rate_limited"));
}

/// An indexer whose quota is spent may ask for a second at a time for hours: the second refusal of
/// a run is not waited out again, and holds the indexer back for a minute.
#[tokio::test]
async fn short_refusals_that_repeat_hold_the_indexer_back_longer() {
    let s = setup().await;
    refuse_bursts(&s, "1", 100).await;
    assert_eq!(s.api(&q(1)).await.headers["x-predatarr-cache"], "error");
    assert_eq!(searches(&s.upstream).await, 2, "asked once more after the second it asked for, and no more");
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    let wait = ix.body["backoff_until"].as_i64().unwrap() - predatarr::now();
    assert!((55..=60).contains(&wait), "a minute after the second refusal: {}", ix.raw);
    assert_eq!(s.api(&q(2)).await.headers["x-predatarr-cache"], "error");
    assert_eq!(searches(&s.upstream).await, 2);
}

/// One long run of text searches (a long anime's absolute episode numbers under six aliases) spent a
/// whole rolling day and left the RSS polls with nothing for hours: a fifth of the limit is theirs.
#[tokio::test]
async fn searches_stop_a_fifth_short_of_the_limit_and_leave_it_to_the_rss_polls() {
    let s = setup().await;
    edit(&s, json!({ "queries_per_day": 10, "queries_unit": "rolling" })).await;
    // Ten searches: the first eight reach the indexer, the last two are refused locally.
    for n in 1..=10 {
        s.api(&q(n)).await;
    }
    assert_eq!(searches(&s.upstream).await, 8, "the searches keep to four fifths");
    let refused = s.api(&q(11)).await;
    assert_eq!(refused.headers["x-predatarr-cache"], "error", "{}", refused.raw);
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["limited"], json!("window_limit_reached"), "{}", ix.raw);
    // An RSS poll (no ids, no text) still gets through, twice, then the whole limit is spent.
    let rss = |n: u32| format!("t=movie&cat=2000,2040,{n}&extended=1&offset=0&limit=100");
    for n in 1..=3 {
        s.api(&rss(n)).await;
    }
    assert_eq!(searches(&s.upstream).await, 10, "RSS used the reserve and stopped at the limit");
}
