//! Language titles in the indexer proxy: expansion, renaming, switches and budgets
//! (docs/specs/language-titles.md §6, §7).

use crate::common;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use predatarr::db::titles::{self as tdb, FoundAlias};
use predatarr::settings::{InstanceSettings, TitleRewrite};
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GODFATHER_SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=238&imdbid=0068646";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

fn item(host: &str, guid: &str, title: &str) -> String {
    format!(
        r#"<item><title>{title}</title><guid>{guid}</guid><link>{host}/files/{guid}.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>2040</category>
<enclosure url="{host}/files/{guid}.torrent?apikey={UPSTREAM_KEY}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2040"/><torznab:attr name="seeders" value="12"/></item>"#
    )
}

fn feed(items: &[String]) -> ResponseTemplate {
    xml(format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="0" total="{}"/>{}</channel></rss>"#,
        items.len(),
        items.concat()
    ))
}

/// Answers a movie search whose parameter `name` is `value` (priority over the generic mocks).
async fn answer(server: &MockServer, name: &str, value: &str, items: &[String]) {
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .and(query_param(name, value))
        .respond_with(feed(items))
        .with_priority(1)
        .mount(server)
        .await;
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
        original_lang: Some("English".into()),
        season_alternates: vec![],
        alternates: vec![],
    }
}

fn matrix() -> LibraryTitle {
    LibraryTitle {
        arr_id: 2,
        tmdb_id: Some(603),
        imdb_id: Some(133093),
        title: "The Matrix".into(),
        year: Some(1999),
        ..godfather()
    }
}

/// The Godfather in the library with the German alias, the instance switched on, the index built.
async fn enable(s: &Setup, rewrite: TitleRewrite, library: &[LibraryTitle]) {
    let now = predatarr::now();
    tdb::replace_library(&s.app.state.db, s.instance, library, now).await.unwrap();
    let id: i64 =
        sqlx::query_scalar("SELECT id FROM media_title WHERE tmdb_id = 238").fetch_one(&s.app.state.db).await.unwrap();
    let found = [FoundAlias {
        media_id: id,
        title: "Der Pate".into(),
        role: "official",
        region: Some("DE".into()),
        lang: "de",
    }];
    tdb::replace_source_aliases(&s.app.state.db, "imdb", &[id], &found, now).await.unwrap();
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_rewrite: rewrite,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
}

fn titles_of(r: &Resp) -> Vec<String> {
    r.raw
        .split("<item>")
        .skip(1)
        .filter_map(|i| i.split("<title>").nth(1)?.split("</title>").next().map(str::to_owned))
        .collect()
}

/// The upstream searches that carried this `q`.
async fn text_searches(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api")
        .filter_map(|r| r.url.query_pairs().find(|(k, _)| k == "q").map(|(_, v)| v.into_owned()))
        .collect()
}

#[tokio::test]
async fn an_id_search_also_searches_by_the_german_title_and_renames_what_it_finds() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;

    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        titles_of(&r),
        vec!["The.Godfather.1972.1080p.BluRay.x264-GRP", "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP"],
        "the German release is found and carries the *arr's title; the duplicate is merged away"
    );
    assert!(r.raw.contains("predatarr_original_title\" value=\"Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP\""));
    assert!(r.raw.contains("/dl/") && !r.raw.contains(UPSTREAM_KEY), "links are still rewritten");
    assert_eq!(text_searches(&s.upstream).await, vec!["Der Pate", "The Godfather"]);
    assert_eq!(searches(&s.upstream).await, 3, "the *arr's search and two text searches");
    // The request detail (indexer-proxy spec §8.6) names both titles.
    let d = s.last_arr_request().await;
    let german = d["releases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["title"] == "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP");
    let german = german.unwrap_or_else(|| panic!("{d}"));
    assert_eq!(german["sent_title"], json!("The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP"));
    assert_eq!((german["decision"].clone(), d["renamed"].clone()), (json!("sent"), json!(1)));

    // The same search again costs the indexer nothing: every part is a cache hit.
    let again = s.api(GODFATHER_SEARCH).await;
    assert_eq!(titles_of(&again), titles_of(&r));
    assert_eq!(searches(&s.upstream).await, 3);
}

#[tokio::test]
async fn a_link_can_leave_an_indexer_out_of_the_text_searches() {
    let s = setup_with(json!({ "titles_expand": false })).await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;

    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(text_searches(&s.upstream).await, Vec::<String>::new());
    assert_eq!(searches(&s.upstream).await, 1, "only the *arr's own search");
    // The switch is about searching: what comes back is still renamed.
    assert_eq!(titles_of(&r), vec!["The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP"]);
}

