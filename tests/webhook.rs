//! The *arr's webhook (docs/specs/arr-webhook.md): predatarr keeps one `Webhook (predatarr)`
//! connection per instance, touches no other, and a call with the instance's secret wakes the
//! worker, while everything else is refused alike.

use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const ADDRESS: &str = "http://predatarr:9797";

/// The *arr's notifications, as a list behind `/api/v3/notification`.
#[derive(Default)]
struct State {
    entries: Vec<Value>,
    next_id: i64,
    writes: Vec<(String, String, Value)>,
    reject: Option<String>,
}

#[derive(Clone, Default)]
struct Notifications(Arc<Mutex<State>>);

fn schema() -> Value {
    // Radarr 6.4.4's Webhook resource as the probe recorded it (arr-settings-probe).
    let mut r = json!({
        "name": "", "implementation": "Webhook", "implementationName": "Webhook", "configContract": "WebhookSettings",
        "includeHealthWarnings": false, "tags": [],
        "fields": [
            {"name": "url", "type": "url"}, {"name": "method", "value": 1, "type": "select"},
            {"name": "username", "type": "textbox", "privacy": "userName"},
            {"name": "password", "type": "password", "privacy": "password"},
            {"name": "headers", "value": [], "type": "keyValueList"}
        ]
    });
    for f in [
        "onGrab",
        "onDownload",
        "onUpgrade",
        "onRename",
        "onMovieAdded",
        "onMovieDelete",
        "onMovieFileDelete",
        "onMovieFileDeleteForUpgrade",
        "onHealthIssue",
        "onHealthRestored",
        "onApplicationUpdate",
        "onManualInteractionRequired",
    ] {
        r[f] = json!(false);
        r[format!("supportsO{}", &f[1..])] = json!(true);
    }
    r
}

fn field<'a>(e: &'a Value, name: &str) -> &'a Value {
    e["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).map(|f| &f["value"]).unwrap_or(&Value::Null)
}

/// What the *arr gives back: the password masked.
fn masked(e: &Value) -> Value {
    let mut e = e.clone();
    for f in e["fields"].as_array_mut().unwrap() {
        if f["name"] == "password" {
            f["value"] = json!("********");
        }
    }
    e
}

impl Respond for Notifications {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let p = req.url.path().to_owned();
        let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        match (req.method.as_str(), p.as_str()) {
            ("GET", "/api/v3/notification/schema") => ResponseTemplate::new(200).set_body_json(json!([schema()])),
            ("GET", "/api/v3/notification") => {
                ResponseTemplate::new(200).set_body_json(Value::Array(s.entries.iter().map(masked).collect()))
            }
            (m, _) => {
                s.writes.push((m.to_owned(), p.clone(), body.clone()));
                if m != "DELETE"
                    && let Some(msg) = &s.reject
                {
                    return ResponseTemplate::new(400).set_body_json(json!([{ "errorMessage": msg }]));
                }
                let id: Option<i64> = p.rsplit('/').next().and_then(|i| i.parse().ok());
                match m {
                    "POST" => {
                        s.next_id += 1;
                        let mut e = body;
                        e["id"] = json!(s.next_id);
                        s.entries.push(e.clone());
                        ResponseTemplate::new(201).set_body_json(masked(&e))
                    }
                    "PUT" => {
                        let mut e = body;
                        // The *arr keeps the stored password when it gets the mask back.
                        let old = s.entries.iter().find(|x| x["id"] == json!(id)).cloned().unwrap();
                        if field(&e, "password") == "********" {
                            for f in e["fields"].as_array_mut().unwrap() {
                                if f["name"] == "password" {
                                    f["value"] = field(&old, "password").clone();
                                }
                            }
                        }
                        s.entries.retain(|x| x["id"] != json!(id));
                        s.entries.push(e.clone());
                        ResponseTemplate::new(202).set_body_json(masked(&e))
                    }
                    _ => {
                        s.entries.retain(|x| x["id"] != json!(id));
                        ResponseTemplate::new(200)
                    }
                }
            }
        }
    }
}

