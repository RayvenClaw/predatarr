//! Magnets stay behind predatarr's download link (docs/specs/indexer-proxy.md §5.4): the *arr never
//! sees one beside a release, so every grab passes predatarr, and `/dl` hands one out when that is
//! all there is.

use crate::common;

use axum::http::{StatusCode, header};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEARCH: &str = "t=search&q=Some&extended=1&offset=0&limit=100";
const BOTH: &str = "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ONLY: &str = "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const LED_TO: &str = "magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc";

fn item(title: &str, link: &str, magnet: Option<&str>) -> String {
    let attr = magnet.map_or(String::new(), |m| format!(r#"<torznab:attr name="magneturl" value="{m}"/>"#));
    format!(
        r#"<item><title>{title}</title><guid>{title}</guid><link>{link}</link><size>1500000000</size>
<category>2040</category><enclosure url="{link}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="seeders" value="12"/><torznab:attr name="infohash" value="abc"/>{attr}</item>"#
    )
}

/// One release per way an indexer hands out a torrent, on `server`.
async fn mount_magnets(server: &MockServer) {
    server.reset().await;
    let host = server.uri();
    let items = [
        item("Some.Both.2020.1080p.WEB.x264-GRP", &format!("{host}/files/1.torrent?apikey={UPSTREAM_KEY}"), Some(BOTH)),
        item("Some.Only.2020.1080p.WEB.x264-GRP", ONLY, None),
        item("Some.Led.2020.1080p.WEB.x264-GRP", &format!("{host}/led/1?apikey={UPSTREAM_KEY}"), None),
        item("Some.Broken.2020.1080p.WEB.x264-GRP", &format!("{host}/broken/1?apikey={UPSTREAM_KEY}"), Some(BOTH)),
        item("Some.Lost.2020.1080p.WEB.x264-GRP", &format!("{host}/broken/2?apikey={UPSTREAM_KEY}"), None),
    ]
    .concat();
    let body = format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>{items}</channel></rss>"#
    );
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "search"))
        .respond_with(xml(body))
        .mount(server)
        .await;
    let file = ResponseTemplate::new(200)
        .insert_header("content-type", "application/x-bittorrent")
        .set_body_bytes(b"d8:announce3:fooe".to_vec());
    Mock::given(method("GET")).and(path("/files/1.torrent")).respond_with(file).mount(server).await;
    let led = ResponseTemplate::new(302).insert_header("location", LED_TO);
    Mock::given(method("GET")).and(path("/led/1")).respond_with(led).mount(server).await;
    Mock::given(method("GET"))
        .and(path_regex("^/broken/"))
        .respond_with(ResponseTemplate::new(500))
        .mount(server)
        .await;
}

/// The download link the *arr got for the release named `name`.
fn link_of(xml: &str, name: &str) -> String {
    let at = xml.find(&format!("<title>Some.{name}.")).unwrap_or_else(|| panic!("{name} is missing: {xml}"));
    let start = at + xml[at..].find("/torznab/").unwrap();
    xml[start..start + xml[start..].find('<').unwrap()].to_owned()
}

async fn fetches(s: &Setup, prefix: &str) -> usize {
    s.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with(prefix)).count()
}

async fn grabs(s: &Setup) -> Vec<Value> {
    let r = s.app.send(get("/api/v1/indexers/requests?kind=grab").cookie(&s.cookie)).await;
    r.body["requests"].as_array().unwrap_or_else(|| panic!("{}", r.raw)).clone()
}

