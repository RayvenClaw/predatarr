//! A title removed from the *arr and added again keeps its ignores, notes, hunt state and outcome
//! history (SPEC §5.1), found by its external id.

use crate::common;

use common::arr;
use predatarr::db::library::{self as lib, ExtIds, ItemRecord};

fn movie(arr_id: i64, tmdb: i64) -> ItemRecord {
    ItemRecord {
        kind: "movie",
        arr_id,
        title: "Heat".into(),
        sort_title: "heat".into(),
        monitored: true,
        available: true,
        ext: ExtIds::new(Some(tmdb), None, Some("tt0113277")),
        ..ItemRecord::default()
    }
}

fn episode(arr_id: i64, series: i64, tvdb: i64, number: i64) -> ItemRecord {
    ItemRecord {
        kind: "episode",
        arr_id,
        series_arr_id: Some(series),
        season: Some(1),
        episode: Some(number),
        title: "Show".into(),
        sort_title: "show".into(),
        monitored: true,
        available: true,
        ext: ExtIds::new(None, Some(tvdb), None),
        ..ItemRecord::default()
    }
}

async fn item_id(db: &sqlx::SqlitePool, instance: i64, kind: &str, arr_id: i64) -> i64 {
    sqlx::query_scalar("SELECT id FROM item WHERE instance_id = ? AND kind = ? AND arr_id = ?")
        .bind(instance)
        .bind(kind)
        .bind(arr_id)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Give the item an ignore with a reason, a note, two attempts, a waiver and a closed outcome.
async fn build_up(db: &sqlx::SqlitePool, instance: i64, item: i64) {
    lib::set_ignored(db, &[item], Some(lib::IGNORE_FOREVER), Some("dubbed badly")).await.unwrap();
    sqlx::query("UPDATE item_hunt SET attempts = 2, note = 'no_subtitle' WHERE item_id = ?")
        .bind(item)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO item_waiver (item_id, kinds, updated_at) VALUES (?, 8, 5)")
        .bind(item)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, closed_at, searches, fixed_by)
         VALUES (?, ?, 4, 100, 200, 3, 'hunt')",
    )
    .bind(item)
    .bind(instance)
    .execute(db)
    .await
    .unwrap();
}

async fn carried(db: &sqlx::SqlitePool, item: i64) -> (Option<String>, i64, Option<String>, i64, i64) {
    let (reason, attempts, note): (Option<String>, i64, Option<String>) =
        sqlx::query_as("SELECT ignore_reason, attempts, note FROM item_hunt WHERE item_id = ?")
            .bind(item)
            .fetch_one(db)
            .await
            .unwrap();
    let waivers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_waiver WHERE item_id = ?")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap();
    let outcomes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_outcome WHERE item_id = ?")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap();
    (reason, attempts, note, waivers, outcomes)
}

#[tokio::test]
async fn a_title_removed_and_added_again_gets_its_state_back() {
    let app = common::app(&[]).await;
    let db = &app.state.db;
    let id = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    lib::replace_items(db, id, &[movie(1, 603), movie_other()], &[], 10).await.unwrap();
    let old = item_id(db, id, "movie", 1).await;
    build_up(db, id, old).await;

    // Removed in one sync, ...
    lib::replace_items(db, id, &[movie_other()], &[], 20).await.unwrap();
    assert_eq!(lib::item_count(db, id).await.unwrap(), 1);
    let ghosts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_ghost").fetch_one(db).await.unwrap();
    assert_eq!(ghosts, 1, "the other movie had nothing worth keeping");
    // ... added again under a new *arr id in a later one.
    lib::replace_items(db, id, &[movie_other(), movie(7, 603)], &[], 30).await.unwrap();
    let back = item_id(db, id, "movie", 7).await;
    assert_eq!(carried(db, back).await, (Some("dubbed badly".into()), 2, Some("no_subtitle".into()), 1, 1));
    let ignored: Option<i64> = sqlx::query_scalar("SELECT ignored_until FROM item_hunt WHERE item_id = ?")
        .bind(back)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(ignored, Some(lib::IGNORE_FOREVER));
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_ghost").fetch_one(db).await.unwrap();
    assert_eq!(left, 0, "a used ghost is gone");
}

