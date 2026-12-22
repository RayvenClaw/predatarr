//! A mock Newznab/Torznab indexer (shapes as the real *arr request them, recorded in
//! docs/specs/indexer-proxy-probe/probe-output.txt) and the setup around it.

use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

/// The key predatarr holds for the mock indexer; it must never appear in anything it serves.
pub const UPSTREAM_KEY: &str = "UPSTREAMKEY123";

pub const CAPS: &str = r#"<?xml version="1.0"?><caps><server title="mock-indexer"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><tv-search available="yes" supportedParams="q,season,ep,tvdbid,imdbid"/>
<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/></category>
<category id="5000" name="TV"><subcat id="5040" name="TV/HD"/><subcat id="5070" name="TV/Anime"/></category></categories></caps>"#;

pub fn results(host: &str, n: usize) -> String {
    let mut items = String::new();
    for i in 0..n {
        items += &format!(
            r#"<item><title>Some.Movie.2020.1080p.BluRay.x264-GRP{i}</title><guid>mock-{i}</guid>
<link>{host}/files/{i}.torrent?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate>
<size>{size}</size><category>2040</category>
<enclosure url="{host}/files/{i}.torrent?apikey={UPSTREAM_KEY}" length="{size}" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2040"/><torznab:attr name="seeders" value="12"/></item>"#,
            size = 1_500_000_000u64 + i as u64
        );
    }
    format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>m</title>
<torznab:response offset="0" total="{n}"/>{items}</channel></rss>"#
    )
}

pub fn xml(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(body)
}

/// Caps, searches (each answers 2 releases) and release files.
pub async fn mount_ok(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(server)
        .await;
    for t in ["search", "tvsearch", "movie"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .and(query_param("apikey", UPSTREAM_KEY))
            .respond_with(xml(results(&server.uri(), 2)))
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path_regex_files())
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/x-bittorrent")
                .set_body_bytes(b"d8:announce3:fooe".to_vec()),
        )
        .mount(server)
        .await;
}

fn path_regex_files() -> wiremock::matchers::PathRegexMatcher {
    wiremock::matchers::path_regex(r"^/files/\d+\.torrent$")
}

/// Upstream requests that were not capability calls.
pub async fn searches(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api" && r.url.query_pairs().any(|(k, v)| k == "t" && v != "caps"))
        .count()
}

pub async fn upstream_requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

pub struct Setup {
    pub app: TestApp,
    pub cookie: String,
    pub instance: i64,
    pub indexer: i64,
    pub proxy_key: String,
    pub upstream: MockServer,
    /// The mock Radarr.
    pub arr: MockServer,
}

impl Setup {
    /// `/torznab/<instance>/<indexer>/api?<query>` with the proxy key appended.
    pub fn url(&self, query: &str) -> String {
        format!("/torznab/{}/{}/api?{query}&apikey={}", self.instance, self.indexer, self.proxy_key)
    }

    pub async fn api(&self, query: &str) -> Resp {
        self.app.send(get(&self.url(query))).await
    }

    /// What the latest *arr request got (indexer-proxy spec §8.6), through the API.
    pub async fn last_arr_request(&self) -> serde_json::Value {
        let list = self.app.send(get("/api/v1/indexers/requests?limit=1").cookie(&self.cookie)).await;
        assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
        let id = list.body["requests"][0]["arr_request_id"].as_i64().unwrap_or_else(|| panic!("{}", list.raw));
        let r = self.app.send(get(&format!("/api/v1/indexers/requests/arr/{id}")).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body
    }
}

/// `(title, decision, rule, note)` of each release of an *arr request's detail.
pub fn decisions(detail: &serde_json::Value) -> Vec<(String, String, Option<String>, Option<String>)> {
    let s = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    detail["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (s(&r["title"]).unwrap(), s(&r["decision"]).unwrap(), s(&r["rule"]), s(&r["note"])))
        .collect()
}

pub async fn setup() -> Setup {
    setup_with(json!({})).await
}

/// An instance, an indexer on a mock upstream (answers via `mount_ok`) linked to it, and a proxy key.
pub async fn setup_with(link: serde_json::Value) -> Setup {
    setup_on(app_with_user(&[]).await, link).await
}

/// `setup`, on a database file (the connection pool is real, unlike `:memory:`).
pub async fn setup_on_disk(dir: &std::path::Path) -> Setup {
    let app = app_on_disk(&[], dir).await;
    app.add_user("admin", PASSWORD).await;
    setup_on(app, json!({})).await
}

async fn setup_on(app: TestApp, link: serde_json::Value) -> Setup {
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let upstream = MockServer::start().await;
    mount_ok(&upstream).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "mock", "protocol": "torrent", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let indexer = created.body["id"].as_i64().unwrap();
    let linked = app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{indexer}"))
                .body(link.to_string())
                .cookie(&cookie),
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    let key =
        app.send(post(&format!("/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie)).await;
    assert_eq!(key.status, StatusCode::OK, "{}", key.raw);
    let proxy_key = key.body["proxy_key"].as_str().unwrap().to_owned();
    Setup { app, cookie, instance, indexer, proxy_key, upstream, arr }
}
