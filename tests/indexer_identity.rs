//! An indexer that answers only the programs on its list (indexer-proxy spec §9.1): predatarr names
//! itself Sonarr to it when told to, and to no other.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const SEARCH: &str = "t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=0133093";

/// Refuse every caller whose `User-Agent` is not Sonarr's, before anything else is looked at.
async fn only_sonarr(upstream: &MockServer) {
    Mock::given(|r: &Request| !agent(r).starts_with("Sonarr/"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(upstream)
        .await;
}

fn header(r: &Request, name: &str) -> String {
    r.headers.get(name).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default()
}

fn agent(r: &Request) -> String {
    header(r, "user-agent")
}

async fn put_indexer(s: &Setup, body: Value) -> Resp {
    let mut b = json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true });
    b.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    s.app.send(req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer)).body(b.to_string()).cookie(&s.cookie)).await
}

async fn test_indexer(s: &Setup, body: Value) -> Value {
    let mut b = json!({ "base_url": s.upstream.uri(), "allow_http": true, "indexer_id": s.indexer });
    b.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    let r = s.app.send(post("/api/v1/indexers/test", b).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

/// The path and query of the first download link in a feed.
fn download_link(feed: &str) -> String {
    let end = feed.find("/dl/").expect("a download link");
    let start = feed[..end].rfind("/torznab/").unwrap();
    let rest = &feed[start..];
    rest[..rest.find(['"', '<']).unwrap()].replace("&amp;", "&")
}

#[tokio::test]
async fn predatarr_names_itself_unless_told_to_be_sonarr() {
    let s = setup().await;
    let feed = s.api(SEARCH).await;
    assert_eq!(s.app.send(get(&download_link(&feed.raw))).await.status, StatusCode::OK);
    let one = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(one.body["identify_as_sonarr"], false, "{}", one.raw);
    let seen = s.upstream.received_requests().await.unwrap();
    assert!(seen.iter().any(|r| r.url.path().starts_with("/files/")));
    assert!(
        seen.iter().all(|r| agent(r).starts_with("predatarr/")),
        "{:?}",
        seen.iter().map(agent).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn an_indexer_only_sonarr_may_use_answers_once_it_is_switched_on() {
    let s = setup().await;
    only_sonarr(&s.upstream).await;
    assert!(!s.api(SEARCH).await.raw.contains("<item>"));
    let refused = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_ne!(refused.body["state"], "ok", "{}", refused.raw);

    // Tried before it is saved: that answers, and changes nothing about the saved one.
    assert_eq!(test_indexer(&s, json!({})).await["ok"], false);
    assert_eq!(test_indexer(&s, json!({ "identify_as_sonarr": true })).await["ok"], true);
    let still = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_ne!(still.body["state"], "ok", "{}", still.raw);

    // Saved without the key: it goes to the same server. The refusal is forgotten at once.
    let on = put_indexer(&s, json!({ "identify_as_sonarr": true })).await;
    assert_eq!((on.status, &on.body["identify_as_sonarr"]), (StatusCode::OK, &json!(true)), "{}", on.raw);
    assert_eq!(on.body["state"], "ok");
    s.upstream.reset().await;
    mount_ok(&s.upstream).await;
    only_sonarr(&s.upstream).await;
    let feed = s.api(SEARCH).await;
    assert!(feed.raw.contains("<item>"), "{}", feed.raw);
    assert_eq!(s.app.send(get(&download_link(&feed.raw))).await.status, StatusCode::OK);
    // The headers a real Sonarr 4.0.20 sent, for a feed and for a torrent file (spec §9.1).
    let seen = s.upstream.received_requests().await.unwrap();
    for r in &seen {
        assert_eq!(agent(r), "Sonarr/4.0.20.3014 (alpine 3.24.4)", "{}", r.url.path());
        let accept = if r.url.path() == "/api" {
            "application/rss+xml, text/rss+xml, application/xml, text/xml"
        } else {
            "application/x-bittorrent"
        };
        assert_eq!(header(r, "accept"), accept, "{}", r.url.path());
    }
    assert!(seen.iter().any(|r| r.url.path().starts_with("/files/")));
    assert_eq!(test_indexer(&s, json!({})).await["ok"], true, "a test uses the saved choice");

    // Left out, the choice stays; off, predatarr is itself again.
    assert_eq!(put_indexer(&s, json!({})).await.body["identify_as_sonarr"], true);
    assert_eq!(put_indexer(&s, json!({ "identify_as_sonarr": false })).await.body["identify_as_sonarr"], false);
    assert_eq!(test_indexer(&s, json!({})).await["ok"], false);
}

#[tokio::test]
async fn the_name_carries_the_connected_sonarrs_version() {
    let s = setup().await;
    let sonarr = arr::sonarr(false).await;
    let id = arr::add_instance(&s.app.state, "sonarr", &sonarr.uri()).await;
    predatarr::db::library::set_version(&s.app.state.db, id, "4.0.99.1234").await.unwrap();
    let made = s
        .app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "strict", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true,
                        "api_key": UPSTREAM_KEY, "identify_as_sonarr": true }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!((made.status, &made.body["identify_as_sonarr"]), (StatusCode::CREATED, &json!(true)), "{}", made.raw);
    put_indexer(&s, json!({ "identify_as_sonarr": true })).await;
    s.api(SEARCH).await;
    test_indexer(&s, json!({})).await;
    let seen = s.upstream.received_requests().await.unwrap();
    assert!(seen.len() >= 3);
    assert!(
        seen.iter().all(|r| agent(r) == "Sonarr/4.0.99.1234 (alpine 3.24.4)"),
        "{:?}",
        seen.iter().map(agent).collect::<Vec<_>>()
    );
}
