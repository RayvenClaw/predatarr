//! The configuration backup carries the user's own title aliases and blocks, never the fetched ones
//! (docs/specs/language-titles.md §4).

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::titles as tdb;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::json;

fn lt(arr_id: i64, title: &str, tmdb: u64) -> LibraryTitle {
    LibraryTitle {
        kind: MediaKind::Movie,
        arr_id,
        tvdb_id: None,
        tmdb_id: Some(tmdb),
        imdb_id: None,
        title: title.into(),
        year: Some(1972),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec!["Vom Arr".into()],
    }
}

async fn install(library: &[LibraryTitle]) -> (TestApp, String, i64) {
    let app = app_with_user(&[]).await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    std::mem::forget(arr);
    tdb::replace_library(&app.state.db, instance, library, 1).await.unwrap();
    let cookie = app.login().await;
    (app, cookie, instance)
}

async fn media_id(app: &TestApp, title: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM media_title WHERE title = ?").bind(title).fetch_one(&app.state.db).await.unwrap()
}

#[tokio::test]
async fn manual_aliases_and_blocks_survive_a_backup_and_restore() {
    let (a, ca, _) = install(&[lt(1, "The Godfather", 238), lt(2, "The Matrix", 603)]).await;
    let g = media_id(&a, "The Godfather").await;
    let added = a.send(post(&format!("/api/v1/titles/{g}/aliases"), json!({ "title": "Der Pate" })).cookie(&ca)).await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.raw);
    // the *arr's own alternate title is fetched data: blocking it is the user's
    let arr_alias = added.body["aliases"].as_array().unwrap().iter().find(|x| x["source"] == "arr").unwrap()["id"]
        .as_i64()
        .unwrap();
    let del =
        a.send(req(axum::http::Method::DELETE, &format!("/api/v1/titles/{g}/aliases/{arr_alias}")).cookie(&ca)).await;
    assert_eq!(del.status, StatusCode::OK);

    let backup = a.send(get("/api/v1/backup/config").cookie(&ca)).await;
    assert_eq!(backup.status, StatusCode::OK, "{}", backup.raw);
    let list = backup.body["title_aliases"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|x| x["alias"] == "Der Pate" && x["blocked"] == false && x["tmdb_id"] == 238));
    assert!(list.iter().any(|x| x["alias"] == "Vom Arr" && x["blocked"] == true));

    // A fresh install with the same instance and library, restored from that file.
    let (b, cb, _) = install(&[lt(7, "The Godfather", 238), lt(8, "The Matrix", 603)]).await;
    let dry = b.send(post("/api/v1/backup/config?dry_run=true", backup.body.clone()).cookie(&cb)).await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.raw);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM title_alias WHERE source = 'manual'")
            .fetch_one(&b.state.db)
            .await
            .unwrap(),
        0
    );
    let done = b.send(post("/api/v1/backup/config", backup.body.clone()).cookie(&cb)).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert_eq!(
        (done.body["title_aliases_restored"].as_i64(), done.body["title_aliases_skipped"].as_i64()),
        (Some(2), Some(0))
    );
    let g2 = media_id(&b, "The Godfather").await;
    let rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT title, blocked FROM title_alias WHERE source = 'manual' AND media_id = ? ORDER BY title",
    )
    .bind(g2)
    .fetch_all(&b.state.db)
    .await
    .unwrap();
    assert_eq!(rows, vec![("Der Pate".to_owned(), false), ("Vom Arr".to_owned(), true)]);

    // Restoring again changes nothing.
    let again = b.send(post("/api/v1/backup/config", backup.body.clone()).cookie(&cb)).await;
    assert_eq!(again.body["title_aliases_restored"], 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM title_alias WHERE source = 'manual'")
            .fetch_one(&b.state.db)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn aliases_of_items_that_are_not_here_are_counted_not_invented() {
    let (a, ca, _) = install(&[lt(1, "The Godfather", 238)]).await;
    let g = media_id(&a, "The Godfather").await;
    a.send(post(&format!("/api/v1/titles/{g}/aliases"), json!({ "title": "Der Pate" })).cookie(&ca)).await;
    let backup = a.send(get("/api/v1/backup/config").cookie(&ca)).await;
    let (b, cb, _) = install(&[lt(5, "Something Else", 1)]).await;
    let r = b.send(post("/api/v1/backup/config", backup.body.clone()).cookie(&cb)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["title_aliases_restored"].as_i64(), r.body["title_aliases_skipped"].as_i64()),
        (Some(0), Some(1))
    );
}