#[tokio::test]
async fn log_mode_counts_what_it_would_rename_and_changes_nothing() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[]).await;
    enable(&s, TitleRewrite::Log, &[godfather()]).await;

    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(titles_of(&r), vec!["Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP"], "still the original name");
    assert!(!r.raw.contains("predatarr_original_title") && !r.raw.contains("predatarr_would_title"));
    let d = s.last_arr_request().await;
    let r0 = &d["releases"][0];
    assert_eq!((r0["sent_title"].clone(), d["renamed"].clone()), (json!(null), json!(0)));
    assert_eq!(r0["would_title"], json!("The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP"));
    s.app.state.titles.flush().await;
    let (would, renamed): (i64, i64) =
        sqlx::query_as("SELECT would_rename, renamed FROM title_stat").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!((would, renamed), (1, 0));
    let (applied, original, new): (i64, String, String) =
        sqlx::query_as("SELECT applied, original, renamed FROM title_rename_log")
            .fetch_one(&s.app.state.db)
            .await
            .unwrap();
    assert_eq!(applied, 0);
    assert_eq!(original, "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP");
    assert_eq!(new, "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP");
}

#[tokio::test]
async fn an_instance_that_did_not_ask_is_left_alone() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p-GRP")]).await;
    // library and aliases exist, the switch stays off
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&InstanceSettings::default()).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();

    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(titles_of(&r), vec!["Der.Pate.1972.German.DL.1080p-GRP"]);
    assert_eq!(searches(&s.upstream).await, 1, "no text search");
}

#[tokio::test]
async fn rss_is_renamed_but_never_expanded() {
    let s = setup().await;
    let h = s.upstream.uri();
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&[
            item(&h, "r1", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP"),
            item(&h, "r2", "Irgendein.Film.2020.German.DL.1080p-GRP"),
        ]))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;

    let r = s.api(RSS).await;
    assert_eq!(
        titles_of(&r),
        vec!["The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP", "Irgendein.Film.2020.German.DL.1080p-GRP"]
    );
    assert_eq!(searches(&s.upstream).await, 1);
}

#[tokio::test]
async fn an_id_search_never_renames_a_release_of_another_library_item() {
    let s = setup().await;
    let h = s.upstream.uri();
    // Searching The Matrix, the indexer also lists The Godfather's German release.
    answer(
        &s.upstream,
        "tmdbid",
        "603",
        &[item(&h, "m1", "Matrix.1999.German.DL.1080p-GRP"), item(&h, "g2", "Der.Pate.1972.German.DL.1080p-GRP")],
    )
    .await;
    enable(&s, TitleRewrite::On, &[godfather(), matrix()]).await;

    let r = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093").await;
    // Not renamed to The Matrix; as a release of another title in an id search it is dropped (§5.7).
    assert_eq!(titles_of(&r), vec!["Matrix.1999.German.DL.1080p-GRP"]);
    // and a Godfather search does rename its own
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g3", "Der.Pate.1972.German.DL.1080p-GRP")]).await;
    let g = s.api(GODFATHER_SEARCH).await;
    assert!(titles_of(&g)[0].starts_with("The.Godfather."), "{:?}", titles_of(&g));
}

#[tokio::test]
async fn a_failing_text_search_does_not_fail_the_search() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "q", "The Godfather", &[]).await;
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p-GRP")]).await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("q", "Der Pate"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(titles_of(&r), vec!["The.Godfather.1972.1080p-GRP"]);
}

#[tokio::test]
async fn expansion_stops_when_the_indexer_is_nearly_out_of_queries() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    sqlx::query("UPDATE indexer SET queries_per_day = 10").execute(&s.app.state.db).await.unwrap();
    let day = predatarr::db::indexers::day_of(predatarr::now());
    sqlx::query("INSERT INTO indexer_usage (indexer_id, day, queries) VALUES (?, ?, 9)")
        .bind(s.indexer)
        .bind(day)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.invalidate_auth();
    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(text_searches(&s.upstream).await.is_empty(), "the last queries are for the *arr");
}