fn movie_other() -> ItemRecord {
    let mut m = movie(2, 949);
    m.title = "Other".into();
    m.ext = ExtIds::new(Some(949), None, None);
    m
}

#[tokio::test]
async fn removed_and_added_in_the_same_answer_counts_too() {
    let app = common::app(&[]).await;
    let db = &app.state.db;
    let id = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
    lib::replace_items(db, id, &[movie(1, 603)], &[], 10).await.unwrap();
    let old = item_id(db, id, "movie", 1).await;
    build_up(db, id, old).await;
    lib::replace_items(db, id, &[movie(9, 603)], &[], 20).await.unwrap();
    let back = item_id(db, id, "movie", 9).await;
    assert_eq!(carried(db, back).await, (Some("dubbed badly".into()), 2, Some("no_subtitle".into()), 1, 1));
}

#[tokio::test]
async fn episodes_match_by_series_season_and_episode_and_old_ghosts_expire() {
    let app = common::app(&[]).await;
    let db = &app.state.db;
    let id = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
    lib::replace_items(db, id, &[episode(11, 1, 555, 1), episode(12, 1, 555, 2)], &[], 10).await.unwrap();
    let ep2 = item_id(db, id, "episode", 12).await;
    build_up(db, id, ep2).await;
    // The series is removed and added again as series 4 with new episode ids; episode 1 first.
    lib::replace_items(db, id, &[], &[], 20).await.unwrap();
    lib::replace_items(db, id, &[episode(41, 4, 555, 1), episode(42, 4, 555, 2)], &[], 30).await.unwrap();
    let e1 = item_id(db, id, "episode", 41).await;
    let e2 = item_id(db, id, "episode", 42).await;
    assert_eq!(carried(db, e2).await.1, 2, "episode 2 got its attempts back");
    let none: Option<i64> = sqlx::query_scalar("SELECT attempts FROM item_hunt WHERE item_id = ?")
        .bind(e1)
        .fetch_optional(db)
        .await
        .unwrap();
    assert!(none.is_none(), "episode 1 had nothing to get back");

    // A ghost older than 30 days is forgotten instead of matched.
    build_up_again(db, id, e2).await;
    lib::replace_items(db, id, &[], &[], 40).await.unwrap();
    lib::replace_items(db, id, &[episode(51, 5, 555, 2)], &[], 40 + 31 * 86_400).await.unwrap();
    let e = item_id(db, id, "episode", 51).await;
    let row: Option<i64> = sqlx::query_scalar("SELECT attempts FROM item_hunt WHERE item_id = ?")
        .bind(e)
        .fetch_optional(db)
        .await
        .unwrap();
    assert!(row.is_none());
}

async fn build_up_again(db: &sqlx::SqlitePool, instance: i64, item: i64) {
    sqlx::query("DELETE FROM item_waiver WHERE item_id = ?").bind(item).execute(db).await.unwrap();
    sqlx::query("DELETE FROM item_outcome WHERE item_id = ?").bind(item).execute(db).await.unwrap();
    build_up(db, instance, item).await;
}

#[test]
fn external_ids_are_checked() {
    let ok = ExtIds::new(Some(603), Some(0), Some("tt0113277"));
    assert_eq!((ok.tmdb, ok.tvdb, ok.imdb.as_deref()), (Some(603), None, Some("tt0113277")));
    for bad in ["", "tt", "nm0000", "tt12x", "tt1234567890123"] {
        assert!(ExtIds::new(None, None, Some(bad)).imdb.is_none(), "{bad}");
    }
}
