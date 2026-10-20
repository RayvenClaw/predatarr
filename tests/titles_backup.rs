//! The configuration backup carries the user's own title aliases and blocks, never the fetched ones
//! (docs/specs/language-titles.md §4).

mod common;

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
