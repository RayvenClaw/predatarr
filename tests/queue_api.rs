//! `/api/v1/queue/*`: listing, approving and dismissing queue actions.

mod common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::library as lib;
use predatarr::db::queue::{self as qdb, NewAction, SeenRow};
use serde_json::json;

async fn instance(app: &TestApp, mode: &str) -> i64 {
    let server = common::arr::radarr().await;
    let id = common::arr::add_instance(&app.state, "radarr", &server.uri()).await;
    // The worker isn't started here; the mock only has to exist for the URL check.
    std::mem::forget(server);
    set_mode(app, id, mode).await;
    id
}

async fn set_mode(app: &TestApp, id: i64, mode: &str) {
    let s = predatarr::settings::InstanceSettings::default().patched(&json!({ "queue_mode": mode })).unwrap();
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&s).unwrap())
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
}

async fn propose(app: &TestApp, instance_id: i64, key: &str, action: &str, reason: &str) -> i64 {
    let detail = json!({ "status": "completed", "messages": ["Not an upgrade"], "files": [] });
    qdb::insert_action(
        &app.state.db,
        &NewAction {
            instance_id,
            group_key: key,
            queue_ids: &[11, 12],
            title: "Release.Title",
            action,
            reason,
            item_ids: &[3],
            detail: &detail,
            state: "proposed",
            trigger: "auto",
        },
        predatarr::now(),
    )
    .await
    .unwrap()
    .unwrap()
}

#[tokio::test]
async fn actions_are_listed_filtered_and_decided() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let a = propose(&app, inst, "d:A", "import", "better_download").await;
    let b = propose(&app, inst, "d:B", "remove", "failed").await;

    let r = app.send(get("/api/v1/queue/actions").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    let list = r.body.as_array().unwrap();
    assert_eq!(list.iter().map(|x| x["id"].as_i64().unwrap()).collect::<Vec<_>>(), [b, a], "newest first");
    assert_eq!(list[1]["instance_name"], "radarr");
    assert_eq!(list[1]["queue_ids"], json!([11, 12]));
    assert_eq!(list[1]["item_ids"], json!([3]));
    assert_eq!(list[1]["detail"]["messages"][0], "Not an upgrade");

    let r = app.send(get("/api/v1/queue/actions?state=done,failed").cookie(&cookie)).await;
    assert!(r.body.as_array().unwrap().is_empty());
    for bad in ["limit=0", "limit=201", "state=bogus", "nope=1"] {
        let r = app.send(get(&format!("/api/v1/queue/actions?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }

    // Approve: manual, ready to run; a second time it is no longer proposed.
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/approve"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["state"].as_str(), r.body["trigger"].as_str()), (Some("approved"), Some("manual")));
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/approve"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_proposed"));

    // Dismiss.
    let r = app.send(post(&format!("/api/v1/queue/actions/{b}/dismiss"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.body["state"].as_str()), (StatusCode::OK, Some("dismissed")));
    let r = app.send(post(&format!("/api/v1/queue/actions/{b}/dismiss"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_proposed"));
    assert!(qdb::dismissed(&app.state.db, inst, "d:B", "remove").await.unwrap());

    // Both decisions are in the audit log.
    let audit: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit WHERE action LIKE 'queue_action_%' ORDER BY id")
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(audit, ["queue_action_approved", "queue_action_dismissed"]);

    for id in [0, -1, 9999] {
        let r = app.send(post(&format!("/api/v1/queue/actions/{id}/approve"), json!({})).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{id}");
    }
}

#[tokio::test]
async fn a_decision_reaches_every_open_page() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let a = propose(&app, inst, "d:A", "import", "better_download").await;
    let b = propose(&app, inst, "d:B", "remove", "failed").await;
    for (id, verb) in [(a, "approve"), (b, "dismiss")] {
        let mut events = app.state.hunt.events.subscribe();
        let r = app.send(post(&format!("/api/v1/queue/actions/{id}/{verb}"), json!({})).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{verb}: {}", r.raw);
        let sent = std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| matches!(e, predatarr::hunt::Event::QueueUpdated { instance_id } if instance_id == inst));
        assert!(sent, "{verb} sends queue.updated");
    }
}

#[tokio::test]
async fn approving_needs_queue_automation_to_be_on() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "off").await;
    let a = propose(&app, inst, "d:A", "import", "better_download").await;
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/approve"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "queue_off"));
    let r = app.send(post(&format!("/api/v1/instances/{inst}/queue/scan"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "queue_off"));
    assert_eq!(qdb::get_action(&app.state.db, a).await.unwrap().unwrap().state, "proposed");

    set_mode(&app, inst, "propose").await;
    let r = app.send(post(&format!("/api/v1/instances/{inst}/queue/scan"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);

    lib::set_paused(&app.state.db, inst, Some("user")).await.unwrap();
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/approve"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "instance_paused"));
}

#[tokio::test]
async fn entries_show_what_was_seen() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    qdb::replace_seen(
        &app.state.db,
        inst,
        &[SeenRow {
            queue_id: 7,
            group_key: "d:X".into(),
            title: "Some.Release".into(),
            status: "completed".into(),
            first_seen_at: 100,
            last_seen_at: 200,
            last_progress_at: 150,
            sizeleft: Some(0),
            blocked_since: Some(120),
            class: "import_wait".into(),
            note: Some("no_improvement".into()),
            arr_block: Some("not_upgrade".into()),
            arr_message: Some("Not a Custom Format upgrade for existing episode file(s).".into()),
        }],
    )
    .await
    .unwrap();
    let r = app.send(get("/api/v1/queue/entries").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body[0]["title"], "Some.Release");
    assert_eq!(
        (r.body[0]["class"].as_str(), r.body[0]["note"].as_str()),
        (Some("import_wait"), Some("no_improvement"))
    );
    assert_eq!(r.body[0]["blocked_since"], 120);
    assert_eq!(r.body[0]["arr_block"], "not_upgrade");
    assert_eq!(r.body[0]["arr_message"], "Not a Custom Format upgrade for existing episode file(s).");
    let r = app.send(get(&format!("/api/v1/queue/entries?instance={}", inst + 1)).cookie(&cookie)).await;
    assert!(r.body.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn the_queue_endpoints_need_a_login() {
    let app = app_with_user(&[]).await;
    for url in ["/api/v1/queue/actions", "/api/v1/queue/entries"] {
        assert_eq!(app.send(get(url)).await.status, StatusCode::UNAUTHORIZED, "{url}");
    }
    let r = app.send(post("/api/v1/queue/actions/1/approve", json!({}))).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
