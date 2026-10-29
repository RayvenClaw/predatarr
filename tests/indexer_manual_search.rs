//! `POST /api/v1/search`: the signed-in user searches every enabled indexer at once, linked to an
//! instance or not, and fetches a release file through predatarr without the indexer's key.

mod common;

use axum::http::{StatusCode, header};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::MockServer;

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
    s.app.send(post("/api/v1/search", body).cookie(&s.cookie)).await
}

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

    let r = search(&s, json!({ "q": "Some Movie", "kind": "movie" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let asked: Vec<(i64, &str)> = r.body["indexers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_i64().unwrap(), i["origin"].as_str().unwrap_or("-")))
        .collect();
    assert_eq!(asked, [(s.indexer, "miss"), (unlinked, "miss")], "{}", r.raw);
    let releases = r.body["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 4);
    assert_eq!(releases[0]["seeders"], 12);
    assert_eq!(releases[0]["published"], 1_792_404_000);
    assert!(!r.raw.contains(UPSTREAM_KEY), "the indexer's key never leaves predatarr: {}", r.raw);
    assert_eq!(searches(&off_upstream).await, 0, "a disabled indexer is not asked");
    assert_eq!(searches(&s.upstream).await, 1);

    // The same search again comes from the cache.
    let again = search(&s, json!({ "q": "Some Movie", "kind": "movie" })).await;
    assert_eq!(again.body["indexers"][0]["origin"], "hit");
    assert_eq!(searches(&s.upstream).await, 1);

    // Only the indexers named.
    let one = search(&s, json!({ "q": "Other", "indexers": [unlinked] })).await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.raw);
    assert_eq!(one.body["indexers"].as_array().unwrap().len(), 1);
    assert_eq!(searches(&s.upstream).await, 1);

    // Logged as manual searches, without an instance.
    let log = s.app.send(get("/api/v1/indexers/requests?source=manual").cookie(&s.cookie)).await;
    assert_eq!(log.status, StatusCode::OK, "{}", log.raw);
    let rows = log.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{}", log.raw);
    assert!(rows.iter().all(|r| r["source"] == "manual" && r["instance_id"].is_null() && r["kind"] == "search"));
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
    assert_eq!(rows[0]["title"], "Some.Movie.2020.1080p.BluRay.x264-GRP0");
}

#[tokio::test]
async fn bad_searches_are_refused() {
    let s = setup().await;
    assert_eq!(s.app.send(post("/api/v1/search", json!({ "q": "x" }))).await.status, StatusCode::UNAUTHORIZED);
    for body in [
        json!({ "q": "" }),
        json!({ "q": "x".repeat(257) }),
        json!({ "q": "x", "kind": "music" }),
        json!({ "q": "x", "season": 1 }),
        json!({ "q": "x", "kind": "tv", "ep": 1 }),
        json!({ "q": "x", "indexers": [9999] }),
        json!({ "q": "x", "categories": [0] }),
        json!({ "q": "x", "apikey": "y" }),
    ] {
        let r = search(&s, body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.raw);
    }
    assert_eq!(searches(&s.upstream).await, 0);
}