impl Notifications {
    async fn mount(&self, server: &MockServer) {
        Mock::given(path_regex(r"^/api/v3/notification(/.*)?$"))
            .respond_with(self.clone())
            .with_priority(1)
            .mount(server)
            .await;
    }
    fn entries(&self) -> Vec<Value> {
        self.0.lock().unwrap().entries.clone()
    }
    fn writes(&self) -> Vec<(String, String, Value)> {
        self.0.lock().unwrap().writes.clone()
    }
    fn add_foreign(&self, name: &str, url: &str) {
        let mut s = self.0.lock().unwrap();
        s.next_id += 1;
        let mut e = schema();
        e["id"] = json!(s.next_id);
        e["name"] = json!(name);
        e["fields"][0]["value"] = json!(url);
        e["fields"][2]["value"] = json!("someone");
        s.entries.push(e);
    }
    fn ours(&self) -> Option<Value> {
        self.entries().into_iter().find(|e| e["name"] == "Webhook (predatarr)")
    }
}

struct Setup {
    app: TestApp,
    cookie: String,
    instance: i64,
    arr: Notifications,
    server: MockServer,
}

async fn setup() -> Setup {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = arr::radarr().await;
    let arr = Notifications::default();
    arr.mount(&server).await;
    let instance = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    Setup { app, cookie, instance, arr, server }
}

impl Setup {
    fn path(&self) -> String {
        format!("/api/v1/instances/{}/webhook", self.instance)
    }

    async fn put(&self, body: Value) -> Resp {
        self.app.send(req(Method::PUT, &self.path()).body(body.to_string()).cookie(&self.cookie)).await
    }