#[tokio::test]
async fn a_backup_with_a_bad_alias_is_refused() {
    let (a, ca, _) = install(&[lt(1, "The Godfather", 238)]).await;
    let mut backup = a.send(get("/api/v1/backup/config").cookie(&ca)).await.body;
    let entry = |alias: &str, kind: &str| {
        json!({ "instance": "radarr", "instance_kind": "radarr", "media_kind": kind,
        "tvdb_id": null, "tmdb_id": 238, "imdb_id": null, "item_title": "The Godfather", "alias": alias, "blocked": false })
    };
    for bad in [entry("", "movie"), entry("Die", "movie"), entry("a\u{0}b", "movie"), entry("Der Pate", "show")] {
        backup["title_aliases"] = json!([bad.clone()]);
        let r = a.send(post("/api/v1/backup/config", backup.clone()).cookie(&ca)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_backed_up_alias_finds_its_item_by_id_first_then_by_title() {
    let (app, _, instance) = install(&[]).await;
    let db = &app.state.db;
    let add = |arr_id: i64, kind: &str, tmdb: Option<i64>, title: &str| {
        sqlx::query(
            "INSERT INTO media_title (instance_id, kind, arr_id, tmdb_id, title, synced_at) VALUES (?, ?, ?, ?, ?, 1)
             RETURNING id",
        )
        .bind(instance)
        .bind(kind.to_owned())
        .bind(arr_id)
        .bind(tmdb)
        .bind(title.to_owned())
        .fetch_one(db)
    };
    let id = |row: sqlx::sqlite::SqliteRow| sqlx::Row::get::<i64, _>(&row, 0);
    let no_id = id(add(1, "movie", None, "THE GODFATHER").await.unwrap());
    let other_id = id(add(2, "movie", Some(999), "The Godfather").await.unwrap());
    let by_id = id(add(3, "movie", Some(238), "Der Pate").await.unwrap());
    add(4, "series", Some(5), "Only A Series").await.unwrap();

    let movies = tdb::MediaMatcher::load(db, instance, "movie").await.unwrap();
    // The id wins over the title.
    assert_eq!(movies.find((None, Some(238), None), "The Godfather"), Some(by_id));
    // By title, ASCII case ignored: an item with another id of that kind ranks above one with none.
    assert_eq!(movies.find((None, Some(5), None), "the godfather"), Some(other_id));
    // With no id to compare, the oldest item.
    assert_eq!(movies.find((None, None, None), "the godfather"), Some(no_id));
    assert_eq!(movies.find((Some(238), None, Some(238)), "Nothing"), None, "a TVDB or IMDb id is not a TMDB id");
    assert_eq!(movies.find((None, Some(5), None), "Only A Series"), None, "another kind");
}

#[tokio::test]
async fn thousands_of_aliases_restore_onto_a_large_library_in_time() {
    let (app, cookie, instance) = install(&[]).await;
    // 100 000 movies. Looking each alias up with a query read all of them, every time: well past
    // the request's 30 s limit (504) for the 5000 aliases a backup can hold.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000)
         INSERT INTO media_title (instance_id, kind, arr_id, tmdb_id, title, synced_at)
         SELECT ?, 'movie', i, i, 'Movie ' || i, 1 FROM n",
    )
    .bind(instance)
    .execute(&app.state.db)
    .await
    .unwrap();
    let mut backup = app.send(get("/api/v1/backup/config").cookie(&cookie)).await.body;
    let aliases: Vec<_> = (1..=5000)
        .map(|i| {
            // Half by id, half by title only.
            let tmdb = (i % 2 == 0).then_some(i * 20);
            json!({ "instance": "radarr", "instance_kind": "radarr", "media_kind": "movie", "tvdb_id": null,
                "tmdb_id": tmdb, "imdb_id": null, "item_title": format!("movie {}", i * 20),
                "alias": format!("Film Nummer {i}"), "blocked": i % 10 == 0 })
        })
        .collect();
    backup["title_aliases"] = json!(aliases);
    let started = std::time::Instant::now();
    let r = app.send(post("/api/v1/backup/config", backup).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["title_aliases_restored"].as_i64(), r.body["title_aliases_skipped"].as_i64()),
        (Some(5000), Some(0))
    );
    println!("5000 aliases onto 100 000 movies restored in {:?}", started.elapsed());
    let on: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT m.id) FROM title_alias a JOIN media_title m ON m.id = a.media_id
         WHERE a.source = 'manual' AND m.arr_id % 20 = 0",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(on, (5000, 5000), "each alias on its own item");
}