#[tokio::test]
async fn a_hunt_purge_by_id_also_removes_the_text_searches() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    s.api(GODFATHER_SEARCH).await;
    let rows = |db: &sqlx::SqlitePool| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM cache_entry WHERE kind = 'search'")
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(rows(&s.app.state.db).await, 3);
    let purged = predatarr::db::indexers::cache_purge_terms(&s.app.state.db, &[s.indexer], &["tmdb:238".to_owned()])
        .await
        .unwrap();
    assert_eq!(purged, 3);
    assert_eq!(rows(&s.app.state.db).await, 0);
}

#[tokio::test]
async fn blocking_an_alias_stops_the_renaming_and_the_text_search() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM media_title").fetch_one(&s.app.state.db).await.unwrap();
    sqlx::query("INSERT INTO title_alias (media_id, title, source, role, blocked, fetched_at) VALUES (?, 'der pate', 'manual', 'official', 1, 1)")
        .bind(id)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(titles_of(&r), vec!["Der.Pate.1972.German.DL.1080p-GRP"]);
    assert!(text_searches(&s.upstream).await.is_empty());
}

#[tokio::test]
async fn the_rename_log_keeps_only_the_newest_rows_per_instance() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[]).await;
    enable(&s, TitleRewrite::Log, &[godfather()]).await;
    for i in 0..250 {
        sqlx::query(
            "INSERT INTO title_rename_log (instance_id, media_id, at, applied, original, renamed)
             VALUES (?, NULL, 1, 0, ?, 'x')",
        )
        .bind(s.instance)
        .bind(format!("old {i}"))
        .execute(&s.app.state.db)
        .await
        .unwrap();
    }
    s.api(GODFATHER_SEARCH).await;
    s.app.state.titles.flush().await;
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT original FROM title_rename_log WHERE instance_id = ? ORDER BY id DESC")
            .bind(s.instance)
            .fetch_all(&s.app.state.db)
            .await
            .unwrap();
    assert_eq!(rows.len(), 200);
    assert_eq!(rows[0], "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP", "the new row is kept");
    assert_eq!(rows[199], "old 51", "the oldest go first");
    let (would,): (i64,) =
        sqlx::query_as("SELECT would_rename FROM title_stat").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!(would, 1, "the counters went out in the same flush");
}

#[tokio::test]
async fn counters_are_written_while_changes_keep_coming() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[]).await;
    enable(&s, TitleRewrite::Log, &[godfather()]).await;
    s.app.state.titles.start();
    s.api(GODFATHER_SEARCH).await;
    // A library that keeps changing (webhooks, refetches): a rebuild is always due.
    let written = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            predatarr::titles::changed();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let n: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM title_stat").fetch_one(&s.app.state.db).await.unwrap();
            if n > 0 {
                break;
            }
        }
    })
    .await;
    assert!(written.is_ok(), "the counters were never flushed");
}

// ---- what the extra searches bring (language-titles spec §7.3) -----------------------------------

async fn yield_rows(s: &Setup) -> Vec<serde_json::Value> {
    s.app.state.titles.flush().await;
    let r = s.app.send(get("/api/v1/titles/yield?days=30").cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body["rows"].as_array().unwrap().clone()
}

fn row<'a>(rows: &'a [serde_json::Value], source: &str) -> &'a serde_json::Value {
    rows.iter().find(|r| r["source"] == source).unwrap_or_else(|| panic!("{source}: {rows:?}"))
}

async fn put_yield_settings(s: &Setup, body: serde_json::Value) -> Resp {
    s.app
        .send(req(axum::http::Method::PUT, "/api/v1/titles/yield/settings").body(body.to_string()).cookie(&s.cookie))
        .await
}

