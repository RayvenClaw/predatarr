//! The library sync feeds the title store (docs/specs/language-titles.md §5.1).

use crate::common;

use common::arr;
use predatarr::db::library as lib;
use predatarr::db::titles as tdb;

async fn count(db: &sqlx::SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(db).await.unwrap()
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
    let found = [tdb::FoundAlias {
        media_id: media,
        title: "Die Serie".into(),
        role: "official",
        region: Some("DE".into()),
        lang: "de",
    }];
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
        season_alternates: vec![],
        alternates: vec!["Alt".into()],
    };
    tdb::replace_library(db, id, &[lt(1, "A"), lt(2, "B")], 1).await.unwrap();
    tdb::replace_library(db, id, &[lt(2, "B2")], 2).await.unwrap();
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM media_title").fetch_all(db).await.unwrap();
    assert_eq!(titles, vec!["B2".to_owned()]);
    assert_eq!(count(db, "SELECT COUNT(*) FROM title_alias").await, 1);
}

#[tokio::test]
async fn a_title_of_one_season_is_stored_as_such_and_follows_the_arr() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let lt = |bound: &[&str]| predatarr::titles::library::LibraryTitle {
        kind: predatarr::titles::index::MediaKind::Series,
        arr_id: 1,
        tvdb_id: Some(7),
        tmdb_id: None,
        imdb_id: None,
        title: "Star Voyage".into(),
        year: None,
        original_title: None,
        original_lang: None,
        season_alternates: bound.iter().map(|s| (*s).to_owned()).collect(),
        alternates: vec!["Sternenfahrt".into(), "Sternenfahrt III".into()],
    };
    let bound = |db: &sqlx::SqlitePool| {
        let db = db.clone();
        async move {
            sqlx::query_as::<_, (String, bool)>("SELECT title, season_bound FROM title_alias ORDER BY title")
                .fetch_all(&db)
                .await
                .unwrap()
        }
    };
    tdb::replace_library(db, id, &[lt(&["Sternenfahrt III"])], 1).await.unwrap();
    assert_eq!(bound(db).await, [("Sternenfahrt".to_owned(), false), ("Sternenfahrt III".to_owned(), true)]);

    // The matcher gets it: the season's title is searched, and no release is renamed from it.
    let inputs = tdb::load_inputs(db, &[(id, vec!["de".to_owned()])]).await.unwrap();
    let flags: Vec<(&str, bool)> = inputs[0].aliases.iter().map(|a| (a.title.as_str(), a.season_bound)).collect();
    assert!(flags.contains(&("Sternenfahrt III", true)) && flags.contains(&("Sternenfahrt", false)), "{flags:?}");
    let idx = predatarr::titles::index::TitleIndex::build(inputs).finish();
    let find = |release: &str| {
        idx.find(id, release, Default::default(), &mut predatarr::titles::normalize::Scratch::default())
    };
    assert!(matches!(find("Sternenfahrt.S03E12.German"), predatarr::titles::index::Verdict::Rename { .. }));
    assert_eq!(find("Sternenfahrt.III.E12.German"), predatarr::titles::index::Verdict::NoMatch);

    // Only the mark changed in Sonarr: the next sync stores that too.
    let changed = tdb::replace_library(db, id, &[lt(&[])], 2).await.unwrap();
    assert!(changed.series.contains(&1));
    assert_eq!(bound(db).await, [("Sternenfahrt".to_owned(), false), ("Sternenfahrt III".to_owned(), false)]);
    let again = tdb::replace_library(db, id, &[lt(&[])], 3).await.unwrap();
    assert!(again.series.is_empty(), "an unchanged record is not rewritten");
}

#[tokio::test]
async fn titles_in_languages_nobody_asked_for_are_left_out() {
    use predatarr::titles::lang::Langs;
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let lt = predatarr::titles::library::LibraryTitle {
        kind: predatarr::titles::index::MediaKind::Series,
        arr_id: 1,
        tvdb_id: None,
        tmdb_id: None,
        imdb_id: None,
        title: "Dreamship".into(),
        year: None,
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: ["Navire Rêve: Le Carnaval Perché", "Космический океан", "ドリームシップ", "Die Show"]
            .map(String::from)
            .into(),
    };
    tdb::replace_library(db, id, &[lt], 1).await.unwrap();
    let media: i64 = sqlx::query_scalar("SELECT id FROM media_title").fetch_one(db).await.unwrap();
    let found = |title: &str, lang| tdb::FoundAlias {
        media_id: media,
        title: title.into(),
        role: "official",
        region: None,
        lang,
    };
    let found = [found("(T)Raumschiff Karneval", "de"), found("Dreamship Carnival", "en"), found("ドリーム", "ja")];
    tdb::replace_source_aliases(db, "imdb", &[media], &found, 1).await.unwrap();

    let titles = |langs| async move {
        let mut t: Vec<String> =
            tdb::aliases_of(db, media, langs).await.unwrap().into_iter().map(|a| a.title).collect();
        t.sort();
        t
    };
    // IMDb knows this item, so the *arr's Latin titles (they could be any language) are redundant.
    assert_eq!(
        titles(Langs::of(&["de", "en", "ja"])).await,
        ["(T)Raumschiff Karneval", "Dreamship Carnival", "ドリーム", "ドリームシップ"]
    );
    // Any supported language: a Cyrillic *arr title is kept for Russian, and an IMDb row only
    // in its own language.
    assert_eq!(titles(Langs::of(&["ru"])).await, ["Космический океан"]);
    let de_en = Langs::of(&["de", "en"]);
    assert_eq!(titles(de_en).await, ["(T)Raumschiff Karneval", "Dreamship Carnival"]);

    let inputs = tdb::load_inputs(db, &[(id, vec!["ja".to_owned()])]).await.unwrap();
    let mut got: Vec<_> = inputs[0].aliases.iter().map(|a| a.title.as_str()).collect();
    got.sort();
    assert_eq!(got, ["ドリーム", "ドリームシップ"]);
}

#[tokio::test]
async fn the_old_language_switches_become_a_list() {
    use predatarr::settings::InstanceSettings;
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let mut old = serde_json::to_value(InstanceSettings { max_attempts: 7, ..InstanceSettings::default() }).unwrap();
    let obj = old.as_object_mut().unwrap();
    obj.remove("titles_languages");
    let cases = [
        (
            serde_json::json!({ "titles_lang_de": true, "titles_lang_en": false, "titles_lang_ja": true }),
            vec!["de", "ja"],
        ),
        (serde_json::json!({ "titles_lang_de": false, "titles_lang_en": true, "titles_lang_ja": false }), vec!["en"]),
        (serde_json::json!({}), vec!["de", "en", "ja"]),
    ];
    for (switches, want) in cases {
        let mut row = old.clone();
        row.as_object_mut().unwrap().extend(switches.as_object().unwrap().clone());
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(row.to_string())
            .bind(id)
            .execute(db)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../migrations/0027_title_language_list.sql")).execute(db).await.unwrap();
        let json: String =
            sqlx::query_scalar("SELECT settings_json FROM instance WHERE id = ?").bind(id).fetch_one(db).await.unwrap();
        let s = InstanceSettings::from_db(&json);
        assert_eq!(s.titles_languages, want, "{json}");
        assert_eq!(s.max_attempts, 7, "the rest is kept, so the row still reads: {json}");
    }
}
