//! The release filter in the indexer proxy: modes, rules, paging and the RSS guards
//! (docs/specs/release-filter.md §3, §4, §7).

use crate::common;

use axum::http::StatusCode;
use common::arr;
use common::indexer::*;
use common::*;
use predatarr::db::library::{self as lib_db, CacheRow};
use predatarr::rules::{FileEvidence, QualityInfo};
use predatarr::settings::{FilterMode, InstanceSettings};
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=238&imdbid=0068646";
const SEARCH_PAGE_2: &str = "t=movie&cat=2000,2040&extended=1&offset=100&limit=100&tmdbid=238&imdbid=0068646";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

fn item(host: &str, guid: &str, title: &str, date: &str) -> String {
    format!(
        r#"<item><title>{title}</title><guid>{guid}</guid><link>{host}/files/1.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>{date}</pubDate><size>1500000000</size><category>2040</category>
<enclosure url="{host}/files/1.torrent?apikey={UPSTREAM_KEY}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2040"/></item>"#
    )
}

fn rel(host: &str, guid: &str, title: &str) -> String {
    item(host, guid, title, "Mon, 19 Oct 2026 10:00:00 +0000")
}

fn feed(items: &[String]) -> ResponseTemplate {
    xml(format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="0" total="{}"/>{}</channel></rss>"#,
        items.len(),
        items.concat()
    ))
}

/// Answers movie searches that carry `name=value` (priority over the generic mocks).
async fn answer(server: &MockServer, extra: &[(&str, &str)], items: &[String]) {
    let mut m = Mock::given(method("GET")).and(path("/api")).and(query_param("t", "movie"));
    for (k, v) in extra {
        m = m.and(query_param(*k, *v));
    }
    m.respond_with(feed(items)).with_priority(1).mount(server).await;
}

/// HD-1080p: Bluray-720p and CAM refused, WEBDL/Bluray/Remux-1080p allowed, cutoff Remux-1080p.
/// The "LQ" group scores -100 against a minimum of 0.
fn profiles() -> serde_json::Value {
    let q = |id: i64, name: &str, res: i64, allowed: bool| json!({ "quality": { "id": id, "name": name, "resolution": res }, "allowed": allowed, "items": [] });
    json!([{
        "id": 1, "name": "HD-1080p", "upgradeAllowed": true, "cutoff": 30,
        "minFormatScore": 0, "cutoffFormatScore": 0, "minUpgradeFormatScore": 1,
        "items": [ q(25, "CAM", 0, false), q(6, "Bluray-720p", 720, false), q(3, "WEBDL-1080p", 1080, true),
                   q(7, "Bluray-1080p", 1080, true), q(30, "Remux-1080p", 1080, true) ],
        "formatItems": [ { "format": 1, "score": -100 } ]
    }])
}

fn formats() -> serde_json::Value {
    json!([{ "id": 1, "name": "LQ", "specifications": [ { "implementation": "ReleaseGroupSpecification",
        "negate": false, "required": false, "fields": [ { "name": "value", "value": "^LQ$" } ] } ] }])
}

/// The Godfather (tmdb 238) in the library with a Bluray-1080p file short of the cutoff, the
/// instance's profile and formats cached, and the filter switched to `mode`.
async fn enable(s: &Setup, mode: FilterMode, upgrades: bool) {
    let db = &s.app.state.db;
    let now = predatarr::now();
    lib_db::put_cache(
        db,
        s.instance,
        &CacheRow {
            languages_json: "[]".into(),
            profiles_json: profiles().to_string(),
            custom_formats_json: formats().to_string(),
            tags_json: "[]".into(),
            media_mgmt_json: "{}".into(),
            indexers_json: "[]".into(),
            limits_json: "{}".into(),
            fetched_at: now,
        },
    )
    .await
    .unwrap();
    let file = FileEvidence {
        quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
        cf_score: 0,
        cutoff_not_met: true,
        scored: true,
        ..FileEvidence::default()
    };
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, quality_profile_id,
                           file_json, synced_at)
         VALUES (?, 'movie', 1, 'The Godfather', 'godfather', 1, 1, 1, ?, ?)",
    )
    .bind(s.instance)
    .bind(serde_json::to_string(&file).unwrap())
    .bind(now)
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
    predatarr::db::titles::replace_library(db, s.instance, &[godfather], now).await.unwrap();
    set_mode(s, mode, upgrades).await;
}

async fn set_mode(s: &Setup, mode: FilterMode, upgrades: bool) {
    let settings = InstanceSettings { filter_mode: mode, filter_upgrades: upgrades, ..InstanceSettings::default() };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

fn titles_of(r: &Resp) -> Vec<String> {
    r.raw
        .split("<item>")
        .skip(1)
        .filter_map(|i| i.split("<title>").nth(1)?.split("</title>").next().map(str::to_owned))
        .collect()
}

/// The releases of the Godfather search: one per rule, an upgrade, and one of unknown quality.
async fn mount_mixed(s: &Setup) {
    let h = s.upstream.uri();
    answer(
        &s.upstream,
        &[("tmdbid", "238")],
        &[
            rel(&h, "r1", "The.Godfather.1972.720p.BluRay.x264-GRP"),
            rel(&h, "r2", "The.Godfather.1972.1080p.BluRay.x264-LQ"),
            rel(&h, "r3", "The.Godfather.1972.1080p.WEB-DL.DD5.1.H.264-GRP"),
            rel(&h, "r4", "The.Godfather.1972.1080p.Remux.AVC.DTS-HD.MA-GRP"),
            rel(&h, "r5", "The.Godfather.1972.1080p.x264-GRP"),
        ],
    )
    .await;
}

const ALL_FIVE: [&str; 5] = [
    "The.Godfather.1972.720p.BluRay.x264-GRP",
    "The.Godfather.1972.1080p.BluRay.x264-LQ",
    "The.Godfather.1972.1080p.WEB-DL.DD5.1.H.264-GRP",
    "The.Godfather.1972.1080p.Remux.AVC.DTS-HD.MA-GRP",
    "The.Godfather.1972.1080p.x264-GRP",
];

async fn counters(s: &Setup) -> (i64, i64, i64, i64, i64, i64) {
    s.app.state.filter.flush().await;
    sqlx::query_as(
        "SELECT judged, removed, kept_unknown, quality_not_allowed, below_min_format_score, not_an_upgrade
         FROM filter_day WHERE instance_id = ?",
    )
    .bind(s.instance)
    .fetch_optional(&s.app.state.db)
    .await
    .unwrap()
    .unwrap_or_default()
}

#[tokio::test]
async fn off_changes_nothing_and_counts_nothing() {
    let s = setup().await;
    mount_mixed(&s).await;
    enable(&s, FilterMode::Off, true).await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(titles_of(&r), ALL_FIVE);
    assert_eq!(counters(&s).await, (0, 0, 0, 0, 0, 0));
}

#[tokio::test]
async fn log_counts_what_it_would_remove_and_changes_nothing() {
    let s = setup().await;
    mount_mixed(&s).await;
    enable(&s, FilterMode::Log, true).await;
    let r = s.api(SEARCH).await;
    assert_eq!(titles_of(&r), ALL_FIVE);
    assert_eq!(counters(&s).await, (5, 3, 1, 1, 1, 1));
    let recent = s.app.state.filter.recent(s.instance);
    assert_eq!(recent.len(), 3);
    assert!(recent.iter().all(|r| r.would && r.profile_id == 1));
    // The request detail (indexer-proxy spec §8.6): all five sent, three marked as would-be removals.
    let d = s.last_arr_request().await;
    assert_eq!((d["received"].clone(), d["sent"].clone(), d["filtered"].clone()), (json!(5), json!(5), json!(0)));
    let would: Vec<_> = decisions(&d).into_iter().filter(|r| r.3.as_deref() == Some("would_filter")).collect();
    assert_eq!(would.len(), 3, "{d}");
    assert!(would.iter().all(|r| r.1 == "sent" && r.2.is_some()));
}

#[tokio::test]
async fn on_removes_what_the_instance_would_reject_and_keeps_the_rest() {
    let s = setup().await;
    mount_mixed(&s).await;
    enable(&s, FilterMode::On, true).await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        titles_of(&r),
        ["The.Godfather.1972.1080p.Remux.AVC.DTS-HD.MA-GRP", "The.Godfather.1972.1080p.x264-GRP"],
        "720p (not allowed), the LQ group (score), WEB-DL (below the file) go; the upgrade and the unknown stay"
    );
    assert!(r.raw.contains("/dl/") && !r.raw.contains(UPSTREAM_KEY));
    // What the *arr got, release by release, with the rule and profile behind each removal.
    let d = s.last_arr_request().await;
    assert_eq!((d["received"].clone(), d["sent"].clone(), d["filtered"].clone()), (json!(5), json!(2), json!(3)));
    let got = decisions(&d);
    let rule_of = |t: &str| got.iter().find(|r| r.0 == t).map(|r| (r.1.clone(), r.2.clone())).unwrap();
    assert_eq!(rule_of(ALL_FIVE[0]), ("filtered".into(), Some("quality_not_allowed".into())));
    assert_eq!(rule_of(ALL_FIVE[1]), ("filtered".into(), Some("below_min_format_score".into())));
    assert_eq!(rule_of(ALL_FIVE[2]), ("filtered".into(), Some("not_an_upgrade".into())));
    assert_eq!(rule_of(ALL_FIVE[3]).0, "sent");
    assert!(
        d["releases"].as_array().unwrap().iter().filter(|r| r["decision"] == "filtered").all(|r| r["profile_id"] == 1)
    );
    let recent = s.app.state.filter.recent(s.instance);
    let mut rules: Vec<&str> = recent.iter().map(|r| r.rule.as_str()).collect();
    rules.sort_unstable();
    assert_eq!(rules, ["below_min_format_score", "not_an_upgrade", "quality_not_allowed"]);
    assert!(recent.iter().all(|r| !r.would));

    // Without the upgrade rule the WEB-DL stays. The cache keeps the raw page: no new upstream call.
    set_mode(&s, FilterMode::On, false).await;
    let r = s.api(SEARCH).await;
    assert_eq!(titles_of(&r).len(), 3);
    assert_eq!(searches(&s.upstream).await, 1);
}

