//! Dub availability through the proxy: what counts as evidence, what leaves the hunt and what
//! brings it back (docs/specs/dub-availability.md).

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use predatarr::db::dubs as dubs_db;
use predatarr::db::hunts as hdb;
use predatarr::db::library::{self as lib_db, CacheRow};
use predatarr::lang::parse_track_list;
use predatarr::rules::{FileEvidence, QualityInfo};
use predatarr::settings::{DubMode, FilterMode, InstanceSettings};
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=238&imdbid=0068646";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";
const SEASON_2: &str = "t=tvsearch&cat=5000,5040&extended=1&offset=0&limit=100&tvdbid=81189&season=2";

/// `query` under another cache key: the answer comes from the indexer again.
fn fresh(query: &str, limit: u32) -> String {
    query.replace("limit=100", &format!("limit={limit}"))
}

const ENGLISH: &str = "The.Godfather.1972.1080p.BluRay.x264-GRP";
const GERMAN: &str = "The.Godfather.1972.German.1080p.BluRay.x264-GRP";

fn rel(host: &str, guid: &str, title: &str) -> String {
    format!(
        r#"<item><title>{title}</title><guid>{guid}</guid><link>{host}/files/1.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>2040</category>
<enclosure url="{host}/files/1.torrent?apikey={UPSTREAM_KEY}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2040"/></item>"#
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

async fn answer(server: &MockServer, mode: &str, titles: &[&str]) {
    let h = server.uri();
    let items: Vec<String> = titles.iter().enumerate().map(|(i, t)| rel(&h, &format!("g{i}{t}"), t)).collect();
    answer_with(server, mode, &items).await;
}

async fn answer_with(server: &MockServer, mode: &str, items: &[String]) {
    server.reset().await;
    mount_ok(server).await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", mode))
        .respond_with(feed(items))
        .with_priority(1)
        .mount(server)
        .await;
}

/// `item` with the id of [`series`]' Dark, which its name alone (`Dark S2`) does not say for sure.
fn with_id(item: &str) -> String {
    item.replace("</item>", r#"<torznab:attr name="tvdbid" value="81189"/></item>"#)
}

/// A profile that scores German, so that only dubs can stand in the hunt's way.
fn cache(now: i64) -> CacheRow {
    CacheRow {
        languages_json: json!([{ "id": 1, "name": "English" }, { "id": 4, "name": "German" }]).to_string(),
        profiles_json: json!([{
            "id": 1, "name": "Any", "upgradeAllowed": true, "cutoff": 3,
            "minFormatScore": 0, "cutoffFormatScore": 1000, "minUpgradeFormatScore": 1,
            "language": { "id": -1, "name": "Any" },
            "items": [ { "quality": { "id": 3, "name": "WEBDL-1080p", "resolution": 1080 }, "allowed": true, "items": [] },
                       { "quality": { "id": 7, "name": "Bluray-1080p", "resolution": 1080 }, "allowed": true, "items": [] } ],
            "formatItems": [ { "format": 1, "score": 1000 } ]
        }])
        .to_string(),
        custom_formats_json: json!([{ "id": 1, "name": "German", "specifications": [ {
            "implementation": "LanguageSpecification", "negate": false, "required": true,
            "fields": [ { "name": "value", "value": 4 } ] } ] }])
        .to_string(),
        tags_json: "[]".into(),
        media_mgmt_json: json!({ "importExtraFiles": false, "extraFileExtensions": "" }).to_string(),
        indexers_json: "[]".into(),
        limits_json: "{}".into(),
        fetched_at: now,
    }
}

fn file(audio: &str, cutoff_not_met: bool) -> String {
    serde_json::to_string(&FileEvidence {
        quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
        audio: Some(parse_track_list(audio)),
        cf_score: 0,
        cutoff_not_met,
        scored: true,
        ..FileEvidence::default()
    })
    .unwrap()
}

async fn settings(s: &Setup, dub_mode: DubMode) {
    let settings = InstanceSettings {
        filter_mode: FilterMode::On,
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        dub_mode,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    s.app.state.titles.rebuild().await.unwrap();
}

/// A target that asks for German and keeps hunting until it has it.
async fn target(s: &Setup, quality: Value) {
    let t = s
        .app
        .send(
            post(
                "/api/v1/targets",
                json!({ "name": "German", "accept": [{ "audio": { "any_of": ["deu"] } }], "quality": quality }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(t.status, StatusCode::CREATED, "{}", t.raw);
    let a = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{}/assignments", s.instance))
                .body(json!({ "default_target_id": t.body["id"], "overrides": [] }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.raw);
}

const AUDIO_ONLY: fn() -> Value = || json!({ "use_arr_cutoff": false });

/// The Godfather with an English file, a target that wants German, and everything switched on.
async fn movie(s: &Setup, quality: Value, cutoff_not_met: bool) {
    let (db, now) = (&s.app.state.db, predatarr::now());
    lib_db::put_cache(db, s.instance, &cache(now)).await.unwrap();
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, quality_profile_id,
                           original_lang, original_lang_raw, file_json, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, 1, 1, 'eng', 'English', ?, ?)",
    )
    .bind(s.instance)
    .bind(file("eng", cutoff_not_met))
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    let title = LibraryTitle {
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
    predatarr::db::titles::replace_library(db, s.instance, &[title], now).await.unwrap();
    target(s, quality).await;
    settings(s, DubMode::On).await;
}

async fn media_id(s: &Setup) -> i64 {
    sqlx::query_scalar("SELECT id FROM media_title").fetch_one(&s.app.state.db).await.unwrap()
}

/// Days of searches on record for a scope, after the pending ones are written.
async fn days(s: &Setup, season: i64) -> i64 {
    s.app.state.dubs.flush().await;
    sqlx::query_scalar("SELECT days FROM dub_search WHERE season = ?")
        .bind(season)
        .fetch_optional(&s.app.state.db)
        .await
        .unwrap()
        .unwrap_or(0)
}

async fn seen(s: &Setup) -> Vec<(i64, String)> {
    s.app.state.dubs.flush().await;
    sqlx::query_as("SELECT season, lang FROM dub_seen ORDER BY season, lang").fetch_all(&s.app.state.db).await.unwrap()
}

async fn set_days(s: &Setup, days: i64) {
    sqlx::query("UPDATE dub_search SET days = ?").bind(days).execute(&s.app.state.db).await.unwrap();
}

/// `(blocked_reason, warnings_json)` after a fresh evaluation.
async fn evaluated(s: &Setup) -> (Option<String>, String) {
    s.app.state.hunt.evaluate(s.instance).await.unwrap();
    sqlx::query_as("SELECT blocked_reason, warnings_json FROM finding LIMIT 1")
        .fetch_one(&s.app.state.db)
        .await
        .unwrap()
}

async fn candidates(s: &Setup) -> usize {
    hdb::candidates(&s.app.state.db, s.instance, predatarr::now()).await.unwrap().len()
}

#[tokio::test]
async fn a_link_left_out_of_language_titles_proves_nothing_about_a_dub() {
    let s = setup_with(serde_json::json!({ "titles_expand": false })).await;
    movie(&s, AUDIO_ONLY(), false).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;

    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(days(&s, -1).await, 0, "the release may hide under a title this link never asked for");
}

#[tokio::test]
async fn searches_that_find_no_german_leave_the_item_out_and_one_release_brings_it_back() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;

    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(days(&s, -1).await, 1, "a working search counts");
    assert_eq!(seen(&s).await, [(-1, "eng".to_owned())]);
    assert_eq!(evaluated(&s).await.0, None, "one day proves nothing");
    assert_eq!(candidates(&s).await, 1);

    set_days(&s, 3).await;
    assert_eq!(evaluated(&s).await.0.as_deref(), Some("no_dub"));
    assert_eq!(candidates(&s).await, 0, "no search is spent on it");

    // An RSS poll is enough: no search, and the title index names the item.
    answer(&s.upstream, "movie", &[GERMAN]).await;
    let r = s.api(RSS).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(seen(&s).await, [(-1, "deu".to_owned()), (-1, "eng".to_owned())]);
    assert_eq!(evaluated(&s).await.0, None, "the release ends it");
    assert_eq!(candidates(&s).await, 1);
}

#[tokio::test]
async fn a_search_that_cannot_tell_does_not_count() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;

    // Nothing came back: the search may not work for this title at all.
    answer(&s.upstream, "movie", &[]).await;
    s.api(SEARCH).await;
    assert_eq!(days(&s, -1).await, 0, "an empty answer");

    // A MULTi from an indexer whose multi-language setting is unknown may be anything.
    answer(&s.upstream, "movie", &[ENGLISH, "The.Godfather.1972.MULTi.1080p.BluRay.x264-GRP"]).await;
    s.api(&fresh(SEARCH, 51)).await;
    assert_eq!(days(&s, -1).await, 0, "an unsure release");

    // The indexer failed, and nothing old can stand in for it.
    s.upstream.reset().await;
    mount_ok(&s.upstream).await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    s.api(&fresh(SEARCH, 52)).await;
    assert_eq!(days(&s, -1).await, 0, "a failed indexer");
}

/// The combined entry's URL for `query`.
fn combined(s: &Setup, query: &str) -> String {
    format!("/torznab/{}/torrent/api?{query}&apikey={}", s.instance, s.proxy_key)
}

/// A torrent indexer linked to the instance beside the first, answering `t=movie` with `status`.
async fn failing_indexer(s: &Setup, status: u16) -> MockServer {
    let up = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(ResponseTemplate::new(status))
        .with_priority(1)
        .mount(&up)
        .await;
    mount_ok(&up).await;
    let body = json!({ "name": format!("failing-{status}"), "protocol": "torrent", "base_url": up.uri(),
                       "allow_http": true, "api_key": UPSTREAM_KEY });
    let created = s.app.send(post("/api/v1/indexers", body).cookie(&s.cookie)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let id = created.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/instances/{}/indexers/{id}", s.instance);
    let linked = s.app.send(req(Method::PUT, &path).body("{}".to_owned()).cookie(&s.cookie)).await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    up
}

#[tokio::test]
async fn an_indexer_that_keeps_failing_does_not_stop_searches_from_counting() {
    // One indexer rate limited most of the day voided nearly every search through the combined
    // entry, so the days never added up.
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    let _limited = failing_indexer(&s, 429).await;
    let r = s.app.send(get(&combined(&s, SEARCH))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(days(&s, -1).await, 1, "one indexer answered, one failed: the search counts");

    // More indexers failed than answered: it proves too little.
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    let _limited = failing_indexer(&s, 429).await;
    let _down = failing_indexer(&s, 500).await;
    let r = s.app.send(get(&combined(&s, SEARCH))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(days(&s, -1).await, 0, "two of three failed");
}

#[tokio::test]
async fn searches_only_count_when_german_titles_were_searched_too() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    let settings = InstanceSettings {
        filter_mode: FilterMode::On,
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_expand: false,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    s.api(SEARCH).await;
    assert_eq!(days(&s, -1).await, 0);
    assert_eq!(seen(&s).await.len(), 1, "what was seen still counts");
}

/// The test profile with HDTV-720p listed and not allowed, or with it allowed.
async fn hdtv(s: &Setup, allowed: bool) {
    let mut c = cache(predatarr::now());
    let mut profiles: Value = serde_json::from_str(&c.profiles_json).unwrap();
    let hd = json!({ "quality": { "id": 4, "name": "HDTV-720p", "resolution": 720 }, "allowed": allowed, "items": [] });
    profiles[0]["items"].as_array_mut().unwrap().insert(0, hd);
    c.profiles_json = profiles.to_string();
    lib_db::put_cache(&s.app.state.db, s.instance, &c).await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

#[tokio::test]
async fn a_dub_the_profile_refuses_parks_the_item_with_the_reason() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    hdtv(&s, false).await;
    // German is out there, but only in a quality the profile does not allow.
    answer(&s.upstream, "movie", &[ENGLISH, "The.Godfather.1972.German.720p.HDTV.x264-GRP"]).await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    s.app.state.dubs.flush().await;
    let rule: Option<String> =
        sqlx::query_scalar("SELECT rule FROM dub_refusal WHERE lang = 'deu'").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!(rule.as_deref(), Some("quality_not_allowed"));
    assert_eq!(evaluated(&s).await.0.as_deref(), Some("dub_refused_quality"));
    assert_eq!(candidates(&s).await, 0, "no search is spent on it");

    // The reason reaches the API with what to change.
    let items = s.app.send(get("/api/v1/items?status=violation").cookie(&s.cookie)).await;
    assert_eq!(items.status, StatusCode::OK, "{}", items.raw);
    assert!(items.raw.contains("dub_refused_quality"), "{}", items.raw);

    // A release the profile can take ends it.
    answer(&s.upstream, "movie", &[GERMAN]).await;
    s.api(RSS).await;
    s.app.state.dubs.flush().await;
    assert_eq!(evaluated(&s).await.0, None, "the profile can take this one");
    assert_eq!(candidates(&s).await, 1);
    // A refusal after that changes nothing.
    answer(&s.upstream, "movie", &[ENGLISH, "The.Godfather.1972.German.720p.HDTV.x264-OTHER"]).await;
    s.api(&fresh(SEARCH, 54)).await;
    s.app.state.dubs.flush().await;
    assert_eq!(evaluated(&s).await.0, None);

    // A change to the profile forgets what it judged: hunted again.
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    hdtv(&s, false).await;
    answer(&s.upstream, "movie", &[ENGLISH, "The.Godfather.1972.German.720p.HDTV.x264-GRP"]).await;
    s.api(SEARCH).await;
    s.app.state.dubs.flush().await;
    assert_eq!(evaluated(&s).await.0.as_deref(), Some("dub_refused_quality"));
    hdtv(&s, true).await;
    assert_eq!(evaluated(&s).await.0, None);
    assert_eq!(candidates(&s).await, 1);
}

#[tokio::test]
async fn a_quality_problem_stays_in_the_hunt() {
    let s = setup().await;
    movie(&s, json!({ "use_arr_cutoff": true }), true).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    s.api(SEARCH).await;
    assert_eq!(days(&s, -1).await, 1);
    set_days(&s, 3).await;
    assert_eq!(evaluated(&s).await.0, None);
    assert_eq!(candidates(&s).await, 1);
}

#[tokio::test]
async fn log_warns_and_blocks_nothing_and_off_collects_nothing() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    s.api(SEARCH).await;
    assert_eq!(days(&s, -1).await, 1);
    set_days(&s, 3).await;

    settings(&s, DubMode::Log).await;
    let (blocked, warnings) = evaluated(&s).await;
    assert_eq!(blocked, None);
    assert_eq!(warnings, r#"["no_dub"]"#);
    assert_eq!(candidates(&s).await, 1);

    settings(&s, DubMode::Off).await;
    assert_eq!(evaluated(&s).await, (None, "[]".to_owned()));
    sqlx::query("DELETE FROM dub_search").execute(&s.app.state.db).await.unwrap();
    s.api(&fresh(SEARCH, 53)).await;
    assert_eq!(days(&s, -1).await, 0);
}

#[tokio::test]
async fn a_day_counts_once_however_many_searches_it_holds() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    let (dubs, media) = (&s.app.state.dubs, media_id(&s).await);
    let day = 86_400 * 20_000;
    dubs.note_search(media, 3, day);
    dubs.note_search(media, 3, day + 60);
    assert_eq!(days(&s, 3).await, 1);
    dubs.note_search(media, 3, day + 3_600);
    assert_eq!(days(&s, 3).await, 1, "written or not, the day is the same");
    dubs.note_search(media, 3, day + 86_400);
    dubs.note_search(media, 3, day + 2 * 86_400);
    assert_eq!(days(&s, 3).await, 2, "days between two writes count as one step");
    dubs.note_search(media, 3, day + 3 * 86_400);
    assert_eq!(days(&s, 3).await, 3);
}

/// Dark, season 1 and 2, English files: German on disk for season 1 says nothing about season 2.
async fn series(s: &Setup) {
    let (db, now) = (&s.app.state.db, predatarr::now());
    sqlx::query("UPDATE instance SET kind = 'sonarr' WHERE id = ?").bind(s.instance).execute(db).await.unwrap();
    lib_db::put_cache(db, s.instance, &cache(now)).await.unwrap();
    for (arr, season, audio, langs) in [(11, 1, "ger", ",deu,"), (21, 2, "eng", ",eng,")] {
        sqlx::query(
            "INSERT INTO item (instance_id, kind, arr_id, series_arr_id, season, episode, title, episode_title, sort_title, monitored,
                               available, quality_profile_id, original_lang, original_lang_raw, series_type, file_json,
                               audio_langs, synced_at)
             VALUES (?, 'episode', ?, 7, ?, 1, 'Dark', 'Secrets', 'dark', 1, 1, 1, 'eng', 'English', 'standard', ?, ?, ?)",
        )
        .bind(s.instance)
        .bind(arr)
        .bind(season)
        .bind(file(audio, false))
        .bind(langs)
        .bind(now)
        .execute(db)
        .await
        .unwrap();
    }
    let title = LibraryTitle {
        kind: MediaKind::Series,
        arr_id: 7,
        tvdb_id: Some(81189),
        tmdb_id: None,
        imdb_id: None,
        title: "Dark".into(),
        year: Some(2017),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec![],
    };
    predatarr::db::titles::replace_library(db, s.instance, &[title], now).await.unwrap();
    target(s, AUDIO_ONLY()).await;
    settings(s, DubMode::On).await;
}

async fn blocked_seasons(s: &Setup) -> Vec<(i64, Option<String>)> {
    s.app.state.hunt.evaluate(s.instance).await.unwrap();
    sqlx::query_as(
        "SELECT i.season, f.blocked_reason FROM finding f JOIN item i ON i.id = f.item_id
         WHERE f.status = 'violation' ORDER BY i.season",
    )
    .fetch_all(&s.app.state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn seasons_are_their_own_scope() {
    let s = setup().await;
    series(&s).await;
    answer(&s.upstream, "tvsearch", &["Dark.S02E01.1080p.WEB.x264-GRP"]).await;
    let r = s.api(SEASON_2).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(days(&s, 2).await, 1);
    assert_eq!(seen(&s).await, [(2, "eng".to_owned())]);
    set_days(&s, 3).await;
    assert_eq!(blocked_seasons(&s).await, [(2, Some("no_dub".to_owned()))], "season 1 has German: no violation");

    // A release of a season the library does not have, or another season's, changes nothing here.
    answer(&s.upstream, "tvsearch", &["Dark.S09E01.German.1080p.WEB.x264-GRP"]).await;
    s.api(&fresh(SEASON_2, 54)).await;
    assert_eq!(seen(&s).await, [(2, "eng".to_owned())]);

    answer(&s.upstream, "tvsearch", &["Dark.S02E01.German.1080p.WEB.x264-GRP"]).await;
    s.api(&fresh(SEASON_2, 55)).await;
    assert_eq!(seen(&s).await, [(2, "deu".to_owned()), (2, "eng".to_owned())]);
    assert_eq!(blocked_seasons(&s).await, [(2, None)]);

    // An anime's name with a season beside the absolute number speaks for that season, not for all:
    // Sonarr's search for one names no season itself.
    let french = rel(&s.upstream.uri(), "fr", "[Grp] Dark S2 - 01 [1080p][French]");
    answer_with(&s.upstream, "tvsearch", &[with_id(&french)]).await;
    s.api(&SEASON_2.replace("season=2", "q=01")).await;
    assert_eq!(seen(&s).await, [(2, "deu".to_owned()), (2, "eng".to_owned()), (2, "fra".to_owned())]);
}

/// [`series`] as the scene numbers it: Sonarr's season 1 is the scene's 1 and 2, its season 2 the scene's 3
/// (`Splitshow` in docs/specs/release-filter-probe/scene/probe-output.txt).
async fn scene_series(s: &Setup) {
    series(s).await;
    let db = &s.app.state.db;
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title, monitored,
                           available, quality_profile_id, original_lang, original_lang_raw, series_type, file_json,
                           audio_langs, search_numbers, synced_at)
         VALUES (?, 'episode', 13, 7, 1, 3, 'Dark', 'dark', 1, 1, 1, 'eng', 'English', 'standard', ?, ',eng,', '[[2,1]]', 0)",
    )
    .bind(s.instance)
    .bind(file("eng", false))
    .execute(db)
    .await
    .unwrap();
    // No German on disk anywhere: only what the proxy sees decides.
    sqlx::query("UPDATE item SET file_json = ?, audio_langs = ',eng,'")
        .bind(file("eng", false))
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE item SET search_numbers = '[[3,1]]' WHERE season = 2").execute(db).await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

#[tokio::test]
async fn a_scene_season_counts_for_the_seasons_sonarr_has_it_as() {
    let s = setup().await;
    scene_series(&s).await;

    // The scene's season 2 is the end of Sonarr's season 1: nothing was asked about its season 2.
    answer(&s.upstream, "tvsearch", &["Dark.S02E01.1080p.WEB.x264-GRP"]).await;
    s.api(SEASON_2).await;
    s.api(&format!("{}&ep=1", fresh(SEASON_2, 71))).await;
    assert_eq!((days(&s, 1).await, days(&s, 2).await), (1, 0));
    assert_eq!(seen(&s).await, [(1, "eng".to_owned())]);
    set_days(&s, 3).await;
    let no_dub = Some("no_dub".to_owned());
    assert_eq!(blocked_seasons(&s).await, [(1, no_dub.clone()), (1, no_dub.clone()), (2, None)]);

    // The scene's season 3 is Sonarr's season 2, though Sonarr has no season 3.
    let season_3 = SEASON_2.replace("season=2", "season=3");
    answer(&s.upstream, "tvsearch", &["Dark.S03E01.1080p.WEB.x264-GRP"]).await;
    s.api(&season_3).await;
    assert_eq!(days(&s, 2).await, 1);
    set_days(&s, 3).await;
    assert_eq!(blocked_seasons(&s).await[2], (2, no_dub.clone()));
    answer(&s.upstream, "tvsearch", &["Dark.S03E01.German.1080p.WEB.x264-GRP"]).await;
    s.api(&fresh(&season_3, 72)).await;
    assert_eq!(seen(&s).await, [(1, "eng".to_owned()), (2, "deu".to_owned()), (2, "eng".to_owned())]);
    assert_eq!(blocked_seasons(&s).await, [(1, no_dub.clone()), (1, no_dub), (2, None)]);
}

async fn library_title(s: &Setup) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, monitored, detail_json, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, '{}', 0) RETURNING id",
    )
    .bind(s.instance)
    .fetch_one(&s.app.state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_person_has_the_last_word() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    let id = library_title(&s).await;
    let url = format!("/api/v1/library/{id}/dubs");
    let mark = |body: Value| req(Method::PUT, &url).body(body.to_string());

    assert_eq!(s.app.send(get(&url)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.app.send(mark(json!({ "lang": "deu", "available": false }))).await.status, StatusCode::UNAUTHORIZED);

    let r = s.app.send(get(&url).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["mode"], "on");
    assert_eq!(r.body["scopes"][0]["season"], -1);
    assert_eq!(
        r.body["scopes"][0]["languages"][0],
        json!({ "lang": "deu", "name": "German", "state": "unknown", "release": null, "seen_at": null })
    );

    let bad = s.app.send(mark(json!({ "lang": "klingon", "available": false })).cookie(&s.cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
    let bad = s.app.send(mark(json!({ "season": 99_999, "lang": "deu", "available": false })).cookie(&s.cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
    let bad = s.app.send(mark(json!({ "lang": "deu", "available": false, "x": 1 })).cookie(&s.cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
    let none = s.app.send(get("/api/v1/library/424242/dubs").cookie(&s.cookie)).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);

    // "There is no dub": left out at once, no searches needed.
    let r = s.app.send(mark(json!({ "lang": "German", "available": false })).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["scopes"][0]["languages"][0]["state"], "marked_none");
    assert_eq!(evaluated(&s).await.0.as_deref(), Some("no_dub"));
    assert!(s.app.audit_actions().await.iter().any(|a| a == "dub_override_set"));

    // "There is one": hunted, whatever the searches say.
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    s.api(SEARCH).await;
    assert_eq!(days(&s, -1).await, 1);
    set_days(&s, 9).await;
    let r = s.app.send(mark(json!({ "lang": "deu", "available": true })).cookie(&s.cookie)).await;
    assert_eq!(r.body["scopes"][0]["languages"][0]["state"], "marked_available");
    assert_eq!(evaluated(&s).await.0, None);

    // Forgetting it hands the decision back to the evidence.
    let r = s.app.send(mark(json!({ "lang": "deu", "available": null })).cookie(&s.cookie)).await;
    assert_eq!(r.body["scopes"][0]["languages"][0]["state"], "none_found");
    assert_eq!(evaluated(&s).await.0.as_deref(), Some("no_dub"));
}

#[tokio::test]
async fn a_lookup_learns_about_a_title_no_hunt_will_ever_search() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    sqlx::query("UPDATE item SET monitored = 0").execute(&s.app.state.db).await.unwrap();
    assert_eq!(evaluated_status(&s).await, "excluded");
    answer(
        &s.upstream,
        "movie",
        &[
            ENGLISH,
            "[Group] The Godfather (1972) [1080p] [Dual Audio]",
            "The.Godfather.1972.French.1080p.BluRay.x264-GRP",
        ],
    )
    .await;
    let settings: InstanceSettings = InstanceSettings {
        filter_mode: FilterMode::On,
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        ..InstanceSettings::default()
    };
    let now = predatarr::now();
    let looked = predatarr::http::dub_checks::run_one(&s.app.state, s.instance, &settings, now).await.unwrap();
    assert!(looked);
    assert_eq!(days(&s, -1).await, 1, "the lookup counts as a search");
    assert!(seen(&s).await.contains(&(-1, "fra".to_owned())));

    // It came back as soon as a day has passed, not before, and stops once the title is settled.
    let db = &s.app.state.db;
    assert_eq!(dubs_db::next_check(db, s.instance, 3, 86_400, now).await.unwrap(), None);
    let due = dubs_db::next_check(db, s.instance, 3, 86_400 * 60, now + 86_400).await.unwrap();
    assert!(due.is_some());
    dubs_db::checked(db, media_id(&s).await, 3, now + 86_400).await.unwrap();
    dubs_db::checked(db, media_id(&s).await, 3, now + 2 * 86_400).await.unwrap();
    let settled = now + 3 * 86_400;
    assert_eq!(dubs_db::next_check(db, s.instance, 3, 86_400 * 60, settled).await.unwrap(), None);
    assert_eq!(dubs_db::next_check(db, s.instance, 3, 0, settled).await.unwrap(), None, "0 is for ever");
    assert!(
        dubs_db::next_check(db, s.instance, 3, 86_400, settled + 2 * 86_400).await.unwrap().is_some(),
        "the round starts over"
    );
}

async fn evaluated_status(s: &Setup) -> String {
    s.app.state.hunt.evaluate(s.instance).await.unwrap();
    sqlx::query_scalar("SELECT status FROM finding LIMIT 1").fetch_one(&s.app.state.db).await.unwrap()
}

#[tokio::test]
async fn unmonitored_titles_are_looked_up_first() {
    let s = setup().await;
    let (db, now) = (&s.app.state.db, predatarr::now());
    let titles: Vec<LibraryTitle> = [(1, 100), (2, 200)]
        .map(|(arr_id, tmdb)| LibraryTitle {
            kind: MediaKind::Movie,
            arr_id,
            tvdb_id: None,
            tmdb_id: Some(tmdb),
            imdb_id: None,
            title: format!("Movie {arr_id}"),
            year: Some(2000),
            original_title: None,
            original_lang: None,
            season_alternates: vec![],
            alternates: vec![],
        })
        .into();
    predatarr::db::titles::replace_library(db, s.instance, &titles, now).await.unwrap();
    for (arr, monitored) in [(1, 1), (2, 0)] {
        sqlx::query(
            "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, monitored, detail_json, synced_at)
             VALUES (?, 'movie', ?, 't', 't', ?, '{}', 0)",
        )
        .bind(s.instance)
        .bind(arr)
        .bind(monitored)
        .execute(db)
        .await
        .unwrap();
    }
    let first = dubs_db::next_check(db, s.instance, 3, 0, now).await.unwrap().unwrap();
    assert_eq!(first.tmdb_id, Some(200));
    dubs_db::checked(db, first.media_id, 3, now).await.unwrap();
    assert_eq!(dubs_db::next_check(db, s.instance, 3, 0, now).await.unwrap().unwrap().tmdb_id, Some(100));
}

// --- New releases set the hunt's empty searches back (SPEC §5.4) -------------------------------

/// `title` published `ago` seconds before now, as an indexer lists it.
fn rel_at(host: &str, guid: &str, title: &str, ago: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let t = predatarr::date::DateTime::from_unix(predatarr::now() - ago).unwrap();
    let date = format!(
        "{:02} {} {} {:02}:{:02}:{:02} +0000",
        t.date.day(),
        MONTHS[usize::from(t.date.month() - 1)],
        t.date.year(),
        t.hour,
        t.minute,
        t.second
    );
    rel(host, guid, title).replace("Mon, 19 Oct 2026 10:00:00 +0000", &date)
}

async fn answer_at(server: &MockServer, mode: &str, releases: &[(&str, i64)]) {
    let h = server.uri();
    let items: Vec<String> =
        releases.iter().enumerate().map(|(i, (t, ago))| rel_at(&h, &format!("f{i}{t}"), t, *ago)).collect();
    answer_with(server, mode, &items).await;
}

/// Give every item a hunt row: `empty` searches in a row found nothing, the last `searched_ago` ago.
async fn searched_before(s: &Setup, empty: i64, searched_ago: i64) {
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, empty_searches, last_searched_at, updated_at)
         SELECT id, 'cooldown', ?, ?, 0 FROM item WHERE true
         ON CONFLICT (item_id) DO UPDATE SET empty_searches = excluded.empty_searches,
           last_searched_at = excluded.last_searched_at",
    )
    .bind(empty)
    .bind(predatarr::now() - searched_ago)
    .execute(&s.app.state.db)
    .await
    .unwrap();
}

/// `(season, empty searches)` per item, after the pending notes are written.
async fn empty_searches(s: &Setup) -> Vec<(Option<i64>, i64)> {
    s.app.state.dubs.flush().await;
    sqlx::query_as(
        "SELECT i.season, h.empty_searches FROM item_hunt h JOIN item i ON i.id = h.item_id ORDER BY i.season",
    )
    .fetch_all(&s.app.state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_release_published_after_the_last_search_lets_the_wait_start_over() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    // The file has English: a first English release is no dub news for it.
    sqlx::query("UPDATE item SET audio_langs = ',eng,'").execute(&s.app.state.db).await.unwrap();
    searched_before(&s, 3, 2 * 86_400).await;

    // Published before the last search: the searches already had their chance at it.
    answer_at(&s.upstream, "movie", &[(ENGLISH, 3 * 86_400)]).await;
    assert_eq!(s.api(RSS).await.status, StatusCode::OK);
    assert_eq!(empty_searches(&s).await, [(None, 3)]);

    // Too far in the future to believe, or long ago: nothing either.
    answer_at(&s.upstream, "movie", &[(ENGLISH, -2 * 86_400), ("The.Godfather.1972.720p.WEB.x264-GRP", 60 * 86_400)])
        .await;
    s.api(&fresh(RSS, 61)).await;
    assert_eq!(empty_searches(&s).await, [(None, 3)]);

    // An RSS poll with a release that came out since: the next empty search waits the base time.
    answer_at(&s.upstream, "movie", &[(ENGLISH, 3600)]).await;
    s.api(&fresh(RSS, 62)).await;
    assert_eq!(empty_searches(&s).await, [(None, 0)]);
}

#[tokio::test]
async fn a_new_episode_release_counts_for_its_episode_only() {
    let s = setup().await;
    series(&s).await;
    searched_before(&s, 2, 2 * 86_400).await;
    // Another title's release, and one of the series that names no season: neither places anything.
    answer_at(&s.upstream, "tvsearch", &[("Other.Show.S02E01.1080p.WEB.x264-GRP", 60), ("Dark.101.1080p.WEB-GRP", 60)])
        .await;
    s.api(SEASON_2).await;
    assert_eq!(empty_searches(&s).await, [(Some(1), 2), (Some(2), 2)]);

    answer_at(&s.upstream, "tvsearch", &[("Dark.S02E01.1080p.WEB.x264-GRP", 60)]).await;
    s.api(&fresh(SEASON_2, 63)).await;
    assert_eq!(empty_searches(&s).await, [(Some(1), 2), (Some(2), 0)]);

    // So does an anime's, by the season in its name; it is no season pack.
    searched_before(&s, 2, 2 * 86_400).await;
    // Published after the one above, which is known already.
    let anime = |title: &str| with_id(&rel_at(&s.upstream.uri(), title, title, 5));
    answer_with(&s.upstream, "tvsearch", &[anime("[Grp] Dark S2 - 02 [1080p]")]).await;
    s.api(&fresh(SEASON_2, 64)).await;
    assert_eq!(empty_searches(&s).await, [(Some(1), 2), (Some(2), 2)], "the library has no second episode");
    answer_with(&s.upstream, "tvsearch", &[anime("[Grp] Dark S2 - 01 [1080p]")]).await;
    s.api(&fresh(SEASON_2, 65)).await;
    assert_eq!(empty_searches(&s).await, [(Some(1), 2), (Some(2), 0)]);
}

#[tokio::test]
async fn a_new_release_under_scene_numbers_counts_for_the_episode_it_means() {
    let s = setup().await;
    scene_series(&s).await;
    searched_before(&s, 2, 2 * 86_400).await;
    answer_at(&s.upstream, "tvsearch", &[("Dark.S02E01.1080p.WEB.x264-GRP", 60)]).await;
    s.api(SEASON_2).await;
    // Sonarr's S01E03, not its S01E01 or S02E01.
    let mut found = empty_searches(&s).await;
    found.sort_unstable();
    assert_eq!(found, [(Some(1), 0), (Some(1), 2), (Some(2), 2)]);
    answer_at(&s.upstream, "tvsearch", &[("Dark.S03.1080p.WEB.x264-GRP", 60)]).await;
    s.api(&fresh(SEASON_2, 73)).await;
    assert_eq!(empty_searches(&s).await[2], (Some(2), 0), "a season pack");
}

// --- A dub seen for the first time re-arms parked items (spec §4, "Coming back") ---------------

async fn hunt_row(s: &Setup) -> (String, i64, i64) {
    sqlx::query_as("SELECT state, attempts, empty_searches FROM item_hunt").fetch_one(&s.app.state.db).await.unwrap()
}

#[tokio::test]
async fn the_first_release_in_a_wanted_language_puts_a_given_up_item_back() {
    let s = setup().await;
    movie(&s, AUDIO_ONLY(), false).await;
    let db = &s.app.state.db;
    sqlx::query("UPDATE item SET audio_langs = ',eng,'").execute(db).await.unwrap();
    s.app.state.hunt.evaluate(s.instance).await.unwrap();
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, attempts, empty_searches, exhausted_at, last_searched_at, updated_at)
         SELECT id, 'exhausted', 3, 2, 1, ?, 0 FROM item",
    )
    // Searched after every release below was published: only the dub news can count.
    .bind(predatarr::now())
    .execute(db)
    .await
    .unwrap();

    // English, which the file has already: nothing new for this item.
    answer(&s.upstream, "movie", &[ENGLISH]).await;
    s.api(RSS).await;
    assert_eq!(seen(&s).await, [(-1, "eng".to_owned())]);
    assert_eq!(hunt_row(&s).await, ("exhausted".to_owned(), 3, 2));

    // The first German release: back into the hunt, everything counted afresh.
    answer(&s.upstream, "movie", &[GERMAN]).await;
    s.api(&fresh(RSS, 64)).await;
    assert_eq!(seen(&s).await, [(-1, "deu".to_owned()), (-1, "eng".to_owned())]);
    assert_eq!(hunt_row(&s).await, ("idle".to_owned(), 0, 0));

    // Seen before: a later sighting re-arms nothing.
    sqlx::query("UPDATE item_hunt SET state = 'exhausted', attempts = 3").execute(db).await.unwrap();
    answer(&s.upstream, "movie", &["The.Godfather.1972.German.720p.WEB.x264-GRP"]).await;
    s.api(&fresh(RSS, 65)).await;
    s.app.state.dubs.flush().await;
    assert_eq!(hunt_row(&s).await.0, "exhausted");

    // A person's request is never undone by it either.
    let n = predatarr::db::dubs::rearm_first_seen(
        db,
        &[(media_id(&s).await, -1, predatarr::lang::Lang::parse("fra").unwrap())],
        predatarr::now(),
    )
    .await
    .unwrap();
    assert_eq!(n, 1, "a parked item and a language its file lacks");
    sqlx::query("UPDATE item_hunt SET state = 'queued'").execute(db).await.unwrap();
    let n = predatarr::db::dubs::rearm_first_seen(
        db,
        &[(media_id(&s).await, -1, predatarr::lang::Lang::parse("ita").unwrap())],
        predatarr::now(),
    )
    .await
    .unwrap();
    assert_eq!((n, hunt_row(&s).await.0.as_str()), (0, "queued"));
}
