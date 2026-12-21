//! The compliance trend: per-target snapshots, the series and the marks
//! (docs/specs/compliance-trend.md).

use crate::common;

use axum::http::StatusCode;
use common::{arr, get};
use predatarr::db::history as hdb;
use serde_json::{Value, json};

const DAY: i64 = 86_400;

/// Items of one instance, `(status, target)` each; large ids keep clear of any sync.
async fn items(app: &common::TestApp, instance: i64, rows: &[(&str, Option<i64>)]) {
    for (n, (status, target)) in rows.iter().enumerate() {
        let id = 9_000 + n as i64;
        sqlx::query(
            "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
             VALUES (?, ?, 'movie', ?, 'M', 'm', 1, 1, 1)",
        )
        .bind(id)
        .bind(instance)
        .bind(id * 10)
        .execute(&app.state.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO finding (item_id, target_id, status, kinds, inferred, evaluated_at) VALUES (?, ?, ?, 0, 0, 1)",
        )
        .bind(id)
        .bind(target)
        .bind(status)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
}

fn share(p: &Value) -> (i64, i64, i64) {
    (p["ok"].as_i64().unwrap(), p["violation"].as_i64().unwrap(), p["missing"].as_i64().unwrap())
}

#[tokio::test]
async fn the_trend_splits_by_instance_and_target_and_marks_rule_changes() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let target = predatarr::db::library::list_targets(&app.state.db).await.unwrap()[0].id;
    items(
        &app,
        instance,
        &[
            ("ok", Some(target)),
            ("ok", Some(target)),
            ("violation", Some(target)),
            ("missing", Some(target)),
            ("excluded", None),
        ],
    )
    .await;
    let now = predatarr::now();
    hdb::snapshot(&app.state.db, instance, now).await.unwrap();
    hdb::note_version(&app.state.db, "9.9.9", Some("abcdef0123456789"), now).await.unwrap();
    // A rule change: saving a target audits it (not through the API: that would re-evaluate the
    // findings this test wrote by hand).
    predatarr::db::auth::audit(
        &app.state.db,
        now,
        "tester",
        "target_updated",
        Some(&format!("target:{target}")),
        json!({ "name": "German household" }),
    )
    .await
    .unwrap();

    let r = app.send(get("/api/v1/stats/compliance?days=7").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let last = r.body["days"].as_array().unwrap().len() - 1;
    assert_eq!(last, 6);
    assert_eq!(share(&r.body["total"]["points"][last]), (2, 1, 1), "excluded items are no part of the share");
    assert!(r.body["total"]["points"][0].is_null() || share(&r.body["total"]["points"][0]) == (2, 1, 1));
    assert_eq!(r.body["instances"][0]["id"], instance);
    assert_eq!(share(&r.body["instances"][0]["points"][last]), (2, 1, 1));
    assert_eq!(r.body["targets"][0]["id"], target);
    assert_eq!(share(&r.body["targets"][0]["points"][last]), (2, 1, 1));
    assert!(r.body["targets"][0]["points"][0].is_null(), "targets are recorded from the first snapshot on");

    let marks = r.body["marks"].as_array().unwrap();
    let kinds: Vec<_> = marks.iter().map(|m| m["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"rule") && kinds.contains(&"version"), "{marks:?}");
    let version = marks.iter().find(|m| m["kind"] == "version").unwrap();
    assert_eq!(version["label"], "Version 9.9.9 (abcdef012345)");
    let rule = marks.iter().find(|m| m["kind"] == "rule").unwrap();
    assert!(rule["label"].as_str().unwrap().starts_with("Target “German household” changed"), "{rule}");

    // One instance only.
    let one = app.send(get(&format!("/api/v1/stats/compliance?days=7&instance={instance}")).cookie(&cookie)).await;
    assert_eq!(one.body["instances"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_target_row_carries_forward_a_few_days_then_leaves_a_gap() {
    let app = common::app_with_user(&[]).await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let target = predatarr::db::library::list_targets(&app.state.db).await.unwrap()[0].id;
    let today = predatarr::now().div_euclid(DAY);
    sqlx::query("INSERT INTO stats_snapshot_target (instance_id, target_id, day, taken_at, ok, violation, missing) VALUES (?, ?, ?, 0, 4, 1, 0)")
        .bind(instance)
        .bind(target)
        .bind(today - 6)
        .execute(&app.state.db)
        .await
        .unwrap();
    let days = hdb::target_days(&app.state.db, today - 6, today, None).await.unwrap();
    let by_day = &days[&target];
    for d in (today - 6)..=(today - 6 + hdb::TARGET_CARRY_DAYS) {
        assert_eq!(by_day[&d].ok, 4, "day {d} carries it");
    }
    assert!(!by_day.contains_key(&(today - 6 + hdb::TARGET_CARRY_DAYS + 1)), "then a gap");
}

#[tokio::test]
async fn today_replaces_todays_rows_and_a_gone_target_loses_its_row() {
    let app = common::app_with_user(&[]).await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let target = predatarr::db::library::list_targets(&app.state.db).await.unwrap()[0].id;
    items(&app, instance, &[("violation", Some(target))]).await;
    let now = predatarr::now();
    hdb::snapshot(&app.state.db, instance, now).await.unwrap();
    sqlx::query("UPDATE finding SET status = 'ok' WHERE item_id = 9000").execute(&app.state.db).await.unwrap();
    hdb::snapshot(&app.state.db, instance, now + 1).await.unwrap();
    let rows: Vec<(i64, i64)> =
        sqlx::query_as("SELECT ok, violation FROM stats_snapshot_target").fetch_all(&app.state.db).await.unwrap();
    assert_eq!(rows, [(1, 0)], "one row per day, the last write wins");
    sqlx::query("UPDATE finding SET target_id = NULL").execute(&app.state.db).await.unwrap();
    hdb::snapshot(&app.state.db, instance, now + 2).await.unwrap();
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM stats_snapshot_target").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn the_version_is_noted_once_per_change() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    hdb::note_version(db, "1.0.0", None, 100).await.unwrap();
    hdb::note_version(db, "1.0.0", None, 200).await.unwrap();
    hdb::note_version(db, "1.1.0", Some("abc"), 300).await.unwrap();
    hdb::note_version(db, "1.1.0", Some("abc"), 400).await.unwrap();
    let v = hdb::versions_between(db, 0, 1000).await.unwrap();
    assert_eq!(v.iter().map(|(at, ..)| *at).collect::<Vec<_>>(), [100, 300]);
}

#[tokio::test]
async fn the_trend_needs_a_session_and_checks_its_arguments() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    assert_eq!(app.send(get("/api/v1/stats/compliance")).await.status, StatusCode::UNAUTHORIZED);
    for bad in ["days=0", "days=366", "days=x", "instance=999", "other=1"] {
        let r = app.send(get(&format!("/api/v1/stats/compliance?{bad}")).cookie(&cookie)).await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.raw);
    }
    let ok = app.send(get("/api/v1/stats/compliance").cookie(&cookie)).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.body["days"].as_array().unwrap().len(), 90);
}
