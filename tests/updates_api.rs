//! The optional check for new versions and "What's new" (docs/specs/updates.md).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const UPDATES: &str = "/api/v1/system/updates";
const NOTES: &str = "/api/v1/system/updates/notes";

async fn github(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/releases")).respond_with(answer).mount(&server).await;
    server
}

/// An install that runs release `version` and asks `server`.
async fn install(version: &str, server: &MockServer) -> (TestApp, String) {
    let app = app_with_user(&[]).await;
    app.state.updates.pretend(version, &format!("{}/releases", server.uri()));
    let cookie = app.login().await;
    (app, cookie)
}

async fn switch(app: &TestApp, cookie: &str, on: bool) -> Value {
    let r = app.send(req(Method::PUT, UPDATES).body(json!({ "enabled": on }).to_string()).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

async fn check(app: &TestApp, cookie: &str) -> Value {
    let r = app.send(post(&format!("{UPDATES}/check"), json!({})).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

async fn job(app: &TestApp, cookie: &str) -> Option<Value> {
    let status = app.send(get("/api/v1/system/status").cookie(cookie)).await.body;
    status["jobs"].as_array().unwrap().iter().find(|j| j["id"] == "updates").cloned()
}

fn releases() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!([
        { "tag_name": "v7.2.0", "body": "## New\n\n- b", "published_at": "2027-02-01T10:00:00Z" },
        { "tag_name": "v7.1.0", "body": "- a", "published_at": "2027-01-01T10:00:00Z" },
        { "tag_name": "v7.0.0", "body": "- old", "published_at": "2026-12-29T10:00:00Z" },
    ]))
}

#[tokio::test]
async fn nothing_is_asked_until_the_check_is_switched_on() {
    let server = github(releases()).await;
    let (app, cookie) = install("7.0.0", &server).await;
    assert_eq!(app.send(get(UPDATES)).await.status, StatusCode::UNAUTHORIZED);
    app.state.updates.start();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let r = app.send(get(UPDATES).cookie(&cookie)).await.body;
    assert_eq!((&r["enabled"], &r["available"], &r["last_run_at"]), (&json!(false), &Value::Null, &Value::Null));
    assert_eq!(r["current"], "7.0.0");
    assert!(server.received_requests().await.unwrap().is_empty(), "off means off");
    assert!(job(&app, &cookie).await.is_none());
    let r = app.send(post("/api/v1/system/jobs/updates/run", json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_check_finds_newer_versions_and_switching_it_off_forgets_them() {
    let server = github(releases()).await;
    let (app, cookie) = install("7.0.0", &server).await;
    assert_eq!(switch(&app, &cookie, true).await["enabled"], true);
    assert!(app.audit_actions().await.contains(&"update_check_changed".to_owned()));
    let r = check(&app, &cookie).await;
    assert_eq!((&r["available"], &r["last_error"]), (&json!("7.2.0"), &Value::Null));
    let j = job(&app, &cookie).await.unwrap();
    assert_eq!(j["last_ok"], true);
    assert_eq!(j["next_run_at"].as_i64().unwrap() - j["last_run_at"].as_i64().unwrap(), 86_400);

    let notes = app.send(get(NOTES).cookie(&cookie)).await.body;
    let versions: Vec<&str> =
        notes["available"].as_array().unwrap().iter().map(|r| r["version"].as_str().unwrap()).collect();
    assert_eq!(versions, ["7.2.0", "7.1.0"], "newer ones only, newest first");
    assert_eq!(notes["available"][0]["notes"], "## New\n\n- b");
    assert_eq!(notes["available"][0]["date"], "2027-02-01");

    // Only the request itself leaves: no cookie, key or body.
    let asked = &server.received_requests().await.unwrap()[0];
    assert!(asked.body.is_empty() && !asked.headers.contains_key("cookie") && !asked.headers.contains_key("x-api-key"));

    // Once updated, what the row still holds is no news any more.
    app.state.updates.pretend("7.2.0", &format!("{}/releases", server.uri()));
    assert_eq!(app.send(get(UPDATES).cookie(&cookie)).await.body["available"], Value::Null);
    app.state.updates.pretend("7.0.0", &format!("{}/releases", server.uri()));

    assert_eq!(switch(&app, &cookie, false).await["available"], Value::Null);
    assert_eq!(app.send(get(NOTES).cookie(&cookie)).await.body["available"], json!([]));
}

#[tokio::test]
async fn a_failed_check_says_why_and_keeps_what_was_known() {
    let server = github(releases()).await;
    let (app, cookie) = install("7.0.0", &server).await;
    switch(&app, &cookie, true).await;
    check(&app, &cookie).await;
    for (answer, code) in [
        (ResponseTemplate::new(403), "rate_limited"),
        (ResponseTemplate::new(429), "rate_limited"),
        (ResponseTemplate::new(500), "unexpected_answer"),
        (ResponseTemplate::new(301).insert_header("location", "https://example.com/"), "unexpected_answer"),
        (ResponseTemplate::new(200).set_body_string("<html>"), "unexpected_answer"),
    ] {
        server.reset().await;
        Mock::given(method("GET")).respond_with(answer).mount(&server).await;
        let r = check(&app, &cookie).await;
        assert_eq!((&r["last_error"], &r["available"]), (&json!(code), &json!("7.2.0")));
    }
    app.state.updates.pretend("7.0.0", "http://127.0.0.1:1/releases");
    assert_eq!(check(&app, &cookie).await["last_error"], "unreachable");
}

#[tokio::test]
async fn the_request_names_predatarr() {
    let server = MockServer::start().await;
    let agent = format!("predatarr/{}", predatarr::version::VERSION);
    Mock::given(header("user-agent", agent.as_str())).respond_with(releases()).expect(1).mount(&server).await;
    let (app, cookie) = install("7.0.0", &server).await;
    assert_eq!(check(&app, &cookie).await["available"], "7.2.0", "a check by hand works while the daily one is off");
}

#[tokio::test]
async fn a_build_that_is_no_release_claims_nothing() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    sqlx::query("INSERT INTO update_check (id, enabled, releases_json) VALUES (1, 1, ?)")
        .bind(r#"[{"version":"99.0.0","date":null,"url":"u","notes":"n"}]"#)
        .execute(&app.state.db)
        .await
        .unwrap();
    let r = app.send(get(UPDATES).cookie(&cookie)).await.body;
    assert_eq!((&r["released"], &r["available"], &r["unseen"]), (&json!(false), &Value::Null, &json!(false)));
    // It still shows the newest changes it knows.
    assert_eq!(app.send(get(NOTES).cookie(&cookie)).await.body["installed"].as_array().unwrap().len(), 1);
}

async fn ran(app: &TestApp, at: i64, version: &str) {
    predatarr::db::history::note_version(&app.state.db, version, None, at).await.unwrap();
}

#[tokio::test]
async fn whats_new_is_shown_once_after_an_update() {
    let server = github(releases()).await;
    let (app, cookie) = install("6.7.0", &server).await;
    let unseen = async || app.send(get(UPDATES).cookie(&cookie)).await.body["unseen"].clone();
    let installed = async || {
        let notes = app.send(get(NOTES).cookie(&cookie)).await.body;
        let list = notes["installed"].as_array().unwrap().clone();
        list.iter().map(|r| r["version"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    let later = predatarr::now() + 1_000;
    // A fresh install has nothing to tell.
    ran(&app, 1, "6.7.0").await;
    assert_eq!(unseen().await, false);

    // Updated over two versions: both, for someone who never opened the window.
    sqlx::query("DELETE FROM version_seen").execute(&app.state.db).await.unwrap();
    ran(&app, 1, "6.5.1").await;
    ran(&app, later, "6.7.0").await;
    assert_eq!(unseen().await, true);
    assert_eq!(installed().await, ["6.7.0", "6.6.0"]);
    let seen = app.send(post(&format!("{UPDATES}/seen"), json!({})).cookie(&cookie)).await;
    assert_eq!(seen.status, StatusCode::NO_CONTENT);
    assert_eq!(unseen().await, false);
    assert_eq!(installed().await, ["6.7.0"], "opened by hand, it shows the running version");

    // Another update, and back again: going back is no news.
    app.state.updates.pretend("7.0.0", &server.uri());
    assert_eq!(unseen().await, true);
    assert_eq!(installed().await, ["7.0.0"]);
    app.state.updates.pretend("6.5.1", &server.uri());
    assert_eq!(unseen().await, false);
}

#[tokio::test]
async fn someone_added_after_the_update_is_told_nothing() {
    let server = github(releases()).await;
    let (app, cookie) = install("6.7.0", &server).await;
    ran(&app, 1, "6.6.0").await;
    ran(&app, 2, "6.7.0").await;
    assert_eq!(app.send(get(UPDATES).cookie(&cookie)).await.body["unseen"], false);
}

#[tokio::test]
async fn the_switch_travels_with_the_configuration() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let file = |on: bool| json!({ "format": "predatarr-config", "version": 1, "exported_at": 1, "targets": [], "instances": [], "update_check": on });
    let r = app.send(post("/api/v1/backup/config", file(true)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["settings_restored"], json!(["update_check"]));
    assert_eq!(app.send(get(UPDATES).cookie(&cookie)).await.body["enabled"], true);
    assert_eq!(app.send(get("/api/v1/backup/config").cookie(&cookie)).await.body["update_check"], true);
}