#[tokio::test]
async fn a_search_with_full_pages_is_answered_at_once_and_page_two_is_empty() {
    let s = setup().await;
    let h = s.upstream.uri();
    let refused: Vec<String> =
        (0..100).map(|i| rel(&h, &format!("p0-{i}"), &format!("The.Godfather.1972.720p.BluRay.x264-G{i}"))).collect();
    let wanted: Vec<String> =
        (0..30).map(|i| rel(&h, &format!("p1-{i}"), &format!("The.Godfather.1972.1080p.Remux.AVC-G{i}"))).collect();
    answer(&s.upstream, &[("tmdbid", "238"), ("offset", "0")], &refused).await;
    answer(&s.upstream, &[("tmdbid", "238"), ("offset", "100")], &wanted).await;
    enable(&s, FilterMode::On, true).await;

    let r = s.api(SEARCH).await;
    let titles = titles_of(&r);
    assert_eq!(titles.len(), 30, "page 0 was all 720p; page 1 came along");
    assert!(titles.iter().all(|t| t.contains("Remux")));
    assert_eq!(searches(&s.upstream).await, 2, "upstream pages 0 and 1, stopping at the short one");

    let next = s.api(SEARCH_PAGE_2).await;
    assert_eq!(next.status, StatusCode::OK);
    assert!(titles_of(&next).is_empty(), "the *arr's page 2 was already in page 1");
    assert_eq!(searches(&s.upstream).await, 2);
}

#[tokio::test]
async fn log_mode_does_not_change_paging() {
    let s = setup().await;
    let h = s.upstream.uri();
    let refused: Vec<String> =
        (0..100).map(|i| rel(&h, &format!("p0-{i}"), &format!("The.Godfather.1972.720p.BluRay.x264-G{i}"))).collect();
    answer(&s.upstream, &[("tmdbid", "238"), ("offset", "0")], &refused).await;
    enable(&s, FilterMode::Log, true).await;
    assert_eq!(titles_of(&s.api(SEARCH).await).len(), 100);
    assert_eq!(searches(&s.upstream).await, 1, "no walk in log mode");
}

#[tokio::test]
async fn rss_never_becomes_empty_and_keeps_its_oldest_release() {
    let s = setup().await;
    let h = s.upstream.uri();
    let old = "Mon, 12 Oct 2026 10:00:00 +0000";
    let new = "Mon, 19 Oct 2026 10:00:00 +0000";
    // RSS: no profile in use besides HD-1080p, so a 720p release is refused for every item.
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&[
            item(&h, "a", "Other.Movie.2020.720p.BluRay.x264-GRP", new),
            item(&h, "b", "Other.Movie.2020.1080p.BluRay.x264-GRP", new),
            item(&h, "c", "Old.Movie.2019.720p.BluRay.x264-GRP", old),
        ]))
        .with_priority(2)
        .mount(&s.upstream)
        .await;
    enable(&s, FilterMode::On, true).await;
    let r = s.api(RSS).await;
    assert_eq!(
        titles_of(&r),
        ["Other.Movie.2020.1080p.BluRay.x264-GRP", "Old.Movie.2019.720p.BluRay.x264-GRP"],
        "the newest 720p goes, the oldest release stays for the *arr's date check"
    );
    // A page of nothing but refused releases is sent whole: the *arr's indexer test needs a result.
    s.upstream.reset().await;
    mount_ok(&s.upstream).await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&[item(&h, "x", "Other.Movie.2020.720p.BluRay.x264-GRP", new)]))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    predatarr::indexers::service::cache_changed();
    sqlx::query("DELETE FROM cache_entry").execute(&s.app.state.db).await.unwrap();
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), ["Other.Movie.2020.720p.BluRay.x264-GRP"]);
}

#[tokio::test]
async fn an_unknown_item_is_judged_by_every_profile_in_use() {
    let s = setup().await;
    let h = s.upstream.uri();
    answer(
        &s.upstream,
        &[("tmdbid", "999")],
        &[
            rel(&h, "u1", "Unknown.Movie.2020.720p.BluRay.x264-GRP"),
            rel(&h, "u2", "Unknown.Movie.2020.1080p.WEB-DL.DD5.1.H.264-GRP"),
        ],
    )
    .await;
    enable(&s, FilterMode::On, true).await;
    let r = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=999").await;
    assert_eq!(
        titles_of(&r),
        ["Unknown.Movie.2020.1080p.WEB-DL.DD5.1.H.264-GRP"],
        "no item: R1 by the profile in use, no upgrade rule"
    );
}

