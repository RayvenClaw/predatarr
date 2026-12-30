//! The /torznab proxy: who may call it, what it caches and what it never lets through
//! (docs/specs/indexer-proxy.md §5, §7, §8.2).

use crate::common;

use std::time::Duration;

use axum::http::{Method, StatusCode, header};
use common::indexer::*;
use common::*;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Download links carry a fresh token each time; compare everything else.
fn without_tokens(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(i) = rest.find("/dl/") {
        out.push_str(&rest[..i + 4]);
        rest = &rest[i + 4..];
        let end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn cache_header(r: &Resp) -> &str {
    r.headers.get("x-predatarr-cache").and_then(|v| v.to_str().ok()).unwrap_or("")
}

/// What the *arr gets when the indexer cannot answer: a valid empty page, never an error it would
/// count against the indexer (spec §5.5).
#[track_caller]
fn assert_stood_in(r: &Resp) {
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(cache_header(r), "error");
    assert!(!r.headers.contains_key("retry-after"));
    assert!(r.raw.contains("<rss") && !r.raw.contains("<item>") && !r.raw.contains("<error"), "{}", r.raw);
}

const RADARR_SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093";
const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

#[tokio::test]
async fn only_the_instances_proxy_key_opens_the_proxy() {
    let s = setup().await;
    let good = s.api(RSS).await;
    assert_eq!(good.status, StatusCode::OK, "{}", good.raw);

    let bad = [
        get(&format!("/torznab/{}/{}/api?{RSS}", s.instance, s.indexer)),
        get(&format!("/torznab/{}/{}/api?{RSS}&apikey=wrong", s.instance, s.indexer)),
        get(&format!("/torznab/{}/{}/api?{RSS}&apikey={UPSTREAM_KEY}", s.instance, s.indexer)),
        // a session cookie and a predatarr API key are different credentials
        get(&format!("/torznab/{}/{}/api?{RSS}", s.instance, s.indexer)).cookie(&s.cookie),
        get(&format!("/torznab/{}/{}/api?{RSS}", s.instance, s.indexer)).header("x-api-key", &s.proxy_key),
        // other instance or indexer ids, with a valid key for this instance
        get(&format!("/torznab/{}/{}/api?{RSS}&apikey={}", s.instance + 1, s.indexer, s.proxy_key)),
        get(&format!("/torznab/{}/{}/api?{RSS}&apikey={}", s.instance, s.indexer + 1, s.proxy_key)),
        get(&format!("/torznab/0/0/api?{RSS}&apikey={}", s.proxy_key)),
    ];
    let mut bodies = Vec::new();
    for r in bad {
        let resp = s.app.send(r).await;
        assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "{}", resp.raw);
        assert!(resp.raw.contains("code=\"100\""), "{}", resp.raw);
        assert!(resp.headers[header::CONTENT_TYPE].to_str().unwrap().contains("xml"), "XML, not the JSON envelope");
        bodies.push(resp.raw);
    }
    assert!(bodies.windows(2).all(|w| w[0] == w[1]), "every refusal looks the same");
    assert_eq!(searches(&s.upstream).await, 1, "refused calls never reach the indexer");
}

#[tokio::test]
async fn disabled_links_and_indexers_look_unknown() {
    let s = setup().await;
    let off = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer))
                .body(json!({ "enabled": false }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK);
    assert_eq!(s.api(RSS).await.status, StatusCode::UNAUTHORIZED);
    let on = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer))
                .body(json!({ "enabled": true }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(on.status, StatusCode::OK);
    assert_eq!(s.api(RSS).await.status, StatusCode::OK);
    sqlx::query("UPDATE indexer SET enabled = 0").execute(&s.app.state.db).await.unwrap();
    s.app.state.indexers.invalidate_auth();
    assert_eq!(s.api(RSS).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn repeated_bad_keys_are_throttled() {
    let s = setup().await;
    let mut last = StatusCode::OK;
    for _ in 0..8 {
        last = s.app.send(get(&format!("/torznab/{}/{}/api?{RSS}&apikey=nope", s.instance, s.indexer))).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // The arr itself, with the right key, is not locked out by someone else's guesses.
    assert_eq!(s.api(RSS).await.status, StatusCode::OK);
}

#[tokio::test]
async fn caps_come_from_the_cache_and_hide_the_upstream() {
    let s = setup().await;
    let a = s.api("t=caps").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.raw);
    assert_eq!(cache_header(&a), "miss");
    assert!(a.raw.contains("movie-search") && a.raw.contains("id=\"5070\""));
    assert!(!a.raw.contains("mock-indexer"), "upstream server details are not passed on");
    let b = s.api("t=caps").await;
    assert_eq!(cache_header(&b), "hit");
    assert_eq!(upstream_requests(&s.upstream).await, 1);
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["caps"]["modes"], json!(["search", "tv-search", "movie-search"]));
}

#[tokio::test]
async fn caps_are_limited_to_the_links_categories() {
    let s = setup_with(json!({ "categories": [2000] })).await;
    let c = s.api("t=caps").await;
    assert!(c.raw.contains("id=\"2040\"") && !c.raw.contains("id=\"5000\""), "{}", c.raw);
}

#[tokio::test]
async fn caps_outlive_their_cache_entry_when_the_indexer_is_down() {
    let s = setup().await;
    s.api("t=caps").await;
    sqlx::query("DELETE FROM cache_entry").execute(&s.app.state.db).await.unwrap();
    predatarr::indexers::service::cache_changed();
    s.upstream.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&s.upstream).await;
    let c = s.api("t=caps").await;
    assert_eq!(c.status, StatusCode::OK, "{}", c.raw);
    assert_eq!(cache_header(&c), "error");
    assert!(c.raw.contains("movie-search") && c.raw.contains("id=\"5070\""), "the last caps it gave: {}", c.raw);
}

#[tokio::test]
async fn an_indexer_never_reached_still_gives_the_arr_caps() {
    let s = setup_with(json!({ "categories": [2000, 2040] })).await;
    sqlx::query("UPDATE indexer SET caps_json = NULL").execute(&s.app.state.db).await.unwrap();
    s.upstream.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&s.upstream).await;
    let c = s.api("t=caps").await;
    assert_eq!(c.status, StatusCode::OK, "{}", c.raw);
    assert!(!c.raw.contains("<error"), "{}", c.raw);
    assert!(c.raw.contains("<movie-search available=\"yes\" supportedParams=\"q\"/>"), "{}", c.raw);
    assert!(c.raw.contains("id=\"2000\"") && c.raw.contains("id=\"2040\""), "{}", c.raw);
}