async fn manual_aliases(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM title_alias WHERE source = 'manual'")
        .fetch_one(&app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_restore_that_fails_part_way_changes_nothing() {
    let (app, cookie, instance) = install(&[lt(1, "The Godfather", 238), lt(2, "The Matrix", 603)]).await;
    let mut backup = app.send(get("/api/v1/backup/config").cookie(&cookie)).await.body;
    backup["instances"][0]["settings"]["cycle_interval"] = json!(3600);
    backup["targets"][0]["definition"]["name"] = json!("Renamed household");
    backup["instances"][0]["default_target"] = json!("Renamed household");
    let alias = |tmdb: i64, item: &str, title: &str| {
        json!({ "instance": "radarr", "instance_kind": "radarr", "media_kind": "movie", "tvdb_id": null,
            "tmdb_id": tmdb, "imdb_id": null, "item_title": item, "alias": title, "blocked": false })
    };
    backup["title_aliases"] =
        json!([alias(238, "The Godfather", "Der Pate"), alias(603, "The Matrix", "Kaputte Matrix")]);
    // The last write the restore makes fails.
    sqlx::query(
        "CREATE TRIGGER refuse BEFORE INSERT ON title_alias WHEN NEW.title = 'Kaputte Matrix'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&app.state.db)
    .await
    .unwrap();
    let settings_before: String = sqlx::query_scalar("SELECT settings_json FROM instance WHERE id = ?")
        .bind(instance)
        .fetch_one(&app.state.db)
        .await
        .unwrap();

    let r = app.send(post("/api/v1/backup/config", backup).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.raw);
    let settings_after: String = sqlx::query_scalar("SELECT settings_json FROM instance WHERE id = ?")
        .bind(instance)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(settings_after, settings_before, "the instance settings were written before the failure");
    let targets: Vec<String> =
        sqlx::query_scalar("SELECT name FROM target ORDER BY name").fetch_all(&app.state.db).await.unwrap();
    assert_eq!(targets, ["German household"], "the new target was kept");
    assert_eq!(manual_aliases(&app).await, 0, "the first alias was kept");
    assert!(!app.audit_actions().await.contains(&"config_restored".to_owned()));
}

#[tokio::test]
async fn a_restore_answers_without_waiting_for_a_sync_and_evaluates_after_it() {
    let (app, cookie, instance) = install(&[lt(1, "The Godfather", 238)]).await;
    let backup = app.send(get("/api/v1/backup/config").cookie(&cookie)).await.body;
    // A full sync holds the instance's lock for as long as it runs.
    let lock = app.state.hunt.lock_for(instance);
    let syncing = lock.lock().await;
    let mut events = app.state.hunt.events.subscribe();
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        app.send(post("/api/v1/backup/config", backup).cookie(&cookie)),
    )
    .await
    .expect("the restore answers while a sync holds the instance");
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(app.audit_actions().await.contains(&"config_restored".to_owned()));
    // Once the sync lets go, the instance is evaluated with the restored targets, and every open
    // GUI hears of it.
    drop(syncing);
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            if let predatarr::hunt::Event::ItemsUpdated { instance_id } = events.recv().await.unwrap()
                && instance_id == instance
            {
                break;
            }
        }
    })
    .await
    .expect("item.updated after the evaluation");
}

/// The user's own aliases and blocks stop at what a restore takes (5000 of all items together),
/// so the export carries all of them instead of quietly cutting the rest.
#[tokio::test]
async fn own_aliases_stop_at_what_a_restore_takes() {
    let (app, cookie, instance) = install(&[lt(1, "The Godfather", 238)]).await;
    let db = &app.state.db;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100)
         INSERT INTO media_title (instance_id, kind, arr_id, tmdb_id, title, synced_at)
         SELECT ?, 'movie', 1000 + i, 1000 + i, 'Movie ' || i, 1 FROM n",
    )
    .bind(instance)
    .execute(db)
    .await
    .unwrap();
    // 50 on each of the 100 others: 5000, under the 64 a single item may carry.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 49)
         INSERT INTO title_alias (media_id, title, source, role, blocked, fetched_at)
         SELECT m.id, 'Alias ' || n.i, 'manual', 'official', 0, 1 FROM media_title m, n WHERE m.arr_id > 1000",
    )
    .execute(db)
    .await
    .unwrap();
    let g = media_id(&app, "The Godfather").await;
    let r =
        app.send(post(&format!("/api/v1/titles/{g}/aliases"), json!({ "title": "Der Pate" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    let backup = app.send(get("/api/v1/backup/config").cookie(&cookie)).await;
    assert_eq!(backup.body["title_aliases"].as_array().unwrap().len(), 5000);
    let r = app.send(post("/api/v1/backup/config?dry_run=true", backup.body).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "the full export restores: {}", r.raw);
}
