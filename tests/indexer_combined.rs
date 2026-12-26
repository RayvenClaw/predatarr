//! The combined entry (docs/specs/indexer-proxy.md §5.6): the *arr has one indexer per protocol,
//! `/torznab/<instance>/torrent`, and predatarr asks every linked indexer behind it.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

/// Caps of an indexer that searches by text only.
const TEXT_CAPS: &str = r#"<?xml version="1.0"?><caps><server title="text"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><movie-search available="yes" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2045" name="Movies/UHD"/></category></categories></caps>"#;

/// Caps as Newznab's own documentation shows them: functions, and no list of what they take.
const BARE_CAPS: &str = r#"<?xml version="1.0"?><caps><server title="bare"/><limits max="100" default="100"/>
<searching><search available="yes"/><tv-search available="yes"/><movie-search available="yes"/></searching>
<categories><category id="2000" name="Movies"/></categories></caps>"#;

struct Two {
    s: Setup,
    second: i64,
    upstream2: MockServer,
}

impl Two {
    fn url(&self, query: &str) -> String {
        format!("/torznab/{}/torrent/api?{query}&apikey={}", self.s.instance, self.s.proxy_key)
    }

    async fn api(&self, query: &str) -> Resp {
        self.s.app.send(get(&self.url(query))).await
    }

    async fn link_second(&self, body: Value) {
        let r = self
            .s
            .app
            .send(
                req(Method::PUT, &format!("/api/v1/instances/{}/indexers/{}", self.s.instance, self.second))
                    .body(body.to_string())
                    .cookie(&self.s.cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    }
}

/// The usual setup plus a second torrent indexer, on its own mock, linked to the same instance.
async fn two(second_caps: Option<&str>, link: Value) -> Two {
    let s = setup().await;
    let upstream2 = MockServer::start().await;
    match second_caps {
        Some(caps) => {
            Mock::given(method("GET"))
                .and(path("/api"))
                .and(query_param("t", "caps"))
                .respond_with(xml(caps.to_owned()))
                .with_priority(1)
                .mount(&upstream2)
                .await;
            mount_ok(&upstream2).await;
        }
        None => mount_ok(&upstream2).await,
    }
    let created = s
        .app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "second", "protocol": "torrent", "base_url": upstream2.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let t = Two { second: created.body["id"].as_i64().unwrap(), s, upstream2 };
    t.link_second(link).await;
    t
}

fn guids(raw: &str) -> Vec<String> {
    raw.split("<guid isPermaLink=\"false\">").skip(1).map(|p| p[..p.find('<').unwrap()].to_owned()).collect()
}

async fn received(server: &MockServer) -> Vec<Vec<(String, String)>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api" && r.url.query_pairs().any(|(k, v)| k == "t" && v != "caps"))
        .map(|r| r.url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect())
        .collect()
}

fn param<'a>(q: &'a [(String, String)], k: &str) -> Option<&'a str> {
    q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

#[tokio::test]
async fn one_request_reaches_every_linked_indexer_and_one_answer_comes_back() {
    let t = two(None, json!({})).await;
    let r = t.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((searches(&t.s.upstream).await, searches(&t.upstream2).await), (1, 1));
    // Both answered mock-0 and mock-1: the second indexer's keep apart by their indexer.
    let mut g = guids(&r.raw);
    g.sort();
    let second = t.second;
    assert_eq!(g, ["mock-0", &format!("mock-0#{second}"), "mock-1", &format!("mock-1#{second}")]);
    // Each release downloads through its own indexer, and no upstream key leaves predatarr.
    let inst = t.s.instance;
    for ix in [t.s.indexer, second] {
        assert_eq!(r.raw.matches(&format!("/torznab/{inst}/{ix}/dl/")).count(), 4, "link and enclosure, twice");
    }
    assert!(!r.raw.contains(UPSTREAM_KEY));
    // The same search again is answered from each indexer's cache.
    t.api(SEARCH).await;
    assert_eq!((searches(&t.s.upstream).await, searches(&t.upstream2).await), (1, 1));
}