#[tokio::test]
async fn a_search_is_fetched_once_and_then_served_from_the_cache() {
    let s = setup().await;
    let first = s.api(RADARR_SEARCH).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.raw);
    assert_eq!(cache_header(&first), "miss");
    assert_eq!(first.raw.matches("<item>").count(), 2);
    let second = s.api(RADARR_SEARCH).await;
    assert_eq!(cache_header(&second), "hit");
    assert_eq!(
        without_tokens(&first.raw),
        without_tokens(&second.raw),
        "the same answer (links are minted per request)"
    );
    assert_eq!(searches(&s.upstream).await, 1);

    // What the upstream was asked is rebuilt from validated fields, with its own key.
    let reqs = s.upstream.received_requests().await.unwrap();
    let q = reqs.iter().find(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v == "movie")).unwrap();
    let pairs: Vec<(String, String)> = q.url.query_pairs().into_owned().collect();
    assert!(pairs.contains(&("apikey".into(), UPSTREAM_KEY.into())));
    assert!(pairs.contains(&("tmdbid".into(), "603".into())) && pairs.contains(&("imdbid".into(), "0133093".into())));
    assert!(!pairs.iter().any(|(_, v)| *v == s.proxy_key), "the proxy key goes nowhere");
}

#[tokio::test]
async fn noise_does_not_split_the_cache_but_a_different_request_does() {
    let s = setup().await;
    s.api(RADARR_SEARCH).await;
    // Radarr and Sonarr spell the IMDb id differently; parameter order and junk do not matter.
    let same = s.api("limit=100&imdbid=tt0133093&tmdbid=603&offset=0&extended=1&cat=2040,2000&t=movie&junk=1").await;
    assert_eq!(cache_header(&same), "hit");
    assert_eq!(searches(&s.upstream).await, 1);
    let other = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=604").await;
    assert_eq!(cache_header(&other), "miss");
    assert_eq!(searches(&s.upstream).await, 2);
}

