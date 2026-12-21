//! `POST /api/v1/instances/{id}/reset-exhausted`: every exhausted item of one instance, however
//! large the library, gets another chance at once.

use crate::common;

use axum::http::StatusCode;
use common::arr;
use serde_json::json;
use sqlx::SqlitePool;

/// `n` items of `instance` with ids from `first`, each in hunt state `state` after 3 attempts.
async fn seed(db: &SqlitePool, instance: i64, first: i64, n: i64, state: &str) {
    sqlx::query(
        "WITH RECURSIVE k(x) AS (SELECT 0 UNION ALL SELECT x + 1 FROM k WHERE x + 1 < ?2)
         INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         SELECT ?1 + x, ?3, 'movie', ?1 + x, 'T' || x, 't' || x, 1, 1, 1 FROM k",
    )
    .bind(first)
    .bind(n)
    .bind(instance)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, attempts, exhausted_at, cooldown_until, updated_at)
         SELECT id, ?, 3, CASE WHEN ? = 'exhausted' THEN 100 END, 200, 1 FROM item WHERE id >= ? AND id < ?",
    )
    .bind(state)
    .bind(state)
    .bind(first)
    .bind(first + n)
    .execute(db)
    .await
    .unwrap();
}

async fn states(db: &SqlitePool, first: i64, n: i64) -> Vec<(String, i64, Option<i64>, Option<i64>)> {
    sqlx::query_as(
        "SELECT state, attempts, exhausted_at, cooldown_until FROM item_hunt
         WHERE item_id >= ? AND item_id < ? GROUP BY state, attempts, exhausted_at, cooldown_until",
    )
    .bind(first)
    .bind(first + n)
    .fetch_all(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn resets_every_exhausted_item_of_one_instance_only() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    // No worker runs: the instances point nowhere and nothing starts them.
    let a = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let b = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
    // More than two batches, so the loop goes past its first short batch only at the end.
    seed(db, a, 1, 2_345, "exhausted").await;
    seed(db, a, 10_000, 5, "cooldown").await;
    seed(db, b, 20_000, 5, "exhausted").await;
    let cookie = app.login().await;
    let mut events = app.state.hunt.events.subscribe();

    let r = app.send(common::post(&format!("/api/v1/instances/{a}/reset-exhausted"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.body.clone()), (StatusCode::OK, json!({ "affected": 2_345 })), "{}", r.raw);
    let now = predatarr::now();
    assert_eq!(states(db, 1, 2_345).await, [("idle".into(), 0, None, None)]);
    let touched: i64 =
        sqlx::query_scalar("SELECT MIN(updated_at) FROM item_hunt WHERE item_id < 10000").fetch_one(db).await.unwrap();
    assert!(touched >= now - 60, "updated_at {touched}");
    // Cooling down is not exhausted, and the other instance's items are its own.
    assert_eq!(states(db, 10_000, 5).await, [("cooldown".into(), 3, None, Some(200))]);
    assert_eq!(states(db, 20_000, 5).await, [("exhausted".into(), 3, Some(100), Some(200))]);
    // Every open GUI refetches the instance's statuses and counts.
    assert!(matches!(
        events.try_recv(),
        Ok(predatarr::hunt::Event::ItemsUpdated { instance_id }) if instance_id == a
    ));
    let (action, target, detail): (String, String, String) =
        sqlx::query_as("SELECT action, target, detail_json FROM audit ORDER BY id DESC LIMIT 1")
            .fetch_one(db)
            .await
            .unwrap();
    assert_eq!((action.as_str(), target), ("instance_exhausted_reset", format!("instance:{a}")));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&detail).unwrap(), json!({ "affected": 2_345 }));

    // Again: nothing left to reset, and nothing to tell.
    let again =
        app.send(common::post(&format!("/api/v1/instances/{a}/reset-exhausted"), json!({})).cookie(&cookie)).await;
    assert_eq!((again.status, again.body), (StatusCode::OK, json!({ "affected": 0 })));
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn needs_a_login_and_a_known_instance() {
    let app = common::app_with_user(&[]).await;
    let a = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    seed(&app.state.db, a, 1, 3, "exhausted").await;
    let anon = app.send(common::post(&format!("/api/v1/instances/{a}/reset-exhausted"), json!({}))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    assert_eq!(states(&app.state.db, 1, 3).await, [("exhausted".into(), 3, Some(100), Some(200))]);
    let cookie = app.login().await;
    let missing = app.send(common::post("/api/v1/instances/999/reset-exhausted", json!({})).cookie(&cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let bad = app.send(common::post("/api/v1/instances/0/reset-exhausted", json!({})).cookie(&cookie)).await;
    assert_ne!(bad.status, StatusCode::OK);
}