#[tokio::test]
async fn extra_searches_are_counted_by_the_source_of_their_title_down_to_the_grab() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    Mock::given(method("GET"))
        .and(path("/files/g2.torrent"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/x-bittorrent")
                .set_body_bytes(b"d8:announce3:fooe".to_vec()),
        )
        .mount(&s.upstream)
        .await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;

    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(!r.raw.contains("predatarr_via"), "the marker never leaves predatarr");
    let rows = yield_rows(&s).await;
    let imdb = row(&rows, "imdb");
    assert_eq!(
        (imdb["queries"].as_i64(), imdb["fresh"].as_i64(), imdb["sent"].as_i64(), imdb["grabs"].as_i64()),
        (Some(1), Some(1), Some(1), Some(0)),
        "the German release came only through the German title"
    );
    let library = row(&rows, "library");
    assert_eq!(
        (library["queries"].as_i64(), library["fresh"].as_i64(), library["grabs"].as_i64()),
        (Some(1), Some(0), Some(0)),
        "the *arr's own title found nothing the id search had not"
    );
    assert_eq!((imdb["instance"].as_str(), imdb["indexer"].as_str()), (Some("radarr"), Some("mock")), "{imdb}");

    // The *arr grabs the German release: counted for the source, and once only.
    let german = r.raw.split("<item>").find(|i| i.contains("German")).unwrap();
    let link = german.split("<link>").nth(1).unwrap().split("</link>").next().unwrap();
    let dl = link[link.find("/torznab/").unwrap()..].to_owned();
    assert_eq!(s.app.send(get(&dl)).await.status, StatusCode::OK);
    assert_eq!(s.app.send(get(&dl)).await.status, StatusCode::OK, "a retry from the file copy");
    let rows = yield_rows(&s).await;
    assert_eq!(row(&rows, "imdb")["grabs"], 1);
    assert_eq!(row(&rows, "library")["grabs"], 0);
}

