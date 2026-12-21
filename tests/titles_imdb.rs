//! The IMDb pass against a mock dataset host (docs/specs/language-titles.md §5.2).

use crate::common;

use std::io::Write;

use common::arr;
use flate2::Compression;
use flate2::write::GzEncoder;
use predatarr::db::titles as tdb;
use predatarr::settings::InstanceSettings;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use predatarr::titles::sources::pass::Outcome;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEADER: &str = "titleId\tordering\ttitle\tregion\tlanguage\ttypes\tattributes\tisOriginalTitle";

fn gz(rows: &[&str]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    writeln!(enc, "{HEADER}").unwrap();
    for r in rows {
        writeln!(enc, "{r}").unwrap();
    }
    enc.finish().unwrap()
}

fn godfather() -> LibraryTitle {
    LibraryTitle {
        kind: MediaKind::Movie,
        arr_id: 1,
        tvdb_id: None,
        tmdb_id: Some(238),
        imdb_id: Some(68646),
        title: "The Godfather".into(),
        year: Some(1972),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec![],
    }
}

async fn setup(imdb: bool) -> (common::TestApp, i64, MockServer) {
    let app = common::app_with_user(&[]).await;
    let arr_server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &arr_server.uri()).await;
    std::mem::forget(arr_server);
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_imdb: imdb,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    tdb::replace_library(&app.state.db, id, &[godfather()], 1).await.unwrap();
    let server = MockServer::start().await;
    app.state.titles.set_imdb_base(&server.uri());
    (app, id, server)
}

async fn aliases(app: &common::TestApp) -> Vec<(String, String)> {
    sqlx::query_as("SELECT title, source FROM title_alias ORDER BY title").fetch_all(&app.state.db).await.unwrap()
}

#[tokio::test]
async fn a_pass_stores_the_wanted_languages_and_a_second_one_is_not_modified() {
    let (app, _, server) = setup(true).await;
    Mock::given(method("GET"))
        .and(path("/title.akas.tsv.gz"))
        .and(header("if-none-match", "\"v1\""))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/title.akas.tsv.gz"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"v1\"")
                .insert_header("last-modified", "Mon, 19 Oct 2026 00:49:02 GMT")
                .set_body_bytes(gz(&[
                    "tt0068646\t1\tThe Godfather\tUS\ten\t\\N\t\\N\t0",
                    "tt0068646\t2\tDer Pate\tDE\tde\timdbDisplay\t\\N\t0",
                    "tt0000001\t1\tNicht in der Bibliothek\tDE\tde\t\\N\t\\N\t0",
                ])),
        )
        .mount(&server)
        .await;

    let t = &app.state.titles;
    let first = predatarr::titles::sources::pass::run(t).await.unwrap();
    assert_eq!(first, Outcome::Updated { items: 1, aliases: 2 });
    assert_eq!(
        aliases(&app).await,
        vec![("Der Pate".to_owned(), "imdb".to_owned()), ("The Godfather".to_owned(), "imdb".to_owned())]
    );
    let state = tdb::source_state(&app.state.db, "imdb").await.unwrap();
    assert_eq!((state.status.as_str(), state.etag.as_deref(), state.rows_kept), ("ok", Some("\"v1\""), 2));

    let second = predatarr::titles::sources::pass::run(t).await.unwrap();
    assert_eq!(second, Outcome::NotModified);
    assert_eq!(aliases(&app).await.len(), 2, "unchanged");

    // A title that joined the library is not covered by the unchanged dataset: the pass downloads again.
    let mut more = godfather();
    more.arr_id = 2;
    more.imdb_id = Some(1);
    more.title = "Nicht in der Bibliothek".into();
    tdb::replace_library(&app.state.db, 1, &[godfather(), more], 2).await.unwrap();
    let third = predatarr::titles::sources::pass::run(t).await.unwrap();
    assert_eq!(third, Outcome::Updated { items: 2, aliases: 3 }, "{third:?}");
}

