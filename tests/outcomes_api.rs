//! `GET /api/v1/stats/outcomes`: outcomes opened and closed by evaluation, and the
//! report built from them (SPEC §7.10).

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::history::DAY_SECS;
use predatarr::db::library as lib;
use predatarr::db::outcomes;
use serde_json::json;
use wiremock::MockServer;

async fn synced(app: &TestApp, kind: &str) -> (i64, MockServer) {
    let server = if kind == "radarr" { arr::radarr().await } else { arr::sonarr(false).await };
    let id = arr::add_instance(&app.state, kind, &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    (id, server)
}

async fn open_ids(app: &TestApp) -> Vec<i64> {
    sqlx::query_scalar("SELECT item_id FROM item_outcome WHERE closed_at IS NULL ORDER BY item_id")
        .fetch_all(&app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn needs_a_session_and_validates_its_parameters() {
    let app = app_with_user(&[]).await;
    assert_eq!(app.send(get("/api/v1/stats/outcomes")).await.status, StatusCode::UNAUTHORIZED);
    let cookie = app.login().await;
    for bad in ["days=0", "days=366", "days=x", "instance=999", "instance=0", "bogus=1"] {
        let r = app.send(get(&format!("/api/v1/stats/outcomes?{bad}")).cookie(&cookie)).await;
        assert!(
            r.status == StatusCode::BAD_REQUEST || r.status == StatusCode::NOT_FOUND,
            "{bad}: {} {}",
            r.status,
            r.raw
        );
    }
    let empty = app.send(get("/api/v1/stats/outcomes?days=365").cookie(&cookie)).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.body["summary"]["fixed"], 0);
    assert_eq!(empty.body["recorded_since"], json!(null));
    assert_eq!(empty.body["time_to_fix"]["median_secs"], json!(null));
    assert_eq!(empty.body["indexers"], json!([]));
}

#[tokio::test]
async fn evaluation_opens_one_outcome_per_violation_and_closes_it_when_ok() {
    let app = app_with_user(&[]).await;
    let (id, _server) = synced(&app, "radarr").await;
    let violating: Vec<i64> =
        sqlx::query_scalar("SELECT item_id FROM finding WHERE status IN ('violation', 'missing') ORDER BY item_id")
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert!(violating.len() >= 3, "the fixture library has violations: {violating:?}");
    assert_eq!(open_ids(&app).await, violating, "one open outcome per violating item");

    // Evaluating again changes nothing.
    app.state.hunt.evaluate(id).await.unwrap();
    app.state.hunt.evaluate(id).await.unwrap();
    assert_eq!(open_ids(&app).await, violating);

    // A finding turning ok closes its outcome; unknown, ignored and excluded leave it open.
    let (fixed, unknown) = (violating[0], violating[1]);
    sqlx::query("UPDATE finding SET status = 'ok' WHERE item_id = ?").bind(fixed).execute(&app.state.db).await.unwrap();
    sqlx::query("UPDATE finding SET status = 'unknown' WHERE item_id = ?")
        .bind(unknown)
        .execute(&app.state.db)
        .await
        .unwrap();
    // Relative to when the outcome was opened, not to the clock: a second can pass in between.
    let opened: i64 = sqlx::query_scalar("SELECT opened_at FROM item_outcome WHERE item_id = ?")
        .bind(fixed)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let mut tx = app.state.db.begin().await.unwrap();
    outcomes::sync_outcomes(&mut tx, id, None, opened + 60, outcomes::Cause::Library).await.unwrap();
    tx.commit().await.unwrap();
    let open = open_ids(&app).await;
    assert!(!open.contains(&fixed) && open.contains(&unknown));
    let closed: i64 = sqlx::query_scalar("SELECT closed_at - opened_at FROM item_outcome WHERE item_id = ?")
        .bind(fixed)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(closed, 60, "time to fix runs from the first sighting to the first ok evaluation");

    // Regressing opens a new stretch for the same item.
    sqlx::query("UPDATE finding SET status = 'violation' WHERE item_id = ?")
        .bind(fixed)
        .execute(&app.state.db)
        .await
        .unwrap();
    let mut tx = app.state.db.begin().await.unwrap();
    outcomes::sync_outcomes(&mut tx, id, None, predatarr::now() + 120, outcomes::Cause::Library).await.unwrap();
    tx.commit().await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_outcome WHERE item_id = ?")
        .bind(fixed)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(rows, 2);
    assert!(open_ids(&app).await.contains(&fixed));
}

#[tokio::test]
async fn labels_only_credit_recent_unlabelled_fixes() {
    let app = app_with_user(&[]).await;
    let (id, _server) = synced(&app, "radarr").await;
    let ids = open_ids(&app).await;
    let now = predatarr::now();
    for (item, closed) in [(ids[0], now - 10), (ids[1], now - 7200), (ids[2], now - 10)] {
        sqlx::query("UPDATE item_outcome SET closed_at = ? WHERE item_id = ?")
            .bind(closed)
            .bind(item)
            .execute(&app.state.db)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE item_outcome SET fixed_by = 'queue' WHERE item_id = ?")
        .bind(ids[2])
        .execute(&app.state.db)
        .await
        .unwrap();
    outcomes::label_fix(&app.state.db, &[ids[0], ids[1], ids[2]], "hunt", now).await.unwrap();
    let by: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT item_id, fixed_by FROM item_outcome WHERE closed_at IS NOT NULL ORDER BY item_id")
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(
        by,
        [(ids[0], Some("hunt".into())), (ids[1], None), (ids[2], Some("queue".into()))],
        "an old fix and an already credited one keep their label"
    );
    let _ = id;
}

#[tokio::test]
async fn a_rule_change_that_clears_a_finding_is_not_a_fix() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, _server) = synced(&app, "radarr").await;
    let ids = open_ids(&app).await;
    let (cleared, fixed) = (ids[0], ids[1]);
    let opened: i64 = sqlx::query_scalar("SELECT opened_at FROM item_outcome WHERE item_id = ?")
        .bind(cleared)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    // A target edit makes one finding ok: the rule went away, the file did not change.
    sqlx::query("UPDATE finding SET status = 'ok' WHERE item_id = ?")
        .bind(cleared)
        .execute(&app.state.db)
        .await
        .unwrap();
    let mut tx = app.state.db.begin().await.unwrap();
    outcomes::sync_outcomes(&mut tx, id, None, opened + 60, outcomes::Cause::Policy).await.unwrap();
    tx.commit().await.unwrap();
    // A later sync finds the other one fixed.
    sqlx::query("UPDATE finding SET status = 'ok' WHERE item_id = ?").bind(fixed).execute(&app.state.db).await.unwrap();
    let mut tx = app.state.db.begin().await.unwrap();
    outcomes::sync_outcomes(&mut tx, id, None, opened + 120, outcomes::Cause::Library).await.unwrap();
    tx.commit().await.unwrap();
    let by: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT item_id, fixed_by FROM item_outcome WHERE closed_at IS NOT NULL ORDER BY item_id")
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(by, [(cleared, Some("policy".into())), (fixed, None)]);

    // An import right after does not turn the cleared one into predatarr's fix.
    outcomes::label_fix(&app.state.db, &[cleared], "hunt", opened + 120).await.unwrap();
    let r = app.send(get(&format!("/api/v1/stats/outcomes?days=30&instance={id}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let s = &r.body["summary"];
    assert_eq!(
        (s["fixed"].clone(), s["reassessed"].clone(), s["fixed_by_hunt"].clone()),
        (json!(1), json!(1), json!(0))
    );
    assert_eq!(r.body["time_to_fix"]["count"], 1, "only the real fix has a time to fix");
    assert_eq!(r.body["time_to_fix"]["median_secs"], 120);
    let target = &r.body["targets"][0];
    assert_eq!(target["fixed"], 1, "{target}");
}

#[tokio::test]
async fn the_report_adds_up() {
    let app = app_with_user(&[]).await;
    let (id, _server) = synced(&app, "radarr").await;
    let (other, _other_server) = synced(&app, "sonarr").await;
    let cookie = app.login().await;
    let db = &app.state.db;
    let now = predatarr::now();
    let ids = open_ids(&app).await;
    let mine: Vec<i64> = sqlx::query_scalar("SELECT item_id FROM item_outcome WHERE instance_id = ? ORDER BY item_id")
        .bind(id)
        .fetch_all(db)
        .await
        .unwrap();
    assert!(mine.len() >= 4 && ids.len() > mine.len());
    let day = DAY_SECS;

    // Known outcomes for the first instance: three fixed (1, 3 and 9 days), the rest open.
    sqlx::query("UPDATE item_outcome SET searches = 0, opened_at = ? WHERE instance_id = ?")
        .bind(now - 10 * day)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    let set = |item: i64, kinds: i64, closed: Option<i64>, by: Option<&'static str>, searches: i64| {
        sqlx::query("UPDATE item_outcome SET kinds = ?, closed_at = ?, fixed_by = ?, searches = ? WHERE item_id = ?")
            .bind(kinds)
            .bind(closed)
            .bind(by)
            .bind(searches)
            .bind(item)
    };
    set(mine[0], 4, Some(now - 9 * day), Some("hunt"), 2).execute(db).await.unwrap();
    set(mine[1], 6, Some(now - 7 * day), Some("queue"), 0).execute(db).await.unwrap();
    set(mine[2], 8, Some(now - day), None, 0).execute(db).await.unwrap();
    set(mine[3], 1, None, None, 5).execute(db).await.unwrap();
    sqlx::query("INSERT INTO item_hunt (item_id, state) VALUES (?, 'exhausted')")
        .bind(mine[3])
        .execute(db)
        .await
        .unwrap();
    let open_mine = mine.len() as i64 - 3;

    // Hunts: 4 + 2 search units; a refused dispatch and a rescan spend none.
    for (command, state, units) in [
        ("MoviesSearch", "completed", 4),
        ("MoviesSearch", "dispatched", 2),
        ("MoviesSearch", "dispatch_failed", 3),
        ("RescanMovie", "completed", 0),
    ] {
        sqlx::query(
            "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at)
             VALUES (?, ?, 'auto', '[]', ?, ?, ?)",
        )
        .bind(id)
        .bind(command)
        .bind(units)
        .bind(state)
        .bind(now - 3600)
        .execute(db)
        .await
        .unwrap();
    }
    // Grabs: NZBdemo fixed twice and failed once, Drone still pending.
    for (n, (indexer, result)) in
        [("NZBdemo", Some("fixed")), ("NZBdemo", Some("fixed")), ("NZBdemo", Some("failed")), ("Drone", None)]
            .into_iter()
            .enumerate()
    {
        sqlx::query(
            "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(mine[n])
        .bind(indexer)
        .bind(now - 3600)
        .bind(result)
        .bind(result.map(|_| now - 1800))
        .execute(db)
        .await
        .unwrap();
    }

    let r = app.send(get(&format!("/api/v1/stats/outcomes?days=30&instance={id}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let s = &r.body["summary"];
    assert_eq!(s["opened"], mine.len());
    assert_eq!(
        (s["fixed"].clone(), s["fixed_by_hunt"].clone(), s["fixed_by_queue"].clone(), s["fixed_elsewhere"].clone()),
        (json!(3), json!(1), json!(1), json!(1))
    );
    assert_eq!(s["fixed_by_subtitle"], 0);
    assert_eq!(s["open_now"], open_mine);
    assert_eq!(s["searches"], 6);
    assert_eq!(s["searches_per_hunt_fix"], json!(6.0));

    let t = &r.body["time_to_fix"];
    assert_eq!(t["count"], 3);
    assert_eq!((t["median_secs"].clone(), t["p90_secs"].clone()), (json!(3 * day), json!(9 * day)));
    assert_eq!(
        t["by_kind"],
        json!([
            { "kind": "audio", "count": 2, "median_secs": day },
            { "kind": "subtitle", "count": 1, "median_secs": 9 * day },
            { "kind": "quality", "count": 1, "median_secs": 3 * day },
        ])
    );

    let ix = r.body["indexers"].as_array().unwrap();
    assert_eq!(ix.len(), 2);
    assert_eq!(
        (ix[0]["indexer"].clone(), ix[0]["grabs"].clone(), ix[0]["fixed"].clone()),
        (json!("NZBdemo"), json!(3), json!(2))
    );
    assert_eq!(ix[0]["failed"], 1);
    assert!((ix[0]["fix_rate"].as_f64().unwrap() - 2.0 / 3.0).abs() < 1e-9);
    assert_eq!(
        (ix[1]["indexer"].clone(), ix[1]["pending"].clone(), ix[1]["fix_rate"].clone()),
        (json!("Drone"), json!(1), json!(null))
    );

    let targets = r.body["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0]["name"], "German household");
    assert_eq!(
        (targets[0]["open"].clone(), targets[0]["fixed"].clone(), targets[0]["searches"].clone()),
        (json!(open_mine), json!(3), json!(7))
    );
    assert_eq!((targets[0]["unresolved_searches"].clone(), targets[0]["exhausted"].clone()), (json!(5), json!(1)));

    // Everything together also holds the second instance's open findings; its filter shows only its own.
    let all = app.send(get("/api/v1/stats/outcomes?days=30").cookie(&cookie)).await.body;
    assert_eq!(all["summary"]["open_now"], ids.len() as i64 - 3);
    let theirs = app.send(get(&format!("/api/v1/stats/outcomes?instance={other}")).cookie(&cookie)).await.body;
    assert_eq!(theirs["summary"]["fixed"], 0);
    assert_eq!(theirs["indexers"], json!([]));
    assert_eq!(theirs["summary"]["searches_per_hunt_fix"], json!(null));

    // A short range leaves the old fixes out; recording began ten days ago.
    let short = app.send(get(&format!("/api/v1/stats/outcomes?days=3&instance={id}")).cookie(&cookie)).await.body;
    assert_eq!(short["summary"]["fixed"], 1);
    assert_eq!(short["summary"]["opened"], 0);
    assert_eq!(short["recorded_since"], now - 10 * day);
}
