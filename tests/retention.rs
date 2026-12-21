//! How long records are kept (`/api/v1/retention`, `predatarr::retention`).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::retention::{Retention, apply};
use serde_json::{Value, json};
use sqlx::SqlitePool;

const DAY: i64 = 86_400;

fn put(body: Value) -> Req {
    req(Method::PUT, "/api/v1/retention").body(body.to_string())
}

async fn count(db: &SqlitePool, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}"))).fetch_one(db).await.unwrap()
}

/// One old and one recent row in each table the settings cover, plus old rows that must stay
/// (a running hunt, an open download action, an open outcome).
async fn seed(app: &TestApp, now: i64) {
    let db = &app.state.db;
    let inst = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    sqlx::query(
        "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (1, ?, 'movie', 1, 'A', 'a', 1, 1, 1), (2, ?, 'movie', 2, 'B', 'b', 1, 1, 1)",
    )
    .bind(inst)
    .bind(inst)
    .execute(db)
    .await
    .unwrap();
    for (age, state) in [(400, "completed"), (1, "completed"), (400, "dispatched")] {
        sqlx::query(
            "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at)
             VALUES (?, 'MoviesSearch', 'auto', '[1]', 1, ?, ?)",
        )
        .bind(inst)
        .bind(state)
        .bind(now - age * DAY)
        .execute(db)
        .await
        .unwrap();
    }
    for (i, (age, state, finished)) in
        [(400, "done", true), (1, "done", true), (400, "proposed", false), (400, "expired", false)]
            .into_iter()
            .enumerate()
    {
        let at = now - age * DAY;
        sqlx::query(
            "INSERT INTO queue_action (instance_id, group_key, queue_ids_json, title, action, reason, state,
               trigger, created_at, updated_at, finished_at)
             VALUES (?, ?, '[]', 't', 'remove', 'failed', ?, 'auto', ?, ?, ?)",
        )
        .bind(inst)
        .bind(format!("g{i}"))
        .bind(state)
        .bind(at)
        .bind(at)
        .bind(finished.then_some(at))
        .execute(db)
        .await
        .unwrap();
    }
    for age in [400, 1] {
        sqlx::query("INSERT INTO audit (at, actor, action) VALUES (?, 'admin', 'test')")
            .bind(now - age * DAY)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO filter_day (instance_id, day) VALUES (?, ?)")
            .bind(inst)
            .bind(now / DAY - age)
            .execute(db)
            .await
            .unwrap();
        predatarr::db::history::snapshot(db, inst, now - age * DAY).await.unwrap();
    }
    // Closed outcomes and finished grabs, old and recent, and an old open outcome.
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, closed_at)
         VALUES (1, ?1, 4, ?2, ?2), (1, ?1, 4, ?3, ?3), (2, ?1, 4, ?2, NULL)",
    )
    .bind(inst)
    .bind(now - 800 * DAY)
    .bind(now - DAY)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at)
         VALUES (?1, 1, 'x', ?2, 'fixed', ?2), (?1, 1, 'x', ?3, 'fixed', ?3)",
    )
    .bind(inst)
    .bind(now - 800 * DAY)
    .bind(now - DAY)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn retention_needs_a_session() {
    let app = app_with_user(&[]).await;
    assert_eq!(app.send(get("/api/v1/retention")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(put(json!({}))).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_defaults_keep_what_predatarr_kept_before() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let r = app.send(get("/api/v1/retention").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        r.body,
        json!({
            "request_log_days": 30, "arr_request_days": 7, "indexer_stats_days": 365,
            "filter_stats_days": 365, "history_days": 730, "outcome_days": 730,
            "hunt_days": null, "queue_action_days": null, "audit_days": null, "log_days": 14,
        })
    );

    let db = &app.state.db;
    let now = predatarr::now();
    seed(&app, now).await;
    apply(db, &Retention::default(), now).await.unwrap();
    // Hunts, download actions and the audit log are kept forever; 400 days of daily counts too.
    assert_eq!(count(db, "hunt").await, 3);
    assert_eq!(count(db, "queue_action").await, 4);
    assert_eq!(count(db, "audit").await, 2 + 1, "the seed's two and the login");
    assert_eq!(count(db, "filter_day").await, 1, "365 days");
    assert_eq!(count(db, "stats_snapshot").await, 2);
    assert_eq!(count(db, "item_outcome").await, 2, "the 800-day-old closed outcome is gone");
    assert_eq!(count(db, "grab").await, 1);
}

#[tokio::test]
async fn shorter_settings_delete_older_records_at_once_but_keep_open_ones() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let db = &app.state.db;
    seed(&app, predatarr::now()).await;
    let all_30 = json!({
        "request_log_days": 30, "arr_request_days": 7, "indexer_stats_days": 30,
        "filter_stats_days": 30, "history_days": 30, "outcome_days": 30,
        "hunt_days": 30, "queue_action_days": 30, "audit_days": 30, "log_days": 14,
    });
    let r = app.send(put(all_30.clone()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["settings"], all_30);
    // hunt 1, queue_action 2 (done and expired), audit 1, filter_day 1, stats_snapshot 1,
    // item_outcome 1, grab 1.
    assert_eq!(r.body["removed"], json!(8));
    assert_eq!(count(db, "hunt").await, 2, "the recent and the running hunt");
    assert_eq!(count(db, "queue_action").await, 2, "the recent and the open action");
    assert_eq!(count(db, "item_outcome").await, 2, "the recent and the open outcome");
    for t in ["filter_day", "stats_snapshot", "grab"] {
        assert_eq!(count(db, t).await, 1, "{t}");
    }
    // The audit keeps the recent entry, the login and the change itself.
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM audit ORDER BY id").fetch_all(db).await.unwrap();
    assert_eq!(actions.len(), 3, "{actions:?}");
    assert_eq!(actions.last().map(String::as_str), Some("retention_changed"));
    assert_eq!(app.send(get("/api/v1/retention").cookie(&cookie)).await.body, all_30);

    // A field left out takes its default.
    let r = app.send(put(json!({ "hunt_days": 60 })).cookie(&cookie)).await;
    assert_eq!(r.body["settings"]["hunt_days"], json!(60));
    assert_eq!(r.body["settings"]["audit_days"], Value::Null);
}

#[tokio::test]
async fn out_of_range_settings_are_refused() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for bad in [
        json!({ "request_log_days": 0 }),
        json!({ "request_log_days": 366 }),
        json!({ "arr_request_days": 91 }),
        json!({ "audit_days": 29 }),
        json!({ "hunt_days": 3651 }),
        json!({ "queue_action_days": 6 }),
        json!({ "hunt_days": "60" }),
        json!({ "logs_days": 5 }),
    ] {
        let r = app.send(put(bad.clone()).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let r = app.send(get("/api/v1/retention").cookie(&cookie)).await;
    assert_eq!(r.body["request_log_days"], json!(30), "nothing was saved");
}

#[tokio::test]
async fn ring_trims_go_in_batches_and_keep_the_newest_rows() {
    let app = app_with_user(&[]).await;
    let db = &app.state.db;
    let now = predatarr::now();
    let inst = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    // 100 requests past their age, then 350 recent ones; each has two releases.
    for i in 0..450i64 {
        let at = if i < 100 { now - 10 * DAY } else { now - 60 };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO arr_request (at, instance_id, entry, kind, query, ms) VALUES (?, ?, 'torrent', 'rss', 't=search', 1)
             RETURNING id",
        )
        .bind(at)
        .bind(inst)
        .fetch_one(db)
        .await
        .unwrap();
        for pos in 0..2 {
            sqlx::query(
                "INSERT INTO arr_request_release (request_id, pos, indexer_id, title, size, decision)
                 VALUES (?, ?, 1, 'x', 1, 'sent')",
            )
            .bind(id)
            .bind(pos)
            .execute(db)
            .await
            .unwrap();
        }
    }
    let newest: i64 = sqlx::query_scalar("SELECT MAX(id) FROM arr_request").fetch_one(db).await.unwrap();
    let gone = predatarr::db::indexers::arr_requests_trim(db, 300, now - 7 * DAY).await.unwrap();
    assert_eq!(gone, 150, "100 by age, then 50 over the cap");
    assert_eq!(count(db, "arr_request").await, 300);
    assert_eq!(count(db, "arr_request_release").await, 600, "the releases went with their requests");
    let oldest: i64 = sqlx::query_scalar("SELECT MIN(id) FROM arr_request").fetch_one(db).await.unwrap();
    assert_eq!(oldest, newest - 299, "the newest 300 are the ones kept");
    assert_eq!(predatarr::db::indexers::arr_requests_trim(db, 300, now - 7 * DAY).await.unwrap(), 0);
}
