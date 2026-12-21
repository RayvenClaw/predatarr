//! Managing indexers, links, proxy keys and the cache over the JSON API
//! (docs/specs/indexer-proxy.md §10): auth, validation, write-only keys, audit.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::MockServer;

fn put(path: &str, body: Value) -> Req {
    req(Method::PUT, path).body(body.to_string())
}

fn delete(path: &str) -> Req {
    req(Method::DELETE, path)
}

fn new_indexer(upstream: &MockServer) -> Value {
    json!({ "name": "NZBs", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY })
}

#[tokio::test]
async fn every_indexer_route_needs_a_session() {
    let s = setup().await;
    let i = s.indexer;
    let n = s.instance;
    for r in [
        get("/api/v1/indexers"),
        post("/api/v1/indexers", json!({})),
        get(&format!("/api/v1/indexers/{i}")),
        put(&format!("/api/v1/indexers/{i}"), json!({})),
        delete(&format!("/api/v1/indexers/{i}")),
        post("/api/v1/indexers/test", json!({})),
        get(&format!("/api/v1/instances/{n}/indexers")),
        put(&format!("/api/v1/instances/{n}/indexers/{i}"), json!({})),
        delete(&format!("/api/v1/instances/{n}/indexers/{i}")),
        get(&format!("/api/v1/instances/{n}/proxy-key")),
        post(&format!("/api/v1/instances/{n}/proxy-key/rotate"), json!({})),
        get("/api/v1/cache"),
        post("/api/v1/cache/purge", json!({})),
        put("/api/v1/cache/settings", json!({ "max_age_minutes": 60 })),
    ] {
        let resp = s.app.send(r).await;
        assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "{}", resp.raw);
    }
}

