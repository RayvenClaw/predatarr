//! The library sync feeds the title store (docs/specs/language-titles.md §5.1).

mod common;

use common::arr;
use predatarr::db::library as lib;
use predatarr::db::titles as tdb;

async fn count(db: &sqlx::SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_sync_stores_ids_titles_and_the_arrs_alternate_titles() {
    let app = common::app_with_user(&[]).await;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();

    let db = &app.state.db;
    assert_eq!(count(db, "SELECT COUNT(*) FROM media_title").await, 2);
    let (tvdb, tmdb, imdb, year): (i64, i64, i64, i64) =
        sqlx::query_as("SELECT tvdb_id, tmdb_id, imdb_id, year FROM media_title WHERE title = 'The Show'")
            .fetch_one(db)
            .await
            .unwrap();
    assert_eq!((tvdb, tmdb, imdb, year), (81189, 1396, 903747, 2019));
    let alias: String =
        sqlx::query_scalar("SELECT title FROM title_alias WHERE source = 'arr'").fetch_one(db).await.unwrap();
    assert_eq!(alias, "Die Show", "the title itself is not its own alias");

    // A second sync neither duplicates nor loses anything, and keeps what other sources and the user added.
    let media: i64 =
        sqlx::query_scalar("SELECT id FROM media_title WHERE title = 'The Show'").fetch_one(db).await.unwrap();
    let found =
        [tdb::FoundAlias { media_id: media, title: "Die Serie".into(), role: "official", region: Some("DE".into()) }];
    tdb::replace_source_aliases(db, "imdb", &[media], &found, 1).await.unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(count(db, "SELECT COUNT(*) FROM media_title").await, 2);
    assert_eq!(count(db, "SELECT COUNT(*) FROM title_alias WHERE source = 'arr'").await, 1);
    assert_eq!(count(db, "SELECT COUNT(*) FROM title_alias WHERE source = 'imdb'").await, 1);

    // Deleting the instance takes its titles along.
    lib::delete_instance(db, id).await.unwrap();
    assert_eq!(count(db, "SELECT COUNT(*) FROM media_title").await, 0);
    assert_eq!(count(db, "SELECT COUNT(*) FROM title_alias").await, 0);
}

#[tokio::test]
async fn titles_that_left_the_library_leave_the_store() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let lt = |arr_id, title: &str| predatarr::titles::library::LibraryTitle {
        kind: predatarr::titles::index::MediaKind::Series,
        arr_id,
        tvdb_id: None,
        tmdb_id: None,
        imdb_id: None,
        title: title.into(),
        year: None,
        original_title: None,
        original_lang: None,
        alternates: vec!["Alt".into()],
    };
    tdb::replace_library(db, id, &[lt(1, "A"), lt(2, "B")], 1).await.unwrap();
    tdb::replace_library(db, id, &[lt(2, "B2")], 2).await.unwrap();
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM media_title").fetch_all(db).await.unwrap();
    assert_eq!(titles, vec!["B2".to_owned()]);
    assert_eq!(count(db, "SELECT COUNT(*) FROM title_alias").await, 1);
}
