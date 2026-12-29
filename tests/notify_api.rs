//! `/api/v1/notifications` (docs/specs/notifications.md): channels keep their secrets, refuse plain
//! http unless allowed, and the Test button sends a real message, signed for a webhook.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::notify::{Event, Kind, Outbox};
use serde_json::{Value, json};
use wiremock::matchers::{header, header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn put(path: &str, body: Value) -> Req {
    req(Method::PUT, path).body(body.to_string())
}

#[tokio::test]
async fn an_ntfy_channel_sends_a_test_and_never_shows_its_topic_or_token() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let ntfy = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/very-secret-topic"))
        .and(header("authorization", "Bearer tk_123"))
        .and(header("title", "predatarr test"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&ntfy)
        .await;
    let url = format!("{}/very-secret-topic", ntfy.uri());

    let body = json!({ "name": "Phone", "events": ["backup_failed"], "config": { "kind": "ntfy", "url": url, "token": "tk_123" } });
    let refused = app.send(post("/api/v1/notifications", body.clone()).cookie(&cookie)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "plain http needs allow_http");

    let mut allowed = body.clone();
    allowed["allow_http"] = json!(true);
    let made = app.send(post("/api/v1/notifications", allowed).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert!(!made.raw.contains("very-secret-topic") && !made.raw.contains("tk_123"), "{}", made.raw);
    assert_eq!(made.body["summary"], "127.0.0.1");
    let id = made.body["id"].as_i64().unwrap();

    let listed = app.send(get("/api/v1/notifications").cookie(&cookie)).await;
    assert!(!listed.raw.contains("very-secret-topic") && !listed.raw.contains("tk_123"));

    let tested = app.send(post(&format!("/api/v1/notifications/{id}/test"), json!({})).cookie(&cookie)).await;
    assert_eq!(tested.body["ok"], true, "{}", tested.raw);
    let after = app.send(get("/api/v1/notifications").cookie(&cookie)).await;
    assert!(after.body[0]["last_sent_at"].as_i64().is_some());

    // An edit without config keeps the stored one, but it must still pass: no allow_http, no save.
    let keep = json!({ "name": "Phone 2", "events": ["backup_failed", "usenet_paused"], "allow_http": true });
    let kept = app.send(put(&format!("/api/v1/notifications/{id}"), keep).cookie(&cookie)).await;
    assert_eq!((kept.status, kept.body["name"].as_str()), (StatusCode::OK, Some("Phone 2")));
    let strict = json!({ "name": "Phone 2", "events": ["backup_failed"], "allow_http": false });
    assert_eq!(
        app.send(put(&format!("/api/v1/notifications/{id}"), strict).cookie(&cookie)).await.status,
        StatusCode::BAD_REQUEST
    );
    let other_kind =
        json!({ "name": "x", "events": [], "allow_http": true, "config": { "kind": "webhook", "url": url } });
    assert_eq!(
        app.send(put(&format!("/api/v1/notifications/{id}"), other_kind).cookie(&cookie)).await.status,
        StatusCode::BAD_REQUEST
    );

    let audit = app.send(get("/api/v1/audit").cookie(&cookie)).await;
    assert!(audit.raw.contains("notify_channel_created") && !audit.raw.contains("tk_123"));
}

#[tokio::test]
async fn a_webhook_test_is_signed_and_a_failure_is_a_fixed_code() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let hook = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ok"))
        .and(header_exists("x-predatarr-signature"))
        .and(header_exists("x-predatarr-timestamp"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&hook)
        .await;
    Mock::given(method("POST"))
        .and(path("/down"))
        .respond_with(ResponseTemplate::new(500).set_body_string("token=leaked-back"))
        .mount(&hook)
        .await;
    let make = |p: &str| {
        json!({ "name": p, "events": ["usenet_paused"], "allow_http": true,
                "config": { "kind": "webhook", "url": format!("{}/{p}", hook.uri()), "secret": "s3cret" } })
    };
    let ok = app.send(post("/api/v1/notifications", make("ok")).cookie(&cookie)).await;
    let id = ok.body["id"].as_i64().unwrap();
    let sent = app.send(post(&format!("/api/v1/notifications/{id}/test"), json!({})).cookie(&cookie)).await;
    assert_eq!(sent.body["ok"], true, "{}", sent.raw);
    let got = &hook.received_requests().await.unwrap()[0];
    let body: Value = serde_json::from_slice(&got.body).unwrap();
    assert_eq!((body["event"].as_str(), body["title"].as_str()), (Some("test"), Some("predatarr test")));
    let at = got.headers.get("x-predatarr-timestamp").unwrap().to_str().unwrap();
    let sig = got.headers.get("x-predatarr-signature").unwrap().to_str().unwrap();
    assert_eq!(sig, predatarr::notify::deliver::signature("s3cret", at.parse().unwrap(), &got.body));

    let down = app.send(post("/api/v1/notifications", make("down")).cookie(&cookie)).await;
    let id = down.body["id"].as_i64().unwrap();
    let failed = app.send(post(&format!("/api/v1/notifications/{id}/test"), json!({})).cookie(&cookie)).await;
    assert_eq!((failed.body["ok"].as_bool(), failed.body["code"].as_str()), (Some(false), Some("server_error")));
    let listed = app.send(get("/api/v1/notifications").cookie(&cookie)).await;
    assert!(!listed.raw.contains("leaked-back") && listed.raw.contains("server_error"));
}

#[tokio::test]
async fn bad_channels_are_refused_and_a_used_proxy_cannot_go() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for bad in [
        json!({ "name": "", "events": [], "config": { "kind": "ntfy", "url": "https://ntfy.sh/t" } }),
        json!({ "name": "a", "events": ["backup_failed", "backup_failed"], "config": { "kind": "ntfy", "url": "https://ntfy.sh/t" } }),
        json!({ "name": "a", "events": [], "config": { "kind": "ntfy", "url": "https://ntfy.sh/" } }),
        json!({ "name": "a", "events": [] }),
        json!({ "name": "a", "events": ["nope"], "config": { "kind": "ntfy", "url": "https://ntfy.sh/t" } }),
        json!({ "name": "a", "events": [], "config": { "kind": "email", "host": "smtp.example.org", "port": 465, "security": "tls",
                "from": "p@example.org", "to": ["x@example.org\r\nBcc: y@example.org"] } }),
        json!({ "name": "a", "events": [], "proxy_id": 99, "config": { "kind": "ntfy", "url": "https://ntfy.sh/t" } }),
    ] {
        let r = app.send(post("/api/v1/notifications", bad.clone()).cookie(&cookie)).await;
        assert!(
            r.status == StatusCode::BAD_REQUEST || r.status == StatusCode::UNPROCESSABLE_ENTITY,
            "{bad} -> {}",
            r.status
        );
    }
    let proxy = app
        .send(
            post("/api/v1/proxies", json!({ "name": "p", "scheme": "socks5h", "host": "127.0.0.1", "port": 1080 }))
                .cookie(&cookie),
        )
        .await;
    let pid = proxy.body["id"].as_i64().unwrap();
    let mail = json!({ "name": "Mail", "events": ["login_locked"], "proxy_id": pid,
        "config": { "kind": "email", "host": "smtp.example.org", "port": 587, "security": "starttls",
                    "username": "u", "password": "pw", "from": "p@example.org", "to": ["me@example.org"] } });
    let made = app.send(post("/api/v1/notifications", mail).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["summary"], "smtp.example.org:587, 1 recipient");
    assert!(!made.raw.contains("me@example.org"));
    let del = app.send(req(Method::DELETE, &format!("/api/v1/proxies/{pid}")).cookie(&cookie)).await;
    assert_eq!(del.status, StatusCode::CONFLICT, "a channel still goes through it");
    assert_eq!(app.send(get("/api/v1/notifications")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_stored_secret_sent_in_the_clear_does_not_follow_a_new_proxy() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let made = app
        .send(
            post(
                "/api/v1/notifications",
                json!({ "name": "Phone", "events": ["backup_failed"], "allow_http": true,
                        "config": { "kind": "ntfy", "url": "http://ntfy.lan/topic", "token": "tk_123" } }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    let id = made.body["id"].as_i64().unwrap();
    let proxy = app
        .send(
            post("/api/v1/proxies", json!({ "name": "p", "scheme": "socks5h", "host": "127.0.0.1", "port": 1080 }))
                .cookie(&cookie),
        )
        .await;
    let pid = proxy.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/notifications/{id}");
    // A proxy reads a plain-http request whole, the token included: it must be typed again.
    let edit = json!({ "name": "Phone", "events": ["backup_failed"], "allow_http": true, "proxy_id": pid });
    let r = app.send(put(&path, edit.clone()).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "config_required"), "{}", r.raw);
    let mut retyped = edit;
    retyped["config"] = json!({ "kind": "ntfy", "url": "http://ntfy.lan/topic", "token": "tk_123" });
    assert_eq!(app.send(put(&path, retyped).cookie(&cookie)).await.status, StatusCode::OK);
    // Under the same proxy an edit keeps the stored settings; going direct sends them to no one new.
    let same = json!({ "name": "Phone 2", "events": [], "allow_http": true, "proxy_id": pid });
    assert_eq!(app.send(put(&path, same).cookie(&cookie)).await.status, StatusCode::OK);
    let direct = json!({ "name": "Phone 2", "events": [], "allow_http": true, "proxy_id": null });
    assert_eq!(app.send(put(&path, direct).cookie(&cookie)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn saves_at_once_keep_the_channel_cap_and_the_names_apart() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let body = |name: &str| {
        json!({ "name": name, "events": ["backup_failed"], "allow_http": true,
                "config": { "kind": "ntfy", "url": "http://127.0.0.1:1/topic" } })
    };
    for i in 0..18 {
        let r = app.send(post("/api/v1/notifications", body(&format!("c{i}"))).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    }
    // Five at once, two of them with one name: two fit the cap of 20, the name is taken once.
    let names = ["x", "y", "z", "w", "x"];
    let all = futures_util::future::join_all(
        names.iter().map(|n| app.send(post("/api/v1/notifications", body(n)).cookie(&cookie))),
    )
    .await;
    let statuses: Vec<StatusCode> = all.iter().map(|x| x.status).collect();
    assert!(!statuses.contains(&StatusCode::INTERNAL_SERVER_ERROR), "{statuses:?}");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notify_channel").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(count, 20, "{statuses:?}");
}

/// A channel whose receiver answers with the statuses given, one after the other, then with 204.
async fn answering(statuses: &[u16]) -> (common::TestApp, MockServer, predatarr::notify::Sender) {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let hook = MockServer::start().await;
    for (n, status) in statuses.iter().enumerate() {
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(*status))
            .up_to_n_times(1)
            .with_priority(n as u8 + 1)
            .mount(&hook)
            .await;
    }
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(204)).with_priority(100).mount(&hook).await;
    let channel = json!({ "name": "hook", "events": ["instance_paused", "instance_back"], "allow_http": true,
                          "config": { "kind": "webhook", "url": format!("{}/h", hook.uri()) } });
    let made = app.send(post("/api/v1/notifications", channel).cookie(&cookie)).await;
    assert!(made.status.is_success(), "{}", made.raw);
    let deps = app.state.hunt.deps();
    let sender = predatarr::notify::Sender {
        db: app.state.db.clone(),
        key: app.state.key.clone(),
        http: deps.http.clone(),
        origin: None,
    };
    (app, hook, sender)
}

async fn events_sent(hook: &MockServer) -> Vec<String> {
    let told = |r: &wiremock::Request| serde_json::from_slice::<Value>(&r.body).unwrap()["event"].to_string();
    hook.received_requests().await.unwrap().iter().map(told).collect()
}

#[tokio::test]
async fn a_message_the_receiver_could_not_take_is_sent_again() {
    let (_app, hook, sender) = answering(&[503, 429]).await;
    let mut outbox = Outbox::default();
    outbox.send(&sender, &Event::new(Kind::InstancePaused), 1, 1000).await.unwrap();
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (1, 1));
    outbox.resend(&sender, 1059).await.unwrap();
    assert_eq!(events_sent(&hook).await.len(), 1, "not before its time");
    outbox.resend(&sender, 1060).await.unwrap();
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (2, 1), "busy: later again");
    outbox.resend(&sender, 1360).await.unwrap();
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (3, 0), "delivered, once");
}

#[tokio::test]
async fn only_a_failure_that_passes_is_tried_again_and_not_for_ever() {
    let (_app, hook, sender) = answering(&[403]).await;
    let mut outbox = Outbox::default();
    outbox.send(&sender, &Event::new(Kind::InstancePaused), 1, 1000).await.unwrap();
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (1, 0), "a refusal needs a person");

    let (_app, hook, sender) = answering(&[500; 9]).await;
    outbox.send(&sender, &Event::new(Kind::InstancePaused), 1, 1000).await.unwrap();
    for n in 1..9 {
        outbox.resend(&sender, 1000 + n * 10_000).await.unwrap();
    }
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (5, 0));
}

#[tokio::test]
async fn an_outage_that_is_over_is_not_told_late() {
    let (app, hook, sender) = answering(&[503, 503]).await;
    let mut outbox = Outbox::default();
    let (one, two) = (Event::new(Kind::InstancePaused).instance(1), Event::new(Kind::InstancePaused).instance(2));
    outbox.send(&sender, &one, 1, 1000).await.unwrap();
    outbox.send(&sender, &two, 1, 1000).await.unwrap();
    assert_eq!(outbox.waiting(), 2);
    outbox.send(&sender, &Event::new(Kind::InstanceBack).instance(1), 1, 1010).await.unwrap();
    assert_eq!(outbox.waiting(), 1, "the other instance is still away");
    assert_eq!(events_sent(&hook).await.last().unwrap(), "\"instance_back\"");

    // A channel switched off meanwhile gets nothing more.
    sqlx::query("UPDATE notify_channel SET enabled = 0").execute(&app.state.db).await.unwrap();
    outbox.resend(&sender, 2000).await.unwrap();
    assert_eq!((events_sent(&hook).await.len(), outbox.waiting()), (3, 0));
}