    async fn state(&self) -> Value {
        let r = self.app.send(get(&self.path()).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body
    }

    async fn sync(&self) -> Resp {
        self.app.send(post(&format!("{}/sync", self.path()), json!({})).cookie(&self.cookie)).await
    }

    /// Switch on and wait for the background sync to write the entry.
    async fn switch_on(&self) -> Value {
        let r = self.put(json!({ "level": "on", "address": ADDRESS })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        for _ in 0..1000 {
            let st = self.state().await;
            if st["entry"]["state"] != "pending" {
                return st;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("the webhook sync did not finish");
    }

    fn secret(&self) -> String {
        field(&self.arr.ours().unwrap(), "password").as_str().unwrap().to_owned()
    }

    async fn call(&self, instance: i64, auth: Option<&str>, body: &str) -> Resp {
        let mut r = req(Method::POST, &format!("/hooks/{instance}")).without("origin").body(body.to_owned());
        if let Some(a) = auth {
            r = r.header("authorization", a);
        }
        self.app.send(r).await
    }
}

fn basic(secret: &str) -> String {
    // reqwest's encoder, not predatarr's, so the test checks against an independent one.
    let r = reqwest::Client::new().get("http://x/").basic_auth("predatarr", Some(secret)).build().unwrap();
    r.headers()["authorization"].to_str().unwrap().to_owned()
}

#[tokio::test]
async fn switching_on_creates_the_entry_and_off_removes_only_it() {
    let s = setup().await;
    s.arr.add_foreign("Notifiarr", "https://notifiarr.com/api/v1/notification/radarr");
    // Without an address there is nothing to point the *arr at.
    let r = s.put(json!({ "level": "on" })).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "address_required"));
    let r = s.put(json!({ "level": "on", "address": "http://u:p@predatarr" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let st = s.switch_on().await;
    assert_eq!(st["entry"]["state"], "synced", "{st}");
    assert_eq!(st["hook_url"], format!("{ADDRESS}/hooks/{}", s.instance));
    assert_eq!(st["secret_set"], true);
    assert!(!st.to_string().contains(&s.secret()), "the secret never leaves predatarr");
    let ours = s.arr.ours().unwrap();
    assert_eq!(field(&ours, "url"), &json!(format!("{ADDRESS}/hooks/{}", s.instance)));
    assert_eq!(field(&ours, "username"), "predatarr");
    assert_eq!(field(&ours, "method"), 1);
    assert_eq!(s.secret().len(), 64);
    for on in [
        "onGrab",
        "onDownload",
        "onUpgrade",
        "onRename",
        "onMovieAdded",
        "onMovieDelete",
        "onMovieFileDelete",
        "onHealthIssue",
        "onManualInteractionRequired",
    ] {
        assert_eq!(ours[on], true, "{on}");
    }
    assert_eq!(ours["onMovieFileDeleteForUpgrade"], false);
    assert_eq!(ours["includeHealthWarnings"], true);
    // The address is index sync's too.
    let ix = s.app.send(get(&format!("/api/v1/instances/{}/indexer-sync", s.instance)).cookie(&s.cookie)).await;
    assert_eq!(ix.body["proxy_url"], ADDRESS);
    assert_eq!(ix.body["level"], "off", "index sync stays off");

    // In sync: a second sync writes nothing.
    let before = s.arr.writes().len();
    let r = s.sync().await;
    assert_eq!((r.body["ok"].clone(), r.body["action"].clone()), (json!(true), json!("none")), "{}", r.raw);
    assert_eq!(s.arr.writes().len(), before);

    // Drift is repaired, with the stored password kept.
    let secret = s.secret();
    {
        let mut st = s.arr.0.lock().unwrap();
        let e = st.entries.iter_mut().find(|e| e["name"] == "Webhook (predatarr)").unwrap();
        e["onGrab"] = json!(false);
    }
    let r = s.sync().await;
    assert_eq!(r.body["action"], "update", "{}", r.raw);
    assert_eq!(s.arr.ours().unwrap()["onGrab"], true);
    assert_eq!(s.secret(), secret);

    // A preview names the unmanaged connection.
    let p = s.app.send(get(&format!("{}/preview", s.path())).cookie(&s.cookie)).await;
    assert_eq!(p.body["action"], "none", "{}", p.raw);
    assert_eq!(p.body["unmanaged"], json!(["Notifiarr"]));

    // Off deletes ours, nothing else.
    let r = s.put(json!({ "level": "off" })).await;
    assert_eq!(r.status, StatusCode::OK);
    for _ in 0..1000 {
        if s.arr.ours().is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(s.arr.ours().is_none());
    assert_eq!(s.arr.entries().len(), 1, "Notifiarr stays");
    let deletes: Vec<_> = s.arr.writes().into_iter().filter(|w| w.0 == "DELETE").collect();
    assert_eq!(deletes.len(), 1);
    let audit = s.app.audit_actions().await;
    for a in ["webhook_configured", "webhook_created", "webhook_updated", "webhook_deleted"] {
        assert!(audit.iter().any(|x| x == a), "{a} in {audit:?}");
    }
}

#[tokio::test]
async fn the_arrs_refusal_is_shown_and_a_name_clash_blocks() {
    let s = setup().await;
    s.arr.0.lock().unwrap().reject =
        Some("Unable to send test message: [401:Unauthorized] at [http://predatarr:9797/hooks/1]".into());
    let st = s.switch_on().await;
    assert_eq!(st["entry"]["state"], "error");
    assert!(st["entry"]["last_error"].as_str().unwrap().contains("Unable to send test message"), "{st}");
    let r = s.sync().await;
    assert_eq!(r.body["ok"], false, "{}", r.raw);
    s.arr.0.lock().unwrap().reject = None;
    // An entry with predatarr's name it did not make.
    {
        let mut e = schema();
        e["id"] = json!(50);
        e["name"] = json!("Webhook (predatarr)");
        e["fields"][0]["value"] = json!("http://elsewhere/x");
        s.arr.0.lock().unwrap().entries.push(e);
    }
    let r = s.sync().await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "name_taken"), "{}", r.raw);
    assert!(s.arr.writes().iter().all(|w| !w.1.ends_with("/50")), "the stranger is never written");
}

#[tokio::test]
async fn calls_are_denied_alike_unless_they_carry_the_secret() {
    let s = setup().await;
    s.switch_on().await;
    let good = basic(&s.secret());
    let test = r#"{"eventType":"Test","movie":{"id":1}}"#;
    let ok = s.call(s.instance, Some(&good), test).await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.raw);

    let denied = [
        s.call(s.instance, None, test).await,
        s.call(s.instance, Some(&basic("wrong")), test).await,
        s.call(s.instance, Some(&good.replace("Basic", "Bearer")), test).await,
        s.call(s.instance + 1, Some(&good), test).await,
        s.call(999, Some(&good), test).await,
    ];
    for d in &denied {
        assert_eq!(
            (d.status, d.raw.replace(|c: char| c.is_ascii_hexdigit(), "")),
            (StatusCode::UNAUTHORIZED, denied[0].raw.replace(|c: char| c.is_ascii_hexdigit(), ""))
        );
        assert_eq!(d.code(), "unauthorized");
    }
    // A session or an API key opens nothing here.
    let r = s.app.send(req(Method::POST, &format!("/hooks/{}", s.instance)).cookie(&s.cookie).body(test.into())).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Not JSON: still accepted, counted as ignored.
    let r = s.call(s.instance, Some(&good), "not json").await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    // Over the cap.
    let big = format!(r#"{{"eventType":"Test","x":"{}"}}"#, "a".repeat(1024 * 1024));
    assert_eq!(s.call(s.instance, Some(&good), &big).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let st = s.state().await;
    assert_eq!(st["events_received"], 2, "{st}");
    assert_eq!(st["events_ignored"], 1);
    assert!(st["last_test_at"].is_i64());
    // Off: even the right secret is refused.
    s.put(json!({ "level": "off" })).await;
    assert_eq!(s.call(s.instance, Some(&good), test).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn repeated_failures_are_throttled() {
    let s = setup().await;
    s.switch_on().await;
    for _ in 0..5 {
        assert_eq!(s.call(s.instance, Some(&basic("nope")), "{}").await.status, StatusCode::UNAUTHORIZED);
    }
    let r = s.call(s.instance, Some(&basic("nope")), "{}").await;
    assert_eq!((r.status, r.code()), (StatusCode::TOO_MANY_REQUESTS, "too_many_attempts"));
}

#[tokio::test]
async fn rotation_pushes_a_new_secret_before_the_old_one_stops() {
    let s = setup().await;
    s.switch_on().await;
    let old = s.secret();
    let r = s.app.send(post(&format!("{}/rotate", s.path()), json!({})).cookie(&s.cookie)).await;
    assert_eq!((r.status, r.body["action"].clone()), (StatusCode::OK, json!("update")), "{}", r.raw);
    let new = s.secret();
    assert_ne!(old, new);
    let test = r#"{"eventType":"Test"}"#;
    assert_eq!(s.call(s.instance, Some(&basic(&old)), test).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.call(s.instance, Some(&basic(&new)), test).await.status, StatusCode::NO_CONTENT);
    assert!(s.app.audit_actions().await.iter().any(|a| a == "webhook_rotated"));
    // A failed push changes nothing.
    s.arr.0.lock().unwrap().reject = Some("nope".into());
    let r = s.app.send(post(&format!("{}/rotate", s.path()), json!({})).cookie(&s.cookie)).await;
    assert_eq!(r.body["ok"], false, "{}", r.raw);
    assert_eq!(s.call(s.instance, Some(&basic(&new)), test).await.status, StatusCode::NO_CONTENT);
}

/// Requests the mock *arr got for `p`.
async fn hits(server: &MockServer, p: &str) -> usize {
    server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == p).count()
}

#[tokio::test]
async fn a_call_wakes_the_worker_to_read_what_it_names() {
    let s = setup().await;
    s.switch_on().await;
    // A movie the *arr just added.
    let mut movie = arr::fixture("radarr", "movie")[0].clone();
    movie["id"] = json!(77);
    movie["title"] = json!("Brand New");
    movie["tmdbId"] = json!(424242);
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/77"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .mount(&s.server)
        .await;
    s.app.state.hunt.start(s.instance);
    // Let the first full sync run, then call.
    for _ in 0..600 {
        if hits(&s.server, "/api/v3/movie").await > 0 && !s.app.state.hunt.run_state(s.instance).syncing {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let history = hits(&s.server, "/api/v3/history/since").await;
    let auth = basic(&s.secret());
    let r = s.call(s.instance, Some(&auth), r#"{"eventType":"MovieAdded","movie":{"id":77}}"#).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let mut found = false;
    for _ in 0..600 {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item WHERE instance_id = ? AND title = 'Brand New'")
            .bind(s.instance)
            .fetch_one(&s.app.state.db)
            .await
            .unwrap();
        if n == 1 {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(found, "the added movie is read at once, not at the next full sync");
    // An import makes the worker read the history now.
    let r = s.call(s.instance, Some(&auth), r#"{"eventType":"Download","movie":{"id":1},"isUpgrade":false}"#).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let mut tracked = false;
    for _ in 0..600 {
        if hits(&s.server, "/api/v3/history/since").await > history {
            tracked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(tracked, "the history is read without waiting for the cycle");
}

#[tokio::test]
async fn the_ai_api_shows_a_failing_webhook_without_its_secret() {
    let s = setup().await;
    s.arr.0.lock().unwrap().reject = Some("Unable to send test message".into());
    s.switch_on().await;
    let r = s.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&s.cookie)).await;
    let key = r.body["key"].as_str().unwrap().to_owned();
    let ai = |p: &str| get(p).header("authorization", &format!("Bearer {key}"));
    let overview = s.app.send(ai("/api/v1/ai/overview")).await;
    let problems = overview.body["problems"].to_string();
    assert!(problems.contains("The webhook sync failed: Unable to send test message"), "{problems}");
    let hook = s.app.send(ai(&format!("/api/v1/ai/instances/{}/webhook", s.instance))).await;
    assert_eq!(hook.status, StatusCode::OK, "{}", hook.raw);
    assert_eq!(hook.body["level"], "on");
}