/// Sonarr searches an episode by the show's titles too. An indexer with nothing but plain search used
/// to be asked for the show alone, and answered with its newest episodes.
#[tokio::test]
async fn a_title_search_for_an_episode_names_it_to_an_indexer_without_tv_search() {
    let t = two(Some(TEXT_CAPS), json!({})).await;
    let r = t.api("t=tvsearch&cat=2000&extended=1&offset=0&limit=100&q=mudlarks&season=2&ep=7").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let first = &received(&t.s.upstream).await[0];
    let asked = |q: &[(String, String)]| ["t", "q", "season", "ep"].map(|k| param(q, k).map(str::to_owned));
    let some = |v: [&str; 4]| v.map(|v| (!v.is_empty()).then(|| v.to_owned()));
    assert_eq!(asked(first), some(["tvsearch", "mudlarks", "2", "7"]));
    assert_eq!(asked(&received(&t.upstream2).await[0]), some(["search", "mudlarks S02E07", "", ""]));
}

#[tokio::test]
async fn an_indexer_that_lists_no_parameters_is_asked_as_the_arrs_would_ask_it() {
    let t = two(Some(BARE_CAPS), json!({})).await;
    t.api(SEARCH).await;
    let got = received(&t.upstream2).await;
    assert_eq!(got.len(), 1, "it was never searched at all");
    assert_eq!((param(&got[0], "imdbid"), param(&got[0], "tmdbid")), (Some("0133093"), None));
    // Its own entry says what it takes, so the *arr searches it there as well.
    let own = t.s.app.send(get(&format!("/torznab/{}/{}/api?t=caps&apikey={}", t.s.instance, t.second, t.s.proxy_key)));
    let caps = own.await.raw;
    assert!(caps.contains(r#"<tv-search available="yes" supportedParams="q,rid,season,ep"/>"#), "{caps}");
    assert!(caps.contains(r#"<movie-search available="yes" supportedParams="q,imdbid"/>"#), "{caps}");
}

#[tokio::test]
async fn caps_offer_what_any_linked_indexer_offers() {
    let t = two(Some(TEXT_CAPS), json!({})).await;
    let c = t.api("t=caps").await;
    assert_eq!(c.status, StatusCode::OK, "{}", c.raw);
    assert!(c.raw.contains(r#"<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/>"#), "{}", c.raw);
    assert!(c.raw.contains(r#"id="2040""#) && c.raw.contains(r#"id="2045""#), "{}", c.raw);
    assert!(!c.raw.contains("mock-indexer") && !c.raw.contains("title=\"text\""), "no upstream server details");
}

#[tokio::test]
async fn an_indexer_without_id_search_is_asked_by_the_library_title() {
    let t = two(Some(TEXT_CAPS), json!({})).await;
    // No caps request first: the *arr keeps caps for days, so a search may come before any.
    // Not in the library: the text-only indexer cannot tell which movie, so it is not asked.
    t.api(SEARCH).await;
    assert_eq!((searches(&t.s.upstream).await, searches(&t.upstream2).await), (1, 0));
    let d = t.s.last_arr_request().await;
    assert_eq!(d["skipped"][0]["reason"], json!("no_title"), "{d}");

    sqlx::query(
        "INSERT INTO media_title (instance_id, kind, arr_id, tmdb_id, imdb_id, title, year, synced_at)
         VALUES (?, 'movie', 1, 603, 133093, 'The Matrix', 1999, 1)",
    )
    .bind(t.s.instance)
    .execute(&t.s.app.state.db)
    .await
    .unwrap();
    t.api(&SEARCH.replace("603", "604").replace("0133093", "0133094")).await;
    assert_eq!(searches(&t.upstream2).await, 0, "a movie the library does not have");
    let r = t.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603").await;
    assert_eq!(r.status, StatusCode::OK);
    let asked = received(&t.upstream2).await;
    let last = asked.last().expect("the text-only indexer was asked");
    assert_eq!((param(last, "t"), param(last, "q")), (Some("movie"), Some("The Matrix 1999")), "{last:?}");
    assert_eq!((param(last, "tmdbid"), param(last, "imdbid")), (None, None));
    // The id indexer got the ids.
    let first = received(&t.s.upstream).await;
    assert_eq!(param(first.last().unwrap(), "tmdbid"), Some("603"));
}

#[tokio::test]
async fn an_indexer_marked_as_ignoring_ids_is_asked_by_title_and_its_own_entry_offers_no_ids() {
    let t = two(None, json!({})).await;
    sqlx::query(
        "INSERT INTO media_title (instance_id, kind, arr_id, tvdb_id, imdb_id, title, synced_at)
         VALUES (?, 'series', 1, 900001, 9000001, 'Mudlarks', 1)",
    )
    .bind(t.s.instance)
    .execute(&t.s.app.state.db)
    .await
    .unwrap();
    let url = format!("/api/v1/indexers/{}", t.second);
    let marked = json!({ "name": "second", "protocol": "torrent", "base_url": t.upstream2.uri(), "allow_http": true, "ignores_ids": true });
    let r = t.s.app.send(req(Method::PUT, &url).body(marked.to_string()).cookie(&t.s.cookie)).await;
    assert_eq!((r.status, r.body["ignores_ids"].clone()), (StatusCode::OK, json!(true)), "{}", r.raw);

    let episode = "t=tvsearch&cat=5000&extended=1&offset=0&limit=100&tvdbid=900001&imdbid=9000001&season=2&ep=7";
    assert_eq!(t.api(episode).await.status, StatusCode::OK);
    let asked = received(&t.upstream2).await;
    let last = asked.last().expect("the marked indexer was asked");
    assert_eq!(
        (param(last, "t"), param(last, "q"), param(last, "season"), param(last, "ep")),
        (Some("tvsearch"), Some("Mudlarks"), Some("2"), Some("7")),
        "{last:?}"
    );
    assert_eq!((param(last, "tvdbid"), param(last, "imdbid")), (None, None));
    let other = received(&t.s.upstream).await;
    assert_eq!(param(other.last().unwrap(), "tvdbid"), Some("900001"), "an unmarked indexer still gets the ids");

    // Its own entry announces no id search, so an *arr linked to it alone searches by title.
    let own = |q: &str| format!("/torznab/{}/{}/api?{q}&apikey={}", t.s.instance, t.second, t.s.proxy_key);
    let caps = t.s.app.send(get(&own("t=caps"))).await;
    assert!(caps.raw.contains(r#"<tv-search available="yes" supportedParams="q,season,ep"/>"#), "{}", caps.raw);
    assert!(!caps.raw.contains("tvdbid"), "{}", caps.raw);
    // An *arr that still holds the old caps and sends the ids anyway is answered by title too.
    assert_eq!(t.s.app.send(get(&own(episode))).await.status, StatusCode::OK);
    let d = t.s.last_arr_request().await;
    assert_eq!(d["answers"][0]["query"].as_str().map(|q| q.contains("q=mudlarks")), Some(true), "{d}");
    assert!(received(&t.upstream2).await.iter().all(|q| param(q, "tvdbid").is_none()));
}

/// An answer with these releases: `(title, tvdbid attribute)`.
fn answer_of(host: &str, releases: &[(&str, Option<&str>)]) -> String {
    let mut items = String::new();
    for (i, (title, tvdb)) in releases.iter().enumerate() {
        let id = tvdb.map(|v| format!(r#"<torznab:attr name="tvdbid" value="{v}"/>"#)).unwrap_or_default();
        items += &format!(
            r#"<item><title>{title}</title><guid>r-{i}</guid><link>{host}/files/{i}.torrent?apikey={UPSTREAM_KEY}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1000000000</size><category>5040</category>
<torznab:attr name="seeders" value="12"/>{id}</item>"#
        );
    }
    format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="0" total="{}"/>{items}</channel></rss>"#,
        releases.len()
    )
}

#[tokio::test]
async fn an_id_search_drops_releases_that_name_other_titles() {
    let t = two(None, json!({})).await;
    let db = &t.s.app.state.db;
    let media: i64 = sqlx::query_scalar(
        "INSERT INTO media_title (instance_id, kind, arr_id, tvdb_id, imdb_id, title, synced_at)
         VALUES (?, 'series', 1, 900002, 9000002, 'The Distant Mages'' Grove', 1) RETURNING id",
    )
    .bind(t.s.instance)
    .fetch_one(db)
    .await
    .unwrap();
    // The *arr's alternate (scene) title, as the library sync stores it.
    sqlx::query("INSERT INTO title_alias (media_id, title, source, role, fetched_at) VALUES (?, 'Mahoutsukai no Niwa', 'arr', 'alternative', 1)")
        .bind(media)
        .execute(db)
        .await
        .unwrap();
    // The second indexer answers the episode search with what an indexer ignoring the ids sends.
    let host = t.upstream2.uri();
    let body = answer_of(
        &host,
        &[
            ("[Some-raws] Mahou Tsukai no Niwa Season 2 - 07 [1080p][HEVC]", None),
            ("The.Distant.Mages.Grove.S02E07.1080p.WEB.H264-GRP", None),
            ("DryDock.S02E07.Set.of.Shells.1080p.WEB.H264-GRP", None),
            ("The.Old.Corn.Market.S02E07.1080p.BluRay.x265-GRP1", None),
            // Another name, but the indexer vouches for the series by its id.
            ("Die.Haine.des.Magiers.S02E07.German.1080p.WEB.H264-GRP", Some("900002")),
            ("random upload without any marker", None),
        ],
    );
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "tvsearch"))
        .respond_with(xml(body))
        .with_priority(1)
        .mount(&t.upstream2)
        .await;
    let r = t.api("t=tvsearch&cat=5000&extended=1&offset=0&limit=100&tvdbid=900002&season=2&ep=7").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    for kept in ["Mahou Tsukai no Niwa", "The.Distant.Mages.Grove", "Die.Haine.des.Magiers", "random upload"] {
        assert!(r.raw.contains(kept), "{kept} is sent: {}", r.raw);
    }
    for gone in ["DryDock", "Old.Corn", "Some.Movie"] {
        assert!(!r.raw.contains(gone), "{gone} is dropped: {}", r.raw);
    }
    // The request log says why.
    let d = t.s.last_arr_request().await;
    let other: Vec<&str> = d["releases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["rule"] == "other_title")
        .map(|r| {
            assert_eq!(r["decision"], "filtered", "{r}");
            r["title"].as_str().unwrap()
        })
        .collect();
    assert_eq!(other.len(), 4, "DryDock, Old Corn and the first indexer's two Some.Movie: {other:?}");

    // A search by text, or for an item the library does not have, drops nothing.
    let r = t.api("t=tvsearch&cat=5000&extended=1&offset=0&limit=100&tvdbid=999999&season=2&ep=7").await;
    assert!(r.raw.contains("DryDock"), "{}", r.raw);
    let r = t.api("t=tvsearch&cat=5000&extended=1&offset=0&limit=100&q=whatever&season=2&ep=7").await;
    assert!(r.raw.contains("DryDock"), "{}", r.raw);
}

#[tokio::test]
async fn a_links_own_settings_still_apply_behind_the_shared_entry() {
    let t = two(None, json!({ "enable_rss": false, "min_seeders": 20 })).await;
    // RSS only from links that have it on.
    t.api(RSS).await;
    assert_eq!((searches(&t.s.upstream).await, searches(&t.upstream2).await), (1, 0));
    // A search reaches both, but the second link wants 20 seeders and its releases have 12.
    let r = t.api(SEARCH).await;
    assert_eq!(searches(&t.upstream2).await, 1);
    assert_eq!(guids(&r.raw), ["mock-0", "mock-1"], "{}", r.raw);

    // What the *arr got (spec §8.6): one request through the shared entry, both indexers' answers,
    // and the second indexer's releases left out for their seeders.
    let d = t.s.last_arr_request().await;
    assert_eq!((d["entry"].clone(), d["entry_name"].clone()), (json!("torrent"), json!("Torrent indexers")));
    assert_eq!(d["answers"].as_array().unwrap().len(), 2);
    assert_eq!((d["received"].clone(), d["sent"].clone(), d["dropped"].clone()), (json!(4), json!(2), json!(2)));
    let second = t.second;
    for r in d["releases"].as_array().unwrap() {
        let want = if r["indexer_id"] == second { "min_seeders" } else { "sent" };
        assert_eq!((r["decision"].as_str(), r["seeders"].clone()), (Some(want), json!(12)), "{r}");
    }
    // The RSS poll before it left the second indexer out, and says why.
    let list = t.s.app.send(get("/api/v1/indexers/requests?kind=rss").cookie(&t.s.cookie)).await;
    let rss = list.body["requests"][0]["arr_request_id"].as_i64().unwrap();
    let rss = t.s.app.send(get(&format!("/api/v1/indexers/requests/arr/{rss}")).cookie(&t.s.cookie)).await;
    assert_eq!(rss.body["skipped"], json!([{ "indexer_id": second, "indexer_name": "second", "reason": "rss_off" }]));

    // A release can be looked for by its title: which answers brought it?
    let found = t.s.app.send(get("/api/v1/indexers/requests?release=GRP1").cookie(&t.s.cookie)).await;
    let ids: Vec<i64> =
        found.body["requests"].as_array().unwrap().iter().map(|r| r["indexer_id"].as_i64().unwrap()).collect();
    assert_eq!(
        ids.len(),
        3,
        "the RSS poll and the search from the first indexer, the search from the second: {}",
        found.raw
    );
    let none = t.s.app.send(get("/api/v1/indexers/requests?release=no%25such_thing").cookie(&t.s.cookie)).await;
    assert!(none.body["requests"].as_array().unwrap().is_empty(), "% and _ are matched as text");
    for bad in ["release=", &format!("release={}", "x".repeat(201))] {
        let r = t.s.app.send(get(&format!("/api/v1/indexers/requests?{bad}")).cookie(&t.s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn an_indexer_that_is_down_drops_out_and_the_arr_never_sees_it() {
    let t = two(None, json!({})).await;
    t.upstream2.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&t.upstream2).await;
    let r = t.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(guids(&r.raw), ["mock-0", "mock-1"]);
    assert!(r.headers.get("x-predatarr-cache").is_none(), "an answer, not a stand-in");
    // Every indexer down: still a valid empty page.
    t.s.upstream.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&t.s.upstream).await;
    let r = t.api(&SEARCH.replace("603", "605")).await;
    assert_eq!((r.status, r.headers["x-predatarr-cache"].to_str().unwrap()), (StatusCode::OK, "error"));
    assert!(guids(&r.raw).is_empty() && !r.raw.contains("<error"));
}

#[tokio::test]
async fn the_shared_entry_takes_the_instances_key_only() {
    let t = two(None, json!({})).await;
    let wrong = format!("/torznab/{}/torrent/api?t=caps&apikey=nope", t.s.instance);
    assert_eq!(t.s.app.send(get(&wrong)).await.status, StatusCode::UNAUTHORIZED);
    let other = format!("/torznab/{}/torrent/api?t=caps&apikey={}", t.s.instance + 1, t.s.proxy_key);
    assert_eq!(t.s.app.send(get(&other)).await.status, StatusCode::UNAUTHORIZED);
    for bad in ["torrents", "0", "-1", "99999999999999999999"] {
        let u = format!("/torznab/{}/{bad}/api?t=caps&apikey={}", t.s.instance, t.s.proxy_key);
        assert_eq!(t.s.app.send(get(&u)).await.status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    // A request for an indexer nobody has (here without a key) never changes what the shared entry
    // reaches.
    t.s.app.state.indexers.invalidate_auth();
    for bad in ["0", "garbage"] {
        t.s.app.send(get(&format!("/torznab/{}/{bad}/api?t=caps", t.s.instance))).await;
    }
    let r = t.api(SEARCH).await;
    assert_eq!(guids(&r.raw).len(), 4, "{}", r.raw);
    // No usenet indexer is linked: the usenet entry answers, with nothing in it.
    let u = format!("/torznab/{}/usenet/api?{SEARCH}&apikey={}", t.s.instance, t.s.proxy_key);
    let r = t.s.app.send(get(&u)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(guids(&r.raw).is_empty() && r.raw.contains("newznab:response"));
}

#[tokio::test]
async fn the_request_detail_needs_a_session_and_an_existing_request() {
    let t = two(None, json!({})).await;
    t.api(SEARCH).await;
    let id = t.s.last_arr_request().await["id"].as_i64().unwrap();
    let anon = t.s.app.send(get(&format!("/api/v1/indexers/requests/arr/{id}"))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    for missing in [id + 1000, 0, -1] {
        let r = t.s.app.send(get(&format!("/api/v1/indexers/requests/arr/{missing}")).cookie(&t.s.cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{missing}");
    }
}

#[tokio::test]
async fn a_search_comes_back_whole_on_its_first_page() {
    let t = two(None, json!({})).await;
    let page2 = t.api(&SEARCH.replace("offset=0", "offset=100")).await;
    assert_eq!(page2.status, StatusCode::OK);
    assert!(guids(&page2.raw).is_empty());
    assert_eq!((searches(&t.s.upstream).await, searches(&t.upstream2).await), (0, 0), "nothing asked for page 2");
}

#[tokio::test]
async fn a_movie_search_drops_other_years_series_and_discs_of_extras() {
    let t = two(None, json!({})).await;
    let db = &t.s.app.state.db;
    sqlx::query(
        "INSERT INTO media_title (instance_id, kind, arr_id, tmdb_id, imdb_id, title, year, synced_at)
         VALUES (?, 'movie', 1, 603, 133093, 'Miner''s Lamp', 1988, 1)",
    )
    .bind(t.s.instance)
    .execute(db)
    .await
    .unwrap();
    // The indexer attaches the searched film's id to everything, as some do.
    let titles = [
        "Miners.Lamp.1988.1080p.BluRay.x264-GRP",
        "Miners.Lamp.German.DL.1080p.BluRay.x264-GRP",
        "Walter.Die.Grubenlampen.1988.German.1080p.BluRay.x264-GRP",
        "Miners.Lamp.2.1990.1080p.BluRay.x264-GRP",
        "Miners.Lamp.2019.1080p.BluRay.x264-GRP",
        "Miners.Lamp.S01E03.1080p.WEB.h264-GRP",
        "Miners.Lamp.1988.BONUS.COMPLETE.BLURAY-GRP",
    ];
    let tagged: Vec<(&str, Option<&str>)> = titles.iter().map(|n| (*n, Some("1"))).collect();
    let body = answer_of(&t.upstream2.uri(), &tagged)
        .replace(r#"name="tvdbid" value="1""#, r#"name="tmdbid" value="603""#)
        .replace("<category>5040<", "<category>2040<");
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(body))
        .with_priority(1)
        .mount(&t.upstream2)
        .await;
    let r = t.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    for (i, title) in titles.iter().enumerate() {
        assert_eq!(r.raw.contains(title), i < 3, "{title}: {}", r.raw);
    }
    // The request log says why.
    let d = t.s.last_arr_request().await;
    let rule = |title: &str| {
        let found = d["releases"].as_array().unwrap().iter().find(|r| r["title"] == title);
        found.map(|r| r["rule"].clone()).unwrap_or_default()
    };
    for title in &titles[3..6] {
        assert_eq!(rule(title), "other_film", "{title}");
    }
    assert_eq!(rule(titles[6]), "bonus_disc");

    // RSS names no item: another year is another film's own release, a disc of extras still goes.
    let r = t.api(RSS).await;
    assert!(r.raw.contains(titles[3]) && r.raw.contains(titles[4]), "{}", r.raw);
    assert!(!r.raw.contains("BONUS"), "{}", r.raw);
}
