//! `/api/v1/queue/*`: listing, approving and dismissing queue actions.

use crate::common;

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
    let ids = |r: &Resp| r.body.as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect::<Vec<_>>();
    for (query, want) in [
        ("action=import", vec![a]),
        ("action=remove", vec![b]),
        ("reason=failed", vec![b]),
        ("reason=failed,better_download", vec![b, a]),
        ("reason=not_upgrade", vec![]),
        ("action=import&reason=failed", vec![]),
        ("state=proposed&reason=better_download", vec![a]),
    ] {
        let r = app.send(get(&format!("/api/v1/queue/actions?{query}")).cookie(&cookie)).await;
        assert_eq!((r.status, ids(&r)), (StatusCode::OK, want), "{query}");
    }
    for bad in [
        "limit=0",
        "limit=201",
        "state=bogus",
        "nope=1",
        "action=delete",
        "action=import,remove",
        "reason=bogus",
        "reason=failed,",
    ] {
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
            active_since: None,
            class: "import_wait".into(),
            note: Some("no_improvement".into()),
            arr_block: Some("not_upgrade".into()),
            arr_message: Some("Not a Custom Format upgrade for existing episode file(s).".into()),
            judged_at: None,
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
async fn entries_filter_by_class_and_progress() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let now = predatarr::now();
    let row = |queue_id: i64, class: &str, status: &str, last_progress_at: i64| SeenRow {
        queue_id,
        group_key: format!("d:{queue_id}"),
        title: format!("Release.{queue_id}"),
        status: status.into(),
        first_seen_at: now - 86_400,
        last_seen_at: now,
        last_progress_at,
        sizeleft: Some(1000),
        blocked_since: None,
        active_since: None,
        class: class.into(),
        note: None,
        arr_block: None,
        arr_message: None,
        judged_at: None,
    };
    // 3 has made no progress for a day: past the default warning time.
    let rows = [
        row(1, "healthy", "downloading", now),
        row(2, "failed", "failed", now),
        row(3, "healthy", "downloading", now - 86_400),
        row(4, "import_wait", "completed", now),
    ];
    qdb::replace_seen(&app.state.db, inst, &rows).await.unwrap();
    qdb::leave(&app.state.db, inst, "d:3", now).await.unwrap();
    let ids = |r: &Resp| {
        let mut v: Vec<i64> = r.body.as_array().unwrap().iter().map(|x| x["queue_id"].as_i64().unwrap()).collect();
        v.sort_unstable();
        v
    };
    for (query, want) in [
        ("", vec![1, 2, 3, 4]),
        ("class=healthy", vec![1, 3]),
        ("class=failed,import_wait", vec![2, 4]),
        ("class=stalled", vec![]),
        ("no_progress=true", vec![3]),
        ("no_progress=false&class=healthy", vec![1]),
        ("left=true", vec![3]),
        ("left=false&class=healthy", vec![1]),
        ("q=release.4", vec![4]),
        ("q=%20RELEASE.%20", vec![1, 2, 3, 4]),
        ("q=nothing", vec![]),
    ] {
        let r = app.send(get(&format!("/api/v1/queue/entries?instance={inst}&{query}")).cookie(&cookie)).await;
        assert_eq!((r.status, ids(&r)), (StatusCode::OK, want), "{query}");
    }
    let long = format!("q={}", "x".repeat(201));
    for bad in
        ["class=bogus", "class=failed,,healthy", "no_progress=maybe", "status=failed", "left=1", "q=a%0Ab", &long]
    {
        let r = app.send(get(&format!("/api/v1/queue/entries?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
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

fn seen_row(queue_id: i64, key: &str, class: &str) -> SeenRow {
    SeenRow {
        queue_id,
        group_key: key.into(),
        title: "Some.Release".into(),
        status: "completed".into(),
        first_seen_at: 100,
        last_seen_at: 200,
        last_progress_at: 150,
        sizeleft: Some(0),
        blocked_since: Some(120),
        active_since: None,
        class: class.into(),
        note: Some("language_unverified".into()),
        arr_block: None,
        arr_message: None,
        judged_at: None,
    }
}

#[tokio::test]
async fn a_dismissal_can_be_taken_back_and_a_download_can_be_left_alone() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let a = propose(&app, inst, "d:A", "remove", "failed").await;
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/undismiss"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_dismissed"));
    app.send(post(&format!("/api/v1/queue/actions/{a}/dismiss"), json!({})).cookie(&cookie)).await;
    assert!(qdb::dismissed(&app.state.db, inst, "d:A", "remove").await.unwrap());
    let r = app.send(post(&format!("/api/v1/queue/actions/{a}/undismiss"), json!({})).cookie(&cookie)).await;
    assert_eq!(
        (r.status, r.body["state"].as_str(), r.body["error"].as_str()),
        (StatusCode::OK, Some("expired"), Some("dismissal_undone"))
    );
    assert!(!qdb::dismissed(&app.state.db, inst, "d:A", "remove").await.unwrap(), "proposable again");

    qdb::replace_seen(&app.state.db, inst, &[seen_row(7, "d:X", "import_wait"), seen_row(8, "d:X", "import_wait")])
        .await
        .unwrap();
    let url = format!("/api/v1/queue/entries/{inst}/7/decide");
    let r = app.send(post(&url, json!({ "decision": "leave" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(qdb::left_entries(&app.state.db, inst).await.unwrap(), 2, "both entries of the download");
    let r = app.send(get("/api/v1/queue/entries").cookie(&cookie)).await;
    assert_eq!(r.body[0]["left"], true);
    app.send(post(&url, json!({ "decision": "count" })).cookie(&cookie)).await;
    assert_eq!(qdb::left_entries(&app.state.db, inst).await.unwrap(), 0);
}

#[tokio::test]
async fn importing_or_removing_by_hand_makes_an_approved_manual_action() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    qdb::replace_seen(
        &app.state.db,
        inst,
        &[seen_row(7, "d:X", "import_wait"), seen_row(9, "d:Y", "stalled"), seen_row(11, "d:Z", "import_wait")],
    )
    .await
    .unwrap();
    let decide = |q: i64, d: &str| post(&format!("/api/v1/queue/entries/{inst}/{q}/decide"), json!({ "decision": d }));
    let r = app.send(decide(7, "import").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["action"].as_str(), r.body["reason"].as_str(), r.body["state"].as_str(), r.body["trigger"].as_str()),
        (Some("import"), Some("manual_import"), Some("approved"), Some("manual"))
    );
    assert_eq!(r.body["queue_ids"], json!([7]));
    let r = app.send(decide(7, "remove").cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "action_open"));
    let r = app.send(decide(9, "import").cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_finished"));
    let r = app.send(decide(9, "remove").cookie(&cookie)).await;
    assert_eq!((r.body["reason"].as_str(), r.body["action"].as_str()), (Some("manual_remove"), Some("remove")));
    let r = app.send(decide(99, "remove").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app
        .send(post(&format!("/api/v1/queue/entries/{inst}/11/decide"), json!({ "decision": "bogus" })).cookie(&cookie))
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "invalid_request"));
    assert_eq!(app.send(decide(11, "remove")).await.status, StatusCode::UNAUTHORIZED);
    set_mode(&app, inst, "off").await;
    let r = app.send(decide(11, "remove").cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "queue_off"));
    // Leaving needs no automation.
    let r = app.send(decide(11, "leave").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn a_download_without_progress_is_counted_and_flagged_by_the_warning_time() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let now = predatarr::now();
    let mut idle = seen_row(7, "d:X", "healthy");
    (idle.status, idle.last_progress_at, idle.sizeleft, idle.blocked_since) =
        ("queued".into(), now - 7 * 3600, Some(500), None);
    let mut paused = seen_row(8, "d:Y", "healthy");
    (paused.status, paused.last_progress_at, paused.sizeleft, paused.blocked_since) =
        ("paused".into(), now - 7 * 3600, Some(500), None);
    let mut fresh = seen_row(9, "d:Z", "healthy");
    (fresh.status, fresh.last_progress_at, fresh.sizeleft, fresh.blocked_since) =
        ("downloading".into(), now - 600, Some(500), None);
    qdb::replace_seen(&app.state.db, inst, &[idle, paused, fresh]).await.unwrap();

    let r = app.send(get("/api/v1/queue/pending").cookie(&cookie)).await;
    assert_eq!((r.body["proposed"].as_i64(), r.body["no_progress"].as_i64()), (Some(0), Some(1)));
    let r = app.send(get("/api/v1/queue/entries").cookie(&cookie)).await;
    let flags: Vec<(i64, bool)> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["queue_id"].as_i64().unwrap(), e["no_progress"].as_bool().unwrap()))
        .collect();
    assert_eq!(flags, [(7, true), (8, false), (9, false)]);

    // A shorter warning time catches the fresh one too; 0 switches the warning off.
    let set = |after: u32| {
        let s = predatarr::settings::InstanceSettings::default()
            .patched(&json!({ "queue_mode": "propose", "queue_no_progress_after": after }))
            .unwrap();
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&s).unwrap())
            .bind(inst)
            .execute(&app.state.db)
    };
    set(3600).await.unwrap();
    let r = app.send(get("/api/v1/queue/pending").cookie(&cookie)).await;
    assert_eq!(r.body["no_progress"], 1, "ten minutes is under an hour");
    set(0).await.unwrap();
    let r = app.send(get("/api/v1/queue/pending").cookie(&cookie)).await;
    assert_eq!(r.body["no_progress"], 0);
}