#[tokio::test]
async fn the_answer_never_contains_an_upstream_key_or_link() {
    let s = setup().await;
    let r = s.api(RADARR_SEARCH).await;
    assert!(!r.raw.contains(UPSTREAM_KEY), "{}", r.raw);
    assert!(!r.raw.contains("/files/") && !r.raw.contains(&s.upstream.uri()), "{}", r.raw);
    assert!(
        r.raw.contains(&format!("{}/torznab/{}/{}/dl/", "https://predatarr.test", s.instance, s.indexer)),
        "{}",
        r.raw
    );
    // Nor does the cache table hold the key in the clear.
    let bodies: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT body FROM cache_body").fetch_all(&s.app.state.db).await.unwrap();
    assert!(!bodies.is_empty());
    for b in bodies {
        let text = String::from_utf8_lossy(&b);
        assert!(!text.contains(UPSTREAM_KEY) && !text.contains("/files/"), "cache body leaks the link");
    }
    let ix = s.app.send(get("/api/v1/indexers").cookie(&s.cookie)).await;
    assert!(!ix.raw.contains(UPSTREAM_KEY) && !ix.raw.contains(&s.proxy_key));
}

#[tokio::test]
async fn identical_requests_in_flight_share_one_upstream_call() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(results(&s.upstream.uri(), 2)).set_delay(Duration::from_millis(300)))
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&s.upstream)
        .await;
    let url = s.url(RADARR_SEARCH);
    let (a, b, c, d) =
        tokio::join!(s.app.send(get(&url)), s.app.send(get(&url)), s.app.send(get(&url)), s.app.send(get(&url)));
    for r in [&a, &b, &c, &d] {
        assert_eq!(r.status, StatusCode::OK);
    }
    assert_eq!(searches(&s.upstream).await, 1);
    let origins: Vec<&str> = [&a, &b, &c, &d].iter().map(|r| cache_header(r)).collect();
    assert_eq!(origins.iter().filter(|o| **o == "miss").count(), 1, "{origins:?}");
    assert_eq!(origins.iter().filter(|o| **o == "coalesced").count(), 3, "{origins:?}");
}

fn expire(s: &Setup, kind: &str, by_secs: i64) -> impl std::future::Future<Output = ()> + use<> {
    let db = s.app.state.db.clone();
    let kind = kind.to_owned();
    async move {
        sqlx::query("UPDATE cache_entry SET fresh_until = fresh_until - ?, created_at = created_at - ? WHERE kind = ?")
            .bind(by_secs)
            .bind(by_secs)
            .bind(kind)
            .execute(&db)
            .await
            .unwrap();
        // Time passing: the in-memory copies must forget what the database now calls old.
        predatarr::indexers::service::cache_changed();
    }
}

#[tokio::test]
async fn when_the_indexer_fails_an_older_answer_is_served() {
    let s = setup().await;
    s.api(RADARR_SEARCH).await;
    expire(&s, "search", 7200).await;
    s.upstream.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&s.upstream).await;
    let r = s.api(RADARR_SEARCH).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(cache_header(&r), "stale");
    assert_eq!(r.raw.matches("<item>").count(), 2);
}

#[tokio::test]
async fn without_an_older_answer_a_failure_backs_the_indexer_off_and_the_arr_never_sees_it() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&s.upstream).await;
    let r = s.api(RADARR_SEARCH).await;
    assert_stood_in(&r);
    assert!(!r.raw.contains(UPSTREAM_KEY));
    let n = upstream_requests(&s.upstream).await;
    // The next calls don't hammer a failing indexer, and RSS is answered the same way.
    for q in [RADARR_SEARCH, RADARR_SEARCH, RSS] {
        assert_stood_in(&s.api(q).await);
    }
    assert_eq!(upstream_requests(&s.upstream).await, n);
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["state"], json!("degraded"));
    assert_eq!(ix.body["last_error"], json!("indexer_error"));
    assert!(ix.body["backoff_until"].is_i64());
}

/// Route this binary's tracing events into the log ring the AI API and the GUI read.
fn capture_logs() {
    let _ = predatarr::logger::Logger::ring().init();
}