/// Two profiles in use: the HD one of The Godfather, and one of another movie that takes 720p.
async fn enable_two_profiles_with_titles(s: &Setup) {
    enable(s, FilterMode::On, true).await;
    let db = &s.app.state.db;
    let now = predatarr::now();
    let mut both = profiles();
    let mut sd = both[0].clone();
    sd["id"] = json!(2);
    sd["name"] = json!("Any");
    sd["items"][1]["allowed"] = json!(true);
    both.as_array_mut().unwrap().push(sd);
    sqlx::query("UPDATE arr_cache SET profiles_json = ? WHERE instance_id = ?")
        .bind(both.to_string())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, quality_profile_id, synced_at)
         VALUES (?, 'movie', 2, 'Other Film', 'other film', 1, 1, 2, ?)",
    )
    .bind(s.instance)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    let settings = InstanceSettings {
        filter_mode: FilterMode::On,
        filter_upgrades: true,
        titles_enabled: true,
        titles_languages: vec!["en".into()],
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    s.app.state.titles.rebuild().await.unwrap();
}

#[tokio::test]
async fn a_text_search_that_names_one_item_is_judged_by_that_items_profile_and_file() {
    let s = setup().await;
    let h = s.upstream.uri();
    let page = [
        rel(&h, "t1", "The.Godfather.1972.720p.BluRay.x264-GRP"),
        rel(&h, "t2", "The.Godfather.1972.1080p.WEB-DL.DD5.1.H.264-GRP"),
        rel(&h, "t3", "The.Godfather.1972.1080p.BluRay.REMUX.AVC-GRP"),
    ];
    answer(&s.upstream, &[("q", "The Godfather 1972")], &page).await;
    answer(&s.upstream, &[("q", "Godfather Saga")], &page).await;
    enable_two_profiles_with_titles(&s).await;

    // Text that is no item's title: every profile in use judges, and one of them takes 720p; no file
    // is known, so the lower WEB-DL stays too.
    let loose = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&q=Godfather%20Saga").await;
    assert_eq!(titles_of(&loose).len(), 3, "{}", loose.raw);

    // The movie's own title and year: its HD profile refuses 720p, and its Bluray-1080p file makes
    // the WEB-DL no upgrade; the remux is one.
    let sure = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&q=The%20Godfather%201972").await;
    assert_eq!(titles_of(&sure), ["The.Godfather.1972.1080p.BluRay.REMUX.AVC-GRP"], "{}", sure.raw);
    let d = s.last_arr_request().await;
    let rules: Vec<_> = d["releases"].as_array().unwrap().iter().map(|x| x["rule"].as_str().unwrap_or("")).collect();
    assert_eq!(rules, ["quality_not_allowed", "not_an_upgrade", ""], "{d}");
}

/// How RSS releases that name an item are judged, beside the settings of
/// [`enable_two_profiles_with_titles`].
async fn set_rss_items(s: &Setup, mode: FilterMode, rss_items: FilterMode) {
    let settings = InstanceSettings {
        filter_mode: mode,
        filter_rss_items: rss_items,
        titles_enabled: true,
        titles_languages: vec!["en".into()],
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

/// An RSS page of releases the "Any" profile takes. The first two surely name The Godfather, whose
/// HD profile and file reject them; the others are an upgrade for it or name nothing for sure.
const RSS_MIX: [&str; 7] = [
    "The.Godfather.1972.720p.BluRay.x264-GRP",
    "The.Godfather.1972.1080p.WEB-DL.DD5.1.H.264-GRP",
    "The.Godfather.1972.1080p.BluRay.REMUX.AVC-GRP",
    "The.Godfather.720p.BluRay.x264-GRP",
    "The.Godfather.1972.720p.BluRay.x264-OTHERID",
    "Unknown.Movie.2020.720p.BluRay.x264-GRP",
    "Old.Movie.2019.1080p.BluRay.x264-GRP",
];

async fn mount_rss_mix(s: &Setup) {
    let h = s.upstream.uri();
    let items: Vec<String> = RSS_MIX
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let day = if i + 1 == RSS_MIX.len() { "Mon, 12" } else { "Mon, 19" };
            let it = item(&h, &format!("i{i}"), t, &format!("{day} Oct 2026 10:00:00 +0000"));
            // The indexer says this one is another film.
            let id =
                if t.ends_with("OTHERID") { r#"<torznab:attr name="tmdbid" value="999"/></item>"# } else { "</item>" };
            it.replace("</item>", id)
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&items))
        .with_priority(2)
        .mount(&s.upstream)
        .await;
}

#[tokio::test]
async fn an_rss_release_that_surely_names_an_item_is_judged_by_that_item() {
    let s = setup().await;
    mount_rss_mix(&s).await;
    enable_two_profiles_with_titles(&s).await;

    // Off: every profile in use judges, and "Any" takes them all.
    set_rss_items(&s, FilterMode::On, FilterMode::Off).await;
    assert_eq!(titles_of(&s.api(RSS).await), RSS_MIX);
    assert!(s.app.state.filter.recent(s.instance).is_empty());

    set_rss_items(&s, FilterMode::On, FilterMode::On).await;
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), &RSS_MIX[2..], "no year, another id and an unknown film stay: {}", r.raw);
    let d = s.last_arr_request().await;
    let rules: Vec<_> =
        d["releases"].as_array().unwrap().iter().filter(|x| x["decision"] == "filtered").map(|x| &x["rule"]).collect();
    assert_eq!(rules, ["quality_not_allowed", "not_an_upgrade"], "{d}");
    let base = format!("/api/v1/instances/{}/release-filter", s.instance);
    let diag = s.app.send(get(&format!("{base}/diagnostics")).cookie(&s.cookie)).await;
    let scope = |name: &str| {
        let t = &diag.body["scopes"][name];
        (t["judged"].as_u64(), t["removed"].as_u64())
    };
    assert_eq!(scope("rss_item"), (Some(3), Some(2)), "{}", diag.raw);
    assert_eq!(scope("rss"), (Some(7 + 4), Some(0)), "the first poll and the rest of this one: {}", diag.raw);

    let e = s.app.send(get(&format!("{base}/explain?title={}", RSS_MIX[1])).cookie(&s.cookie)).await;
    assert_eq!((&e.body["verdict"], &e.body["recorded"]), (&json!("remove"), &json!(false)), "{}", e.raw);
    assert_eq!((&e.body["item"], &e.body["rule"]), (&json!("The Godfather"), &json!("not_an_upgrade")));
    let e = s.app.send(get(&format!("{base}/explain?title={}", RSS_MIX[3])).cookie(&s.cookie)).await;
    assert_eq!((&e.body["verdict"], e.body["profiles"].as_array().unwrap().len()), (&json!("keep"), 2), "{}", e.raw);
}

#[tokio::test]
async fn judging_rss_by_the_item_can_be_recorded_before_it_removes_anything() {
    assert_eq!(InstanceSettings::default().filter_rss_items, FilterMode::Log);
    let s = setup().await;
    mount_rss_mix(&s).await;
    enable_two_profiles_with_titles(&s).await;

    // The filter removes, but what only the item rejects is recorded: listed and marked in the
    // request log, not counted as removed.
    set_rss_items(&s, FilterMode::On, FilterMode::Log).await;
    assert_eq!(titles_of(&s.api(RSS).await), RSS_MIX);
    let (judged, removed, ..) = counters(&s).await;
    assert_eq!((judged, removed), (7, 0));
    let recent = s.app.state.filter.recent(s.instance);
    let would: Vec<_> = recent.iter().rev().map(|r| (r.title.as_str(), r.rule.as_str(), r.would)).collect();
    assert_eq!(would, [(RSS_MIX[0], "quality_not_allowed", true), (RSS_MIX[1], "not_an_upgrade", true)]);
    let d = s.last_arr_request().await;
    assert_eq!((d["sent"].clone(), d["filtered"].clone()), (json!(7), json!(0)));
    let marked: Vec<_> = decisions(&d).into_iter().filter(|r| r.3.as_deref() == Some("would_filter")).collect();
    assert_eq!(marked.len(), 2, "{d}");
    let explain = format!("/api/v1/instances/{}/release-filter/explain?title={}", s.instance, RSS_MIX[0]);
    let e = s.app.send(get(&explain).cookie(&s.cookie)).await;
    assert_eq!((&e.body["verdict"], &e.body["recorded"]), (&json!("remove"), &json!(true)), "{}", e.raw);

    // The whole filter only records: what it would remove is counted, and nothing goes.
    set_rss_items(&s, FilterMode::Log, FilterMode::On).await;
    assert_eq!(titles_of(&s.api(RSS).await), RSS_MIX);
    let (judged, removed, ..) = counters(&s).await;
    assert_eq!((judged, removed), (14, 2));
}

