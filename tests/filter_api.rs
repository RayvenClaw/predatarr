//! The release filter's settings and report (docs/specs/release-filter.md §7, §8).

use crate::common;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use serde_json::json;

#[tokio::test]
async fn settings_are_validated_and_the_report_counts_what_was_judged() {
    let s = setup().await;
    let id = s.instance;
    // The helper stores the mock's address as given; the API compares the normalised form.
    sqlx::query("UPDATE instance SET base_url = base_url || '/' WHERE id = ? AND base_url NOT LIKE '%/'")
        .bind(id)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    let bad = s
        .app
        .send(
            patch(&format!("/api/v1/instances/{id}"), json!({ "settings": { "filter_mode": "maybe" } }))
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);

    // Off: the report says so and holds nothing.
    let off = s.app.send(get(&format!("/api/v1/instances/{id}/release-filter")).cookie(&s.cookie)).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.raw);
    assert_eq!(off.body["mode"], "off");
    assert_eq!(off.body["upgrades"], true);
    assert!(off.body["engine"].is_null());
    assert_eq!(off.body["days"], json!([]));

    let ok = s
        .app
        .send(
            patch(
                &format!("/api/v1/instances/{id}"),
                json!({ "settings": { "filter_mode": "log", "filter_upgrades": false } }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    s.app.state.filter.rebuild().await.unwrap();
    // An RSS poll through the proxy: two releases judged. (Saving the settings started the instance's
    // worker, which syncs the mock library in the background; what its profiles reject depends on
    // whether that sync got there first, so only the counts' consistency is asserted.)
    let r = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);

    let rep = s.app.send(get(&format!("/api/v1/instances/{id}/release-filter?days=7")).cookie(&s.cookie)).await;
    assert_eq!(rep.status, StatusCode::OK, "{}", rep.raw);
    assert_eq!(rep.body["mode"], "log");
    assert_eq!(rep.body["upgrades"], false);
    assert_eq!(rep.body["days"][0]["judged"], 2);
    let removed = rep.body["days"][0]["removed"].as_u64().unwrap();
    assert!(removed <= 2);
    // log mode: what would have been removed is listed, marked as not done
    let recent = rep.body["recent"].as_array().unwrap();
    assert_eq!(recent.len() as u64, removed);
    assert!(recent.iter().all(|r| r["would"] == true));
    assert!(rep.body["engine"].is_object(), "{}", rep.raw);
    assert!(rep.body["today"].as_i64().is_some_and(|d| d == rep.body["days"][0]["day"].as_i64().unwrap_or(-1)));
}

#[tokio::test]
async fn the_report_checks_its_input_and_needs_a_login() {
    let s = setup().await;
    let id = s.instance;
    let anon = s.app.send(get(&format!("/api/v1/instances/{id}/release-filter"))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    for days in ["0", "91", "x"] {
        let r = s.app.send(get(&format!("/api/v1/instances/{id}/release-filter?days={days}")).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "days={days}: {}", r.raw);
    }
    let missing = s.app.send(get("/api/v1/instances/9999/release-filter").cookie(&s.cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let zero = s.app.send(get("/api/v1/instances/0/release-filter").cookie(&s.cookie)).await;
    assert!(zero.status.is_client_error());
}