#[tokio::test]
async fn the_badge_counts_only_what_predatarr_still_watches() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let now = predatarr::now();
    let idle = |id: i64, key: &str| {
        let mut r = seen_row(id, key, "healthy");
        (r.status, r.last_progress_at, r.sizeleft, r.blocked_since) =
            ("downloading".into(), now - 7 * 3600, Some(500), None);
        r
    };
    qdb::replace_seen(&app.state.db, inst, &[idle(7, "d:X"), idle(8, "d:Y")]).await.unwrap();
    propose(&app, inst, "d:Z", "remove", "stalled").await;
    let pending = || async {
        let r = app.send(get("/api/v1/queue/pending").cookie(&cookie)).await;
        (r.body["proposed"].as_i64().unwrap(), r.body["no_progress"].as_i64().unwrap())
    };
    assert_eq!(pending().await, (1, 2));

    // A download left alone needs no attention, as Downloads already says.
    let r = app
        .send(post(&format!("/api/v1/queue/entries/{inst}/8/decide"), json!({ "decision": "leave" })).cookie(&cookie))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(pending().await, (1, 1));

    // A paused instance is not scanned: its last scan's rows are not "no progress", however old.
    sqlx::query("UPDATE instance SET paused_reason = 'manual' WHERE id = ?")
        .bind(inst)
        .execute(&app.state.db)
        .await
        .unwrap();
    assert_eq!(pending().await, (1, 0));
    let r = app.send(get("/api/v1/queue/entries").cookie(&cookie)).await;
    assert!(r.body.as_array().unwrap().iter().all(|e| e["no_progress"] == false), "{}", r.body);

    // With the download manager off nothing is scanned, and its proposals cannot be approved.
    sqlx::query("UPDATE instance SET paused_reason = NULL WHERE id = ?")
        .bind(inst)
        .execute(&app.state.db)
        .await
        .unwrap();
    set_mode(&app, inst, "off").await;
    assert_eq!(pending().await, (0, 0));
}

