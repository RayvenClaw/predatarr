//! Which Sonarr upgrades a cycle picks first (SPEC §5.2): the last episodes of a series that
//! mostly meets its target go ahead of series that are far from it.

use crate::common;

use common::arr;
use predatarr::db::library as lib;
use predatarr::hunt::cycle::{self, Spec};
use predatarr::settings::InstanceSettings;
use serde_json::json;

/// A Sonarr instance whose library is seeded straight into the database: per series, how many
/// episodes already meet the target and how many lack the wanted audio. Item ids follow the
/// order given, so without the progress ranking the first series' episodes would go first.
async fn library(series: &[(i64, i64, i64)]) -> (common::TestApp, i64) {
    let app = common::app(&[]).await;
    // Nothing listens there: the test plans a cycle, it never syncs or dispatches.
    let id = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
    let mut item = 0;
    for &(series_id, ok, violating) in series {
        for n in 0..ok + violating {
            item += 1;
            let status = if n < ok { "ok" } else { "violation" };
            let kinds = if n < ok { 0 } else { 4 };
            sqlx::query(
                "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                                   monitored, available, synced_at)
                 VALUES (?, ?, 'episode', ?, ?, 1, ?, 'Show', 'show', 1, 1, 1)",
            )
            .bind(item)
            .bind(id)
            .bind(item * 10)
            .bind(series_id)
            .bind(n + 1)
            .execute(&app.state.db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, ?, ?, 0, 1)")
                .bind(item)
                .bind(status)
                .bind(kinds)
                .execute(&app.state.db)
                .await
                .unwrap();
        }
    }
    (app, id)
}

/// The item ids of the cycle's single-episode search, in pick order.
async fn picks(app: &common::TestApp, id: i64, patch: serde_json::Value) -> Vec<i64> {
    let settings = InstanceSettings::default()
        .patched(&json!({ "batch_missing": 0, "batch_upgrade": 3, "season_pack_threshold": 1.0 }))
        .unwrap()
        .patched(&patch)
        .unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    let plan = cycle::plan(app.state.hunt.deps(), &inst, &settings, predatarr::now()).await.unwrap();
    let searches: Vec<_> = plan.iter().filter(|p| matches!(p.spec, Spec::EpisodeSearch(_))).collect();
    assert_eq!(searches.len(), 1, "{plan:?}");
    assert!(!plan.iter().any(|p| matches!(p.spec, Spec::SeasonSearch { .. })), "{plan:?}");
    searches[0].items.clone()
}

#[tokio::test]
async fn the_last_episodes_of_a_mostly_done_series_are_searched_first() {
    // Series 1: 1 of 5 German (20 %), items 1–5. Series 2: 5 of 10 (50 %), items 6–15.
    // Series 3: 8 of 10 (80 %), items 16–25, of which 24 and 25 are still English.
    let (app, id) = library(&[(1, 1, 4), (2, 5, 5), (3, 8, 2)]).await;

    assert_eq!(picks(&app, id, json!({})).await, [24, 25, 11], "80 % series first, then the 50 % one");
    // Switched off, the plain order (least recently searched, then item id) decides.
    assert_eq!(picks(&app, id, json!({ "series_stragglers_first": false })).await, [2, 3, 4]);
}

#[tokio::test]
async fn progress_does_not_count_missing_episodes() {
    let (app, id) = library(&[(1, 1, 4), (2, 3, 1)]).await;
    // Series 1 has many missing episodes besides: they say nothing about its language, so it
    // stays at 20 % and series 2 (75 %) still goes first.
    for n in 0..20 {
        let item = 100 + n;
        sqlx::query(
            "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                               monitored, available, synced_at)
             VALUES (?, ?, 'episode', ?, 1, 2, ?, 'Show', 'show', 1, 1, 1)",
        )
        .bind(item)
        .bind(id)
        .bind(item * 10)
        .bind(n + 1)
        .execute(&app.state.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, 'missing', 1, 0, 1)",
        )
        .bind(item)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    assert_eq!(picks(&app, id, json!({})).await, [9, 2, 3]);
}

