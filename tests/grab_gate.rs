//! Refusing a grab that cannot improve its item, opt-in (docs/specs/queue-automation.md §11).

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use predatarr::db::library::{self as lib_db, CacheRow};
use predatarr::lang::parse_track_list;
use predatarr::rules::{FileEvidence, QualityInfo};
use predatarr::settings::InstanceSettings;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=238&imdbid=0068646";

fn rel(host: &str, guid: &str, title: &str) -> String {
    format!(
        r#"<item><title>{title}</title><guid>{guid}</guid><link>{host}/files/1.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>2040</category>
<enclosure url="{host}/files/1.torrent?apikey={UPSTREAM_KEY}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2040"/><torznab:attr name="seeders" value="12"/></item>"#
    )
}

/// The Godfather with an English Bluray-1080p file that meets an English target and the *arr's
/// cutoff, language titles on, and the setting as given.
async fn library(s: &Setup, refuse: bool) {
    let (db, now) = (&s.app.state.db, predatarr::now());
    let cache = CacheRow {
        languages_json: json!([{ "id": 1, "name": "English" }]).to_string(),
        profiles_json: json!([{
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 7,
            "minFormatScore": 0, "cutoffFormatScore": 0, "minUpgradeFormatScore": 1,
            "language": { "id": -1, "name": "Any" },
            "items": [ { "quality": { "id": 4, "name": "HDTV-720p", "resolution": 720 }, "allowed": true, "items": [] },
                       { "quality": { "id": 3, "name": "WEBDL-1080p", "resolution": 1080 }, "allowed": true, "items": [] },
                       { "quality": { "id": 7, "name": "Bluray-1080p", "resolution": 1080 }, "allowed": true, "items": [] },
                       { "quality": { "id": 19, "name": "Bluray-2160p", "resolution": 2160 }, "allowed": true, "items": [] } ],
            "formatItems": []
        }])
        .to_string(),
        custom_formats_json: "[]".into(),
        tags_json: "[]".into(),
        media_mgmt_json: json!({ "importExtraFiles": false, "extraFileExtensions": "" }).to_string(),
        indexers_json: "[]".into(),
        limits_json: "{}".into(),
        fetched_at: now,
    };
    lib_db::put_cache(db, s.instance, &cache).await.unwrap();
    let file = serde_json::to_string(&FileEvidence {
        quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
        audio: Some(parse_track_list("eng")),
        embedded_subs: Some(vec![]),
        external_subs: Some(vec![]),
        cf_score: 0,
        cutoff_not_met: false,
        scored: true,
        ..FileEvidence::default()
    })
    .unwrap();
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, quality_profile_id,
                           original_lang, original_lang_raw, file_json, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, 1, 1, 'eng', 'English', ?, ?)",
    )
    .bind(s.instance)
    .bind(file)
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
        original_lang: Some("English".into()),
        season_alternates: vec![],
        alternates: vec![],
    };
    predatarr::db::titles::replace_library(db, s.instance, &[title], now).await.unwrap();
    let t = s
        .app
        .send(
            post("/api/v1/targets", json!({ "name": "English", "accept": [{ "audio": { "any_of": ["eng"] } }] }))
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
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["en".into()],
        refuse_no_upgrade_grabs: refuse,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
}

/// The `/dl/` paths of an answer, by release title.
fn links(raw: &str) -> Vec<(String, String)> {
    raw.split("<item>")
        .skip(1)
        .filter_map(|i| {
            let title = i.split("<title>").nth(1)?.split("</title>").next()?.to_owned();
            let link = i.split("<link>").nth(1)?.split("</link>").next()?;
            Some((title, link[link.find("/torznab/")?..].to_owned()))
        })
        .collect()
}

async fn grabs(s: &Setup, releases: &[&str]) -> Vec<(String, StatusCode)> {
    grabs_tagged(s, releases, "").await
}

/// [`grabs`] of releases the indexer gives these attributes too.
async fn grabs_tagged(s: &Setup, releases: &[&str], attrs: &str) -> Vec<(String, StatusCode)> {
    let h = s.upstream.uri();
    let items: Vec<String> = releases
        .iter()
        .enumerate()
        .map(|(i, t)| rel(&h, &format!("g{i}"), t).replace("</item>", &format!("{attrs}</item>")))
        .collect();
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(format!(
            r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>{}</channel></rss>"#,
            items.concat()
        )))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/files/1.torrent"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/x-bittorrent")
                .set_body_bytes(b"d4:infod4:name1:xee".to_vec()),
        )
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let mut out = Vec::new();
    for (title, link) in links(&r.raw) {
        out.push((title, s.app.send(get(&link)).await.status));
    }
    out.sort();
    out
}