#[tokio::test]
async fn a_failure_log_names_the_status_but_not_the_key() {
    capture_logs();
    let s = setup().await;
    s.upstream.reset().await;
    // 503 and Newznab 201 appear in no other test here, so the entries found are this test's.
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&s.upstream).await;
    assert_stood_in(&s.api(RADARR_SEARCH).await);
    let s2 = setup().await;
    s2.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(xml(r#"<error code="201" description="Incorrect parameter"/>"#.to_owned()))
        .mount(&s2.upstream)
        .await;
    assert_stood_in(&s2.api(RADARR_SEARCH).await);

    let failed =
        predatarr::logs::LogBuffer::global().query(tracing::Level::WARN, Some("indexer request failed"), None, 1000);
    for want in ["the indexer answered HTTP 503", "the indexer answered with error 201"] {
        let e = failed
            .iter()
            .find(|e| e.fields.get("error").and_then(|v| v.as_str()) == Some(want))
            .unwrap_or_else(|| panic!("no log entry with {want:?}: {failed:?}"));
        assert_eq!(e.fields["code"], json!("indexer_error"));
        assert!(!serde_json::to_string(e).unwrap().contains(UPSTREAM_KEY));
    }
}

#[tokio::test]
async fn a_rate_limited_indexer_is_backed_off_for_its_retry_after() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1800"))
        .mount(&s.upstream)
        .await;
    assert_stood_in(&s.api(RADARR_SEARCH).await);
    assert_stood_in(&s.api(RADARR_SEARCH).await);
    assert_eq!(upstream_requests(&s.upstream).await, 1, "still backing off");
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    let until = ix.body["backoff_until"].as_i64().unwrap();
    assert!((until - predatarr::now() - 1800).abs() <= 5, "the indexer's own Retry-After: {}", ix.body);
}

/// Searches that started before the indexer said "rate limited" (their indexer row read before it)
/// don't ask it again once their turn comes: they used to send nearly half of such calls.
#[tokio::test]
async fn searches_waiting_their_turn_do_not_ask_an_indexer_that_just_rate_limited() {
    let s = setup().await;
    sqlx::query("UPDATE indexer SET max_concurrent = 1").execute(&s.app.state.db).await.unwrap();
    s.app.state.indexers.invalidate_auth();
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(query_param("t", "movie"))
        .respond_with(
            ResponseTemplate::new(429).insert_header("retry-after", "600").set_delay(Duration::from_millis(300)),
        )
        .mount(&s.upstream)
        .await;
    let url = |id: u32| s.url(&format!("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid={id}"));
    let (a, b, c, d) = tokio::join!(
        s.app.send(get(&url(601))),
        s.app.send(get(&url(602))),
        s.app.send(get(&url(603))),
        s.app.send(get(&url(604)))
    );
    for r in [&a, &b, &c, &d] {
        assert_stood_in(r);
    }
    assert_eq!(searches(&s.upstream).await, 1, "only the first search reached the indexer");
}

#[tokio::test]
async fn a_refused_key_disables_the_indexer_until_it_is_fixed() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(xml(r#"<error code="100" description="Incorrect user credentials"/>"#.to_owned()))
        .mount(&s.upstream)
        .await;
    let r = s.api(RADARR_SEARCH).await;
    assert_stood_in(&r);
    assert!(!r.raw.contains("100"), "the *arr is not told its own key is wrong: {}", r.raw);
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!(
        (ix.body["state"].clone(), ix.body["last_error"].clone()),
        (json!("disabled"), json!("indexer_auth_failed"))
    );
    let n = upstream_requests(&s.upstream).await;
    s.api(RSS).await;
    assert_eq!(upstream_requests(&s.upstream).await, n, "no retries while disabled");
    // Fixing the key (replacing it) clears it.
    s.upstream.reset().await;
    mount_ok(&s.upstream).await;
    let fixed = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/indexers/{}", s.indexer))
                .body(json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(fixed.body["state"], json!("ok"));
    assert_eq!(s.api(RADARR_SEARCH).await.status, StatusCode::OK);
}

#[tokio::test]
async fn pages_that_are_not_indexer_answers_are_not_cached() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("<html>Please log in</html>"),
        )
        .mount(&s.upstream)
        .await;
    assert_stood_in(&s.api(RADARR_SEARCH).await);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cache_entry").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn an_oversized_answer_is_refused() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(6 * 1024 * 1024)))
        .mount(&s.upstream)
        .await;
    assert_stood_in(&s.api(RADARR_SEARCH).await);
}

