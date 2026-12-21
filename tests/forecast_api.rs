//! `GET /api/v1/stats/forecast`: what waits, what is held, and the estimate built from what the
//! database holds (SPEC §7.12). The arithmetic is tested in `src/hunt/forecast.rs`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::library as lib;
use predatarr::settings::InstanceSettings;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use wiremock::MockServer;

const DAY: i64 = 86_400;

/// A synced Radarr whose settings come straight from the database, so no hunt worker runs.
async fn synced(app: &TestApp, settings: InstanceSettings) -> (i64, MockServer) {
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    set_settings(&app.state.db, id, &settings).await;
    (id, server)
}

async fn set_settings(db: &SqlitePool, id: i64, s: &InstanceSettings) {
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(s).unwrap())
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

/// The fixture's open findings, made plain audio findings the cycle would search.
async fn open_items(db: &SqlitePool) -> Vec<i64> {
    sqlx::query("UPDATE finding SET kinds = 4, status = 'violation', blocked_reason = NULL WHERE status IN ('violation', 'missing')")
        .execute(db)
        .await
        .unwrap();
    sqlx::query_scalar("SELECT item_id FROM finding WHERE status = 'violation' ORDER BY item_id")
        .fetch_all(db)
        .await
        .unwrap()
}

/// A finished search of `items` for `units` units, `ago` seconds back.
async fn hunt(db: &SqlitePool, id: i64, items: &[i64], units: i64, ago: i64) -> i64 {
    let now = predatarr::now();
    sqlx::query_scalar(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at, upgrade_items)
         VALUES (?, 'MoviesSearch', 'auto', ?, ?, 'finished', ?, ?) RETURNING id",
    )
    .bind(id)
    .bind(serde_json::to_string(items).unwrap())
    .bind(units)
    .bind(now - ago)
    .bind(items.len() as i64)
    .fetch_one(db)
    .await
    .unwrap()
}

async fn forecast(app: &TestApp, cookie: &str, id: i64) -> Value {
    let r = app.send(get(&format!("/api/v1/stats/forecast?instance={id}")).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

#[tokio::test]
async fn needs_a_session_and_validates_its_parameters() {
    let app = app_with_user(&[]).await;
    assert_eq!(app.send(get("/api/v1/stats/forecast")).await.status, StatusCode::UNAUTHORIZED);
    let cookie = app.login().await;
    for bad in ["instance=999", "instance=0", "instance=x", "bogus=1", "days=30"] {
        let r = app.send(get(&format!("/api/v1/stats/forecast?{bad}")).cookie(&cookie)).await;
        assert!(
            r.status == StatusCode::BAD_REQUEST || r.status == StatusCode::NOT_FOUND,
            "{bad}: {} {}",
            r.status,
            r.raw
        );
    }
    let empty = app.send(get("/api/v1/stats/forecast").cookie(&cookie)).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.body, json!({ "window_days": 30, "instances": [], "targets": [] }));
}

#[tokio::test]
async fn findings_the_cycle_would_skip_are_held_and_stay_out_of_the_estimate() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    let open = open_items(db).await;
    assert!(open.len() >= 3, "the fixture library has violations: {open:?}");

    let before = forecast(&app, &cookie, id).await;
    let row = &before["instances"][0];
    assert_eq!(row["open"], open.len(), "{row}");
    assert_eq!(row["waiting"], open.len());
    assert_eq!(row["never_searched"], open.len());
    assert_eq!(row["estimate"]["trend"], "unknown", "no fixes yet: {row}");
    assert_eq!(row["searches_per_fix"], json!(null));

    let now = predatarr::now();
    sqlx::query("UPDATE finding SET blocked_reason = 'profile' WHERE item_id = ?")
        .bind(open[0])
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO item_hunt (item_id, state, ignored_until, updated_at) VALUES (?, 'idle', ?, ?)")
        .bind(open[1])
        .bind(now + DAY)
        .bind(now)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, cooldown_until, last_searched_at, updated_at)
         VALUES (?, 'cooldown', ?, ?, ?)",
    )
    .bind(open[2])
    .bind(now + DAY)
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .unwrap();

    let after = forecast(&app, &cookie, id).await;
    let row = &after["instances"][0];
    assert_eq!(row["open"], open.len(), "held findings are still open");
    assert_eq!(row["waiting"], open.len() - 2, "a cooling item still waits");
    assert_eq!(row["cooling"], 1);
    assert_eq!(row["never_searched"], open.len() - 3);
    assert_eq!(row["held"]["blocked"], 1);
    assert_eq!(row["held"]["ignored"], 1);
}

