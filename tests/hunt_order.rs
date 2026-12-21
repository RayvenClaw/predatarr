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