/// The HD profile asks for a German audio track: the "German" language format scores 200 against a
/// minimum of 100. The Godfather's original language is English, so a release that names no
/// language is English for the *arr (release-filter §6.5).
async fn enable_language(s: &Setup, indexers: serde_json::Value) {
    enable(s, FilterMode::On, false).await;
    let mut profiles = profiles();
    profiles[0]["minFormatScore"] = json!(100);
    profiles[0]["formatItems"] = json!([{ "format": 2, "score": 200 }]);
    let formats = json!([{ "id": 2, "name": "German", "specifications": [ { "implementation": "LanguageSpecification",
        "negate": false, "required": false, "fields": [ { "name": "value", "value": 4 } ] } ] }]);
    let db = &s.app.state.db;
    lib_db::put_cache(
        db,
        s.instance,
        &CacheRow {
            languages_json: "[]".into(),
            profiles_json: profiles.to_string(),
            custom_formats_json: formats.to_string(),
            tags_json: "[]".into(),
            media_mgmt_json: "{}".into(),
            indexers_json: indexers.to_string(),
            limits_json: "{}".into(),
            fetched_at: predatarr::now(),
        },
    )
    .await
    .unwrap();
    // Title lookups name the item of an RSS release.
    let settings = InstanceSettings {
        filter_mode: FilterMode::On,
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE item SET original_lang_raw = 'English' WHERE instance_id = ?")
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

const LANGUAGE_MIX: [&str; 4] = [
    "The.Godfather.1972.1080p.BluRay.x264-GRP",
    "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP",
    "The.Godfather.1972.MULTi.1080p.BluRay.x264-GRP",
    "Unknown.Movie.2020.1080p.BluRay.x264-GRP",
];

#[tokio::test]
async fn language_conditions_are_judged_with_the_items_original_language() {
    let s = setup().await;
    let h = s.upstream.uri();
    let items: Vec<String> = LANGUAGE_MIX.iter().enumerate().map(|(i, t)| rel(&h, &format!("l{i}"), t)).collect();
    answer(&s.upstream, &[("tmdbid", "238")], &items).await;
    enable_language(&s, json!([])).await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        titles_of(&r),
        &LANGUAGE_MIX[1..3],
        "no language word: English, below the minimum; German DL stays; MULTi depends on the indexer's \
         setting in the *arr (not known), so it stays; another movie never reaches the filter (other_title)"
    );
    let recent = s.app.state.filter.recent(s.instance);
    let gone: Vec<(&str, &str)> = recent.iter().map(|r| (r.title.as_str(), r.rule.as_str())).collect();
    assert_eq!(gone, [(LANGUAGE_MIX[0], "below_min_format_score")]);

    // RSS: the release names the library item by its title (the title index), so it is judged the
    // same; a release of an item not in the library stays unsure.
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&items))
        .with_priority(2)
        .mount(&s.upstream)
        .await;
    let r = s.api(RSS).await;
    assert_eq!(titles_of(&r), &LANGUAGE_MIX[1..]);

    // A Radarr from before the language rules ported here: none of its languages is sure.
    lib_db::set_version(&s.app.state.db, s.instance, "5.14.0.9383").await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    assert_eq!(titles_of(&s.api(SEARCH).await), &LANGUAGE_MIX[..3]);
}

#[tokio::test]
async fn multi_releases_follow_the_indexers_multi_language_setting() {
    let s = setup().await;
    let h = s.upstream.uri();
    let items: Vec<String> = LANGUAGE_MIX[..3].iter().enumerate().map(|(i, t)| rel(&h, &format!("m{i}"), t)).collect();
    answer(&s.upstream, &[("tmdbid", "238")], &items).await;
    // The *arr's entry for this proxied indexer says MULTi means English only.
    let base = format!("https://predatarr.test/torznab/{}/{}", s.instance, s.indexer);
    enable_language(&s, json!([{ "base_url": base, "multi_languages": [1] }])).await;
    let r = s.api(SEARCH).await;
    assert_eq!(titles_of(&r), [LANGUAGE_MIX[1]], "MULTi is English here: below the minimum, like the plain one");
}