/// An item the hunt is searching, or the *arr is downloading, is not waiting for a search.
#[tokio::test]
async fn searches_and_downloads_under_way_are_held_not_waiting() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    let open = open_items(db).await;
    let now = predatarr::now();
    sqlx::query("INSERT INTO item_hunt (item_id, state, last_searched_at, updated_at) VALUES (?, 'grabbed', ?, ?)")
        .bind(open[0])
        .bind(now)
        .bind(now)
        .execute(db)
        .await
        .unwrap();
    let arr_id: i64 =
        sqlx::query_scalar("SELECT arr_id FROM item WHERE id = ?").bind(open[1]).fetch_one(db).await.unwrap();
    predatarr::db::hunts::replace_downloading(db, id, &[("movie", arr_id)], now).await.unwrap();

    let row = &forecast(&app, &cookie, id).await["instances"][0];
    assert_eq!(row["held"]["in_progress"], 2, "{row}");
    assert_eq!(row["waiting"], open.len() - 2, "{row}");

    // A queue read from long ago no longer says it is downloading.
    predatarr::db::hunts::replace_downloading(db, id, &[("movie", arr_id)], now - 2 * 3600).await.unwrap();
    let row = &forecast(&app, &cookie, id).await["instances"][0];
    assert_eq!(row["held"]["in_progress"], 1, "{row}");
}

#[tokio::test]
async fn measures_items_per_search_the_recent_pace_and_fixes() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let settings = InstanceSettings {
        daily_search_cap: 1000,
        hourly_search_cap: 100,
        item_cooldown: 3600,
        ..InstanceSettings::default()
    };
    let (id, _server) = synced(&app, settings).await;
    let db = &app.state.db;
    let open = open_items(db).await;

    // A season-like search: one unit for two items, 20 days ago, past the recent days.
    hunt(db, id, &open[..2], 1, 20 * DAY).await;
    // One unit for one item, 2 days ago.
    hunt(db, id, &open[..1], 1, 2 * DAY).await;
    // A failed dispatch spent nothing.
    let failed = hunt(db, id, &open, 50, DAY).await;
    sqlx::query("UPDATE hunt SET state = 'dispatch_failed' WHERE id = ?").bind(failed).execute(db).await.unwrap();
    // Outside the 30 days.
    hunt(db, id, &open[..1], 40, 31 * DAY).await;

    // Five fixes a hunt made in the window, on rows of their own.
    let now = predatarr::now();
    for _ in 0..5 {
        sqlx::query(
            "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, closed_at, fixed_by)
             VALUES (?, ?, 4, ?, ?, 'hunt')",
        )
        .bind(open[0])
        .bind(id)
        .bind(now - 40 * DAY)
        .bind(now - DAY)
        .execute(db)
        .await
        .unwrap();
    }

    let body = forecast(&app, &cookie, id).await;
    let row = &body["instances"][0];
    assert_eq!(row["items_per_search"], 1.5, "{row}");
    assert_eq!(row["peak_per_day"], 1, "the failed and the old search don't count: {row}");
    assert_eq!(row["searches_per_fix"], 1.0, "3 items, 5 fixes, at least one: {row}");
    assert!((row["recent_per_day"].as_f64().unwrap() - 1.0 / 7.0).abs() < 1e-9, "{row}");
    assert_ne!(row["estimate"]["trend"], "unknown", "{row}");
    assert!(row["estimate"]["clear_days"].as_f64().is_some(), "{row}");
    assert_eq!(row["estimate"]["limited_by"], "pace", "one search on the busiest day: {row}");

    let settings: Vec<&str> =
        row["scenarios"].as_array().unwrap().iter().map(|s| s["setting"].as_str().unwrap()).collect();
    assert_eq!(settings, ["daily_search_cap", "hourly_search_cap", "batch", "daily_upgrade_cap", "cycle_interval"]);
    for s in row["scenarios"].as_array().unwrap() {
        assert_eq!(s["estimate"]["round_days"], row["estimate"]["round_days"], "{s}");
    }
}

