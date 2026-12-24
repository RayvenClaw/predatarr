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
    // The database layer's slow statements are kept, except those about the stored log itself.
    let slow = |summary: &str| entry("warn", "sqlx::query", "slow statement", json!({ "summary": summary }));
    LogBuffer::global().push(slow("INSERT INTO log_stored (ts, level, …"));
    LogBuffer::global().push(slow("DELETE FROM item WHERE … stored-marker"));
    let mut rows = json!([]);
    for _ in 0..300 {
        let r = app.send(get("/api/v1/logs/stored?q=stored-marker").cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        rows = r.body;
        if rows.as_array().is_some_and(|a| !a.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    let by_target = |t: &str| rows.iter().find(|r| r["target"] == t).unwrap_or_else(|| panic!("{t}: {rows:?}"));
    let (kept_slow, warning) = (by_target("sqlx::query"), by_target("predatarr::x"));
    assert!(kept_slow["fields"]["summary"].as_str().unwrap().starts_with("DELETE FROM item"));
    assert!(warning["message"].as_str().unwrap().contains("[redacted]"));
    assert!(!format!("{rows:?}").contains(hex));
    let all = app.send(get("/api/v1/logs/stored").cookie(&cookie)).await;
    let text = all.body.to_string();
    assert!(!text.contains("info is not stored") && !text.contains("INSERT INTO log_stored"), "{text}");

    let dl = app.send(get("/api/v1/logs/download?source=stored&level=warn").cookie(&cookie)).await;
    assert!(dl.raw.contains("stored-marker") && !dl.raw.contains(hex));

    // Retention: a short window deletes it.
    let removed = predatarr::db::logs::trim(&app.state.db, i64::MAX).await.unwrap();
    assert!(removed >= 1);
    assert_eq!(app.send(get("/api/v1/logs/stored").cookie(&cookie)).await.body, json!([]));
}

#[tokio::test]
async fn the_stored_download_finds_what_the_stored_view_finds() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let db = &app.state.db;
    // Matched only by a field, then one matched by its message under 10,000 newer lines.
    sqlx::query("INSERT INTO log_stored (ts, level, target, message, fields_json) VALUES (1, 'warn', 'predatarr::x', 'request failed', '{\"indexer\":\"fieldmark\"}')")
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO log_stored (ts, level, target, message) VALUES (2, 'warn', 'predatarr::x', 'oldmark')")
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
         INSERT INTO log_stored (ts, level, target, message) SELECT 3, 'warn', 'predatarr::x', 'filler' FROM n",
    )
    .execute(db)
    .await
    .unwrap();
    for q in ["fieldmark", "oldmark"] {
        let view = app.send(get(&format!("/api/v1/logs/stored?q={q}")).cookie(&cookie)).await;
        assert_eq!(view.body.as_array().map(Vec::len), Some(1), "{q}: {}", view.raw);
        let dl = app.send(get(&format!("/api/v1/logs/download?source=stored&level=warn&q={q}")).cookie(&cookie)).await;
        assert_eq!(dl.status, StatusCode::OK);
        assert_eq!(dl.raw.lines().count(), 1, "{q}: {}", dl.raw);
    }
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

#[tokio::test]
async fn logs_are_picked_and_left_out_by_module() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let rows = [
        entry("warn", "boringtun::noise::timers", "module-marker handshake", json!({})),
        entry("warn", "predatarr::usenet::pool", "module-marker paused", json!({})),
        entry("warn", "predatarr::usenet", "module-marker usenet", json!({})),
        entry("warn", "predatarr::usenet_x", "module-marker look-alike", json!({})),
    ];
    predatarr::db::logs::insert_batch(&app.state.db, &rows).await.unwrap();
    for e in &rows {
        LogBuffer::global().push(e.clone());
    }
    let messages = |v: &serde_json::Value| -> Vec<String> {
        v.as_array().unwrap().iter().map(|e| e["message"].as_str().unwrap().replace("module-marker ", "")).collect()
    };
    for path in ["/api/v1/logs?level=warn&", "/api/v1/logs/stored?"] {
        for (query, expect) in [
            ("", vec!["handshake", "paused", "usenet", "look-alike"]),
            ("skip_target=boringtun", vec!["paused", "usenet", "look-alike"]),
            ("target=predatarr::usenet", vec!["paused", "usenet"]),
            ("target=predatarr::usenet::,boringtun&skip_target=predatarr::usenet::pool", vec!["handshake", "usenet"]),
        ] {
            let r = app.send(get(&format!("{path}q=module-marker&{query}")).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::OK, "{path}{query}: {}", r.raw);
            assert_eq!(messages(&r.body), expect, "{path}{query}");
        }
        for bad in ["target=a%20b", "skip_target=a,b,c,d,e,f,g,h,i", "target=x;drop"] {
            let r = app.send(get(&format!("{path}{bad}")).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}{bad}");
        }
    }
}

#[tokio::test]
async fn logs_are_picked_by_time() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    // 1 800 000 000 s is the helper's time; one entry each 10 minutes from there.
    let rows: Vec<LogEntry> = (0..4)
        .map(|i| LogEntry {
            ts: (1_800_000_000 + i * 600) * 1000,
            ..entry("warn", "t", &format!("time-marker {i}"), json!({}))
        })
        .collect();
    predatarr::db::logs::insert_batch(&app.state.db, &rows).await.unwrap();
    for e in &rows {
        LogBuffer::global().push(e.clone());
    }
    let messages = |v: &serde_json::Value| -> Vec<String> {
        v.as_array().unwrap().iter().map(|e| e["message"].as_str().unwrap().replace("time-marker ", "")).collect()
    };
    for path in ["/api/v1/logs?level=warn&", "/api/v1/logs/stored?"] {
        for (query, expect) in [
            ("", vec!["0", "1", "2", "3"]),
            ("since=1800000600", vec!["1", "2", "3"]),
            ("until=1800001200", vec!["0", "1"]),
            ("since=1800000001&until=1800001201", vec!["1", "2"]),
        ] {
            let r = app.send(get(&format!("{path}q=time-marker&{query}")).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::OK, "{path}{query}: {}", r.raw);
            assert_eq!(messages(&r.body), expect, "{path}{query}");
        }
        for bad in ["since=-1", "since=5&until=5", "until=x", "since=99999999999999"] {
            let r = app.send(get(&format!("{path}{bad}")).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}{bad}");
        }
    }
}