#[tokio::test]
async fn multi_releases_through_the_combined_entry_follow_its_setting() {
    let s = setup().await;
    let h = s.upstream.uri();
    let items: Vec<String> = LANGUAGE_MIX[..3].iter().enumerate().map(|(i, t)| rel(&h, &format!("c{i}"), t)).collect();
    answer(&s.upstream, &[("tmdbid", "238")], &items).await;
    // One *arr entry for every torrent indexer (indexer-proxy §5.6); MULTi means English there.
    let base = format!("https://predatarr.test/torznab/{}/torrent", s.instance);
    enable_language(&s, json!([{ "base_url": base, "multi_languages": [1] }])).await;
    let url = format!("/torznab/{}/torrent/api?{SEARCH}&apikey={}", s.instance, s.proxy_key);
    let r = s.app.send(get(&url)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(titles_of(&r), [LANGUAGE_MIX[1]], "MULTi is English through the combined entry too");

    // The indexer's own (older) entry says French: the request may have come through either, so
    // MULTi is unknown again and stays.
    let own = format!("https://predatarr.test/torznab/{}/{}", s.instance, s.indexer);
    let both = json!([{ "base_url": base, "multi_languages": [1] }, { "base_url": own, "multi_languages": [2] }]);
    sqlx::query("UPDATE arr_cache SET indexers_json = ? WHERE instance_id = ?")
        .bind(both.to_string())
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    let r = s.app.send(get(&url)).await;
    assert_eq!(titles_of(&r), &LANGUAGE_MIX[1..3]);
}

#[tokio::test]
async fn rules_and_explain_show_how_a_release_is_judged() {
    let s = setup().await;
    let base = format!("/api/v1/instances/{}/release-filter", s.instance);
    let anon = s.app.send(get(&format!("{base}/rules"))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    // Off: nothing is built, so there is nothing to show.
    let off = s.app.send(get(&format!("{base}/rules")).cookie(&s.cookie)).await;
    assert_eq!(off.status, StatusCode::NOT_FOUND, "{}", off.raw);
    enable(&s, FilterMode::On, true).await;

    let rules = s.app.send(get(&format!("{base}/rules")).cookie(&s.cookie)).await;
    assert_eq!(rules.status, StatusCode::OK, "{}", rules.raw);
    assert_eq!(rules.body["in_use"], json!([1]));
    assert_eq!(rules.body["profiles"][0]["name"], "HD-1080p");
    assert_eq!(rules.body["profiles"][0]["formatItems"][0]["score"], -100);
    assert_eq!(rules.body["formats"][0]["name"], "LQ");
    assert_eq!(rules.body["formats"][0]["specifications"][0]["implementation"], "ReleaseGroupSpecification");

    let explain = |title: &str, query: Option<&str>| {
        let mut url = format!("{base}/explain?title={}", urlencode(title));
        if let Some(q) = query {
            url.push_str(&format!("&indexer={}&query={}", s.indexer, urlencode(q)));
        }
        s.app.send(get(&url).cookie(&s.cookie))
    };
    // RSS: every profile in use judges; 720p is not allowed.
    let e = explain("The.Godfather.1972.720p.BluRay.x264-GRP", None).await;
    assert_eq!(e.status, StatusCode::OK, "{}", e.raw);
    assert_eq!((e.body["verdict"].as_str(), e.body["rule"].as_str()), (Some("remove"), Some("quality_not_allowed")));
    assert_eq!(e.body["quality"], "Bluray-720p");
    assert_eq!(e.body["group"], "GRP");
    assert_eq!(e.body["profiles"][0]["quality"], "not_allowed");
    assert!(e.body["file"].is_null(), "RSS has no upgrade rule");

    // The format the profile scores, with its answer and the score interval: below the minimum.
    let e = explain("The.Godfather.1972.1080p.WEB-DL.x264-LQ", None).await;
    assert_eq!(e.body["rule"], "below_min_format_score", "{}", e.raw);
    let p = &e.body["profiles"][0];
    assert_eq!(p["formats"], json!([{ "id": 1, "name": "LQ", "score": -100, "matched": "pass", "unknown": [] }]));
    assert_eq!((p["score_low"].as_i64(), p["score_high"].as_i64()), (Some(-100), Some(-100)));
    assert_eq!(p["quality"], "allowed");

    // A search for the movie: its file is the upgrade rule's yardstick.
    let e = explain("The.Godfather.1972.1080p.BluRay.x264-GRP", Some(SEARCH)).await;
    assert_eq!(e.status, StatusCode::OK, "{}", e.raw);
    assert_eq!(e.body["rule"], "not_an_upgrade", "{}", e.raw);
    assert_eq!(e.body["item"], "The Godfather");
    assert_eq!(e.body["file"]["quality"], "Bluray-1080p");

    // Nothing to go by: kept, unsure.
    let e = explain("Some.Thing-LQ-Raws", None).await;
    assert_eq!(e.body["verdict"], "keep_unsure", "{}", e.raw);
    assert!(e.body["quality"].is_null());
    assert_eq!(e.body["profiles"][0]["quality"], "unknown");
    // ... and why: no source, no resolution, and a name without a year may end anywhere, so its group
    // may be the LQ format's
    assert_eq!(e.body["quality_unparsed"], "no_source_no_resolution");
    assert_eq!(e.body["profiles"][0]["doubts"], json!(["quality_unparsed", "score"]));
    assert_eq!(
        e.body["profiles"][0]["formats"][0]["unknown"],
        json!(["ReleaseGroupSpecification '': group_may_match"])
    );

    let long = "x".repeat(513);
    for bad in [format!("{base}/explain?title="), format!("{base}/explain?title={long}"), format!("{base}/explain")] {
        let r = s.app.send(get(&bad).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let r = s.app.send(get(&format!("{base}/explain?title=a&query=t%3Dnope")).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    let r = s.app.send(get(&format!("{base}/explain?title=a&indexer=9999")).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.raw);
}

/// The movie is 100 minutes long and tagged 7; the limits are what the *arr would list.
async fn limit(s: &Setup, limits: serde_json::Value, indexers: serde_json::Value) {
    let db = &s.app.state.db;
    sqlx::query("UPDATE arr_cache SET limits_json = ?, indexers_json = ? WHERE instance_id = ?")
        .bind(limits.to_string())
        .bind(indexers.to_string())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE item SET runtime = 100, tags_json = '[7]' WHERE instance_id = ? AND arr_id = 1")
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

fn sized(host: &str, guid: &str, title: &str, mb: u64) -> String {
    rel(host, guid, title).replace("1500000000", &(mb << 20).to_string())
}

/// `(size_limit, release_profile)` of the day's counters.
async fn limit_counters(s: &Setup) -> (i64, i64) {
    s.app.state.filter.flush().await;
    sqlx::query_as("SELECT size_limit, release_profile FROM filter_day WHERE instance_id = ?")
        .bind(s.instance)
        .fetch_one(&s.app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_size_outside_the_limits_is_removed_when_the_movie_is_known() {
    let s = setup().await;
    let h = s.upstream.uri();
    let web = |g: &str| format!("The.Godfather.1972.1080p.WEB-DL.DD5.1.H.264-{g}");
    let page = [
        sized(&h, "s1", &web("Small"), 999),
        sized(&h, "s2", &web("Least"), 1000),
        sized(&h, "s3", &web("Most"), 5000),
        sized(&h, "s4", &web("Large"), 5001),
        // No limit is listed for its quality, but nothing over the maximum is taken.
        sized(&h, "s5", "The.Godfather.1972.1080p.BluRay.x264-Fine", 9000),
        sized(&h, "s6", "The.Godfather.1972.1080p.BluRay.x264-Huge", 9001),
    ];
    answer(&s.upstream, &[("tmdbid", "238")], &page).await;
    enable(&s, FilterMode::On, false).await;
    let limits = json!({ "sizes": [{ "quality": "WEBDL-1080p", "min": 10.0, "max": 50.0 },
                                   { "quality": "Bluray-1080p", "min": 0.0, "max": null }],
                         "maximum_size": 9000, "release_profiles": [] });
    limit(&s, limits.clone(), json!([])).await;
    let kept = titles_of(&s.api(SEARCH).await);
    assert_eq!(kept, [web("Least"), web("Most"), "The.Godfather.1972.1080p.BluRay.x264-Fine".into()]);
    let d = s.last_arr_request().await;
    let rules: Vec<_> = d["releases"].as_array().unwrap().iter().map(|x| x["rule"].as_str().unwrap_or("")).collect();
    assert_eq!(rules, ["size_limit", "", "", "size_limit", "", "size_limit"], "{d}");
    assert_eq!(limit_counters(&s).await, (3, 0));

    // A movie whose length is not known: only the maximum counts.
    sqlx::query("UPDATE item SET runtime = NULL").execute(&s.app.state.db).await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    assert_eq!(titles_of(&s.api(SEARCH).await).len(), 5);
    let id = s.instance;
    let url = format!("/api/v1/instances/{id}/release-filter/diagnostics");
    let d = s.app.send(get(&url).cookie(&s.cookie)).await;
    assert!(d.raw.contains("size_runtime"), "{}", d.raw);
}

#[tokio::test]
async fn release_profiles_remove_by_their_words_tags_and_indexer() {
    let s = setup().await;
    let h = s.upstream.uri();
    let titles = [
        "The.Godfather.1972.German.1080p.WEB-DL.H.264-GRP",
        "The.Godfather.1972.GERMAN.1080p.WEB-DL.x265-GRP",
        "The.Godfather.1972.1080p.WEB-DL.H.264-GRP",
    ];
    let page: Vec<_> = titles.iter().enumerate().map(|(i, t)| rel(&h, &format!("w{i}"), t)).collect();
    answer(&s.upstream, &[("tmdbid", "238")], &page).await;
    enable(&s, FilterMode::On, false).await;
    let entry = |id: i64, path: &str| json!({ "id": id, "base_url": format!("https://predatarr.test/torznab/{}/{path}", s.instance), "multi_languages": [] });
    let own = json!([entry(4, &s.indexer.to_string())]);
    let words = |over: serde_json::Value| {
        let mut p = json!({ "id": 1, "name": "German", "required": ["german"], "ignored": ["/x26[5]/i"],
                            "indexer_id": 0, "tags": [], "unfamiliar": false });
        p.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
        json!({ "sizes": [], "maximum_size": 0, "release_profiles": [p] })
    };
    limit(&s, words(json!({})), own.clone()).await;
    assert_eq!(titles_of(&s.api(SEARCH).await), &titles[..1]);
    assert_eq!(limit_counters(&s).await, (0, 2));

    for (over, indexers, kept) in [
        // The movie's tag, or another.
        (json!({ "tags": [7, 8] }), own.clone(), 1),
        (json!({ "tags": [8] }), own.clone(), 3),
        // This indexer's entry in the *arr, or another's.
        (json!({ "indexer_id": 4 }), own.clone(), 1),
        (json!({ "indexer_id": 5 }), own.clone(), 3),
        // The combined entry may be the one that asks: not sure.
        (json!({ "indexer_id": 4 }), json!([entry(4, &s.indexer.to_string()), entry(6, "torrent")]), 3),
        // A setting this predatarr does not know.
        (json!({ "unfamiliar": true }), own.clone(), 3),
    ] {
        limit(&s, words(over.clone()), indexers).await;
        assert_eq!(titles_of(&s.api(SEARCH).await), &titles[..kept], "{over}");
    }
}

#[tokio::test]
async fn an_rss_release_is_judged_by_its_own_movies_length_and_tags() {
    let s = setup().await;
    let h = s.upstream.uri();
    let titles = [
        "The.Godfather.1972.1080p.WEB-DL.H.264-GRP",
        "Unknown.Movie.2020.1080p.WEB-DL.H.264-GRP",
        "Unknown.Movie.2020.1080p.WEB-DL.H.264-Never",
        "Unknown.Movie.2021.1080p.WEB-DL.H.264-GRP",
    ];
    let page: Vec<_> = titles.iter().enumerate().map(|(i, t)| rel(&h, &format!("r{i}"), t)).collect();
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(feed(&page))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    enable_two_profiles_with_titles(&s).await;
    let profile = |id: i64, ignored: &str, tags: serde_json::Value| {
        json!({ "id": id, "name": "", "required": [], "ignored": [ignored], "indexer_id": 0, "tags": tags,
                "unfamiliar": false })
    };
    // At most 1000 MB for the 100 minutes of the one movie in the library: 1430 MB is too much for it,
    // and not known to be for the others. The tagged profile is for no movie that is not in the library.
    let limits = json!({ "sizes": [{ "quality": "WEBDL-1080p", "min": null, "max": 10.0 }], "maximum_size": 0,
                         "release_profiles": [profile(1, "never", json!([])), profile(2, "2020", json!([7]))] });
    limit(&s, limits, json!([])).await;
    // What the item a release names would remove is only recorded at first.
    assert_eq!(titles_of(&s.api(RSS).await), [titles[0], titles[1], titles[3]]);
    assert_eq!(limit_counters(&s).await, (0, 1));
    let recent = s.app.state.filter.recent(s.instance);
    assert!(recent.iter().any(|r| r.title == titles[0] && r.rule == "size_limit" && r.would), "{recent:?}");

    sqlx::query("UPDATE instance SET settings_json = json_set(settings_json, '$.filter_rss_items', 'on') WHERE id = ?")
        .bind(s.instance)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    assert_eq!(titles_of(&s.api(RSS).await), [titles[1], titles[3]]);
    assert_eq!(limit_counters(&s).await, (1, 2));
}

#[tokio::test]
async fn the_tester_shows_sizes_and_release_profiles() {
    let s = setup().await;
    let base = format!("/api/v1/instances/{}/release-filter", s.instance);
    enable(&s, FilterMode::On, false).await;
    let limits = json!({ "sizes": [{ "quality": "WEBDL-1080p", "min": 10.0, "max": 50.0 }], "maximum_size": 9000,
        "release_profiles": [{ "id": 3, "name": "Words", "required": ["german", "french"], "ignored": ["x265", "cam"],
                               "indexer_id": 0, "tags": [7], "unfamiliar": false }] });
    limit(&s, limits.clone(), json!([])).await;
    let rules = s.app.send(get(&format!("{base}/rules")).cookie(&s.cookie)).await;
    assert_eq!(rules.body["limits"], limits, "{}", rules.raw);

    let explain = async |title: &str, size: u64, query: &str| {
        let url = format!("{base}/explain?title={}&size={size}&query={}", urlencode(title), urlencode(query));
        let e = s.app.send(get(&url).cookie(&s.cookie)).await;
        assert_eq!(e.status, StatusCode::OK, "{}", e.raw);
        e.body
    };
    let e = explain("The.Godfather.1972.German.1080p.WEB-DL.H.264-GRP", 6000 << 20, SEARCH).await;
    assert_eq!((&e["verdict"], &e["rule"]), (&json!("remove"), &json!("size_limit")), "{e}");
    assert_eq!(
        e["size_limit"],
        json!({ "minutes_low": 100, "minutes_high": 100, "min": 1000u64 << 20, "max": 5000u64 << 20 })
    );
    assert_eq!(e["size_maximum"], json!(9000u64 << 20));
    assert_eq!(e["release_profiles"][0]["refuses"], "fail");

    let e = explain("The.Godfather.1972.1080p.WEB-DL.x265-GRP", 2000 << 20, SEARCH).await;
    assert_eq!((&e["verdict"], &e["rule"]), (&json!("remove"), &json!("release_profile")), "{e}");
    assert_eq!(
        e["release_profiles"],
        json!([{ "id": 3, "name": "Words", "required": ["german", "french"], "has_required": "fail",
                 "ignored": ["x265"], "refuses": "pass" }])
    );
    // RSS, and no title index: no movie, so no length and no tags.
    let e = explain("The.Godfather.1972.1080p.WEB-DL.x265-GRP", 6000 << 20, "").await;
    assert_eq!(e["verdict"], "keep", "{e}");
    assert!(e["size_limit"].is_null() && e["release_profiles"] == json!([]), "{e}");
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Five refused releases named after the offset asked for: every page is full and new.
struct EveryPageFull(String);
impl wiremock::Respond for EveryPageFull {
    fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
        let offset =
            req.url.query_pairs().find(|(k, _)| k == "offset").map(|(_, v)| v.into_owned()).unwrap_or_default();
        let items: Vec<String> = (0..5)
            .map(|i| rel(&self.0, &format!("o{offset}-{i}"), &format!("The.Godfather.1972.720p.BluRay.x264-G{i}")))
            .collect();
        feed(&items)
    }
}

#[tokio::test]
async fn the_page_walk_stops_after_a_few_pages_or_when_nothing_new_comes() {
    let small = "t=movie&cat=2000,2040&extended=1&offset=0&limit=5&tmdbid=238&imdbid=0068646";
    // Every page full and new: ten pages in all, not on to offset 1000.
    let s = setup().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .and(query_param("tmdbid", "238"))
        .respond_with(EveryPageFull(s.upstream.uri()))
        .with_priority(1)
        .mount(&s.upstream)
        .await;
    enable(&s, FilterMode::On, true).await;
    assert_eq!(s.api(small).await.status, StatusCode::OK);
    assert_eq!(searches(&s.upstream).await, 10, "ten pages, as the *arr would ask");

    // An indexer that ignores the offset sends the same page again: the walk ends there.
    let s = setup().await;
    let h = s.upstream.uri();
    let same: Vec<String> =
        (0..5).map(|i| rel(&h, &format!("same-{i}"), &format!("The.Godfather.1972.720p.BluRay.x264-G{i}"))).collect();
    answer(&s.upstream, &[("tmdbid", "238")], &same).await;
    enable(&s, FilterMode::On, true).await;
    assert_eq!(s.api(small).await.status, StatusCode::OK);
    assert_eq!(searches(&s.upstream).await, 2, "one repeated page ends the walk");
}

#[tokio::test]
async fn diagnostics_say_why_releases_stayed_unsure() {
    let s = setup().await;
    mount_mixed(&s).await;
    let odd = "The.Godfather.1972.UHDBDRip.x265-LQ-GER";
    answer(&s.upstream, &[("q", "Godfather")], &[rel(&s.upstream.uri(), "t1", odd)]).await;
    enable(&s, FilterMode::Log, true).await;
    let r = s.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let key = r.body["key"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/ai/instances/{}/release-filter/diagnostics", s.instance);
    let ai = |q: &str| s.app.send(get(&format!("{base}{q}")).header("authorization", &format!("Bearer {key}")));
    assert_eq!(ai("").await.status, StatusCode::NOT_FOUND, "nothing judged yet");

    // The movie search: the source-less 1080p is no quality the profile lists, so neither R1 nor
    // the upgrade rule can decide. A text search: `UHDBDRip` is a source since Radarr 5.28 only, and
    // since then `-LQ-GER` is the group LQ, which was `LQ-GER` before.
    s.api(SEARCH).await;
    let r = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&q=Godfather").await;
    assert_eq!(titles_of(&r), [odd]);

    let d = ai("?samples=format:&recent=5").await;
    assert_eq!(d.status, StatusCode::OK, "{}", d.raw);
    let b = &d.body;
    assert_eq!(b["unsure"], 2, "{b}");
    let scope = &b["scopes"]["item_with_file"];
    assert_eq!((scope["judged"].as_u64(), scope["removed"].as_u64()), (Some(5), Some(3)), "{b}");
    assert_eq!((scope["kept_sure"].as_u64(), scope["kept_unsure"].as_u64()), (Some(1), Some(1)), "{b}");
    assert_eq!(b["scopes"]["text_search"]["kept_unsure"], 1, "{b}");
    let count = |list: &str, key: &str| {
        b[list].as_array().unwrap().iter().find(|c| c["key"] == key).and_then(|c| c["count"].as_u64())
    };
    for route in ["quality_not_listed", "upgrade_release_quality", "quality_unparsed", "score"] {
        assert_eq!(count("routes", route), Some(1), "{route}: {b}");
    }
    assert_eq!(b["only"], json!([]), "each kept release has two doubts");
    assert_eq!(b["quality_unparsed"], json!([{ "key": "versions_differ", "count": 1 }]));
    assert_eq!(b["quality_not_listed"], json!([{ "key": "HDTV-1080p", "count": 1 }]));
    assert_eq!(b["upgrade"], json!([{ "key": "upgrade_release_quality", "count": 1 }]));
    assert_eq!(
        b["formats"],
        json!([{ "id": 1, "name": "LQ", "unknown": 1, "only": 0,
                 "conditions": [{ "key": "ReleaseGroupSpecification '': group_may_match", "count": 1 }] }])
    );
    assert_eq!(b["profiles"], json!([{ "id": 1, "name": "HD-1080p", "unsure": 2 }]));
    // Examples: only the keys asked for, with the profile's answer in full.
    let keys: Vec<&str> = b["sample_keys"].as_array().unwrap().iter().filter_map(|k| k["key"].as_str()).collect();
    assert!(keys.contains(&"format:1") && keys.contains(&"quality:versions_differ"), "{keys:?}");
    assert_eq!(b["samples"].as_object().unwrap().keys().collect::<Vec<_>>(), ["format:1"]);
    let ex = &b["samples"]["format:1"][0];
    assert_eq!((ex["title"].as_str(), ex["scope"].as_str()), (Some(odd), Some("text_search")));
    assert_eq!(ex["quality_unparsed"], "versions_differ");
    assert_eq!(ex["profiles"][0]["doubts"], json!(["quality_unparsed", "score"]));
    assert_eq!(ex["profiles"][0]["formats"][0]["unknown"], json!(["ReleaseGroupSpecification '': group_may_match"]));
    let recent: Vec<&str> = b["recent"].as_array().unwrap().iter().filter_map(|r| r["title"].as_str()).collect();
    assert_eq!(recent, [odd, "The.Godfather.1972.1080p.x264-GRP"], "newest first");
    assert_eq!(b["recent"][1]["file"]["quality"], "Bluray-1080p");

    for bad in ["?recent=51", "?limit=3", &format!("?samples={}", "x".repeat(101))] {
        assert_eq!(ai(bad).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let other = s
        .app
        .send(
            get("/api/v1/ai/instances/9999/release-filter/diagnostics")
                .header("authorization", &format!("Bearer {key}")),
        )
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    // A session cookie does not open the AI API.
    let r = s.app.send(get(&base).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // The Release filter page reads the same report with its session, and nothing without one.
    let page = format!("/api/v1/instances/{}/release-filter/diagnostics?samples=format:&recent=5", s.instance);
    let seen = s.app.send(get(&page).cookie(&s.cookie)).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.raw);
    assert_eq!(seen.body, d.body);
    assert_eq!(s.app.send(get(&page)).await.status, StatusCode::UNAUTHORIZED);
}

/// The Godfather's file becomes a PROPER of the LQ group (score -100), and the *arr's "Propers and
/// Repacks" is `propers` (none: its media management does not say).
async fn proper_file(s: &Setup, propers: Option<&str>) {
    let db = &s.app.state.db;
    let file = FileEvidence {
        quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
        cf_score: -100,
        cutoff_not_met: true,
        scored: true,
        revised: true,
        audio: Some(predatarr::lang::parse_track_list("eng")),
        ..FileEvidence::default()
    };
    sqlx::query("UPDATE item SET file_json = ? WHERE instance_id = ?")
        .bind(serde_json::to_string(&file).unwrap())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    let media = propers.map_or(json!({}), |p| json!({ "downloadPropersAndRepacks": p }));
    let mut cache = lib_db::get_cache(db, s.instance).await.unwrap().unwrap();
    cache.media_mgmt_json = media.to_string();
    lib_db::put_cache(db, s.instance, &cache).await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
}

#[tokio::test]
async fn a_first_release_is_no_upgrade_of_a_proper_the_arr_prefers() {
    let s = setup().await;
    let h = s.upstream.uri();
    let plain = "The.Godfather.1972.1080p.BluRay.x264-GRP";
    let proper = "The.Godfather.1972.PROPER.1080p.BluRay.x264-GRP";
    let remux = "The.Godfather.1972.1080p.Remux.AVC.DTS-HD.MA-GRP";
    answer(&s.upstream, &[("tmdbid", "238")], &[rel(&h, "r1", plain), rel(&h, "r2", proper), rel(&h, "r3", remux)])
        .await;
    enable(&s, FilterMode::On, true).await;

    // The *arr prefers revisions: the first release of the file's own quality is refused, however
    // much better it scores (0 against the file's -100); a PROPER and a better quality stay.
    proper_file(&s, Some("preferAndUpgrade")).await;
    assert_eq!(titles_of(&s.api(SEARCH).await), [proper, remux]);
    let log = s.last_arr_request().await;
    let dropped: Vec<_> = log["releases"].as_array().unwrap().iter().filter(|r| r["decision"] == "filtered").collect();
    assert_eq!(dropped.len(), 1, "{log}");
    assert_eq!((&dropped[0]["title"], &dropped[0]["rule"]), (&json!(plain), &json!("not_an_upgrade")));
    let explain =
        format!("/api/v1/instances/{}/release-filter/explain?title={plain}&query=t%3Dmovie%26tmdbid%3D238", s.instance);
    let why = s.app.send(get(&explain).cookie(&s.cookie)).await;
    assert_eq!(why.status, StatusCode::OK, "{}", why.raw);
    assert_eq!(
        (&why.body["verdict"], &why.body["file"]["revision"]),
        (&json!("remove"), &json!("held")),
        "{}",
        why.raw
    );

    // "Do not Prefer": the score decides again. An *arr that does not say: kept, not sure.
    proper_file(&s, Some("doNotPrefer")).await;
    assert_eq!(titles_of(&s.api(SEARCH).await), [plain, proper, remux]);
    assert_eq!(s.app.send(get(&explain).cookie(&s.cookie)).await.body["file"]["revision"], "first");
    proper_file(&s, None).await;
    assert_eq!(titles_of(&s.api(SEARCH).await), [plain, proper, remux]);
    let unsure = s.app.send(get(&explain).cookie(&s.cookie)).await;
    assert_eq!((&unsure.body["verdict"], &unsure.body["file"]["revision"]), (&json!("keep_unsure"), &json!("unknown")));
    assert_eq!(unsure.body["profiles"][0]["doubts"], json!(["upgrade_revision"]));
}

#[tokio::test]
async fn items_a_preferred_proper_holds_back_are_counted_for_the_instance() {
    let s = setup().await;
    enable(&s, FilterMode::On, true).await;
    proper_file(&s, Some("preferAndUpgrade")).await;
    let db = &s.app.state.db;
    let preflight = format!("/api/v1/instances/{}/preflight", s.instance);
    // No violation yet: nothing is held back.
    let none = s.app.send(get(&preflight).cookie(&s.cookie)).await;
    let warned = |r: &Resp| r.body["warnings"].as_array().unwrap().contains(&json!("propers_preferred"));
    assert_eq!((&none.body["held_by_revision"], warned(&none)), (&json!(0), false), "{}", none.raw);

    sqlx::query("INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) SELECT id, 'violation', 4, 0, 1 FROM item")
        .execute(db)
        .await
        .unwrap();
    let held = s.app.send(get(&preflight).cookie(&s.cookie)).await;
    assert_eq!(held.status, StatusCode::OK, "{}", held.raw);
    assert_eq!((&held.body["held_by_revision"], warned(&held)), (&json!(1), true), "{}", held.raw);

    // The AI overview says so for the instance.
    let key = s.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&s.cookie)).await;
    let bearer = format!("Bearer {}", key.body["key"].as_str().unwrap());
    let overview = s.app.send(get("/api/v1/ai/overview").header("authorization", &bearer)).await;
    assert_eq!(overview.status, StatusCode::OK, "{}", overview.raw);
    let said = overview.body["problems"].as_array().unwrap().iter().any(|p| {
        p["severity"] == "info"
            && p["message"].as_str().is_some_and(|m| m.starts_with("1 item(s) with an audio violation"))
    });
    assert!(said, "{}", overview.body["problems"]);

    // "Do not Prefer" in the *arr: nothing is held back any more.
    proper_file(&s, Some("doNotPrefer")).await;
    let free = s.app.send(get(&preflight).cookie(&s.cookie)).await;
    assert_eq!((&free.body["held_by_revision"], warned(&free)), (&json!(0), false), "{}", free.raw);
}

/// The scene counts TVDB's two seasons of this series as three, and Sonarr searches by the scene's
/// numbers (docs/specs/release-filter-probe/scene): `season=2&ep=1` is TVDB's S01E03, which has no
/// file, and not S02E01, which has a better one than the release.
#[tokio::test]
async fn a_search_by_scene_numbers_is_compared_with_the_file_of_its_own_episode() {
    let s = setup().await;
    let db = &s.app.state.db;
    let sonarr = MockServer::start().await;
    let get_json = |p: &str, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(p.to_owned()))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
    };
    let episode = |id: i64, own: (i64, i64), scene: (i64, i64), file: i64| {
        json!({ "id": id, "seriesId": 1, "seasonNumber": own.0, "episodeNumber": own.1, "sceneSeasonNumber": scene.0,
                "sceneEpisodeNumber": scene.1, "title": "Part", "airDateUtc": "2020-01-01T00:00:00Z", "monitored": true,
                "hasFile": file > 0, "episodeFileId": file })
    };
    get_json(
        "/api/v3/series",
        json!([{ "id": 1, "title": "Splitshow", "tvdbId": 900002, "monitored": true, "qualityProfileId": 1,
                 "useSceneNumbering": true, "alternateTitles": [] }]),
    )
    .mount(&sonarr)
    .await;
    get_json(
        "/api/v3/episode",
        json!([
            episode(11, (1, 1), (1, 1), 0),
            episode(12, (1, 2), (1, 2), 0),
            episode(13, (1, 3), (2, 1), 0),
            episode(21, (2, 1), (3, 1), 501)
        ]),
    )
    .mount(&sonarr)
    .await;
    get_json(
        "/api/v3/episodefile",
        json!([{ "id": 501, "seriesId": 1, "seasonNumber": 2, "relativePath": "S02E01.mkv", "size": 500,
                 "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 } },
                 "customFormatScore": 0, "qualityCutoffNotMet": true, "mediaInfo": { "audioLanguages": "eng" } }]),
    )
    .mount(&sonarr)
    .await;
    get_json("/api/v3/filesystem", json!({ "files": [] })).mount(&sonarr).await;
    get_json("/api/v3/qualityprofile", profiles()).mount(&sonarr).await;
    get_json("/api/v3/customformat", formats()).mount(&sonarr).await;
    arr::meta(&sonarr, "sonarr").await;
    sqlx::query("UPDATE instance SET kind = 'sonarr', base_url = ? WHERE id = ?")
        .bind(sonarr.uri())
        .bind(s.instance)
        .execute(db)
        .await
        .unwrap();
    let inst = lib_db::get_instance(db, s.instance).await.unwrap().unwrap();
    s.app.state.hunt.sync_now(&inst).await.unwrap();
    set_mode(&s, FilterMode::On, true).await;

    let h = s.upstream.uri();
    for (season, name) in
        [("2", "Splitshow.S02E01.1080p.WEB-DL.x264-GRP"), ("3", "Splitshow.S03E01.1080p.WEB-DL.x264-GRP")]
    {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", "tvsearch"))
            .and(query_param("season", season))
            .respond_with(feed(&[rel(&h, name, name).replace("2040", "5040")]))
            .with_priority(1)
            .mount(&s.upstream)
            .await;
    }
    let search = |season: i64| {
        format!("t=tvsearch&cat=5000,5040&extended=1&offset=0&limit=100&tvdbid=900002&season={season}&ep=1")
    };
    assert_eq!(titles_of(&s.api(&search(2)).await), ["Splitshow.S02E01.1080p.WEB-DL.x264-GRP"], "S01E03 has no file");
    assert!(titles_of(&s.api(&search(3)).await).is_empty(), "S02E01 has a better one");

    // Without the numbers the search would be taken for TVDB's S02E01, and the wanted release removed.
    sqlx::query("UPDATE item SET search_numbers = NULL").execute(db).await.unwrap();
    s.app.state.filter.rebuild().await.unwrap();
    assert!(titles_of(&s.api(&search(2)).await).is_empty());
}
