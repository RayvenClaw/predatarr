//! What MULTi means on an indexer (indexer-proxy spec §5.13): the *arr are told the languages of each MULTi
//! release, by a `language` attribute per language.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use predatarr::settings::InstanceSettings;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=238&imdbid=0068646";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

const PLAIN: &str = "The.Godfather.1972.1080p.BluRay.x264-GRP";
const MULTI: &str = "The.Godfather.1972.MULTi.1080p.BluRay.x264-GRP";
const MULTI_GERMAN: &str = "The.Godfather.1972.MULTi.German.1080p.BluRay.x264-GRP";
const MULTI_TOLD: &str = "The.Godfather.1972.MULTi.720p.BluRay.x264-GRP";
const MULTI_OTHER: &str = "Unknown.Movie.2020.MULTi.1080p.BluRay.x264-GRP";

async fn mount(s: &Setup) {
    let h = s.upstream.uri();
    let item = |i: usize, title: &str, more: &str| {
        format!(
            r#"<item><title>{title}</title><guid>m{i}</guid><link>{h}/files/1.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>2040</category>
<torznab:attr name="category" value="2040"/>{more}</item>"#
        )
    };
    let told = r#"<torznab:attr name="language" value="Italian"/>"#;
    let items: String = [(PLAIN, ""), (MULTI, ""), (MULTI_GERMAN, ""), (MULTI_TOLD, told), (MULTI_OTHER, "")]
        .iter()
        .enumerate()
        .map(|(i, (title, more))| item(i, title, more))
        .collect();
    let feed: ResponseTemplate = xml(format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
<torznab:response offset="0" total="5"/>{items}</channel></rss>"#
    ));
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed)
        .with_priority(1)
        .mount(&s.upstream)
        .await;
}

/// The Godfather in the library, in Japanese for once: English is what the *arr assume anyway.
async fn library(s: &Setup) {
    let db = &s.app.state.db;
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, quality_profile_id,
                           original_lang_raw, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, 1, 1, 'Japanese', 0)",
    )
    .bind(s.instance)
    .execute(db)
    .await
    .unwrap();
    let godfather = LibraryTitle {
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
    };
    predatarr::db::titles::replace_library(db, s.instance, &[godfather], 0).await.unwrap();
}

async fn means(s: &Setup, languages: Value) -> Resp {
    let body = json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true,
                       "multi_languages": languages });
    s.app
        .send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(body.to_string()).cookie(&s.cookie))
        .await
}

/// The `language` attributes of the release with this title in a feed.
fn languages(feed: &Resp, title: &str) -> Vec<String> {
    let item = feed.raw.split("<item>").find(|i| i.contains(title)).unwrap_or_else(|| panic!("{title}: {}", feed.raw));
    item.split("name=\"language\" value=\"").skip(1).map(|r| r[..r.find('"').unwrap()].to_owned()).collect()
}

#[tokio::test]
async fn a_search_says_which_languages_multi_means() {
    let s = setup().await;
    mount(&s).await;
    library(&s).await;
    let none: [&str; 0] = [];
    let before = s.api(SEARCH).await;
    assert_eq!(languages(&before, MULTI), none, "nothing set, nothing said");

    // Changed at once, though the answer is in the cache.
    let set = means(&s, json!(["$original", "fre"])).await;
    assert_eq!(
        (set.status, &set.body["multi_languages"]),
        (StatusCode::OK, &json!(["$original", "fra"])),
        "{}",
        set.raw
    );
    let feed = s.api(SEARCH).await;
    assert_eq!(languages(&feed, MULTI), ["Japanese", "French"]);
    assert_eq!(languages(&feed, PLAIN), none, "not a MULTi release");
    assert_eq!(languages(&feed, MULTI_GERMAN), none, "its name names another language");
    assert_eq!(languages(&feed, MULTI_TOLD), ["Italian"], "the indexer said it itself");
    let detail = s.last_arr_request().await;
    let note = |title: &str| {
        detail["releases"].as_array().unwrap().iter().find(|r| r["title"] == title).unwrap()["note"].clone()
    };
    assert_eq!((note(MULTI), note(PLAIN)), (json!("multi_languages"), Value::Null), "{detail}");

    // The combined entry, which is what the *arr really use, says the same.
    let url = format!("/torznab/{}/torrent/api?{SEARCH}&apikey={}", s.instance, s.proxy_key);
    assert_eq!(languages(&s.app.send(get(&url)).await, MULTI), ["Japanese", "French"]);

    assert_eq!(means(&s, Value::Null).await.body["multi_languages"], json!(["$original", "fra"]), "left out, it stays");
    assert_eq!(means(&s, json!([])).await.body["multi_languages"], json!([]));
    assert_eq!(languages(&s.api(SEARCH).await, MULTI), none);
}

#[tokio::test]
async fn a_feed_says_it_where_the_original_language_is_known_or_not_needed() {
    let s = setup().await;
    mount(&s).await;
    library(&s).await;
    means(&s, json!(["$original", "fra"])).await;
    let none: [&str; 0] = [];
    // Without language titles no release of a feed names a library item: French alone would deny the original.
    assert_eq!(languages(&s.api(RSS).await, MULTI), none);
    means(&s, json!(["eng", "fra"])).await;
    let feed = s.api(RSS).await;
    assert_eq!(languages(&feed, MULTI), ["English", "French"]);
    assert_eq!(languages(&feed, MULTI_OTHER), ["English", "French"]);

    titles_on(&s).await;
    means(&s, json!(["$original", "fra"])).await;
    let feed = s.api(RSS).await;
    assert_eq!(languages(&feed, MULTI), ["Japanese", "French"]);
    assert_eq!(languages(&feed, MULTI_OTHER), none, "not in the library");
}

async fn titles_on(s: &Setup) {
    let settings = InstanceSettings { titles_enabled: true, ..InstanceSettings::default() };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
}

#[tokio::test]
async fn a_setting_that_says_nothing_or_is_no_language_is_refused() {
    let s = setup().await;
    for bad in [json!(["$original"]), json!(["fra", "fre"]), json!(["klingon"]), json!("fra")] {
        let r = means(&s, bad.clone()).await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.raw);
    }
}