#[tokio::test]
async fn past_actions_list_the_latest_change_first_and_page_through_all() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let a1 = propose(&app, inst, "d:A", "remove", "stalled").await;
    let a2 = propose(&app, inst, "d:B", "remove", "stalled").await;
    let a3 = propose(&app, inst, "d:C", "remove", "stalled").await;
    // Proposed long ago; the oldest one is approved now.
    sqlx::query("UPDATE queue_action SET created_at = 1000, updated_at = 1000 + id")
        .execute(&app.state.db)
        .await
        .unwrap();
    let r = app.send(post(&format!("/api/v1/queue/actions/{a1}/approve"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);

    let page = |before: Option<i64>| {
        let at = match before {
            Some(b) => format!("/api/v1/queue/actions?limit=1&before={b}"),
            None => "/api/v1/queue/actions?limit=1".to_owned(),
        };
        let cookie = cookie.clone();
        let app = &app;
        async move {
            let r = app.send(get(&at).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
            r.body.as_array().unwrap().iter().map(|a| a["id"].as_i64().unwrap()).collect::<Vec<_>>()
        }
    };
    // The approved one leads, as "Past actions" says; the rest by their last change.
    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let ids = page(before).await;
        let Some(&last) = ids.last() else { break };
        seen.extend(ids);
        before = Some(last);
    }
    assert_eq!(seen, [a1, a3, a2]);
}

#[tokio::test]
async fn a_page_goes_on_where_the_last_one_ended_though_its_cursor_changed() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let inst = instance(&app, "propose").await;
    let a1 = propose(&app, inst, "d:A", "remove", "stalled").await;
    let a2 = propose(&app, inst, "d:B", "remove", "stalled").await;
    let a3 = propose(&app, inst, "d:C", "remove", "stalled").await;
    sqlx::query("UPDATE queue_action SET created_at = 1000, updated_at = 1000 + id")
        .execute(&app.state.db)
        .await
        .unwrap();
    let ids = |r: &Resp| r.body.as_array().unwrap().iter().map(|a| a["id"].as_i64().unwrap()).collect::<Vec<_>>();
    let r = app.send(get("/api/v1/queue/actions?limit=2").cookie(&cookie)).await;
    assert_eq!(ids(&r), [a3, a2]);
    let at = r.body[1]["updated_at"].as_i64().unwrap();

    // The last action shown changes (a scan ran it after a bulk approval) before Load more.
    sqlx::query("UPDATE queue_action SET updated_at = 5000 WHERE id = ?")
        .bind(a2)
        .execute(&app.state.db)
        .await
        .unwrap();
    let next = format!("/api/v1/queue/actions?limit=2&before={a2}&before_at={at}");
    let r = app.send(get(&next).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(ids(&r), [a1], "the next page repeats nothing");

    // Retention removed it: the list still goes on.
    sqlx::query("DELETE FROM queue_action WHERE id = ?").bind(a2).execute(&app.state.db).await.unwrap();
    let r = app.send(get(&next).cookie(&cookie)).await;
    assert_eq!(ids(&r), [a1]);

    for bad in [format!("before_at={at}"), "before=0".to_owned(), format!("before={a2}&before_at=-1")] {
        let r = app.send(get(&format!("/api/v1/queue/actions?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
}