#[tokio::test]
async fn the_arr_sees_no_magnet_so_every_grab_passes_predatarr() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(!r.raw.contains("magnet"), "{}", r.raw);
    assert!(r.raw.contains(r#"name="infohash""#), "the rest of the release stays: {}", r.raw);

    // A file link with a magnet beside it stays a file.
    let file = s.app.send(get(&link_of(&r.raw, "Both"))).await;
    assert_eq!((file.status, file.raw.as_str()), (StatusCode::OK, "d8:announce3:fooe"));
    assert_eq!(fetches(&s, "/files/").await, 1);
}

#[tokio::test]
async fn a_release_that_is_only_a_magnet_is_a_logged_grab_without_a_fetch() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    let dl = link_of(&s.api(SEARCH).await.raw, "Only");
    let before = s.upstream.received_requests().await.unwrap().len();

    let first = s.app.send(get(&dl)).await;
    assert_eq!(first.status, StatusCode::FOUND, "{}", first.raw);
    assert_eq!(first.headers[header::LOCATION], ONLY);
    assert_eq!(first.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(s.upstream.received_requests().await.unwrap().len(), before, "a magnet needs no fetch");

    // A retry is no second grab.
    assert_eq!(s.app.send(get(&dl)).await.headers[header::LOCATION], ONLY);
    let usage = s.app.send(get(&format!("/api/v1/indexers/{}/usage", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(usage.body["days"][0]["grabs"], 1, "{}", usage.raw);
    let seen = grabs(&s).await;
    let origins: Vec<_> = seen.iter().map(|g| (g["origin"].as_str().unwrap(), g["error"].clone())).collect();
    assert_eq!(origins, [("hit", Value::Null), ("miss", Value::Null)]);
    assert_eq!(seen[0]["title"], "Some.Only.2020.1080p.WEB.x264-GRP");
}

#[tokio::test]
async fn a_file_link_can_end_in_a_magnet() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    let r = s.api(SEARCH).await;

    // The indexer redirects to one.
    let led = s.app.send(get(&link_of(&r.raw, "Led"))).await;
    assert_eq!(led.status, StatusCode::FOUND, "{}", led.raw);
    assert_eq!(led.headers[header::LOCATION], LED_TO);

    // The file fails and the release has one.
    let broken = s.app.send(get(&link_of(&r.raw, "Broken"))).await;
    assert_eq!(broken.status, StatusCode::FOUND, "{}", broken.raw);
    assert_eq!(broken.headers[header::LOCATION], BOTH);
    assert_eq!(fetches(&s, "/broken/1").await, 1, "the file comes first");

    // The file fails and it has none: a release that is gone, as ever.
    assert_eq!(s.app.send(get(&link_of(&r.raw, "Lost"))).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_spent_grab_limit_holds_for_magnets_too() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    sqlx::query("UPDATE indexer SET grabs_per_day = 1").execute(&s.app.state.db).await.unwrap();
    let r = s.api(SEARCH).await;
    assert_eq!(s.app.send(get(&link_of(&r.raw, "Led"))).await.status, StatusCode::FOUND);
    assert_eq!(s.app.send(get(&link_of(&r.raw, "Only"))).await.status, StatusCode::NOT_FOUND);
    assert_eq!(grabs(&s).await[0]["error"], "grab_limit_reached");
}

#[tokio::test]
async fn usenet_has_no_magnets() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    sqlx::query("UPDATE indexer SET protocol = 'usenet'").execute(&s.app.state.db).await.unwrap();
    let r = s.api(SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(!r.raw.contains("Some.Only") && !r.raw.contains("magnet"), "{}", r.raw);
    assert_eq!(s.app.send(get(&link_of(&r.raw, "Led"))).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.app.send(get(&link_of(&r.raw, "Broken"))).await.status, StatusCode::NOT_FOUND);
    let codes: Vec<_> = grabs(&s).await.iter().map(|g| g["origin"].clone()).collect();
    assert_eq!(codes, [json!("error"), json!("error")]);
}

#[tokio::test]
async fn a_manual_search_offers_the_magnet_and_no_file_it_cannot_serve() {
    let s = setup().await;
    mount_magnets(&s.upstream).await;
    let view = run_search(&s.app, &s.cookie, json!({ "q": "Some" })).await;
    let rows = view.body["releases"].as_array().unwrap_or_else(|| panic!("{}", view.raw));
    let row = |name: &str| rows.iter().find(|r| r["title"].as_str().unwrap().contains(name)).unwrap();

    assert_eq!((&row("Only")["magnet_url"], &row("Only")["download"]), (&json!(ONLY), &Value::Null));
    assert_eq!(row("Both")["magnet_url"], BOTH);
    assert!(row("Both")["download"].is_string());
    let led = s.app.send(get(row("Led")["download"].as_str().unwrap()).cookie(&s.cookie)).await;
    assert_eq!(led.status, StatusCode::FOUND, "{}", led.raw);
    assert_eq!(led.headers[header::LOCATION], LED_TO);
}
