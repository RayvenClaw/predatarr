//! The Wikidata gap filler against a mock query service (docs/specs/language-titles.md §5.3).

use crate::common;

use std::time::Duration;

use common::arr;
use predatarr::db::titles as tdb;
use predatarr::settings::InstanceSettings;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use wiremock::matchers::{header_exists, method, path, query_param_contains};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn lt(arr_id: i64, title: &str, imdb: u64, tmdb: u64) -> LibraryTitle {
    LibraryTitle {
        kind: MediaKind::Movie,
        arr_id,
        tvdb_id: None,
        tmdb_id: Some(tmdb),
        imdb_id: Some(imdb),
        title: title.into(),
        year: Some(1972),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec![],
    }
}

async fn setup(wikidata: bool) -> (common::TestApp, MockServer) {
    let app = common::app_with_user(&[]).await;
    let arr_server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &arr_server.uri()).await;
    std::mem::forget(arr_server);
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_imdb: false,
        titles_wikidata: wikidata,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    tdb::replace_library(&app.state.db, id, &[lt(1, "The Godfather", 68646, 238), lt(2, "The Matrix", 133093, 603)], 1)
        .await
        .unwrap();
    let server = MockServer::start().await;
    app.state.titles.set_wikidata(&server.uri(), Duration::ZERO);
    (app, server)
}

const ANSWER: &str = r#"{"results":{"bindings":[
  {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"l":{"value":"Der Pate","xml:lang":"de"}},
  {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"a":{"value":"Mario Puzo's Der Pate","xml:lang":"de"}},
  {"kind":{"value":"imdb"},"v":{"value":"tt0133093"}}
]}}"#;

async fn aliases(app: &common::TestApp) -> Vec<(String, String)> {
    sqlx::query_as("SELECT title, source FROM title_alias ORDER BY title").fetch_all(&app.state.db).await.unwrap()
}

#[tokio::test]
async fn gaps_are_filled_once_and_nothing_is_asked_twice() {
    let (app, server) = setup(true).await;
    Mock::given(method("GET"))
        .and(path("/sparql"))
        .and(query_param_contains("query", "tt0068646"))
        .and(query_param_contains("query", r#"lang(?l) IN ("de", "en", "ja")"#))
        .and(header_exists("user-agent"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ANSWER))
        .mount(&server)
        .await;
    let t = &app.state.titles;
    let r = predatarr::titles::sources::pass::run_wikidata(t).await.unwrap();
    assert_eq!((r.asked, r.hit), (2, 1));
    assert_eq!(
        aliases(&app).await,
        vec![
            ("Der Pate".to_owned(), "wikidata".to_owned()),
            ("Mario Puzo's Der Pate".to_owned(), "wikidata".to_owned())
        ]
    );
    // The Matrix has no German title: it is a recorded gap, not asked again.
    let gaps: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM title_gap WHERE result = 'none'")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(gaps, 1);
    let again = predatarr::titles::sources::pass::run_wikidata(t).await.unwrap();
    assert_eq!(again.asked, 0);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(!t.wikidata_due(predatarr::now() + 7200).await.unwrap(), "30 days for a gap");
    assert!(t.wikidata_due(predatarr::now() + 31 * 86_400).await.unwrap());
}

#[tokio::test]
async fn it_asks_nothing_unless_it_was_switched_on() {
    let (app, server) = setup(false).await;
    let r = predatarr::titles::sources::pass::run_wikidata(&app.state.titles).await.unwrap();
    assert_eq!(r.asked, 0);
    assert_eq!(server.received_requests().await.unwrap().len(), 0, "no id leaves the host");
    assert!(!app.state.titles.wikidata_due(predatarr::now()).await.unwrap());
}

#[tokio::test]
async fn an_error_is_remembered_for_a_week_and_keeps_the_stored_titles() {
    let (app, server) = setup(true).await;
    Mock::given(method("GET")).and(path("/sparql")).respond_with(ResponseTemplate::new(429)).mount(&server).await;
    let err = predatarr::titles::sources::pass::run_wikidata(&app.state.titles).await.unwrap_err();
    assert_eq!(err.code(), "http_429");
    let state = tdb::source_state(&app.state.db, "wikidata").await.unwrap();
    assert_eq!((state.status.as_str(), state.last_error.as_deref()), ("error", Some("http_429")));
    let errors: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM title_gap WHERE result = 'error'")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(errors, 2);
    let again = predatarr::titles::sources::pass::run_wikidata(&app.state.titles).await.unwrap();
    assert_eq!(again.asked, 0, "asked again only after a week");
}

#[tokio::test]
async fn a_wrong_answer_is_refused() {
    let (app, server) = setup(true).await;
    Mock::given(method("GET"))
        .and(path("/sparql"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>blocked</html>"))
        .mount(&server)
        .await;
    let err = predatarr::titles::sources::pass::run_wikidata(&app.state.titles).await.unwrap_err();
    assert_eq!(err.code(), "unreadable");
    assert!(aliases(&app).await.is_empty());
}

#[tokio::test]
async fn items_that_another_source_resolved_are_not_asked() {
    let (app, server) = setup(true).await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM media_title WHERE title = 'The Godfather'")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let found =
        [tdb::FoundAlias { media_id: id, title: "Der Pate".into(), role: "official", region: None, lang: "de" }];
    tdb::replace_source_aliases(&app.state.db, "imdb", &[id], &found, 1).await.unwrap();
    Mock::given(method("GET"))
        .and(path("/sparql"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"results":{"bindings":[]}}"#))
        .mount(&server)
        .await;
    let r = predatarr::titles::sources::pass::run_wikidata(&app.state.titles).await.unwrap();
    assert_eq!(r.asked, 1, "only The Matrix");
    let q = server.received_requests().await.unwrap()[0].url.query().unwrap().to_owned();
    assert!(!q.contains("0068646") && q.contains("0133093"), "{q}");
}
