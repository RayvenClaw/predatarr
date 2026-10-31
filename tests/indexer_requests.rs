//! The request log (docs/specs/indexer-proxy.md §8.5): every answer predatarr gives the *arr on its
//! Torznab endpoint and every grab is logged with where it came from and how long it took, and
//! `GET /api/v1/indexers/requests` lists them, newest first.

mod common;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use predatarr::db::indexers::{self as idb, RequestAdd};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093";

fn download_path(xml: &str) -> String {
    let start = xml.find("/torznab/").unwrap();
    let rest = &xml[start..];
    rest[..rest.find('<').unwrap()].to_owned()
}

async fn requests(s: &Setup, query: &str) -> Resp {
    s.app.send(get(&format!("/api/v1/indexers/requests{query}")).cookie(&s.cookie)).await
}

fn rows(r: &Resp) -> &Vec<Value> {
    r.body["requests"].as_array().unwrap_or_else(|| panic!("{}", r.raw))
}

#[tokio::test]
async fn every_answer_and_grab_is_logged_with_its_origin_and_time() {
    let s = setup().await;
    let first = s.api(SEARCH).await;
    assert_eq!(first.headers["x-predatarr-cache"], "miss");
    assert_eq!(s.api(SEARCH).await.headers["x-predatarr-cache"], "hit");
    let dl = download_path(&first.raw);
    assert_eq!(s.app.send(get(&dl)).await.status, StatusCode::OK);
    // A retried grab comes from the copy of the last few minutes.
    assert_eq!(s.app.send(get(&dl)).await.status, StatusCode::OK);
    // A wrong key, a bad parameter and a forged link are not logged: anyone can send those.
    let wrong = format!("/torznab/{}/{}/api?{SEARCH}&apikey=nope", s.instance, s.indexer);
    assert_eq!(s.app.send(get(&wrong)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.api("t=bogus").await.status, StatusCode::BAD_REQUEST);
    let forged = format!("/torznab/{}/{}/dl/00ff", s.instance, s.indexer);
    assert_eq!(s.app.send(get(&forged)).await.status, StatusCode::NOT_FOUND);

    let r = requests(&s, "").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let all = rows(&r);
    let seen: Vec<(&str, &str)> =
        all.iter().map(|e| (e["kind"].as_str().unwrap(), e["origin"].as_str().unwrap())).collect();
    assert_eq!(seen, [("grab", "hit"), ("grab", "miss"), ("search", "hit"), ("search", "miss")], "newest first");
    assert_eq!(r.body["next_before"], Value::Null);
    let search = &all[3];
    assert_eq!(search["source"], "arr");
    assert_eq!(search["instance_id"], json!(s.instance));
    assert!(search["instance_name"].is_string());
    assert_eq!((search["indexer_id"].clone(), search["indexer_name"].clone()), (json!(s.indexer), json!("mock")));
    assert_eq!(search["query"], "t=movie&cat=2000,2040&extended=1&imdbid=0133093&tmdbid=603");
    assert_eq!(search["releases"], json!(2));
    assert_eq!(search["error"], Value::Null);
    assert!(search["ms"].as_i64().unwrap() >= 0);
    let grab = &all[1];
    assert_eq!(grab["title"], "Some.Movie.2020.1080p.BluRay.x264-GRP0", "the release the *arr grabbed");
    assert_eq!(grab["query"], Value::Null);
    // Neither predatarr's proxy key nor the indexer's key is ever in the log.
    assert!(!r.raw.contains(UPSTREAM_KEY) && !r.raw.contains(&s.proxy_key) && !r.raw.contains("apikey"));
}

#[tokio::test]
async fn the_log_is_filtered_and_paged() {
    let s = setup().await;
    for n in 1..=4 {
        s.api(&format!("t=movie&cat=2000&tmdbid={n}")).await;
    }
    s.api("t=caps").await;

    let searches = requests(&s, "?kind=search").await;
    assert_eq!(rows(&searches).len(), 4, "{}", searches.raw);
    assert!(rows(&searches).iter().all(|e| e["kind"] == "search"));
    assert_eq!(rows(&requests(&s, "?kind=caps").await).len(), 1);
    assert_eq!(rows(&requests(&s, "?source=prefetch").await).len(), 0);
    assert_eq!(rows(&requests(&s, &format!("?indexer={}&instance={}", s.indexer, s.instance)).await).len(), 5);
    assert_eq!(rows(&requests(&s, &format!("?indexer={}", s.indexer + 1)).await).len(), 0);

    let page1 = requests(&s, "?kind=search&limit=3").await;
    assert_eq!(rows(&page1).len(), 3);
    let next = page1.body["next_before"].as_i64().expect("a further page");
    let page2 = requests(&s, &format!("?kind=search&limit=3&before={next}")).await;
    assert_eq!(rows(&page2).len(), 1);
    assert_eq!(rows(&page2)[0]["query"], "t=movie&cat=2000&tmdbid=1", "the oldest comes last");
    assert_eq!(page2.body["next_before"], Value::Null);

    for bad in
        ["?kind=bogus", "?origin=nope", "?source=x", "?limit=0", "?limit=501", "?indexer=0", "?before=-1", "?x=1"]
    {
        assert_eq!(requests(&s, bad).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let anon = s.app.send(get("/api/v1/indexers/requests")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_failed_search_is_logged_with_its_error() {
    let s = setup().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("tmdbid", "7"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    assert_eq!(s.api("t=movie&cat=2000&tmdbid=7").await.headers["x-predatarr-cache"], "error");
    // The indexer now backs off: the next search is not even tried.
    assert_eq!(s.api("t=movie&cat=2000&tmdbid=8").await.headers["x-predatarr-cache"], "error");
    let r = requests(&s, "?origin=error").await;
    let errors: Vec<&str> = rows(&r).iter().map(|e| e["error"].as_str().unwrap()).collect();
    assert_eq!(errors, ["indexer_backing_off", "indexer_error"], "{}", r.raw);
}

#[tokio::test]
async fn the_log_keeps_only_its_newest_rows() {
    let s = setup().await;
    let now = predatarr::now();
    let row = |at: i64| RequestAdd {
        at,
        instance_id: Some(s.instance),
        indexer_id: s.indexer,
        kind: "rss",
        source: "arr",
        query: Some("t=movie".into()),
        title: None,
        origin: "hit",
        error: None,
        ms: 1,
        releases: 0,
        filtered: 0,
        extras: 0,
    };
    let mut batch: Vec<RequestAdd> = (0..10).map(|i| row(now - 10 + i)).collect();
    // A row for an indexer deleted meanwhile is dropped, not the batch.
    batch.push(RequestAdd { indexer_id: s.indexer + 99, ..row(now) });
    idb::requests_add_many(&s.app.state.db, &batch).await.unwrap();
    assert_eq!(rows(&requests(&s, "?limit=500").await).len(), 10);

    // Older than the cut-off goes, then all but the newest `keep`.
    assert_eq!(idb::requests_trim(&s.app.state.db, 5, now - 8).await.unwrap(), 5);
    let left = requests(&s, "").await;
    let ats: Vec<i64> = rows(&left).iter().map(|e| e["at"].as_i64().unwrap()).collect();
    assert_eq!(ats, (now - 5..now).rev().collect::<Vec<_>>());

    // Deleting the indexer takes its log with it.
    let del =
        s.app.send(req(axum::http::Method::DELETE, &format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT, "{}", del.raw);
    assert_eq!(rows(&requests(&s, "").await).len(), 0);
}

#[tokio::test]
async fn what_is_still_pending_at_shutdown_is_written_out() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    let new = idb::NewIndexer {
        name: "mock",
        protocol: "usenet",
        base_url: "http://127.0.0.1:1",
        api_path: "/api",
        allow_http: true,
        enabled: true,
        priority: 25,
        timeout_s: 20,
        queries_per_day: None,
        grabs_per_day: None,
        min_interval_ms: 0,
        max_concurrent: 2,
        rss_prefetch_minutes: None,
        cache_max_age_minutes: None,
        ignores_ids: false,
    };
    let ix = idb::insert(&app.state.db, &new, |_| vec![1], 1).await.unwrap();
    // Logged in memory, as the proxy does; the flush loop is not running.
    app.state.indexers.log_request(RequestAdd {
        at: predatarr::now(),
        instance_id: None,
        indexer_id: ix,
        kind: "rss",
        source: "prefetch",
        query: Some("t=search".into()),
        title: None,
        origin: "miss",
        error: None,
        ms: 12,
        releases: 3,
        filtered: 0,
        extras: 0,
    });
    app.state.finish().await;
    assert!(app.state.db.is_closed());
    drop(app);
    let reopened = predatarr::db::open(dir.path()).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM indexer_request WHERE indexer_id = ?")
        .bind(ix)
        .fetch_one(&reopened)
        .await
        .unwrap();
    assert_eq!(n, 1, "the request logged just before the stop is kept");
}

#[tokio::test]
async fn a_read_does_not_wait_out_a_held_write_lock_and_loses_nothing() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    app.add_user("admin", PASSWORD).await;
    let cookie = app.login().await;
    let new = idb::NewIndexer {
        name: "mock",
        protocol: "usenet",
        base_url: "http://127.0.0.1:1",
        api_path: "/api",
        allow_http: true,
        enabled: true,
        priority: 25,
        timeout_s: 20,
        queries_per_day: None,
        grabs_per_day: None,
        min_interval_ms: 0,
        max_concurrent: 2,
        rss_prefetch_minutes: None,
        cache_max_age_minutes: None,
        ignores_ids: false,
    };
    let ix = idb::insert(&app.state.db, &new, |_| vec![1], 1).await.unwrap();
    app.state.indexers.log_request(RequestAdd {
        at: predatarr::now(),
        instance_id: None,
        indexer_id: ix,
        kind: "rss",
        source: "prefetch",
        query: Some("t=search".into()),
        title: None,
        origin: "miss",
        error: None,
        ms: 12,
        releases: 3,
        filtered: 0,
        extras: 0,
    });
    // Another writer (a sync, a hunt, a frozen filesystem) holds the write lock.
    let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("predatarr.db"));
    let mut holder = sqlx::ConnectOptions::connect(&opts).await.unwrap();
    sqlx::query("BEGIN IMMEDIATE").execute(&mut holder).await.unwrap();

    let started = std::time::Instant::now();
    let r = app.send(get("/api/v1/indexers/requests").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "waited {:?}", started.elapsed());

    // Once the lock is free, the write the read did not wait for lands.
    sqlx::query("COMMIT").execute(&mut holder).await.unwrap();
    let count = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM indexer_request WHERE indexer_id = ?")
            .bind(ix)
            .fetch_one(&app.state.db)
            .await
            .unwrap()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    while count().await == 0 {
        assert!(std::time::Instant::now() < deadline, "the logged request was lost");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}
