//! A grab refused for an indexer's download limit is served by another linked indexer that has the
//! same release (indexer-proxy spec §5.9).

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::{CAPS, UPSTREAM_KEY, xml};
use common::*;
use serde_json::json;
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";
const TITLE: &str = "Some.Movie.2020.1080p.WEB.x264-GRP";
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="&quot;a.mkv&quot; yEnc (1/1)"><groups><group>a.b</group></groups><segments><segment bytes="10" number="1">x@y</segment></segments></file></nzb>"#;

/// A Newznab indexer whose feed (every search) holds one release named `title` of `size`.
async fn indexer(title: &str, size: u64) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    let host = server.uri();
    let feed = format!(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title><item><title>{title}</title><guid>g</guid>
<link>{host}/nzb/0.nzb?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{size}</size><category>2040</category></item></channel></rss>"#
    );
    for t in ["movie", "search"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .respond_with(xml(feed.clone()))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path_regex(r"^/nzb/0\.nzb$"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(NZB),
        )
        .mount(&server)
        .await;
    server
}

async fn add(app: &TestApp, cookie: &str, instance: i64, name: &str, server: &MockServer, grabs: Option<i64>) -> i64 {
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": name, "protocol": "usenet", "base_url": server.uri(), "allow_http": true,
                        "api_key": UPSTREAM_KEY, "grabs_per_day": grabs }),
            )
            .cookie(cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let id = created.body["id"].as_i64().unwrap();
    let linked = app
        .send(req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{id}")).body("{}".into()).cookie(cookie))
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    id
}

fn dl_path(raw: &str) -> String {
    let start = raw.find("<link>").unwrap() + 6;
    let url = &raw[start..start + raw[start..].find("</link>").unwrap()];
    url[url.find("/torznab/").unwrap()..].to_owned()
}

async fn nzb_fetches(s: &MockServer) -> usize {
    s.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with("/nzb/")).count()
}

/// `other`: the second indexer's release (title, size).
async fn run(other: (&str, u64)) -> (TestApp, String, i64, Resp, MockServer, MockServer, MockServer) {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let spent = indexer(TITLE, 1_500_000_000).await;
    let spare = indexer(other.0, other.1).await;
    let first = add(&app, &cookie, instance, "spent", &spent, Some(1)).await;
    let now = predatarr::now();
    let day = predatarr::db::indexers::day_of(now);
    assert!(
        predatarr::db::indexers::take_grab(&app.state.db, first, day, Some(1)).await.unwrap(),
        "the day's one grab"
    );
    add(&app, &cookie, instance, "spare", &spare, None).await;
    let k = app.send(post(&format!("/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie)).await;
    let key = k.body["proxy_key"].as_str().unwrap();
    let page = app.send(get(&format!("/torznab/{instance}/{first}/api?{RSS}&apikey={key}"))).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.raw);
    let got = app.send(get(&dl_path(&page.raw))).await;
    (app, cookie, first, got, spent, spare, arr)
}

#[tokio::test]
async fn a_spent_limit_is_served_by_the_same_release_elsewhere() {
    let (app, cookie, first, got, spent, spare, _arr) =
        run(("Some Movie 2020 1080p WEB x264-GRP", 1_505_000_000)).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.raw);
    assert!(got.raw.contains("<nzb"));
    assert_eq!((nzb_fetches(&spent).await, nzb_fetches(&spare).await), (0, 1), "the spare indexer's file");

    let stats = app.send(get("/api/v1/indexers/stats?days=1").cookie(&cookie)).await;
    let mine = stats.body["indexers"].as_array().unwrap().iter().find(|i| i["id"] == first).unwrap().clone();
    assert_eq!(mine["grabs_elsewhere"], 1, "{mine}");
    let log = app.send(get("/api/v1/indexers/requests?kind=grab").cookie(&cookie)).await;
    assert!(log.raw.contains("grab_limit_reached"), "{}", log.raw);
    assert_eq!(
        log.body["requests"].as_array().unwrap().iter().filter(|r| r["error"].is_null()).count(),
        1,
        "{}",
        log.raw
    );
}

#[tokio::test]
async fn another_release_is_never_served_instead() {
    for other in [(TITLE, 2_400_000_000u64), ("Some.Movie.2020.720p.WEB.x264-GRP", 1_500_000_000)] {
        let (_app, _c, _f, got, _spent, spare, _arr) = run(other).await;
        assert_eq!(got.status, StatusCode::NOT_FOUND, "{other:?}: {}", got.raw);
        assert_eq!(nzb_fetches(&spare).await, 0);
    }
}
