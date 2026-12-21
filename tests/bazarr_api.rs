//! The Bazarr connection of an instance: the API around it, its guards, and
//! that its key never leaves predatarr (docs/specs/bazarr.md).

use crate::common;

use axum::http::{Method, StatusCode};
use common::bazarr::{self, KEY};
use common::*;
use predatarr::db::bazarr as bdb;
use serde_json::json;

async fn setup() -> (TestApp, i64, wiremock::MockServer, wiremock::MockServer, String) {
    let app = app_with_user(&[]).await;
    let arr = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    // The API stores URLs normalized; the helper stores them as given.
    sqlx::query("UPDATE instance SET base_url = base_url || '/'").execute(&app.state.db).await.unwrap();
    let bz = wiremock::MockServer::start().await;
    bazarr::mount(&bz).await;
    let cookie = app.login().await;
    (app, id, arr, bz, cookie)
}

fn put(id: i64, body: serde_json::Value) -> Req {
    req(Method::PUT, &format!("/api/v1/instances/{id}/bazarr")).body(body.to_string())
}

fn delete(id: i64) -> Req {
    req(Method::DELETE, &format!("/api/v1/instances/{id}/bazarr"))
}

#[tokio::test]
async fn every_bazarr_route_needs_a_session() {
    let (app, id, _a, _b, _c) = setup().await;
    let base = format!("/api/v1/instances/{id}/bazarr");
    for r in [
        get(&base),
        put(id, json!({ "base_url": "http://x" })),
        delete(id),
        post(&format!("{base}/test"), json!({ "base_url": "http://x" })),
    ] {
        assert_eq!(app.send(r).await.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn a_connection_is_saved_tested_and_removed_without_leaking_the_key() {
    let (app, id, _a, bz, c) = setup().await;
    let base = format!("/api/v1/instances/{id}/bazarr");
    let none = app.send(get(&base).cookie(&c)).await;
    assert_eq!(none.body["configured"], json!(false));

    // A new connection needs its key; a bad URL is refused like an *arr's.
    for (body, code) in [
        (json!({ "base_url": bz.uri(), "allow_http": true }), "api_key_required"),
        (json!({ "base_url": bz.uri() }), "invalid_request"),
        (json!({ "base_url": "https://169.254.169.254/" , "api_key": KEY }), "invalid_request"),
        (json!({ "base_url": "https://u:p@bazarr/", "api_key": KEY }), "invalid_request"),
        (json!({ "base_url": bz.uri(), "allow_http": true, "api_key": "has space" }), "invalid_request"),
        (json!({ "base_url": bz.uri(), "allow_http": true, "api_key": KEY, "extra": 1 }), "invalid_request"),
    ] {
        let r = app.send(put(id, body.clone()).cookie(&c)).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, code), "{body}");
    }

    let saved = app.send(put(id, json!({ "base_url": bz.uri(), "allow_http": true, "api_key": KEY })).cookie(&c)).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.raw);
    assert_eq!(saved.body["configured"], json!(true));
    assert_eq!(saved.body["api_key_set"], json!(true));
    assert!(!saved.raw.contains(KEY), "the key is write-only");
    let inst = app.send(get(&format!("/api/v1/instances/{id}")).cookie(&c)).await;
    assert_eq!(inst.body["bazarr"]["configured"], json!(true));
    assert!(!inst.raw.contains(KEY));
    let stored = bdb::get(&app.state.db, id).await.unwrap().unwrap();
    assert!(!String::from_utf8_lossy(&stored.api_key_enc).contains(KEY), "encrypted at rest");

    // The stored key tests the same URL, and only that.
    let ok =
        app.send(post(&format!("{base}/test"), json!({ "base_url": bz.uri(), "allow_http": true })).cookie(&c)).await;
    assert_eq!((ok.body["ok"].clone(), ok.body["version"].clone()), (json!(true), json!("1.6.2")));
    let got = app.send(get(&base).cookie(&c)).await;
    assert_eq!((got.body["version"].clone(), got.body["last_error"].clone()), (json!("1.6.2"), json!(null)));
    let elsewhere = app
        .send(post(&format!("{base}/test"), json!({ "base_url": "http://other:6767", "allow_http": true })).cookie(&c))
        .await;
    assert_eq!((elsewhere.status, elsewhere.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    let moved = app.send(put(id, json!({ "base_url": "http://other:6767", "allow_http": true })).cookie(&c)).await;
    assert_eq!((moved.status, moved.code()), (StatusCode::BAD_REQUEST, "api_key_required"));

    // A wrong key is reported with a code, not with Bazarr's answer.
    let bad = app
        .send(
            post(&format!("{base}/test"), json!({ "base_url": bz.uri(), "allow_http": true, "api_key": "wrongkey" }))
                .cookie(&c),
        )
        .await;
    assert_eq!((bad.body["ok"].clone(), bad.body["code"].clone()), (json!(false), json!("bazarr_auth_failed")));
    assert_eq!(bad.body["message"], "Bazarr rejected the API key.");

    // The key travelled in a header, never in the URL.
    for r in bz.received_requests().await.unwrap() {
        assert!(!r.url.as_str().contains(KEY) && !r.url.as_str().contains("wrongkey"), "{}", r.url);
    }

    let gone = app.send(delete(id).cookie(&c)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(app.send(delete(id).cookie(&c)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.send(get(&base).cookie(&c)).await.body["configured"], json!(false));
    let audit: Vec<String> = sqlx::query_scalar("SELECT action FROM audit WHERE action LIKE 'bazarr_%' ORDER BY id")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(audit, ["bazarr_configured", "bazarr_removed"]);
}

#[tokio::test]
async fn choosing_bazarr_for_subtitles_needs_a_connection_and_removal_undoes_it() {
    let (app, id, _a, bz, c) = setup().await;
    let url = format!("/api/v1/instances/{id}");
    let choose = patch(&url, json!({ "settings": { "subtitle_fix": "bazarr" } }));
    let refused = app.send(choose.cookie(&c)).await;
    assert_eq!((refused.status, refused.code()), (StatusCode::BAD_REQUEST, "bazarr_not_configured"));

    app.send(put(id, json!({ "base_url": bz.uri(), "allow_http": true, "api_key": KEY })).cookie(&c)).await;
    let chosen = app.send(patch(&url, json!({ "settings": { "subtitle_fix": "bazarr" } })).cookie(&c)).await;
    assert_eq!(chosen.status, StatusCode::OK, "{}", chosen.raw);
    assert_eq!(chosen.body["settings"]["subtitle_fix"], "bazarr");

    app.send(delete(id).cookie(&c)).await;
    let after = app.send(get(&url).cookie(&c)).await;
    assert_eq!(after.body["settings"]["subtitle_fix"], "report", "without Bazarr, subtitles are reported again");

    // A new instance cannot start with Bazarr either.
    let created = app
        .send(
            post(
                "/api/v1/instances",
                json!({ "kind": "radarr", "name": "Other", "base_url": "http://r:7878", "allow_http": true,
                        "api_key": "k", "settings": { "subtitle_fix": "bazarr" } }),
            )
            .cookie(&c),
        )
        .await;
    assert_eq!((created.status, created.code()), (StatusCode::BAD_REQUEST, "bazarr_not_configured"));
}

#[tokio::test]
async fn a_restore_never_chooses_bazarr_for_an_instance_without_it() {
    let (app, id, _a, bz, c) = setup().await;
    app.send(put(id, json!({ "base_url": bz.uri(), "allow_http": true, "api_key": KEY })).cookie(&c)).await;
    app.send(patch(&format!("/api/v1/instances/{id}"), json!({ "settings": { "subtitle_fix": "bazarr" } })).cookie(&c))
        .await;
    let backup = app.send(get("/api/v1/backup/config").cookie(&c)).await.body;
    assert_eq!(backup["instances"][0]["settings"]["subtitle_fix"], "bazarr");
    assert!(!backup.to_string().contains(&bz.uri()), "the connection is not part of the backup");

    // Restored onto an instance that has lost its connection: reported, not applied.
    sqlx::query("DELETE FROM bazarr").execute(&app.state.db).await.unwrap();
    let r = app.send(post("/api/v1/backup/config", backup).cookie(&c)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["bazarr_not_connected"], json!(["radarr"]));
    let after = app.send(get(&format!("/api/v1/instances/{id}")).cookie(&c)).await;
    assert_eq!(after.body["settings"]["subtitle_fix"], "report");
}