#[tokio::test]
async fn a_stopped_hunt_has_no_estimate_and_every_instance_gets_its_own() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (a, _one) = synced(&app, InstanceSettings { hunting_enabled: false, ..InstanceSettings::default() }).await;
    let open = open_items(&app.state.db).await;
    let body = forecast(&app, &cookie, a).await;
    let row = &body["instances"][0];
    assert_eq!(row["estimate"]["trend"], "off");
    assert_eq!(row["estimate"]["round_days"], json!(null));
    assert_eq!(row["scenarios"], json!([]));

    // A kind that is not hunted, and a lane with no batch: neither waits.
    sqlx::query("UPDATE finding SET kinds = 1, status = 'missing' WHERE item_id = ?")
        .bind(open[0])
        .execute(&app.state.db)
        .await
        .unwrap();
    let s = InstanceSettings { hunt_missing: false, batch_upgrade: 0, ..InstanceSettings::default() };
    set_settings(&app.state.db, a, &s).await;
    let body = forecast(&app, &cookie, a).await;
    let row = &body["instances"][0];
    assert_eq!(row["waiting"], 0, "{row}");
    assert_eq!(row["estimate"]["trend"], "clear", "{row}");
    assert_eq!(row["held"]["not_hunted"], 1, "{row}");
    assert_eq!(row["held"]["batch_off"], open.len() - 1, "{row}");

    let all = app.send(get("/api/v1/stats/forecast").cookie(&cookie)).await;
    assert_eq!(all.body["instances"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_paused_instance_has_no_estimate() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (a, _one) = synced(&app, InstanceSettings::default()).await;
    // The worker hunts only while enabled and not paused (by a person or a failed login).
    lib::set_paused(&app.state.db, a, Some("user")).await.unwrap();
    let body = forecast(&app, &cookie, a).await;
    let row = &body["instances"][0];
    assert_eq!(row["estimate"]["trend"], "off", "{row}");
    assert_eq!(row["estimate"]["round_days"], json!(null), "{row}");
}

/// Only the 20 busiest targets are listed, but each share is of every target's searches.
#[tokio::test]
async fn shares_are_of_all_searches_when_more_targets_searched_than_are_listed() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    let model = open_items(db).await[0];
    for k in 0..21_i64 {
        // A copy of an open item, judged by a target of its own, searched once.
        let mut tx = db.begin().await.unwrap();
        sqlx::query("CREATE TEMP TABLE IF NOT EXISTS copy AS SELECT * FROM item WHERE 0")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM copy").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO copy SELECT * FROM item WHERE id = ?").bind(model).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE copy SET id = NULL, arr_id = 90000 + ?").bind(k).execute(&mut *tx).await.unwrap();
        let item: i64 =
            sqlx::query_scalar("INSERT INTO item SELECT * FROM copy RETURNING id").fetch_one(&mut *tx).await.unwrap();
        let target: i64 = sqlx::query_scalar(
            "INSERT INTO target (name, definition_json, updated_at)
             SELECT 'Copy ' || ?, definition_json, updated_at FROM target LIMIT 1 RETURNING id",
        )
        .bind(k)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        sqlx::query("CREATE TEMP TABLE IF NOT EXISTS fcopy AS SELECT * FROM finding WHERE 0")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM fcopy").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO fcopy SELECT * FROM finding WHERE item_id = ?")
            .bind(model)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE fcopy SET item_id = ?, target_id = ?")
            .bind(item)
            .bind(target)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO finding SELECT * FROM fcopy").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        hunt(db, id, &[item], 1, DAY).await;
    }
    let body = forecast(&app, &cookie, id).await;
    let rows = body["targets"].as_array().unwrap();
    assert_eq!(rows.len(), 20, "{body}");
    for row in rows {
        let share = row["share"].as_f64().unwrap();
        assert!((share - 1.0 / 21.0).abs() < 1e-9, "{row}");
    }
}