#[tokio::test]
async fn rss_is_served_stale_while_it_refreshes_behind_the_scenes() {
    let s = setup().await;
    assert_eq!(cache_header(&s.api(RSS).await), "miss");
    // Past "fresh" (5 min) but inside twice that: answer at once, refresh in the background.
    expire(&s, "rss", 400).await;
    let r = s.api(RSS).await;
    assert_eq!(cache_header(&r), "hit");
    for _ in 0..600 {
        if searches(&s.upstream).await >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(searches(&s.upstream).await, 2, "refreshed once");
    assert_eq!(cache_header(&s.api(RSS).await), "hit");
}

#[tokio::test]
async fn categories_the_instance_was_not_given_are_never_asked() {
    let s = setup_with(json!({ "categories": [2000, 2040] })).await;
    let tv = s.api("t=tvsearch&cat=5030,5040&extended=1&offset=0&limit=100&tvdbid=81189&season=1&ep=1").await;
    assert_eq!(tv.status, StatusCode::OK);
    assert_eq!(tv.raw.matches("<item>").count(), 0);
    assert_eq!(upstream_requests(&s.upstream).await, 0, "nothing was sent upstream");
    // No category at all means the link's categories.
    s.api("t=movie&q=dune").await;
    let reqs = s.upstream.received_requests().await.unwrap();
    let cat = reqs.iter().flat_map(|r| r.url.query_pairs().into_owned()).find(|(k, _)| k == "cat").unwrap();
    assert_eq!(cat.1, "2000,2040");
}

#[tokio::test]
async fn bad_requests_are_answered_in_newznab_terms_and_never_forwarded() {
    let s = setup().await;
    for (q, code) in [
        ("", "200"),
        ("t=register", "202"),
        ("t=get&id=1", "202"),
        ("t=search&limit=x", "201"),
        ("t=search&tvdbid=1%3Bdrop", "201"),
        ("t=search&cat=2000,x", "201"),
    ] {
        let r = s.api(q).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{q}");
        assert!(r.raw.contains(&format!("code=\"{code}\"")), "{q}: {}", r.raw);
    }
    assert_eq!(upstream_requests(&s.upstream).await, 0);
    // A function the indexer's own caps do not offer (the *arr still holds older caps): not
    // forwarded, and an empty page rather than an error the *arr would hold against the indexer.
    s.api("t=caps").await;
    sqlx::query("UPDATE indexer SET caps_json = ?")
        .bind(r#"{"max":100,"default":100,"modes":[{"name":"search","params":["q"]}],"categories":[]}"#)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.invalidate_auth();
    let n = upstream_requests(&s.upstream).await;
    assert_stood_in(&s.api(RADARR_SEARCH).await);
    assert_eq!(upstream_requests(&s.upstream).await, n);
}

fn download_path(xml: &str) -> String {
    let start = xml.find("/torznab/").unwrap();
    let rest = &xml[start..];
    rest[..rest.find('<').unwrap()].to_owned()
}

#[tokio::test]
async fn downloads_go_through_predatarr_and_only_for_the_pair_that_asked() {
    let s = setup().await;
    let r = s.api(RADARR_SEARCH).await;
    let dl = download_path(&r.raw);
    assert!(dl.contains("/dl/"));
    let file = s.app.send(get(&dl)).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.bytes, b"d8:announce3:fooe");
    assert_eq!(file.headers[header::CONTENT_TYPE], "application/x-bittorrent");
    let files_hit =
        s.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with("/files/")).count();
    assert_eq!(files_hit, 1);

    // Another instance's or indexer's id, a changed token, junk: nothing is fetched.
    let token = dl.rsplit('/').next().unwrap();
    for bad in [
        format!("/torznab/{}/{}/dl/{token}", s.instance + 1, s.indexer),
        format!("/torznab/{}/{}/dl/{token}", s.instance, s.indexer + 1),
        format!("/torznab/{}/{}/dl/{}00", s.instance, s.indexer, token),
        format!("/torznab/{}/{}/dl/not-a-token", s.instance, s.indexer),
    ] {
        assert_eq!(s.app.send(get(&bad)).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    let files_hit =
        s.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with("/files/")).count();
    assert_eq!(files_hit, 1);
}

#[tokio::test]
async fn a_login_page_instead_of_a_release_file_is_not_passed_on() {
    let s = setup().await;
    let r = s.api(RADARR_SEARCH).await;
    let dl = download_path(&r.raw);
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("content-type", "text/html").set_body_string("<html>login</html>"),
        )
        .mount(&s.upstream)
        .await;
    let file = s.app.send(get(&dl)).await;
    // A 404 makes the *arr try the next release; any other error would mark the indexer failed.
    assert_eq!(file.status, StatusCode::NOT_FOUND);
    assert!(!file.raw.contains("login"));
}