#[tokio::test]
async fn the_proxy_key_is_not_a_management_credential() {
    let s = setup().await;
    let r = s.app.send(get("/api/v1/indexers").header("x-api-key", &s.proxy_key)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_indexer_is_created_listed_changed_and_removed_without_leaking_its_key() {
    let s = setup().await;
    let up = MockServer::start().await;
    mount_ok(&up).await;
    let c = &s.cookie;

    // Invalid input is refused before anything is stored.
    for (body, code) in [
        (
            json!({ "name": "", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k" }),
            "invalid_request",
        ),
        (json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true }), "api_key_required"),
        (json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "api_key": "k" }), "invalid_request"),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": "https://169.254.169.254/", "api_key": "k" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": "https://u:p@idx/", "api_key": "k" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "ftp", "base_url": up.uri(), "allow_http": true, "api_key": "k" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "has space" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k", "api_path": "api" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k", "api_path": "/a?b=c" }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k", "priority": 0 }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k", "timeout_s": 60 }),
            "invalid_request",
        ),
        (
            json!({ "name": "x", "protocol": "usenet", "base_url": up.uri(), "allow_http": true, "api_key": "k", "extra": 1 }),
            "invalid_request",
        ),
    ] {
        let r = s.app.send(post("/api/v1/indexers", body.clone()).cookie(c)).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, code), "{body}: {}", r.raw);
    }

    let made = s.app.send(post("/api/v1/indexers", new_indexer(&up)).cookie(c)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["api_key_set"], json!(true));
    assert_eq!((made.body["protocol"].clone(), made.body["state"].clone()), (json!("usenet"), json!("ok")));
    assert!(!made.raw.contains(UPSTREAM_KEY), "the key is write-only");
    let id = made.body["id"].as_i64().unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("SELECT api_key_enc FROM indexer WHERE id = ?")
        .bind(id)
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(UPSTREAM_KEY), "encrypted at rest");
    assert_eq!(s.app.send(post("/api/v1/indexers", new_indexer(&up)).cookie(c)).await.code(), "name_taken");

    let list = s.app.send(get("/api/v1/indexers").cookie(c)).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);
    assert!(!list.raw.contains(UPSTREAM_KEY));

    // A change keeps the key; a new URL does not take the old key along.
    let mut edit = new_indexer(&up);
    edit["api_key"] = Value::Null;
    edit["name"] = json!("NZBs 2");
    edit["priority"] = json!(10);
    let ok = s.app.send(put(&format!("/api/v1/indexers/{id}"), edit.clone()).cookie(c)).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!((ok.body["name"].clone(), ok.body["priority"].clone()), (json!("NZBs 2"), json!(10)));
    edit["base_url"] = json!("http://127.0.0.1:1/");
    let moved = s.app.send(put(&format!("/api/v1/indexers/{id}"), edit.clone()).cookie(c)).await;
    assert_eq!((moved.status, moved.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    edit["api_key"] = json!("another-key");
    assert_eq!(s.app.send(put(&format!("/api/v1/indexers/{id}"), edit).cookie(c)).await.status, StatusCode::OK);

    assert_eq!(s.app.send(delete(&format!("/api/v1/indexers/{id}")).cookie(c)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(s.app.send(get(&format!("/api/v1/indexers/{id}")).cookie(c)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.app.send(delete(&format!("/api/v1/indexers/{id}")).cookie(c)).await.status, StatusCode::NOT_FOUND);
    for bad in ["0", "-1", "999"] {
        assert_eq!(s.app.send(get(&format!("/api/v1/indexers/{bad}")).cookie(c)).await.status, StatusCode::NOT_FOUND);
    }

    let actions = s.app.audit_actions().await;
    for a in ["indexer_created", "indexer_updated", "indexer_deleted"] {
        assert!(actions.contains(&a.to_owned()), "{a} in {actions:?}");
    }
    let detail: String =
        sqlx::query_scalar("SELECT group_concat(detail_json) FROM audit").fetch_one(&s.app.state.db).await.unwrap();
    assert!(
        !detail.contains(UPSTREAM_KEY) && !detail.contains("another-key") && !detail.contains(&s.proxy_key),
        "no secret in the audit log"
    );
}

#[tokio::test]
async fn testing_an_indexer_fetches_its_capabilities() {
    let s = setup().await;
    let c = &s.cookie;
    let url = s.upstream.uri();
    let ok = s
        .app
        .send(
            post("/api/v1/indexers/test", json!({ "base_url": url, "allow_http": true, "api_key": UPSTREAM_KEY }))
                .cookie(c),
        )
        .await;
    assert_eq!(ok.body["ok"], json!(true), "{}", ok.raw);
    assert_eq!(ok.body["caps"]["modes"], json!(["search", "tv-search", "movie-search"]));
    assert_eq!(ok.body["caps"]["categories"][1]["subs"][1]["id"], json!(5070));

    // The stored key tests the same URL, and only that.
    let stored = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": format!("{url}/"), "allow_http": true, "indexer_id": s.indexer }),
            )
            .cookie(c),
        )
        .await;
    assert_eq!(stored.body["ok"], json!(true), "{}", stored.raw);
    let other = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": "http://127.0.0.1:1", "allow_http": true, "indexer_id": s.indexer }),
            )
            .cookie(c),
        )
        .await;
    assert_eq!((other.status, other.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    // Nor through a proxy it never went through: that proxy would see a plain-http request whole.
    let proxy = s.app.add_proxy(c, "elsewhere", "http://127.0.0.1:3128").await;
    let proxied = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": url, "allow_http": true, "indexer_id": s.indexer, "proxy_id": proxy }),
            )
            .cookie(c),
        )
        .await;
    assert_eq!((proxied.status, proxied.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    let nokey =
        s.app.send(post("/api/v1/indexers/test", json!({ "base_url": url, "allow_http": true })).cookie(c)).await;
    assert_eq!(nokey.code(), "api_key_required");

    // Saving follows the same rule as testing: the stored key is not handed to a new proxy.
    let saved = |proxy: Value| json!({ "name": "Up", "protocol": "usenet", "base_url": url, "allow_http": true, "proxy_id": proxy });
    let path = format!("/api/v1/indexers/{}", s.indexer);
    let set = s.app.send(req(Method::PUT, &path).body(saved(json!(proxy)).to_string()).cookie(c)).await;
    assert_eq!((set.status, set.code()), (StatusCode::BAD_REQUEST, "api_key_required"), "{}", set.raw);

    // Failures are described in generic terms, with a code.
    let down = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": "http://127.0.0.1:1", "allow_http": true, "api_key": "k", "timeout_s": 5 }),
            )
            .cookie(c),
        )
        .await;
    assert_eq!((down.body["ok"].clone(), down.body["code"].clone()), (json!(false), json!("indexer_unreachable")));
    assert!(!down.raw.contains("127.0.0.1"), "no URL in the message: {}", down.raw);
    s.upstream.reset().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .respond_with(xml(r#"<error code="100" description="Incorrect user credentials"/>"#.to_owned()))
        .mount(&s.upstream)
        .await;
    let refused = s
        .app
        .send(post("/api/v1/indexers/test", json!({ "base_url": url, "allow_http": true, "api_key": "bad" })).cookie(c))
        .await;
    assert_eq!(refused.body["code"], json!("indexer_auth_failed"));
    assert!(!refused.raw.contains("bad\""), "{}", refused.raw);
}

#[tokio::test]
async fn a_wrong_key_fails_the_test_even_when_caps_ignore_it() {
    let s = setup().await;
    // Like Prowlarr, Jackett and most Newznab sites: caps for anyone, searches only with the key.
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::query_param("t", "search"))
        .respond_with(xml(r#"<error code="100" description="Incorrect user credentials"/>"#.to_owned()))
        .with_priority(10)
        .mount(&s.upstream)
        .await;
    let url = s.upstream.uri();
    let test = |key: &'static str| {
        post("/api/v1/indexers/test", json!({ "base_url": url, "allow_http": true, "api_key": key })).cookie(&s.cookie)
    };
    let wrong = s.app.send(test("wrong-key")).await;
    assert_eq!((wrong.body["ok"].clone(), wrong.body["code"].clone()), (json!(false), json!("indexer_auth_failed")));
    let right = s.app.send(test(UPSTREAM_KEY)).await;
    assert_eq!(right.body["ok"], json!(true), "{}", right.raw);

    let searches = s.upstream.received_requests().await.unwrap();
    let probe = searches.iter().rfind(|r| r.url.query().is_some_and(|q| q.contains("t=search"))).unwrap();
    let q: std::collections::HashMap<_, _> = probe.url.query_pairs().into_owned().collect();
    assert_eq!((q["limit"].as_str(), q.contains_key("q")), ("1", false), "an RSS-style probe: {q:?}");
}

#[tokio::test]
async fn a_good_test_clears_a_disabled_indexer() {
    let s = setup().await;
    sqlx::query("UPDATE indexer SET state = 'disabled', last_error = 'indexer_auth_failed', failures = 3")
        .execute(&s.app.state.db)
        .await
        .unwrap();
    let url = s.upstream.uri();
    let r = s
        .app
        .send(
            post("/api/v1/indexers/test", json!({ "base_url": url, "allow_http": true, "indexer_id": s.indexer }))
                .cookie(&s.cookie),
        )
        .await;
    assert_eq!(r.body["ok"], json!(true), "{}", r.raw);
    let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    assert_eq!((ix.body["state"].clone(), ix.body["failures"].clone()), (json!("ok"), json!(0)));
}

#[tokio::test]
async fn a_test_with_an_unsaved_key_or_proxy_leaves_a_disabled_indexer_alone() {
    let s = setup().await;
    sqlx::query("UPDATE indexer SET state = 'disabled', last_error = 'indexer_auth_failed', failures = 3")
        .execute(&s.app.state.db)
        .await
        .unwrap();
    let url = s.upstream.uri();
    for unsaved in [json!({ "api_key": UPSTREAM_KEY }), json!({ "proxy_id": null })] {
        let mut body = json!({ "base_url": url, "allow_http": true, "indexer_id": s.indexer });
        body.as_object_mut().unwrap().extend(unsaved.as_object().unwrap().clone());
        let r = s.app.send(post("/api/v1/indexers/test", body).cookie(&s.cookie)).await;
        assert_eq!(r.body["ok"], json!(true), "{unsaved}: {}", r.raw);
        let ix = s.app.send(get(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
        assert_eq!(
            (ix.body["state"].clone(), ix.body["last_error"].clone(), ix.body["failures"].clone()),
            (json!("disabled"), json!("indexer_auth_failed"), json!(3)),
            "{unsaved}"
        );
    }
}

#[tokio::test]
async fn links_connect_an_indexer_to_an_instance() {
    let s = setup().await;
    let (n, i, c) = (s.instance, s.indexer, &s.cookie);
    let list = s.app.send(get(&format!("/api/v1/instances/{n}/indexers")).cookie(c)).await;
    assert_eq!(list.body[0]["proxy_path"], json!(format!("/torznab/{n}/{i}")));
    let set = s
        .app
        .send(
            put(
                &format!("/api/v1/instances/{n}/indexers/{i}"),
                json!({ "enabled": true, "categories": [2040, 2000, 2000] }),
            )
            .cookie(c),
        )
        .await;
    assert_eq!(set.body["categories"], json!([2000, 2040]));
    for bad in [
        json!({ "categories": [0] }),
        json!({ "categories": [1000000] }),
        json!({ "categories": (1..70).collect::<Vec<u32>>() }),
        json!({ "x": 1 }),
    ] {
        let r = s.app.send(put(&format!("/api/v1/instances/{n}/indexers/{i}"), bad.clone()).cookie(c)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(
        s.app.send(put(&format!("/api/v1/instances/{n}/indexers/999"), json!({})).cookie(c)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        s.app.send(put(&format!("/api/v1/instances/999/indexers/{i}"), json!({})).cookie(c)).await.status,
        StatusCode::NOT_FOUND
    );
    let ix = s.app.send(get(&format!("/api/v1/indexers/{i}")).cookie(c)).await;
    assert_eq!(ix.body["links"][0]["instance_id"], json!(n));
    assert_eq!(
        s.app.send(delete(&format!("/api/v1/instances/{n}/indexers/{i}")).cookie(c)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        s.app.send(delete(&format!("/api/v1/instances/{n}/indexers/{i}")).cookie(c)).await.status,
        StatusCode::NOT_FOUND
    );
    // Without the link the instance's key opens nothing.
    assert_eq!(s.api("t=caps").await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_proxy_key_is_shown_once_and_stored_encrypted() {
    let s = setup().await;
    let status = s.app.send(get(&format!("/api/v1/instances/{}/proxy-key", s.instance)).cookie(&s.cookie)).await;
    assert_eq!(status.body["configured"], json!(true));
    assert!(!status.raw.contains(&s.proxy_key));
    assert_eq!(s.proxy_key.len(), 64);
    let stored: Vec<u8> = sqlx::query_scalar("SELECT key_enc FROM proxy_key").fetch_one(&s.app.state.db).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(&s.proxy_key));
    assert_eq!(
        s.app.send(post("/api/v1/instances/999/proxy-key/rotate", json!({})).cookie(&s.cookie)).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(s.app.audit_actions().await.contains(&"proxy_key_rotated".to_owned()));
    s.api("t=caps").await;
    let used = s.app.send(get(&format!("/api/v1/instances/{}/proxy-key", s.instance)).cookie(&s.cookie)).await;
    assert!(used.body["last_used_at"].is_i64());
}

#[tokio::test]
async fn creating_the_first_proxy_key_never_replaces_one() {
    let s = setup().await;
    let (app, c, n, i) = (&s.app, &s.cookie, s.instance, s.indexer);
    let rotate = format!("/api/v1/instances/{n}/proxy-key/rotate");
    let opens =
        |key: String| async move { app.send(get(&format!("/torznab/{n}/{i}/api?t=caps&apikey={key}"))).await.status };
    let stored = || async move {
        sqlx::query_scalar::<_, Vec<u8>>("SELECT key_enc FROM proxy_key WHERE instance_id = ?")
            .bind(n)
            .fetch_optional(&app.state.db)
            .await
            .unwrap()
    };
    let before = stored().await;
    assert!(before.is_some());

    // The instance has a key (a sync may have made it): create-only refuses and leaves it.
    let refused = s.app.send(post(&rotate, json!({ "create_only": true })).cookie(c)).await;
    assert_eq!((refused.status, refused.code()), (StatusCode::CONFLICT, "key_exists"), "{}", refused.raw);
    assert!(refused.body.get("proxy_key").is_none());
    assert_eq!(stored().await, before);
    assert_eq!(opens(s.proxy_key.clone()).await, StatusCode::OK);
    // A body that is not the documented one changes nothing either.
    for body in [r#"{"create_only":"yes"}"#, r#"{"create_only":true,"other":1}"#, "create_only", "7", "{} {}"] {
        let r = s.app.send(req(Method::POST, &rotate).body(body.into()).cookie(c)).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "invalid_request"), "{body}: {}", r.raw);
    }
    assert_eq!(stored().await, before);

    // Without a body, as before, and with create_only false or a null body, it rotates.
    let bodiless = s.app.send(req(Method::POST, &rotate).cookie(c)).await;
    assert_eq!(bodiless.status, StatusCode::OK, "{}", bodiless.raw);
    let mut last = bodiless.body["proxy_key"].as_str().unwrap().to_owned();
    assert_ne!(last, s.proxy_key);
    assert_eq!(opens(s.proxy_key.clone()).await, StatusCode::UNAUTHORIZED, "the old key stops working");
    for body in [json!({ "create_only": false }), json!({}), Value::Null] {
        let r = s.app.send(post(&rotate, body.clone()).cookie(c)).await;
        assert_eq!(r.status, StatusCode::OK, "{body}: {}", r.raw);
        let key = r.body["proxy_key"].as_str().unwrap().to_owned();
        assert_ne!(key, last, "{body}");
        assert_eq!(opens(key.clone()).await, StatusCode::OK, "{body}");
        last = key;
    }

    // With no key, create-only makes one; asked again, it finds that one.
    sqlx::query("DELETE FROM proxy_key").execute(&s.app.state.db).await.unwrap();
    let made = s.app.send(post(&rotate, json!({ "create_only": true })).cookie(c)).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.raw);
    let key = made.body["proxy_key"].as_str().unwrap().to_owned();
    assert_eq!(key.len(), 64);
    assert_eq!(opens(key.clone()).await, StatusCode::OK);
    assert!(s.app.audit_actions().await.contains(&"proxy_key_created".to_owned()));
    let made_again = s.app.send(post(&rotate, json!({ "create_only": true })).cookie(c)).await;
    assert_eq!((made_again.status, made_again.code()), (StatusCode::CONFLICT, "key_exists"));
    assert_eq!(opens(key).await, StatusCode::OK);
    assert_eq!(
        s.app
            .send(post("/api/v1/instances/999/proxy-key/rotate", json!({ "create_only": true })).cookie(c))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_cache_can_be_inspected_and_purged() {
    let s = setup().await;
    s.api("t=caps").await;
    s.api("t=movie&cat=2000&extended=1&offset=0&limit=100").await;
    s.api("t=movie&cat=2000&tmdbid=603").await;
    let stats = s.app.send(get("/api/v1/cache").cookie(&s.cookie)).await;
    assert_eq!(stats.body["entries"], json!(3));
    assert!(stats.body["bytes"].as_i64().unwrap() > 0);
    assert_eq!(stats.body["max_bytes"], json!(1024 * 1024 * 1024), "the cache holds up to 1 GiB");
    let bad = s.app.send(post("/api/v1/cache/purge", json!({ "kind": "files" })).cookie(&s.cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let rss = s.app.send(post("/api/v1/cache/purge", json!({ "kind": "rss" })).cookie(&s.cookie)).await;
    assert_eq!(rss.body["removed"], json!(1));
    let all = s.app.send(post("/api/v1/cache/purge", json!({})).cookie(&s.cookie)).await;
    assert_eq!(all.body["removed"], json!(2));
    // Deleting an indexer takes its entries and links with it.
    s.api("t=caps").await;
    s.app.send(delete(&format!("/api/v1/indexers/{}", s.indexer)).cookie(&s.cookie)).await;
    let n: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM cache_entry) + (SELECT COUNT(*) FROM indexer_link)")
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

/// The longest (stale_until - created_at) of the cached answers of `kind`.
async fn longest_life(s: &Setup, kind: &str) -> i64 {
    sqlx::query_scalar("SELECT MAX(stale_until - created_at) FROM cache_entry WHERE kind = ?")
        .bind(kind)
        .fetch_one(&s.app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_maximum_cache_age_deletes_older_answers_and_caps_new_ones() {
    let s = setup().await;
    let stats = s.app.send(get("/api/v1/cache").cookie(&s.cookie)).await;
    assert_eq!(stats.body["max_age_minutes"], Value::Null, "no maximum age by default");
    for bad in [json!(0), json!(43_201), json!(-5), json!("60")] {
        let r = s.app.send(put("/api/v1/cache/settings", json!({ "max_age_minutes": bad })).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }

    s.api("t=caps").await;
    s.api("t=movie&cat=2000&tmdbid=603").await;
    // The search was cached two hours ago.
    sqlx::query(
        "UPDATE cache_entry SET created_at = created_at - 7200, fresh_until = fresh_until - 7200,
           stale_until = stale_until - 7200 WHERE kind = 'search'",
    )
    .execute(&s.app.state.db)
    .await
    .unwrap();
    assert_eq!(longest_life(&s, "caps").await, 7 * 86_400);

    let r = s.app.send(put("/api/v1/cache/settings", json!({ "max_age_minutes": 60 })).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body, json!({ "max_age_minutes": 60, "removed": 1 }), "the two-hour-old search is gone");
    let stats = s.app.send(get("/api/v1/cache").cookie(&s.cookie)).await;
    assert_eq!(stats.body["max_age_minutes"], json!(60));
    assert_eq!(stats.body["entries"], json!(1));
    assert_eq!(longest_life(&s, "caps").await, 3600, "the kept answer expires at the maximum age");

    // A new answer is stored for at most the maximum age, and is fetched again after it.
    let first = s.api("t=movie&cat=2000&tmdbid=603").await;
    assert_eq!(first.headers.get("x-predatarr-cache").and_then(|v| v.to_str().ok()), Some("miss"));
    assert_eq!(longest_life(&s, "search").await, 3600);
    sqlx::query("UPDATE cache_entry SET fresh_until = fresh_until - 3600, stale_until = stale_until - 3600")
        .execute(&s.app.state.db)
        .await
        .unwrap();
    predatarr::indexers::service::cache_changed();
    let again = s.api("t=movie&cat=2000&tmdbid=603").await;
    assert_eq!(
        again.headers.get("x-predatarr-cache").and_then(|v| v.to_str().ok()),
        Some("miss"),
        "an expired answer is not served"
    );

    let r = s.app.send(put("/api/v1/cache/settings", json!({ "max_age_minutes": null })).cookie(&s.cookie)).await;
    assert_eq!(r.body, json!({ "max_age_minutes": null, "removed": 0 }));
    s.app.send(post("/api/v1/cache/purge", json!({})).cookie(&s.cookie)).await;
    s.api("t=movie&cat=2000&tmdbid=603").await;
    assert_eq!(longest_life(&s, "search").await, 24 * 3600, "without a maximum the kind's own window applies");
}

#[tokio::test]
async fn deleting_an_instance_removes_its_links_and_key() {
    let s = setup().await;
    let r = s.app.send(delete(&format!("/api/v1/instances/{}", s.instance)).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    let n: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM proxy_key) + (SELECT COUNT(*) FROM indexer_link)")
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

fn prowlarr_list() -> Value {
    json!([
        { "id": 1, "name": "NZBdemo", "implementation": "Newznab", "protocol": "usenet", "enable": true,
          "fields": [{ "name": "baseUrl", "value": "https://api.nzbdemo.test" }, { "name": "apiPath", "value": "/api" },
                     { "name": "apiKey", "value": "********" }] },
        { "id": 2, "name": "Some Tracker", "implementation": "Cardigann", "protocol": "torrent", "enable": true, "fields": [] },
        { "id": 3, "name": "BTN", "implementation": "BroadcastheNet", "protocol": "torrent", "enable": false, "fields": [] },
        { "id": 4, "name": "Already Here", "implementation": "Torznab", "protocol": "torrent", "enable": true,
          "fields": [{ "name": "baseUrl", "value": "http://jackett:9117/api/v2.0/indexers/x/results/torznab" }] }
    ])
}

#[tokio::test]
async fn the_prowlarr_inventory_says_what_can_move_and_stores_nothing() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, ResponseTemplate};
    let s = setup().await;
    let prowlarr = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/indexer"))
        .and(header("x-api-key", "PROWLARR-KEY"))
        .respond_with(ResponseTemplate::new(200).set_body_json(prowlarr_list()))
        .mount(&prowlarr)
        .await;
    // The first indexer here shares a name with one of Prowlarr's.
    sqlx::query("UPDATE indexer SET name = 'Already Here'").execute(&s.app.state.db).await.unwrap();

    let ok = s
        .app
        .send(
            post(
                "/api/v1/prowlarr/inventory",
                json!({ "url": prowlarr.uri(), "api_key": "PROWLARR-KEY", "allow_http": true }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!((ok.body["portable"].clone(), ok.body["blocked"].clone()), (json!(2), json!(2)));
    let names: Vec<&str> = ok.body["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["Already Here", "NZBdemo", "BTN", "Some Tracker"], "portable first, then by name");
    assert_eq!(ok.body["items"][0]["already_added"], json!(true));
    assert_eq!(ok.body["items"][1]["base_url"], json!("https://api.nzbdemo.test"));
    assert_eq!(ok.body["items"][3]["reason"], json!("cardigann"));
    assert!(!ok.raw.contains("PROWLARR-KEY") && !ok.raw.contains("********"));
    let audit: String = sqlx::query_scalar("SELECT group_concat(detail_json || action) FROM audit")
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert!(audit.contains("prowlarr_inventory") && !audit.contains("PROWLARR-KEY"));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM indexer").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!(n, 1, "listing creates nothing");
}

#[tokio::test]
async fn the_prowlarr_inventory_reports_failures_generically() {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    let s = setup().await;
    let c = &s.cookie;
    let call = |body: Value| s.app.send(post("/api/v1/prowlarr/inventory", body).cookie(c));
    assert_eq!(s.app.send(post("/api/v1/prowlarr/inventory", json!({}))).await.status, StatusCode::UNAUTHORIZED);
    for bad in [
        json!({ "url": "http://prowlarr:9696", "api_key": "k" }),
        json!({ "url": "https://169.254.169.254", "api_key": "k" }),
        json!({ "url": "https://u:p@prowlarr", "api_key": "k" }),
        json!({ "url": "https://prowlarr", "api_key": "has space" }),
        json!({ "url": "https://prowlarr", "api_key": "k", "x": 1 }),
    ] {
        assert_eq!(call(bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let down = call(json!({ "url": "http://127.0.0.1:1", "api_key": "k", "allow_http": true })).await;
    assert_eq!((down.status, down.code()), (StatusCode::BAD_GATEWAY, "prowlarr_unreachable"));
    assert!(!down.raw.contains("127.0.0.1"));
    for (status, body, code) in [
        (401, "", "prowlarr_auth_failed"),
        (500, "", "prowlarr_error"),
        (200, "<html>nope</html>", "prowlarr_invalid_response"),
        (200, r#"{"a":1}"#, "prowlarr_invalid_response"),
    ] {
        let p = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&p).await;
        let r = call(json!({ "url": p.uri(), "api_key": "k", "allow_http": true })).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_GATEWAY, code), "{status} {body}");
    }
}

#[tokio::test]
async fn a_long_maximum_cache_age_removes_nothing_that_is_younger_than_it() {
    let s = setup().await;
    s.api("t=caps").await;
    s.api("t=movie&cat=2000&tmdbid=603").await;
    // The search ran over two days ago and its own window has since ended; it is not the new age's doing.
    sqlx::query(
        "UPDATE cache_entry SET created_at = created_at - 200000, fresh_until = fresh_until - 200000,
           stale_until = stale_until - 200000 WHERE kind = 'search'",
    )
    .execute(&s.app.state.db)
    .await
    .unwrap();
    let r = s.app.send(put("/api/v1/cache/settings", json!({ "max_age_minutes": 43_200 })).cookie(&s.cookie)).await;
    assert_eq!(r.body, json!({ "max_age_minutes": 43_200, "removed": 0 }), "{}", r.raw);
    let stats = s.app.send(get("/api/v1/cache").cookie(&s.cookie)).await;
    assert_eq!(stats.body["entries"], json!(1), "the expired one is swept silently, the caps answer stays");
}

async fn cache_origin(s: &Setup) -> String {
    let r = s.api("t=movie&cat=2000&tmdbid=603").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.headers.get("x-predatarr-cache").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned()
}

async fn age_cache(s: &Setup, secs: i64) {
    sqlx::query(
        "UPDATE cache_entry SET created_at = created_at - ?1, fresh_until = fresh_until - ?1,
           stale_until = stale_until - ?1 WHERE kind = 'search'",
    )
    .bind(secs)
    .execute(&s.app.state.db)
    .await
    .unwrap();
    predatarr::indexers::service::cache_changed();
}

async fn set_cache_age(s: &Setup, minutes: Value) -> Resp {
    let body = json!({
        "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true,
        "cache_max_age_minutes": minutes,
    });
    s.app.send(put(&format!("/api/v1/indexers/{}", s.indexer), body).cookie(&s.cookie)).await
}

#[tokio::test]
async fn an_indexer_with_its_own_cache_age_serves_only_answers_younger_than_it() {
    let s = setup().await;
    for bad in [json!(0), json!(43_201), json!(-1), json!("10")] {
        let r = set_cache_age(&s, bad.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let r = set_cache_age(&s, json!(10)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["cache_max_age_minutes"], json!(10));

    assert_eq!(cache_origin(&s).await, "miss");
    assert_eq!(cache_origin(&s).await, "hit");
    // Five minutes old: still younger than ten.
    age_cache(&s, 300).await;
    assert_eq!(cache_origin(&s).await, "hit");
    // A shorter age applies to the answers already cached: this one is older than three minutes.
    let r = set_cache_age(&s, json!(3)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(cache_origin(&s).await, "miss", "the indexer is asked again");
    assert_eq!(cache_origin(&s).await, "hit");
    age_cache(&s, 240).await;
    assert_eq!(cache_origin(&s).await, "miss", "four minutes is past the three allowed");
    // A longer age brings the cached answer's window out to it.
    age_cache(&s, 60).await;
    let r = set_cache_age(&s, json!(60)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(cache_origin(&s).await, "hit");
    // Without it the kind's own hour applies again to new answers.
    let r = set_cache_age(&s, Value::Null).await;
    assert_eq!(r.body["cache_max_age_minutes"], Value::Null);
}

#[tokio::test]
async fn saving_an_indexer_changes_its_connection_only_when_the_proxy_really_changes() {
    let s = setup().await;
    let c = &s.cookie;
    let db = &s.app.state.db;
    let proxy = s.app.add_proxy(c, "first", "http://127.0.0.1:3128").await;
    let other = s.app.add_proxy(c, "second", "http://127.0.0.1:3129").await;
    assert_eq!(cache_origin(&s).await, "miss");
    let until = predatarr::now() + 600;
    sqlx::query(
        "UPDATE indexer SET caps_json = '{}', caps_fetched_at = 7, state = 'degraded', failures = 2,
           backoff_until = ?, last_error = 'indexer_error', last_ok_at = 5 WHERE id = ?",
    )
    .bind(until)
    .bind(s.indexer)
    .execute(db)
    .await
    .unwrap();
    let health = || async {
        sqlx::query_as::<_, (Option<String>, String, i64, Option<i64>, Option<i64>)>(
            "SELECT caps_json, state, failures, backoff_until, last_ok_at FROM indexer WHERE id = ?",
        )
        .bind(s.indexer)
        .fetch_one(db)
        .await
        .unwrap()
    };
    let cached = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cache_entry WHERE indexer_id = ?")
            .bind(s.indexer)
            .fetch_one(db)
            .await
            .unwrap()
    };
    let before = cached().await;
    assert!(before > 0);
    let kept = (Some("{}".to_owned()), "degraded".to_owned(), 2, Some(until), Some(5));
    let edit = |extra: Value| {
        let mut body =
            json!({ "name": "mock", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true });
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        put(&format!("/api/v1/indexers/{}", s.indexer), body).cookie(c)
    };

    // Direct, and saved as direct: a rename is no new connection.
    let r = s.app.send(edit(json!({ "priority": 9, "proxy_id": null }))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(health().await, kept, "a null that changes nothing");
    assert_eq!(cached().await, before);

    // A new cache age still retimes what is cached, with the proxy in the body.
    let r = s.app.send(edit(json!({ "cache_max_age_minutes": 60, "proxy_id": null }))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let (kept_for,): (i64,) = sqlx::query_as(
        "SELECT min(fresh_until - created_at) FROM cache_entry WHERE indexer_id = ? AND kind = 'search'",
    )
    .bind(s.indexer)
    .fetch_one(db)
    .await
    .unwrap();
    assert_eq!(kept_for, 3600);
    assert_eq!(health().await, kept);

    // The same saved proxy is no change either, and needs no key.
    sqlx::query("UPDATE indexer SET proxy_id = ? WHERE id = ?").bind(proxy).bind(s.indexer).execute(db).await.unwrap();
    let r = s.app.send(edit(json!({ "proxy_id": proxy }))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["proxy_id"], json!(proxy));
    assert_eq!(health().await, kept, "the proxy it already has");
    assert_eq!(cached().await, before);

    // Another proxy is: it wants the key again and starts over.
    let r = s.app.send(edit(json!({ "proxy_id": other }))).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    assert!(r.raw.contains("proxy"), "{}", r.raw);
    let r = s.app.send(edit(json!({ "proxy_id": other, "api_key": UPSTREAM_KEY }))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((health().await.0, cached().await), (None, 0));

    // Taking the proxy away needs no key, and is a change as well.
    sqlx::query("UPDATE indexer SET caps_json = '{}' WHERE id = ?").bind(s.indexer).execute(db).await.unwrap();
    let r = s.app.send(edit(json!({ "proxy_id": null }))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["proxy_id"], json!(null));
    assert_eq!(health().await.0, None);
}

#[tokio::test]
async fn a_proxy_needs_the_key_again_only_where_it_could_read_it() {
    let s = setup().await;
    let c = &s.cookie;
    let db = &s.app.state.db;
    let first = s.app.add_proxy(c, "first", "http://127.0.0.1:3128").await;
    let second = s.app.add_proxy(c, "second", "http://127.0.0.1:3129").await;
    let url = "https://indexer.invalid/";
    sqlx::query("UPDATE indexer SET base_url = ?, allow_http = 0 WHERE id = ?")
        .bind(url)
        .bind(s.indexer)
        .execute(db)
        .await
        .unwrap();
    let sealed = || async {
        sqlx::query_scalar::<_, Vec<u8>>("SELECT api_key_enc FROM indexer WHERE id = ?")
            .bind(s.indexer)
            .fetch_one(db)
            .await
            .unwrap()
    };
    let key = sealed().await;
    let path = format!("/api/v1/indexers/{}", s.indexer);
    let edit = |proxy: i64, allow_http: bool| {
        let body = json!({ "name": "mock", "protocol": "torrent", "base_url": url, "allow_http": allow_http, "proxy_id": proxy });
        put(&path, body).cookie(c)
    };

    // Over https the proxy carries a tunnel: saving and testing use the stored key.
    let r = s.app.send(edit(first, false)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["proxy_id"], json!(first));
    let r = s.app.send(edit(second, false)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(sealed().await, key, "the stored key stays");
    let test = |allow_http: bool| {
        let body = json!({ "base_url": url, "allow_http": allow_http, "indexer_id": s.indexer, "proxy_id": first, "timeout_s": 5 });
        post("/api/v1/indexers/test", body).cookie(c)
    };
    let r = s.app.send(test(false)).await;
    assert_eq!((r.status, r.body["ok"].clone()), (StatusCode::OK, json!(false)), "{}", r.raw);

    // Allowing plain http gives the proxy a way to read it, with or without a new proxy.
    let r = s.app.send(test(true)).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "api_key_required"), "{}", r.raw);
    for proxy in [second, first] {
        let r = s.app.send(edit(proxy, true)).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "api_key_required"), "{}", r.raw);
    }
    assert_eq!(sealed().await, key);
}

#[tokio::test]
async fn a_stored_key_never_follows_a_save_that_raced_a_move() {
    let s = setup().await;
    let up = MockServer::start().await;
    let c = &s.cookie;
    let made = s.app.send(post("/api/v1/indexers", new_indexer(&up)).cookie(c)).await;
    let id = made.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/indexers/{id}");
    let enc = || async {
        sqlx::query_as::<_, (String, Vec<u8>)>("SELECT base_url, api_key_enc FROM indexer WHERE id = ?")
            .bind(id)
            .fetch_one(&s.app.state.db)
            .await
            .unwrap()
    };
    for round in 0..20i64 {
        // Back at X with X's own key.
        let r = s.app.send(put(&path, new_indexer(&up)).cookie(c)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        let (x, x_key) = enc().await;
        // One tab moves the indexer to Y with Y's key; another, opened earlier, saves X with no key.
        let mut to_y = new_indexer(&up);
        to_y["base_url"] = json!("http://127.0.0.1:1/");
        to_y["api_key"] = json!("key-of-y");
        let mut stay = new_indexer(&up);
        stay["api_key"] = Value::Null;
        stay["priority"] = json!(round + 1);
        let (a, b) = tokio::join!(s.app.send(put(&path, to_y).cookie(c)), s.app.send(put(&path, stay).cookie(c)));
        assert_eq!(a.status, StatusCode::OK, "{}", a.raw);
        assert!(b.status == StatusCode::OK || b.code() == "api_key_required", "{}", b.raw);
        let (url, key) = enc().await;
        if url == x {
            assert_eq!(key, x_key, "round {round}: Y's key went to X");
        }
    }
}

#[tokio::test]
async fn two_indexers_created_at_once_under_one_name_get_name_taken() {
    let s = setup().await;
    let up = MockServer::start().await;
    let c = &s.cookie;
    for round in 0..10 {
        let mut a = new_indexer(&up);
        a["name"] = json!(format!("Geek {round}"));
        let mut b = a.clone();
        b["name"] = json!(format!("geek {round}"));
        let (a, b) = tokio::join!(
            s.app.send(post("/api/v1/indexers", a).cookie(c)),
            s.app.send(post("/api/v1/indexers", b).cookie(c))
        );
        let mut got = [(a.status, a.code()), (b.status, b.code())];
        got.sort_by_key(|g| g.0);
        assert_eq!(got[0].0, StatusCode::CREATED, "round {round}: {} {}", a.raw, b.raw);
        assert_eq!(got[1], (StatusCode::CONFLICT, "name_taken"), "round {round}: {} {}", a.raw, b.raw);
    }
}

#[tokio::test]
async fn purging_the_cache_of_an_indexer_that_does_not_exist_is_refused() {
    let s = setup().await;
    for bad in [json!(999), json!(-1), json!(0)] {
        let r = s.app.send(post("/api/v1/cache/purge", json!({ "indexer_id": bad })).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    assert!(!s.app.audit_actions().await.contains(&"cache_purged".to_owned()), "nothing purged, nothing logged");
    let ok = s.app.send(post("/api/v1/cache/purge", json!({ "indexer_id": s.indexer })).cookie(&s.cookie)).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
}

#[tokio::test]
async fn linking_to_all_instances_keeps_a_link_saved_at_the_same_time() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let s = setup_on_disk(dir.path()).await;
    let up = MockServer::start().await;
    let (n, c) = (s.instance, &s.cookie);
    for round in 0..100 {
        let mut body = new_indexer(&up);
        body["name"] = json!(format!("Fresh {round}"));
        let ix = s.app.send(post("/api/v1/indexers", body).cookie(c)).await.body["id"].as_i64().unwrap();
        let (set, all) = tokio::join!(
            s.app.send(
                put(&format!("/api/v1/instances/{n}/indexers/{ix}"), json!({ "enabled": true, "categories": [2000] }))
                    .cookie(c)
            ),
            s.app.send(post("/api/v1/indexers/bulk", json!({ "ids": [ix], "action": "link_all" })).cookie(c))
        );
        assert_eq!((set.status, all.status), (StatusCode::OK, StatusCode::OK), "{} {}", set.raw, all.raw);
        let cats: String =
            sqlx::query_scalar("SELECT categories_json FROM indexer_link WHERE indexer_id = ? AND instance_id = ?")
                .bind(ix)
                .bind(n)
                .fetch_one(&s.app.state.db)
                .await
                .unwrap();
        assert_eq!(cats, "[2000]", "round {round}: the saved link was overwritten with the defaults");
    }
}
