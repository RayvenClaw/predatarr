//! Log download (scrubbed), stored warnings, and the level endpoint.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::logs::{LogBuffer, LogEntry};
use serde_json::json;

fn put_json(path: &str, body: serde_json::Value) -> Req {
    req(Method::PUT, path).body(body.to_string())
}

fn entry(level: &str, target: &str, message: &str, fields: serde_json::Value) -> LogEntry {
    LogEntry {
        seq: 0,
        ts: 1_800_000_000_123,
        level: level.into(),
        target: target.into(),
        message: message.into(),
        fields: fields.as_object().cloned().unwrap_or_default(),
    }
}

#[tokio::test]
async fn a_download_is_scrubbed_and_searched_in_its_scrubbed_form() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    assert_eq!(app.send(get("/api/v1/logs/download")).await.status, StatusCode::UNAUTHORIZED);
    let hex = "0123456789abcdef0123456789abcdef";
    LogBuffer::global().push(entry(
        "error",
        "predatarr::dl",
        &format!("fetch https://user:hunter2pw@host.example/api?apikey={hex}&t=1 failed"),
        json!({ "api_key": "topsecretvalue", "note": format!("token=abc{hex}"), "n": 3 }),
    ));
    let r = app.send(get("/api/v1/logs/download?level=error&q=host.example").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(r.headers["content-disposition"].to_str().unwrap().contains("attachment; filename=\"predatarr-logs-"));
    assert!(r.headers["content-type"].to_str().unwrap().starts_with("application/x-ndjson"));
    for secret in ["hunter2pw", hex, "topsecretvalue"] {
        assert!(!r.raw.contains(secret), "{secret} leaked: {}", r.raw);
    }
    assert!(r.raw.contains("[redacted]") && r.raw.contains("t=1"));
    let line: serde_json::Value = serde_json::from_str(r.raw.lines().last().unwrap()).unwrap();
    assert_eq!(line["level"], "error");

    // The search runs on scrubbed text: a guess at a secret finds nothing.
    let guess = app.send(get("/api/v1/logs/download?level=error&q=hunter2pw").cookie(&cookie)).await;
    assert_eq!(guess.raw.trim(), "");

    let text = app.send(get("/api/v1/logs/download?level=error&format=text&q=host.example").cookie(&cookie)).await;
    assert!(text.headers["content-type"].to_str().unwrap().starts_with("text/plain"));
    let last = text.raw.lines().last().unwrap();
    assert!(last.starts_with("2027-01-15T08:00:00.123Z ERROR predatarr::dl fetch"), "{last}");
    assert!(!text.raw.contains("hunter2pw"));

    for bad in ["format=xml", "level=loud", "source=disk", "extra=1"] {
        let r = app.send(get(&format!("/api/v1/logs/download?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn warnings_are_stored_scrubbed_and_trimmed() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    predatarr::logs::start_store(app.state.db.clone());
    let hex = "fedcba9876543210fedcba9876543210";
    LogBuffer::global().push(entry("warn", "predatarr::x", &format!("bad key {hex} stored-marker"), json!({})));
    LogBuffer::global().push(entry("info", "predatarr::x", "info is not stored", json!({})));
    LogBuffer::global().push(entry("warn", "sqlx::query", "slow statement", json!({})));
    let mut rows = json!([]);
    for _ in 0..40 {
        let r = app.send(get("/api/v1/logs/stored?q=stored-marker").cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        rows = r.body;
        if rows.as_array().is_some_and(|a| !a.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert!(rows[0]["message"].as_str().unwrap().contains("[redacted]"));
    assert!(!rows.to_string().contains(hex));
    let all = app.send(get("/api/v1/logs/stored").cookie(&cookie)).await;
    let text = all.body.to_string();
    assert!(!text.contains("info is not stored") && !text.contains("slow statement"), "{text}");

    let dl = app.send(get("/api/v1/logs/download?source=stored&level=warn").cookie(&cookie)).await;
    assert!(dl.raw.contains("stored-marker") && !dl.raw.contains(hex));

    // Retention: a short window deletes it.
    let removed = predatarr::db::logs::trim(&app.state.db, i64::MAX).await.unwrap();
    assert!(removed >= 1);
    assert_eq!(app.send(get("/api/v1/logs/stored").cookie(&cookie)).await.body, json!([]));
}

#[tokio::test]
async fn the_level_endpoint_validates_audits_and_needs_a_session() {
    let app = app_with_user(&[("PREDATARR_LOG", "info")]).await;
    let cookie = app.login().await;
    assert_eq!(app.send(get("/api/v1/logs/level")).await.status, StatusCode::UNAUTHORIZED);
    let r = app.send(get("/api/v1/logs/level").cookie(&cookie)).await;
    assert_eq!(
        (r.body["filter"].as_str(), r.body["default"].as_str(), r.body["changed"].as_bool()),
        (Some("info"), Some("info"), Some(false))
    );
    for bad in [
        json!({ "filter": "info=loud" }),
        json!({ "filter": "a".repeat(300) }),
        json!({ "filter": "info\n" }),
        json!({ "x": 1 }),
    ] {
        let r = app.send(put_json("/api/v1/logs/level", bad).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    }
    // The test binary has no process logger, which the endpoint says instead of pretending.
    let r = app.send(put_json("/api/v1/logs/level", json!({ "filter": "debug" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.raw);
    assert!(!app.audit_actions().await.contains(&"log_level_changed".to_owned()));
}