#[tokio::test]
async fn a_source_can_be_switched_off_and_the_settings_are_checked() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;

    let on = put_yield_settings(
        &s,
        json!({ "trim": false, "min_queries": 300, "min_grabs": 1, "window_days": 30, "off_sources": ["imdb"] }),
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.raw);
    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(text_searches(&s.upstream).await, vec!["The Godfather"], "the German title is not searched");

    for bad in [
        json!({ "trim": true, "min_queries": 5, "min_grabs": 1, "window_days": 30, "off_sources": [] }),
        json!({ "trim": true, "min_queries": 300, "min_grabs": 0, "window_days": 30, "off_sources": [] }),
        json!({ "trim": true, "min_queries": 300, "min_grabs": 1, "window_days": 400, "off_sources": [] }),
        json!({ "trim": true, "min_queries": 300, "min_grabs": 1, "window_days": 30, "off_sources": ["tvdb"] }),
        json!({ "trim": true }),
    ] {
        assert_eq!(put_yield_settings(&s, bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let anon = s.app.send(get("/api/v1/titles/yield")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.app.send(get("/api/v1/titles/yield?days=0").cookie(&s.cookie)).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn trimming_stops_a_source_that_never_paid_off_on_a_link_and_only_that() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(&s.upstream, "tmdbid", "238", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "Der Pate", &[item(&h, "g2", "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP")]).await;
    answer(&s.upstream, "q", "The Godfather", &[item(&h, "g1", "The.Godfather.1972.1080p.BluRay.x264-GRP")]).await;
    enable(&s, TitleRewrite::On, &[godfather()]).await;
    let db = &s.app.state.db;
    let today = predatarr::db::indexers::day_of(predatarr::now());
    let numbers = |source: &str, day: i64, queries: i64, grabs: i64| {
        let (instance, indexer, source) = (s.instance, s.indexer, source.to_owned());
        async move {
            sqlx::query(
                "INSERT INTO title_yield (instance_id, indexer_id, source, day, queries, grabs) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(instance)
            .bind(indexer)
            .bind(source)
            .bind(day)
            .bind(queries)
            .bind(grabs)
            .execute(db)
            .await
            .unwrap();
        }
    };
    // imdb: 400 searches in the window, nothing grabbed. library: 400 searches, one grab.
    numbers("imdb", today - 3, 400, 0).await;
    numbers("library", today - 3, 400, 1).await;

    // Off by default: nothing is stopped however the numbers look.
    let r = s.api(GODFATHER_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(text_searches(&s.upstream).await, vec!["Der Pate", "The Godfather"]);

    let on = put_yield_settings(
        &s,
        json!({ "trim": true, "min_queries": 300, "min_grabs": 1, "window_days": 30, "off_sources": [] }),
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.raw);
    let rows = yield_rows(&s).await;
    assert_eq!(
        (row(&rows, "imdb")["stopped"].clone(), row(&rows, "library")["stopped"].clone()),
        (json!(true), json!(false))
    );
    // A search that is not cached yet: the hunt purge makes it run again.
    sqlx::query("DELETE FROM cache_entry").execute(db).await.unwrap();
    s.app.state.indexers.invalidate_auth();
    let before = text_searches(&s.upstream).await.len();
    s.api(&format!("{GODFATHER_SEARCH}&year=1972")).await;
    let after = text_searches(&s.upstream).await;
    assert_eq!(after[before..], ["The Godfather"], "the German title is no longer searched on this link");

    // Numbers outside the window do not count: the source is tried again.
    sqlx::query("DELETE FROM title_yield").execute(db).await.unwrap();
    numbers("imdb", today - 60, 400, 0).await;
    s.app.state.titles.refresh_trim().await.unwrap();
    assert!(!s.app.state.titles.skips(s.instance, s.indexer, "imdb"));
}

// ---- a group left out after an upgrade loop (indexer-proxy spec §5.10) ---------------------------

#[tokio::test]
async fn a_group_left_out_for_a_title_is_dropped_for_that_title_only_until_it_is_lifted() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(
        &s.upstream,
        "cat",
        "2000,2040",
        &[
            item(&h, "a", "The.Godfather.1972.1080p.BluRay.x264-GRP"),
            item(&h, "b", "The.Godfather.1972.720p.BluRay.x264-OTHER"),
            item(&h, "c", "The.Matrix.1999.1080p.BluRay.x264-GRP"),
            item(&h, "d", "Godfather.Unknown.Title.Without.Marker"),
        ],
    )
    .await;
    enable(&s, TitleRewrite::Off, &[godfather(), matrix()]).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    // The Godfather (arr id 1) looped on releases of GRP; nothing is left out yet.
    let all = s.api(RSS).await;
    assert_eq!(titles_of(&all).len(), 4, "{}", all.raw);

    predatarr::db::group_block::put(db, (s.instance, "movie", 1, "grp"), 7, 3, now, now + 3600).await.unwrap();
    s.app.state.titles.forget_blocks();
    let r = s.api(RSS).await;
    assert_eq!(
        titles_of(&r),
        vec![
            "The.Godfather.1972.720p.BluRay.x264-OTHER",
            "The.Matrix.1999.1080p.BluRay.x264-GRP",
            "Godfather.Unknown.Title.Without.Marker",
        ],
        "only GRP's release of that title goes: other groups, other titles and unreadable names stay"
    );
    // The request detail says which and why.
    let d = s.last_arr_request().await;
    let dropped: Vec<_> = d["releases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["decision"] == "filtered" && x["rule"] == "blocked_group")
        .map(|x| x["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(dropped, vec!["The.Godfather.1972.1080p.BluRay.x264-GRP"], "{d}");

    // Lifted: back at the next request. An expired block does nothing either.
    let list = s.app.send(get(&format!("/api/v1/instances/{}/group-blocks", s.instance)).cookie(&s.cookie)).await;
    let id = list.body["items"][0]["id"].as_i64().unwrap_or_else(|| panic!("{}", list.raw));
    let lifted =
        s.app.send(req(axum::http::Method::DELETE, &format!("/api/v1/group-blocks/{id}")).cookie(&s.cookie)).await;
    assert_eq!(lifted.status, StatusCode::NO_CONTENT, "{}", lifted.raw);
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4);
    predatarr::db::group_block::put(db, (s.instance, "movie", 1, "grp"), 7, 3, now - 7200, now - 3600).await.unwrap();
    s.app.state.titles.forget_blocks();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4, "a block that ended is not applied");
}

// ---- a release an import already showed to be no fix (indexer-proxy spec §5.12) ------------------

#[tokio::test]
async fn a_release_imported_without_a_fix_is_not_offered_again_while_the_item_still_violates() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(
        &s.upstream,
        "cat",
        "2000,2040",
        &[
            item(&h, "a", "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP"),
            item(&h, "b", "The Godfather 1972 German DL 1080p BluRay x264-GRP"),
            item(&h, "c", "The.Godfather.1972.German.DL.PROPER.1080p.BluRay.x264-GRP"),
            item(&h, "d", "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP"),
        ],
    )
    .await;
    enable(&s, TitleRewrite::Off, &[godfather(), matrix()]).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    // The Godfather has a file without German audio; its finding opened an hour ago.
    let item_id: i64 = sqlx::query_scalar(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, 1, ?) RETURNING id",
    )
    .bind(s.instance)
    .bind(now)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, 'violation', 4, 0, ?)",
    )
    .bind(item_id)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at) VALUES (?, ?, 4, ?)")
        .bind(item_id)
        .bind(s.instance)
        .bind(now - 3600)
        .execute(db)
        .await
        .unwrap();
    let all = s.api(RSS).await;
    assert_eq!(titles_of(&all).len(), 4, "{}", all.raw);

    // A hunt's grab imported the GRP release and the film still lacks German audio.
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at, release, kinds, audio)
         VALUES (?, ?, 'ix', ?, 'no_fix', ?, 'The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP', 4, 'eng')",
    )
    .bind(s.instance)
    .bind(item_id)
    .bind(now - 600)
    .bind(now - 300)
    .execute(db)
    .await
    .unwrap();
    s.app.state.titles.forget_blocks();
    let r = s.api(RSS).await;
    assert_eq!(
        titles_of(&r),
        vec![
            "The.Godfather.1972.German.DL.PROPER.1080p.BluRay.x264-GRP",
            "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP"
        ],
        "the same name goes, however it is punctuated; a PROPER and another film stay"
    );
    let d = s.last_arr_request().await;
    let dropped: Vec<_> = d["releases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["decision"] == "filtered" && x["rule"] == "imported_without_fix")
        .map(|x| x["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(dropped.len(), 2, "{d}");
    // The AI API's count of what the kept request details say, and the newest of one rule.
    let counted = predatarr::db::indexers::arr_release_decisions(db, Some(s.instance), now - 60).await.unwrap();
    let by_rule = |rule: Option<&str>| counted.iter().filter(|c| c.1.as_deref() == rule).map(|c| c.3).sum::<i64>();
    assert_eq!((by_rule(Some("imported_without_fix")), by_rule(None)), (2, 6), "{counted:?}");
    let newest =
        predatarr::db::indexers::arr_release_samples(db, None, now - 60, "imported_without_fix", 1).await.unwrap();
    assert_eq!(newest.len(), 1);
    assert!(newest[0].4.starts_with("The"), "{newest:?}");
    assert!(predatarr::db::indexers::arr_release_decisions(db, Some(s.instance + 1), 0).await.unwrap().is_empty());

    let refresh = || s.app.state.titles.forget_blocks();
    // The file is gone: the same release may fill the item again.
    sqlx::query("UPDATE finding SET status = 'missing', kinds = 1 WHERE item_id = ?")
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    refresh();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4, "a missing item takes any release");
    sqlx::query("UPDATE finding SET status = 'violation', kinds = 4 WHERE item_id = ?")
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    refresh();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 2);

    // The finding closed and a new one opened after that import: it says nothing about this one.
    sqlx::query("UPDATE item_outcome SET opened_at = ? WHERE item_id = ?")
        .bind(now - 100)
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    refresh();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4, "an import from before the finding does not count");
    sqlx::query("UPDATE item_outcome SET opened_at = ? WHERE item_id = ?")
        .bind(now - 3600)
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    // Fixed since: nothing is left out for an item that meets its target.
    sqlx::query("UPDATE finding SET status = 'ok', kinds = 0 WHERE item_id = ?")
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    refresh();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4);
    sqlx::query("UPDATE finding SET status = 'violation', kinds = 4 WHERE item_id = ?")
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();

    // Too long ago: offered once more.
    let old = now - predatarr::hunt::loops::UNFIXING_SECS - 60;
    sqlx::query("UPDATE item_outcome SET opened_at = ? WHERE item_id = ?")
        .bind(old - 60)
        .bind(item_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE grab SET grabbed_at = ? WHERE item_id = ?").bind(old).bind(item_id).execute(db).await.unwrap();
    refresh();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 4, "an import older than 90 days no longer counts");
}