/// `n` past searches on every violating episode of a series, `fixed` of them a hunt's fix.
async fn past(app: &common::TestApp, id: i64, series: i64, searches: i64, fixed: i64) {
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, searches)
         SELECT i.id, i.instance_id, 4, 1, ?3 FROM item i JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ?1 AND i.series_arr_id = ?2 AND f.status = 'violation'",
    )
    .bind(id)
    .bind(series)
    .bind(searches)
    .execute(&app.state.db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, closed_at, fixed_by, searches)
         SELECT i.id, i.instance_id, 4, 1, ?4, 'hunt', 1 FROM item i JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ?1 AND i.series_arr_id = ?2 AND f.status = 'ok' LIMIT ?3",
    )
    .bind(id)
    .bind(series)
    .bind(fixed)
    .bind(predatarr::now())
    .execute(&app.state.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn upgrades_go_by_how_often_past_searches_fixed_their_series() {
    // Series 1 (80 % done, items 1–50): 10 left, searched 30 times each, never a fix. Series 2
    // (40 %, items 51–100): 30 left, searched once each, 20 fixed.
    let (app, id) = library(&[(1, 40, 10), (2, 20, 30)]).await;
    let batch = json!({ "batch_upgrade": 5, "daily_upgrade_cap": 1000 });
    assert_eq!(picks(&app, id, batch.clone()).await, [41, 42, 43, 44, 45], "nothing on record: the mostly done one");

    past(&app, id, 1, 30, 0).await;
    past(&app, id, 2, 1, 20).await;
    let got = picks(&app, id, batch.clone()).await;
    assert_eq!(got.len(), 5);
    assert_eq!(got.iter().filter(|&&i| i > 50).count(), 4, "the likely series first: {got:?}");
    assert!(got.contains(&41), "and one place for a long shot: {got:?}");

    let with = |k: &str, v: serde_json::Value| {
        let mut p = batch.clone();
        p[k] = v;
        p
    };
    assert!(picks(&app, id, with("long_shot_share", json!(0))).await.iter().all(|&i| i > 50));
    assert_eq!(picks(&app, id, with("hunt_by_chance", json!(false))).await, [41, 42, 43, 44, 45]);

    // The day's share is spent: 24 long shots went out and little else.
    sqlx::query(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at, outcome_json, long_shots)
         VALUES (?, 'EpisodeSearch', 'auto', '[]', 30, 'completed', ?, '{}', 24)",
    )
    .bind(id)
    .bind(predatarr::now() - 60)
    .execute(&app.state.db)
    .await
    .unwrap();
    assert!(picks(&app, id, batch).await.iter().all(|&i| i > 50));
}

#[tokio::test]
async fn an_items_details_tell_its_chance() {
    let (app, id) = library(&[(1, 40, 10), (2, 20, 30)]).await;
    past(&app, id, 1, 30, 0).await;
    past(&app, id, 2, 1, 20).await;
    app.add_user("admin", common::PASSWORD).await;
    let cookie = app.login().await;
    let chance = async |item: i64| {
        app.send(common::get(&format!("/api/v1/items/{item}")).cookie(&cookie)).await.body["hunt"]["chance"].clone()
    };
    let (far, likely) = (chance(41).await, chance(71).await);
    assert_eq!((&far["long_shot"], &likely["long_shot"]), (&json!(true), &json!(false)), "{far} {likely}");
    assert!(likely["per_search"].as_f64().unwrap() > far["per_search"].as_f64().unwrap());
    assert_eq!(chance(1).await, json!(null), "nothing to fix");
}

/// A missing episode of a series of its own, with its air date.
async fn missing(app: &common::TestApp, instance: i64, item: i64, air_date: i64, available: bool) {
    sqlx::query(
        "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                           monitored, available, air_date, synced_at)
         VALUES (?1, ?2, 'episode', ?1, ?1, 1, 1, 'Show', 'show', 1, ?4, ?3, 1)",
    )
    .bind(item)
    .bind(instance)
    .bind(air_date)
    .bind(available)
    .execute(&app.state.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, ?, ?, 0, 1)")
        .bind(item)
        .bind(if available { "missing" } else { "excluded" })
        .bind(i64::from(available))
        .execute(&app.state.db)
        .await
        .unwrap();
}

#[tokio::test]
async fn episodes_just_out_go_first_in_half_of_the_batch() {
    let (app, id) = library(&[]).await;
    let now = predatarr::now();
    for item in 1..=4 {
        missing(&app, id, item, now - 400 * 86_400, true).await;
    }
    for item in 11..=14 {
        missing(&app, id, item, now - 7 * 3600, true).await;
    }
    // Aired an hour ago: held back.
    missing(&app, id, 20, now - 3600, true).await;
    let batch = |n: i64| json!({ "batch_missing": n, "batch_upgrade": 0 });
    assert_eq!(picks(&app, id, batch(4)).await, [11, 12, 1, 2]);
    assert_eq!(picks(&app, id, batch(1)).await, [11]);
    assert_eq!(picks(&app, id, batch(20)).await, [11, 12, 13, 14, 1, 2, 3, 4], "the rest of the batch is not wasted");
    // Switched off, the hold ends as well.
    let mut off = batch(20);
    off["release_timing"] = json!(false);
    assert_eq!(picks(&app, id, off).await, [1, 2, 3, 4, 11, 12, 13, 14, 20]);
}

#[tokio::test]
async fn an_episode_that_aired_is_missing_before_the_next_full_sync() {
    let (app, id) = library(&[]).await;
    let now = predatarr::now();
    missing(&app, id, 1, now - 60, false).await;
    missing(&app, id, 2, now + 3600, false).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    let deps = app.state.hunt.deps();
    let client = predatarr::hunt::sync::client_for(deps, &inst).unwrap();
    let settings = InstanceSettings::default();
    let came_out = || predatarr::hunt::release::came_out(deps, &inst, &client, &settings, now);
    assert!(came_out().await.unwrap());
    let status: Vec<(i64, String)> =
        sqlx::query_as("SELECT item_id, status FROM finding ORDER BY item_id").fetch_all(&app.state.db).await.unwrap();
    assert_eq!(status, [(1, "missing".into()), (2, "excluded".into())]);
    assert!(!came_out().await.unwrap(), "once");
}