#[tokio::test]
async fn a_release_link_to_a_forbidden_address_is_never_fetched() {
    let s = setup().await;
    s.upstream.reset().await;
    let evil = results("http://169.254.169.254", 1);
    Mock::given(method("GET")).and(path("/api")).respond_with(xml(evil)).mount(&s.upstream).await;
    let r = s.api("t=movie&q=x").await;
    let file = s.app.send(get(&download_path(&r.raw))).await;
    assert_eq!(file.status, StatusCode::NOT_FOUND, "link-local destinations are refused by the resolver or the client");
}

#[tokio::test]
async fn rotating_the_key_stops_the_old_one() {
    let s = setup().await;
    let old = s.proxy_key.clone();
    let new = s
        .app
        .send(post(&format!("/api/v1/instances/{}/proxy-key/rotate", s.instance), json!({})).cookie(&s.cookie))
        .await;
    let new_key = new.body["proxy_key"].as_str().unwrap().to_owned();
    assert_ne!(new_key, old);
    let with_old = s.app.send(get(&format!("/torznab/{}/{}/api?{RSS}&apikey={old}", s.instance, s.indexer))).await;
    assert_eq!(with_old.status, StatusCode::UNAUTHORIZED);
    let with_new = s.app.send(get(&format!("/torznab/{}/{}/api?{RSS}&apikey={new_key}", s.instance, s.indexer))).await;
    assert_eq!(with_new.status, StatusCode::OK);
}