#[tokio::test]
async fn a_release_whose_download_was_removed_as_no_upgrade_is_not_offered_again() {
    let s = setup().await;
    let h = s.upstream.uri();
    let (godfather_name, matrix_name) =
        ("The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP", "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP");
    answer(
        &s.upstream,
        "cat",
        "2000,2040",
        &[
            item(&h, "a", godfather_name),
            item(&h, "b", matrix_name),
            item(&h, "c", "The.Matrix.1999.German.DL.2160p.UHD.BluRay.x265-GRP"),
        ],
    )
    .await;
    enable(&s, TitleRewrite::Off, &[godfather(), matrix()]).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    let titles = &s.app.state.titles;
    let instance = s.instance;
    let removal = |title: &'static str, reason: &'static str, state: &'static str, at: i64| async move {
        sqlx::query(
            "INSERT INTO queue_action (instance_id, group_key, queue_ids_json, title, action, reason, state, trigger,
                                       created_at, updated_at, finished_at)
             VALUES (?, ?, '[]', ?, 'remove', ?, ?, 'auto', ?, ?, ?)",
        )
        .bind(instance)
        .bind(format!("{title}{reason}{state}{at}"))
        .bind(title)
        .bind(reason)
        .bind(state)
        .bind(at)
        .bind(at)
        .bind(at)
        .execute(db)
        .await
        .unwrap();
        titles.forget_blocks();
    };
    // Removals that say nothing about the release: one only proposed, one that could not be
    // imported (another upload of the name may), a failed download, one from too long ago.
    removal(godfather_name, "not_upgrade", "proposed", now - 60).await;
    removal(godfather_name, "unimportable", "done", now - 60).await;
    removal(matrix_name, "failed", "done", now - 60).await;
    removal(matrix_name, "pending_not_upgrade", "done", now - predatarr::hunt::loops::REMOVED_SECS - 60).await;
    assert_eq!(titles_of(&s.api(RSS).await).len(), 3);

    // Judged no upgrade, once finished and once while still downloading.
    removal(godfather_name, "not_upgrade", "done", now - 60).await;
    removal(matrix_name, "pending_not_upgrade", "done", now - 60).await;
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), vec!["The.Matrix.1999.German.DL.2160p.UHD.BluRay.x265-GRP"], "{}", r.raw);
    let d = s.last_arr_request().await;
    let dropped = d["releases"].as_array().unwrap().iter().filter(|x| x["rule"] == "removed_no_upgrade").count();
    assert_eq!(dropped, 2, "{d}");

    // An instance that does not blocklist what it removes gets a finished download's release again;
    // one removed while downloading is always blocklisted, so it stays out.
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into()],
        queue_blocklist: false,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.forget_blocks();
    assert_eq!(
        titles_of(&s.api(RSS).await),
        vec![godfather_name, "The.Matrix.1999.German.DL.2160p.UHD.BluRay.x265-GRP"]
    );
}

