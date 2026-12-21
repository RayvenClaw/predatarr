//! The run journal (`predatarr::runs`) as the API shows it. Alone in its binary, and keep it so: a
//! process has one journal, and every other test of the status and the problems expects none.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::runs::Journal;
use serde_json::json;

#[tokio::test]
async fn the_status_lists_the_runs_and_an_unclean_end_is_a_problem() {
    let data = predatarr::testutil::tempdir().unwrap();
    // A run before this one that nothing ended: it said it was alive, then no more.
    let mut before = Journal::begin(data.path(), "4.0.0", Some("0123456789ab"), predatarr::now() - 500);
    before.seen(predatarr::now() - 440);
    drop(before);
    predatarr::runs::begin(data.path());

    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let status = app.send(get("/api/v1/system/status").cookie(&cookie)).await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.raw);
    let runs = status.body["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!((&runs[0]["ending"], &runs[0]["ended_at"]), (&json!(null), &json!(null)), "this run goes on");
    assert_eq!(runs[0]["version"], json!(predatarr::version::VERSION));
    assert_eq!((&runs[1]["ending"], &runs[1]["version"]), (&json!("lost"), &json!("4.0.0")));
    assert_eq!(runs[1]["ended_at"], runs[1]["last_seen_at"], "lost at its last sign of life");
    assert_eq!(status.body["problems"], 1);

    let problems = app.send(get("/api/v1/system/problems").cookie(&cookie)).await;
    assert_eq!(
        problems.body,
        json!([{ "severity": "warning", "kind": "unclean_stop", "subject": null, "detail": "lost", "page": "/settings/system" }])
    );

    // The AI API says it in words, first thing in the overview.
    let key = app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&cookie)).await;
    let bearer = format!("Bearer {}", key.body["key"].as_str().unwrap());
    let overview = app.send(get("/api/v1/ai/overview").header("authorization", &bearer)).await;
    assert_eq!(overview.status, StatusCode::OK, "{}", overview.raw);
    let first = &overview.body["problems"][0];
    assert_eq!((&first["severity"], &first["scope"]), (&json!("warn"), &json!("server")), "{first}");
    assert!(first["message"].as_str().unwrap().contains("without a clean stop"), "{first}");
    let ai = app.send(get("/api/v1/ai/system/status").header("authorization", &bearer)).await;
    assert_eq!(ai.body["runs"], status.body["runs"]);

    // A clean stop is on record at once, for the start after it.
    predatarr::runs::finish();
    let status = app.send(get("/api/v1/system/status").cookie(&cookie)).await;
    assert_eq!(status.body["runs"][0]["ending"], "stopped");
    let next = Journal::begin(data.path(), "next", None, predatarr::now() + 60);
    assert_eq!(next.unclean(predatarr::now() + 61), None);
}