#[tokio::test]
async fn targets_share_the_searches_and_season_searches_split_evenly() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    let open = open_items(db).await;
    let target: i64 = sqlx::query_scalar("SELECT target_id FROM finding WHERE item_id = ?")
        .bind(open[0])
        .fetch_one(db)
        .await
        .unwrap();
    let other: i64 = sqlx::query_scalar(
        "INSERT INTO target (name, definition_json, updated_at)
         SELECT 'Other', definition_json, updated_at FROM target WHERE id = ? RETURNING id",
    )
    .bind(target)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("UPDATE finding SET target_id = ? WHERE item_id = ?")
        .bind(other)
        .bind(open[1])
        .execute(db)
        .await
        .unwrap();

    // One unit over two items of two targets, and three units for one target alone.
    hunt(db, id, &open[..2], 1, DAY).await;
    hunt(db, id, &open[..1], 3, DAY).await;
    let body = forecast(&app, &cookie, id).await;
    let rows = body["targets"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{body}");
    assert_eq!(rows[0]["target_id"], target);
    assert_eq!(rows[0]["searches"], 3.5);
    assert_eq!(rows[0]["share"], 0.875);
    assert_eq!(rows[1]["name"], "Other");
    assert_eq!(rows[1]["searches"], 0.5);
    assert_eq!(rows[1]["share"], 0.125);
    assert!(rows[0]["open"].as_i64().unwrap() >= 1, "{body}");
    assert_eq!(rows[0]["fixed"], 0);

    // All instances: the same, as only this one searched.
    let none = app.send(get("/api/v1/stats/forecast").cookie(&cookie)).await;
    assert_eq!(none.body["targets"], body["targets"]);
}

#[tokio::test]
async fn an_indexer_without_a_limit_lifts_the_indexer_limit() {
    let app = app_with_user(&[]).await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    assert_eq!(predatarr::db::forecast::indexer_query_limit(db, id).await.unwrap(), None, "none linked");

    let mut ids = Vec::new();
    for (name, limit) in [("a", Some(100_i64)), ("b", Some(300))] {
        let ix: i64 = sqlx::query_scalar(
            "INSERT INTO indexer (name, protocol, base_url, api_key_enc, queries_per_day, created_at, updated_at)
             VALUES (?, 'usenet', 'https://x.test', x'00', ?, 0, 0) RETURNING id",
        )
        .bind(name)
        .bind(limit)
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO indexer_link (instance_id, indexer_id, created_at, updated_at) VALUES (?, ?, 0, 0)")
            .bind(id)
            .bind(ix)
            .execute(db)
            .await
            .unwrap();
        ids.push(ix);
    }
    assert_eq!(predatarr::db::forecast::indexer_query_limit(db, id).await.unwrap(), Some(300), "the most of them");

    sqlx::query("UPDATE indexer SET queries_per_day = NULL WHERE id = ?").bind(ids[0]).execute(db).await.unwrap();
    assert_eq!(predatarr::db::forecast::indexer_query_limit(db, id).await.unwrap(), None);
}

#[tokio::test]
async fn a_target_that_does_not_hunt_a_kind_holds_its_findings() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, InstanceSettings::default()).await;
    let db = &app.state.db;
    let open = open_items(db).await;
    // The instance hunts audio, the target of the open findings does not (SPEC §5.7).
    sqlx::query(
        "UPDATE target SET definition_json = json_set(definition_json, '$.hunt', json('{\"hunt_audio\":false}'))
         WHERE id IN (SELECT target_id FROM finding WHERE item_id = ?)",
    )
    .bind(open[0])
    .execute(db)
    .await
    .unwrap();
    let on_target: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM finding WHERE status = 'violation'
         AND target_id = (SELECT target_id FROM finding WHERE item_id = ?)",
    )
    .bind(open[0])
    .fetch_one(db)
    .await
    .unwrap();
    let body = forecast(&app, &cookie, id).await;
    let row = &body["instances"][0];
    assert_eq!(row["held"]["not_hunted"], on_target, "{row}");
    assert_eq!(row["waiting"], open.len() as i64 - on_target, "{row}");
}