#[tokio::test]
async fn the_release_a_violating_item_already_has_is_not_offered_to_it_again() {
    let s = setup().await;
    let h = s.upstream.uri();
    let (godfather_name, matrix_name) =
        ("The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP", "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP");
    answer(&s.upstream, "cat", "2000,2040", &[item(&h, "a", godfather_name), item(&h, "b", matrix_name)]).await;
    enable(&s, TitleRewrite::Off, &[godfather(), matrix()]).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    // Both films have the file these releases would bring; only The Godfather violates its target.
    for (arr_id, title, release, status, kinds) in
        [(1, "The Godfather", godfather_name, "violation", 4), (2, "The Matrix", matrix_name, "ok", 0)]
    {
        let item_id: i64 = sqlx::query_scalar(
            "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, file_json, synced_at)
             VALUES (?, 'movie', ?, ?, ?, 1, 1, ?, ?) RETURNING id",
        )
        .bind(s.instance)
        .bind(arr_id)
        .bind(title)
        .bind(title.to_lowercase())
        .bind(json!({ "release_name": release }).to_string())
        .bind(now)
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, ?, ?, 0, ?)")
            .bind(item_id)
            .bind(status)
            .bind(kinds)
            .bind(now)
            .execute(db)
            .await
            .unwrap();
    }
    s.app.state.titles.forget_blocks();
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), vec![matrix_name], "an item that meets its target is the *arr's to upgrade: {}", r.raw);
    let d = s.last_arr_request().await;
    let rule = d["releases"].as_array().unwrap().iter().find(|x| x["title"] == godfather_name).unwrap();
    assert_eq!((rule["decision"].as_str(), rule["rule"].as_str()), (Some("filtered"), Some("imported_without_fix")));

    // Another file since, or none: the release is offered again.
    sqlx::query("UPDATE item SET file_json = ? WHERE arr_id = 1")
        .bind(json!({ "release_name": "The.Godfather.1972.1080p.WEB.x264-OTHER" }).to_string())
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.forget_blocks();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 2);
}

