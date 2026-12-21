//! `GET /api/v1/stats/history`: snapshots carried forward, hunts and queue
//! actions rolled up per UTC day, validation and auth.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::history::{self, DAY_SECS};
use predatarr::db::queue::{self as qdb, NewAction};
use serde_json::json;

async fn instance(app: &TestApp, name: &str) -> i64 {
    let server = common::arr::radarr().await;
    let id = common::arr::add_instance(&app.state, name, &server.uri()).await;
    std::mem::forget(server);
    id
}

async fn snap(app: &TestApp, instance: i64, day: i64, violation: i64, ok: i64) {
    sqlx::query(
        "INSERT INTO stats_snapshot (instance_id, day, taken_at, total, violation, missing, unknown, ok, ignored,
                                     excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, ?, ?, ?, 0, 0, ?, 0, 0, ?, 0, 0, 0)",
    )
    .bind(instance)
    .bind(day)
    .bind(day * DAY_SECS)
    .bind(violation + ok)
    .bind(violation)
    .bind(ok)
    .bind(violation)
    .execute(&app.state.db)
    .await
    .unwrap();
}

async fn hunt(app: &TestApp, instance: i64, at: i64, command: &str, state: &str, units: i64, outcome: &str) {
    sqlx::query(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at, outcome_json,
                           upgrade_items)
         VALUES (?, ?, 'auto', '[]', ?, ?, ?, ?, 1)",
    )
    .bind(instance)
    .bind(command)
    .bind(units)
    .bind(state)
    .bind(at)
    .bind(outcome)
    .execute(&app.state.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn needs_a_session_and_validates_its_parameters() {
    let app = app_with_user(&[]).await;
    assert_eq!(app.send(get("/api/v1/stats/history")).await.status, StatusCode::UNAUTHORIZED);
    let cookie = app.login().await;
    for bad in [
        "days=0",
        "days=366",
        "days=-3",
        "days=x",
        "hours=0",
        "hours=169",
        "hours=x",
        "days=7&hours=24",
        "instance=999",
        "instance=0",
        "bogus=1",
    ] {
        let r = app.send(get(&format!("/api/v1/stats/history?{bad}")).cookie(&cookie)).await;
        assert!(r.status == StatusCode::BAD_REQUEST || r.status == StatusCode::NOT_FOUND, "{bad}: {}", r.status);
    }
    let r = app.send(get("/api/v1/stats/history?days=7").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    let days = r.body["days"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    assert!(days.iter().all(|d| d["findings"].is_null() && d["hunts"] == 0 && d["imports"] == 0));
    assert_eq!(app.send(get("/api/v1/stats/history").cookie(&cookie)).await.body["days"].as_array().unwrap().len(), 30);
}

#[tokio::test]
async fn counts_carry_forward_per_instance_and_sum() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = instance(&app, "radarr").await;
    let b = instance(&app, "sonarr").await;
    let today = predatarr::now() / DAY_SECS;
    snap(&app, a, today - 20, 9, 1).await; // before the 5-day window: the baseline
    snap(&app, a, today - 2, 4, 6).await;
    snap(&app, b, today - 1, 2, 3).await;

    let r = app.send(get("/api/v1/stats/history?days=5").cookie(&cookie)).await;
    let days = r.body["days"].as_array().unwrap();
    let v = |i: usize| days[i]["findings"]["violation"].as_i64();
    // today-4, today-3: only A's baseline. today-2: A updated. today-1 and today: B joins, A carries.
    assert_eq!([v(0), v(1), v(2), v(3), v(4)], [Some(9), Some(9), Some(4), Some(6), Some(6)]);
    assert_eq!(days[4]["findings"]["total"], 10 + 5);
    assert_eq!(days[4]["findings"]["ok"], 6 + 3);

    let r = app.send(get(&format!("/api/v1/stats/history?days=5&instance={b}")).cookie(&cookie)).await;
    let days = r.body["days"].as_array().unwrap();
    assert!(days[0]["findings"].is_null() && days[2]["findings"].is_null(), "no counts before the first snapshot");
    assert_eq!(days[3]["findings"]["violation"], 2);
    assert_eq!(days[4]["findings"]["violation"], 2);
}

#[tokio::test]
async fn hunts_and_queue_actions_are_rolled_up_per_day() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = instance(&app, "radarr").await;
    let now = predatarr::now();
    let day_start = (now / DAY_SECS) * DAY_SECS;
    let yesterday = day_start - 3600;

    hunt(&app, a, yesterday, "MoviesSearch", "completed", 5, r#"{"items":5,"still_violating":2}"#).await;
    hunt(&app, a, day_start + 10, "EpisodeSearch", "completed", 3, r#"{"items":3,"still_violating":3}"#).await;
    hunt(&app, a, day_start + 20, "MoviesSearch", "failed", 4, r#"{"items":4,"still_violating":4}"#).await;
    hunt(&app, a, day_start + 30, "MoviesSearch", "dispatch_failed", 9, "{}").await;
    hunt(&app, a, day_start + 40, "RescanMovie", "completed", 0, r#"{"items":1,"still_violating":0}"#).await;
    hunt(&app, a, day_start + 50, "MoviesSearch", "dispatched", 2, "{}").await; // not finished: no outcome

    let detail = json!({});
    for (key, action, state) in [("d:1", "import", "done"), ("d:2", "remove", "done"), ("d:3", "remove", "failed")] {
        let id = qdb::insert_action(
            &app.state.db,
            &NewAction {
                instance_id: a,
                group_key: key,
                queue_ids: &[1],
                title: "t",
                action,
                reason: if action == "import" { "better_download" } else { "failed" },
                item_ids: &[],
                detail: &detail,
                state: "approved",
                trigger: "auto",
            },
            now,
        )
        .await
        .unwrap()
        .unwrap();
        sqlx::query("UPDATE queue_action SET state = ?, finished_at = ? WHERE id = ?")
            .bind(state)
            .bind(day_start + 100)
            .bind(id)
            .execute(&app.state.db)
            .await
            .unwrap();
    }

    let r = app.send(get("/api/v1/stats/history?days=2").cookie(&cookie)).await;
    let days = r.body["days"].as_array().unwrap();
    let (y, t) = (&days[0], &days[1]);
    assert_eq!(
        (y["hunts"].as_i64(), y["searches"].as_i64(), y["checked"].as_i64(), y["fixed"].as_i64()),
        (Some(1), Some(5), Some(5), Some(3))
    );
    assert_eq!(t["hunts"], 5);
    assert_eq!(t["failed_hunts"], 2, "failed and dispatch_failed");
    // The failed-to-dispatch hunt's units were never spent; rescans spend none.
    assert_eq!(t["searches"], 3 + 4 + 2);
    assert_eq!(t["upgrades"], 5);
    // Only finished, non-rescan hunts with an outcome count as checked.
    assert_eq!((t["checked"].as_i64(), t["fixed"].as_i64()), (Some(7), Some(0)));
    assert_eq!((t["imports"].as_i64(), t["removals"].as_i64()), (Some(1), Some(1)), "only done actions");
}

#[tokio::test]
async fn snapshot_records_one_row_per_day_and_drops_old_ones() {
    let app = app_with_user(&[]).await;
    let a = instance(&app, "radarr").await;
    let now = predatarr::now();
    snap(&app, a, now / DAY_SECS - 800, 1, 1).await;
    history::snapshot(&app.state.db, a, now).await.unwrap();
    history::snapshot(&app.state.db, a, now + 5).await.unwrap();
    // The retention job drops snapshots older than its `history_days` (730 by default).
    predatarr::retention::apply(&app.state.db, &Default::default(), now).await.unwrap();
    let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT day, taken_at FROM stats_snapshot WHERE instance_id = ?")
        .bind(a)
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(rows, [(now / DAY_SECS, now + 5)], "the day's last snapshot wins; the 800-day-old one is gone");
}

#[tokio::test]
async fn hourly_history_buckets_snapshots_and_hunts_by_the_hour() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = instance(&app, "radarr").await;
    let hour = predatarr::now() / 3600;
    // An hour ago, one violation; the hunt started in the current hour.
    sqlx::query(
        "INSERT INTO stats_snapshot_hour (instance_id, hour, taken_at, total, violation, missing, unknown, ok,
                                          ignored, excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, ?, 4, 1, 0, 0, 3, 0, 0, 1, 0, 0, 0)",
    )
    .bind(a)
    .bind(hour - 1)
    .bind((hour - 1) * 3600)
    .execute(&app.state.db)
    .await
    .unwrap();
    hunt(&app, a, hour * 3600 + 1, "MoviesSearch", "done", 6, "{}").await;

    let r = app.send(get("/api/v1/stats/history?hours=3").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["granularity"], "hour");
    let hours = r.body["days"].as_array().unwrap();
    assert_eq!(hours.len(), 3);
    assert!(hours[0]["findings"].is_null(), "before the first snapshot");
    // Carried forward into the current hour.
    assert_eq!(hours[1]["findings"]["violation"], 1);
    assert_eq!(hours[2]["findings"]["violation"], 1);
    assert_eq!((hours[1]["searches"].as_i64(), hours[2]["searches"].as_i64()), (Some(0), Some(6)));
    let label = hours[2]["date"].as_str().unwrap();
    assert!(label.len() == 13 && label.as_bytes()[10] == b'T', "{label}");
    assert_eq!(app.send(get("/api/v1/stats/history").cookie(&cookie)).await.body["granularity"], "day");
}

#[tokio::test]
async fn snapshot_also_keeps_the_hours_last_row_and_drops_old_hours() {
    let app = app_with_user(&[]).await;
    let a = instance(&app, "radarr").await;
    let now = predatarr::now();
    sqlx::query(
        "INSERT INTO stats_snapshot_hour (instance_id, hour, taken_at, total, violation, missing, unknown, ok,
                                          ignored, excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0)",
    )
    .bind(a)
    .bind(now / 3600 - 400)
    .execute(&app.state.db)
    .await
    .unwrap();
    history::snapshot(&app.state.db, a, now).await.unwrap();
    history::snapshot(&app.state.db, a, now + 5).await.unwrap();
    let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT hour, taken_at FROM stats_snapshot_hour WHERE instance_id = ?")
        .bind(a)
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(rows, [(now / 3600, now + 5)]);
}

#[tokio::test]
async fn an_instance_without_new_snapshots_keeps_its_last_hour() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = instance(&app, "radarr").await;
    let b = instance(&app, "sonarr").await;
    let now = predatarr::now();
    // A was last counted 15 days ago (paused, or its *arr unreachable); B keeps syncing.
    sqlx::query(
        "INSERT INTO stats_snapshot_hour (instance_id, hour, taken_at, total, violation, missing, unknown, ok,
                                          ignored, excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, ?, 3, 2, 0, 0, 1, 0, 0, 2, 0, 0, 0)",
    )
    .bind(a)
    .bind(now / 3600 - 15 * 24)
    .bind(now - 15 * DAY_SECS)
    .execute(&app.state.db)
    .await
    .unwrap();
    history::snapshot(&app.state.db, b, now).await.unwrap();
    let r = app.send(get(&format!("/api/v1/stats/history?hours=24&instance={a}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let hours = r.body["days"].as_array().unwrap();
    assert_eq!(hours.last().unwrap()["findings"]["violation"], 2, "carried forward as the daily view does");
}
