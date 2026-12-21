//! Hunt policy per target (SPEC §5.7): one instance hunts quality for one target and not for
//! another, and sends subtitles to another way, while the instance's settings stay the default.

use crate::common;

use common::arr;
use predatarr::db::library as lib;
use predatarr::hunt::cycle::{self, Spec};
use predatarr::settings::InstanceSettings;
use serde_json::json;

const QUALITY: i64 = 2;
const SUBTITLE: i64 = 8;

async fn target(app: &common::TestApp, name: &str, hunt: Option<serde_json::Value>) -> i64 {
    let mut def = json!({ "name": name, "accept": [{ "audio": { "any_of": ["deu"] } }] });
    if let Some(h) = hunt {
        def["hunt"] = h;
    }
    lib::insert_target(&app.state.db, name, &def.to_string(), 1).await.unwrap().unwrap()
}

async fn movie(app: &common::TestApp, instance: i64, id: i64, target: i64, kinds: i64) {
    sqlx::query(
        "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (?, ?, 'movie', ?, 'Film', 'film', 1, 1, 1)",
    )
    .bind(id)
    .bind(instance)
    .bind(id * 10)
    .execute(&app.state.db)
    .await
    .unwrap();
    let status = if kinds == 0 { "missing" } else { "violation" };
    sqlx::query(
        "INSERT INTO finding (item_id, target_id, status, kinds, inferred, evaluated_at) VALUES (?, ?, ?, ?, 0, 1)",
    )
    .bind(id)
    .bind(target)
    .bind(status)
    .bind(if kinds == 0 { 1 } else { kinds })
    .execute(&app.state.db)
    .await
    .unwrap();
}

/// The items the cycle searches for, sorted.
async fn searched(app: &common::TestApp, instance: i64, patch: serde_json::Value) -> Vec<i64> {
    let settings = InstanceSettings::default()
        .patched(&json!({ "batch_missing": 10, "batch_upgrade": 10 }))
        .unwrap()
        .patched(&patch)
        .unwrap();
    let inst = lib::get_instance(&app.state.db, instance).await.unwrap().unwrap();
    let plan = cycle::plan(app.state.hunt.deps(), &inst, &settings, predatarr::now()).await.unwrap();
    let mut items: Vec<i64> =
        plan.iter().filter(|p| matches!(p.spec, Spec::MoviesSearch(_))).flat_map(|p| p.items.clone()).collect();
    items.sort_unstable();
    items
}

#[tokio::test]
async fn a_target_overrides_what_the_instance_hunts() {
    let app = common::app(&[]).await;
    // Nothing listens there: the test plans a cycle, it never syncs or dispatches.
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let plain = target(&app, "Plain", None).await;
    let anime = target(&app, "Anime", Some(json!({ "hunt_quality": false, "hunt_missing": false }))).await;
    let movies = target(&app, "Movies", Some(json!({ "subtitle_fix": "search" }))).await;
    movie(&app, instance, 1, plain, QUALITY).await;
    movie(&app, instance, 2, anime, QUALITY).await;
    movie(&app, instance, 3, movies, SUBTITLE).await;
    movie(&app, instance, 4, plain, SUBTITLE).await;
    movie(&app, instance, 5, anime, 0).await; // missing
    movie(&app, instance, 6, plain, 0).await; // missing

    // The instance reports subtitles and hunts the rest: the anime target hunts neither quality
    // nor missing files, the movies target hunts subtitles.
    assert_eq!(searched(&app, instance, json!({})).await, [1, 3, 6]);
    // The instance's own values are the default for a target that sets nothing.
    assert_eq!(searched(&app, instance, json!({ "hunt_quality": false })).await, [3, 6]);
    assert_eq!(searched(&app, instance, json!({ "subtitle_fix": "search" })).await, [1, 3, 4, 6]);
}

#[tokio::test]
async fn bazarr_for_one_target_needs_a_connection_and_leaves_the_others_alone() {
    let app = common::app(&[]).await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    let subs = target(&app, "Subtitles", Some(json!({ "subtitle_fix": "bazarr" }))).await;
    let plain = target(&app, "Plain", None).await;
    movie(&app, instance, 1, subs, SUBTITLE).await;
    movie(&app, instance, 2, plain, SUBTITLE).await;
    // No Bazarr connection: the target's subtitles go the instance's way, as when the connection
    // of an instance that uses Bazarr is removed.
    assert!(searched(&app, instance, json!({})).await.is_empty());
    assert_eq!(searched(&app, instance, json!({ "subtitle_fix": "search" })).await, [1, 2]);
}
