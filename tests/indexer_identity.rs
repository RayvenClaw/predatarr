//! predatarr names itself to every indexer, in searches, downloads and tests (indexer-proxy spec §9.1).

use crate::common;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use serde_json::json;
use wiremock::Request;

const SEARCH: &str = "t=movie&cat=2000&extended=1&offset=0&limit=100&imdbid=0133093";

fn agent(r: &Request) -> String {
    r.headers.get("user-agent").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default()
}

/// The path and query of the first download link in a feed.
fn download_link(feed: &str) -> String {
    let end = feed.find("/dl/").expect("a download link");
    let start = feed[..end].rfind("/torznab/").unwrap();
    let rest = &feed[start..];
    rest[..rest.find(['"', '<']).unwrap()].replace("&amp;", "&")
}

#[tokio::test]
async fn predatarr_names_itself_to_every_indexer() {
    let s = setup().await;
    let feed = s.api(SEARCH).await;
    assert_eq!(s.app.send(get(&download_link(&feed.raw))).await.status, StatusCode::OK);
    let test = json!({ "base_url": s.upstream.uri(), "allow_http": true, "indexer_id": s.indexer });
    let r = s.app.send(post("/api/v1/indexers/test", test).cookie(&s.cookie)).await;
    assert_eq!(r.body["ok"], true, "{}", r.raw);
    let seen = s.upstream.received_requests().await.unwrap();
    assert!(seen.iter().any(|r| r.url.path().starts_with("/files/")));
    assert!(
        seen.iter().all(|r| agent(r).starts_with("predatarr/")),
        "{:?}",
        seen.iter().map(agent).collect::<Vec<_>>()
    );
}