#[tokio::test]
async fn a_failed_pass_keeps_what_was_there_and_says_why() {
    let (app, _, server) = setup(true).await;
    let ok = Mock::given(method("GET"))
        .and(path("/title.akas.tsv.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(gz(&["tt0068646\t2\tDer Pate\tDE\tde\t\\N\t\\N\t0"])))
        .up_to_n_times(1)
        .mount_as_scoped(&server)
        .await;
    predatarr::titles::sources::pass::run(&app.state.titles).await.unwrap();
    drop(ok);
    for (response, code) in [
        (ResponseTemplate::new(503), "http_503"),
        (ResponseTemplate::new(200).set_body_bytes(b"not gzip at all".to_vec()), "unreadable"),
        (ResponseTemplate::new(200).set_body_bytes(gz(&["x"])[..20].to_vec()), "unreadable"),
    ] {
        server.reset().await;
        Mock::given(method("GET")).and(path("/title.akas.tsv.gz")).respond_with(response).mount(&server).await;
        let err = predatarr::titles::sources::pass::run(&app.state.titles).await.unwrap_err();
        assert_eq!(err.code(), code);
        let state = tdb::source_state(&app.state.db, "imdb").await.unwrap();
        assert_eq!((state.status.as_str(), state.last_error.as_deref()), ("error", Some(code)));
        assert_eq!(aliases(&app).await, vec![("Der Pate".to_owned(), "imdb".to_owned())], "old titles stay");
    }
}

#[tokio::test]
async fn the_source_stays_quiet_when_nobody_asked() {
    let (app, _, server) = setup(false).await;
    let out = predatarr::titles::sources::pass::run(&app.state.titles).await.unwrap();
    assert_eq!(out, Outcome::Nothing);
    assert_eq!(server.received_requests().await.unwrap().len(), 0, "no request leaves");
    assert!(!app.state.titles.imdb_due(predatarr::now()).await.unwrap());
}

#[tokio::test]
async fn a_redirect_off_the_host_is_not_followed() {
    let (app, _, server) = setup(true).await;
    Mock::given(method("GET"))
        .and(path("/title.akas.tsv.gz"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/latest"))
        .mount(&server)
        .await;
    let err = predatarr::titles::sources::pass::run(&app.state.titles).await.unwrap_err();
    assert_eq!(err.code(), "http_302");
}

#[tokio::test]
async fn the_schedule_runs_on_new_titles_and_waits_after_a_failure() {
    let (app, _, server) = setup(true).await;
    let t = &app.state.titles;
    let now = predatarr::now();
    assert!(t.imdb_due(now).await.unwrap(), "never ran");
    Mock::given(method("GET"))
        .and(path("/title.akas.tsv.gz"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(gz(&["tt0068646\t2\tDer Pate\tDE\tde\t\\N\t\\N\t0"])))
        .mount(&server)
        .await;
    predatarr::titles::sources::pass::run(t).await.unwrap();
    assert!(!t.imdb_due(now + 10).await.unwrap(), "just ran");
    assert!(!t.imdb_due(now + 6 * 86_400).await.unwrap(), "not a week yet");
    assert!(t.imdb_due(now + 8 * 86_400).await.unwrap(), "a week");
    let mut more = godfather();
    more.arr_id = 2;
    more.imdb_id = Some(7);
    tdb::replace_library(&app.state.db, 1, &[godfather(), more], 2).await.unwrap();
    assert!(!t.imdb_due(now + 60).await.unwrap(), "new titles wait out the daily gap");
    assert!(t.imdb_due(now + 2 * 86_400).await.unwrap(), "new titles, a day later");

    sqlx::query("UPDATE title_source_state SET status = 'error', last_pass_at = ?")
        .bind(now)
        .execute(&app.state.db)
        .await
        .unwrap();
    assert!(!t.imdb_due(now + 3600).await.unwrap(), "after a failure, not at once");
    assert!(t.imdb_due(now + 7 * 3600).await.unwrap());
}