#[tokio::test]
async fn a_grab_that_cannot_improve_the_item_is_refused_only_when_asked() {
    let releases = [
        // Lower in the profile than the file: refused.
        "The.Godfather.1972.720p.HDTV.x264-GRP",
        // Same quality, file meets the target and the cutoff: refused.
        "The.Godfather.1972.1080p.BluRay.x264-OTHER",
        // A revision may be the *arr's own upgrade: through.
        "The.Godfather.1972.PROPER.1080p.BluRay.x264-GRP",
        // Better quality, but the file meets the *arr's cutoff: the *arr would not upgrade either.
        "The.Godfather.1972.2160p.BluRay.x265-GRP",
    ];
    let s = setup().await;
    library(&s, true).await;
    let got = grabs(&s, &releases).await;
    let status = |t: &str| got.iter().find(|(x, _)| x == t).map(|(_, c)| *c);
    assert_eq!(status(releases[0]), Some(StatusCode::NOT_FOUND), "{got:?}");
    assert_eq!(status(releases[1]), Some(StatusCode::NOT_FOUND), "{got:?}");
    assert_eq!(status(releases[2]), Some(StatusCode::OK), "{got:?}");
    assert_eq!(status(releases[3]), Some(StatusCode::NOT_FOUND), "{got:?}");
    let log = s.app.send(get("/api/v1/indexers/requests?error=grab_not_an_upgrade").cookie(&s.cookie)).await;
    assert_eq!(log.status, StatusCode::OK, "{}", log.raw);
    assert!(log.body["requests"].as_array().unwrap().len() >= 2, "{}", log.raw);

    // Off (the default): every grab goes through.
    let s = setup().await;
    library(&s, false).await;
    let got = grabs(&s, &releases).await;
    assert!(got.iter().all(|(_, c)| *c == StatusCode::OK), "{got:?}");
}

#[tokio::test]
async fn a_grab_of_another_film_under_this_ones_id_is_refused() {
    let s = setup().await;
    library(&s, false).await;
    // What Radarr's lookup knows: the film behind each title, or the one grabbed for beside it.
    let film = |tmdb: i64, title: &str, alternate: &str| {
        json!({ "title": title, "originalTitle": title, "year": 1972, "tmdbId": tmdb,
                "alternateTitles": [{ "title": alternate }] })
    };
    for (term, found) in [
        ("station die schöner ist 1972", json!([film(900_004, "Chalk", "Station, die schöner ist")])),
        ("der pate 1972", json!([film(5, "Le Parrain", "Der Pate"), film(238, "The Godfather", "x")])),
        ("nur aehnlich 1972", json!([film(6, "Other", "Nur Aehnlich Und Mehr")])),
    ] {
        Mock::given(method("GET"))
            .and(path("/api/v3/movie/lookup"))
            .and(query_param("term", term))
            .respond_with(ResponseTemplate::new(200).set_body_json(found))
            .with_priority(1)
            .mount(&s.arr)
            .await;
    }
    let releases = [
        "Station.Die.Schoener.ist.1972.German.DL.1080p.BluRay.x264-GRP",
        "Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP",
        "Nur.Aehnlich.1972.German.DL.1080p.BluRay.x264-GRP",
        // The lookup fails for this one (no mock answers it).
        "Ganz.Unbekannt.1972.German.DL.1080p.BluRay.x264-GRP",
        "The.Godfather.1972.1080p.BluRay.x264-GRP",
    ];
    let got = grabs_tagged(&s, &releases, r#"<torznab:attr name="tmdbid" value="238"/>"#).await;
    for title in releases {
        let status = got.iter().find(|(t, _)| t == title).map(|(_, c)| *c);
        let want = if title == releases[0] { StatusCode::NOT_FOUND } else { StatusCode::OK };
        assert_eq!(status, Some(want), "{title}: {got:?}");
    }
    let log = s.app.send(get("/api/v1/indexers/requests?error=grab_other_film").cookie(&s.cookie)).await;
    assert_eq!(log.body["requests"].as_array().map(Vec::len), Some(1), "{}", log.raw);

    let asked = |r: &[wiremock::Request], word: &str| {
        r.iter()
            .filter(|r| r.url.path().ends_with("/lookup") && r.url.query().is_some_and(|q| q.contains(word)))
            .count()
    };
    let seen = s.arr.received_requests().await.unwrap();
    assert_eq!(asked(&seen, "godfather"), 0, "a release that names the film asks nothing");
    // The *arr tries again: the answer is remembered.
    let before = asked(&seen, "station");
    grabs_tagged(&s, &releases[..1], r#"<torznab:attr name="tmdbid" value="238"/>"#).await;
    assert_eq!(asked(&s.arr.received_requests().await.unwrap(), "station"), before);
}