#[tokio::test]
async fn the_proxy_works_behind_a_base_path_and_names_it_in_download_links() {
    let app = app_with_user(&[("PREDATARR_BASE_PATH", "/predatarr")]).await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let upstream = MockServer::start().await;
    mount_ok(&upstream).await;
    let login =
        app.send(post("/predatarr/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.raw);
    let cookie = login.cookie();
    let c = app
        .send(
            post("/predatarr/api/v1/indexers", json!({ "name": "m", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }))
                .cookie(&cookie),
        )
        .await;
    assert_eq!(c.status, StatusCode::CREATED, "{}", c.raw);
    let ix = c.body["id"].as_i64().unwrap();
    app.send(
        req(Method::PUT, &format!("/predatarr/api/v1/instances/{instance}/indexers/{ix}"))
            .body("{}".into())
            .cookie(&cookie),
    )
    .await;
    let key = app
        .send(post(&format!("/predatarr/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie))
        .await;
    let key = key.body["proxy_key"].as_str().unwrap().to_owned();
    let r = app.send(get(&format!("/predatarr/torznab/{instance}/{ix}/api?{RSS}&apikey={key}"))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(r.raw.contains("https://predatarr.test/predatarr/torznab/"), "{}", r.raw);
    assert!(
        r.raw.contains("newznab:attr") && r.raw.contains("application/x-nzb"),
        "usenet answers use the newznab namespace"
    );
}

async fn arr_with_movie(movie: serde_json::Value) -> (MockServer, predatarr::arr::ArrClient) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .mount(&server)
        .await;
    let url = predatarr::arr::validate_base_url(&server.uri(), true).unwrap();
    let client = predatarr::arr::ArrClient::new(
        &predatarr::arr::HttpClient::new(None).unwrap(),
        predatarr::arr::ArrKind::Radarr,
        url,
        "k".to_owned().into(),
    );
    (server, client)
}

#[tokio::test]
async fn a_hunt_purges_the_cached_searches_for_its_item_only() {
    let s = setup().await;
    let other = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=604&imdbid=0000604";
    s.api(RADARR_SEARCH).await;
    s.api(other).await;
    s.api(RSS).await;
    s.api("t=caps").await;
    assert_eq!(searches(&s.upstream).await, 3);

    let (_arr, client) = arr_with_movie(json!({ "id": 5, "tmdbId": 603, "imdbId": "tt0133093" })).await;
    let removed = predatarr::indexers::purge::purge_for_search(&s.app.state.db, &client, s.instance, &[5], &[]).await;
    assert_eq!(removed, 1);
    // The item's search goes to the indexer again; everything else is still cached.
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "miss");
    assert_eq!(cache_header(&s.api(other).await), "hit");
    assert_eq!(cache_header(&s.api(RSS).await), "hit");
    assert_eq!(cache_header(&s.api("t=caps").await), "hit");
}

/// Lidarr and the others search by a name nobody else can work out: all such searches go.
#[tokio::test]
async fn a_hunt_of_an_app_without_ids_purges_the_searches_by_name() {
    let s = setup().await;
    s.api(RADARR_SEARCH).await;
    s.api(RSS).await;
    s.api("t=search&q=foghorn").await;
    let (_arr, mut client) = arr_with_movie(json!({})).await;
    client.kind = predatarr::arr::ArrKind::Lidarr;
    assert_eq!(predatarr::indexers::purge::purge_for_search(&s.app.state.db, &client, s.instance, &[], &[1]).await, 1);
    assert_eq!(cache_header(&s.api("t=search&q=foghorn").await), "miss");
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "hit");
    assert_eq!(cache_header(&s.api(RSS).await), "hit");
}

#[tokio::test]
async fn the_purge_can_be_switched_off_per_instance() {
    let s = setup().await;
    s.api(RADARR_SEARCH).await;
    let off = s
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{}/indexer-sync", s.instance))
                .body(json!({ "level": "off", "purge_before_hunt": false }).to_string())
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.raw);
    let (_arr, client) = arr_with_movie(json!({ "id": 5, "tmdbId": 603, "imdbId": "tt0133093" })).await;
    assert_eq!(predatarr::indexers::purge::purge_for_search(&s.app.state.db, &client, s.instance, &[5], &[]).await, 0);
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "hit");
}

#[tokio::test]
async fn a_purge_that_cannot_look_the_item_up_changes_nothing() {
    let s = setup().await;
    s.api(RADARR_SEARCH).await;
    let (_arr, client) = arr_with_movie(json!({ "id": 5, "tmdbId": 603 })).await;
    // Movie 6 does not exist in the mock *arr.
    assert_eq!(predatarr::indexers::purge::purge_for_search(&s.app.state.db, &client, s.instance, &[6], &[]).await, 0);
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "hit");
}

#[tokio::test]
async fn a_purge_reaches_the_in_memory_copy_too() {
    let s = setup().await;
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "miss");
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "hit");
    // A hunt's purge by item id.
    let purged = predatarr::db::indexers::cache_purge_terms(&s.app.state.db, &[s.indexer], &["tmdb:603".to_owned()])
        .await
        .unwrap();
    assert_eq!(purged, 1);
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "miss", "not served from memory after a hunt purge");
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "hit");
    // The user's purge.
    let r = s.app.send(post("/api/v1/cache/purge", serde_json::json!({})).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(cache_header(&s.api(RADARR_SEARCH).await), "miss");
}

#[tokio::test]
async fn a_request_dropped_mid_call_leaves_no_flight_behind() {
    let s = setup().await;
    s.upstream.reset().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(results(&s.upstream.uri(), 2)).set_delay(Duration::from_secs(2)))
        .mount(&s.upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&s.upstream)
        .await;
    let url = s.url(RADARR_SEARCH);
    // The *arr hangs up while predatarr waits on the indexer, and nobody else asks the same.
    let gave_up = tokio::time::timeout(Duration::from_millis(500), s.app.send(get(&url))).await;
    assert!(gave_up.is_err());
    assert_eq!(searches(&s.upstream).await, 1, "the call was under way");
    assert_eq!(s.app.state.indexers.flights_in_air(), 0);
}