#[tokio::test]
async fn a_download_without_a_file_to_import_takes_its_name_out_when_it_is_a_disc_or_came_empty_twice() {
    let s = setup().await;
    let h = s.upstream.uri();
    let (disc, encode) =
        ("The.Matrix.1999.German.DL.1080p.BluRay.AVC-GRP", "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP");
    answer(&s.upstream, "cat", "2000,2040", &[item(&h, "a", disc), item(&h, "b", encode)]).await;
    enable(&s, TitleRewrite::Off, &[godfather(), matrix()]).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    let titles = &s.app.state.titles;
    let instance = s.instance;
    let empty = |title: &'static str, n: i64| async move {
        let detail = json!({ "messages": [format!("No files found are eligible for import in /downloads/{title}")] });
        sqlx::query(
            "INSERT INTO queue_action (instance_id, group_key, queue_ids_json, title, action, reason, detail_json, state,
                                       trigger, created_at, updated_at, finished_at)
             VALUES (?, ?, '[]', ?, 'remove', 'unimportable', ?, 'done', 'auto', ?, ?, ?)",
        )
        .bind(instance)
        .bind(format!("{title}{n}"))
        .bind(title)
        .bind(detail.to_string())
        .bind(now - 60)
        .bind(now - 60)
        .bind(now - 60)
        .execute(db)
        .await
        .unwrap();
        titles.forget_blocks();
    };
    // Once each: the disc's name says why nothing could be imported; the encode may have been one
    // bad upload.
    empty(disc, 1).await;
    empty(encode, 1).await;
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), vec![encode], "{}", r.raw);
    let d = s.last_arr_request().await;
    let gone = d["releases"].as_array().unwrap().iter().find(|x| x["title"] == disc).unwrap();
    assert_eq!((gone["decision"].as_str(), gone["rule"].as_str()), (Some("filtered"), Some("removed_no_files")));
    // A second download of the encode came as empty.
    empty(encode, 2).await;
    assert_eq!(titles_of(&s.api(RSS).await), Vec::<String>::new());

    // An instance that does not blocklist what it removes gets both again.
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into()],
        queue_blocklist: false,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.forget_blocks();
    assert_eq!(titles_of(&s.api(RSS).await).len(), 2);
}

/// The upstream searches that carried a `q`, with their season and episode.
async fn text_searches_with_episode(server: &MockServer) -> Vec<(String, Option<String>, Option<String>)> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api")
        .filter_map(|r| {
            let get = |n: &str| r.url.query_pairs().find(|(k, _)| k == n).map(|(_, v)| v.into_owned());
            Some((get("q")?, get("season"), get("ep")))
        })
        .collect()
}

#[tokio::test]
async fn an_anime_search_keeps_its_episode_number_in_the_german_searches() {
    let s = setup().await;
    let (db, now) = (&s.app.state.db, predatarr::now());
    sqlx::query("UPDATE instance SET kind = 'sonarr' WHERE id = ?").bind(s.instance).execute(db).await.unwrap();
    let series = LibraryTitle {
        kind: MediaKind::Series,
        arr_id: 7,
        tvdb_id: Some(267_440),
        tmdb_id: None,
        imdb_id: None,
        title: "Attack on Titan".into(),
        year: Some(2013),
        original_lang: Some("Japanese".into()),
        ..godfather()
    };
    tdb::replace_library(db, s.instance, &[series], now).await.unwrap();
    let id: i64 = sqlx::query_scalar("SELECT id FROM media_title WHERE tvdb_id = 267440").fetch_one(db).await.unwrap();
    let found = [FoundAlias {
        media_id: id,
        title: "Angriff auf die Titanen".into(),
        role: "official",
        region: Some("DE".into()),
        lang: "de",
    }];
    tdb::replace_source_aliases(db, "imdb", &[id], &found, now).await.unwrap();
    // Sonarr's episode 4 of the series is S01E04.
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, series_arr_id, season, episode, absolute_episode, title,
                           sort_title, monitored, available, tvdb_id, synced_at)
         VALUES (?, 'episode', 70, 7, 1, 4, 4, 'Attack on Titan', 'attack on titan', 1, 1, 267440, ?)",
    )
    .bind(s.instance)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into()],
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();

    // Sonarr's anime search: the absolute number as the text, no season.
    let r = s.api("t=tvsearch&cat=5070&extended=1&offset=0&limit=100&tvdbid=267440&q=04").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let one =
        |q: &str, se: Option<&str>, ep: Option<&str>| (q.to_owned(), se.map(str::to_owned), ep.map(str::to_owned));
    // The extra searches run side by side: their order is the indexer's.
    let mut sent = text_searches_with_episode(&s.upstream).await;
    sent.sort();
    assert_eq!(
        sent,
        vec![
            one("04", None, None),
            one("Angriff auf die Titanen", Some("1"), Some("4")),
            one("Angriff auf die Titanen 04", None, None),
            one("Attack on Titan", Some("1"), Some("4")),
        ],
        "the German searches keep the episode, within the default budget of three"
    );
}
