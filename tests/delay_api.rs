//! Delay profiles (docs/specs/arr-delay-profiles.md): one delay profile, marked by predatarr's own
//! tag, for the assignment tags whose target wants another language, bypassed by the language
//! score; the user's default profile only with its own switch, and put back when that goes.

use crate::common;

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::*;
use predatarr::db::library::{self as lib, AssignmentRow};
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Default)]
struct State {
    tags: Vec<Value>,
    profiles: Vec<Value>,
    next: i64,
    writes: Vec<(String, String, Value)>,
    /// Refuse every write, as a *arr that went away between its read and the write would fail.
    refuse: bool,
}

#[derive(Clone, Default)]
struct Arr(Arc<Mutex<State>>);

impl Respond for Arr {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let p = req.url.path().to_owned();
        let m = req.method.as_str().to_owned();
        let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        let id: Option<i64> = p.rsplit('/').next().and_then(|i| i.parse().ok());
        if m != "GET" {
            s.writes.push((m.clone(), p.clone(), body.clone()));
        }
        if s.refuse && m != "GET" {
            return ResponseTemplate::new(500);
        }
        match (m.as_str(), p.as_str()) {
            ("GET", "/api/v3/tag") => ResponseTemplate::new(200).set_body_json(&s.tags),
            ("POST", "/api/v3/tag") => {
                s.next += 1;
                let t = json!({ "id": s.next, "label": body["label"] });
                s.tags.push(t.clone());
                ResponseTemplate::new(201).set_body_json(t)
            }
            ("GET", "/api/v3/delayprofile") => ResponseTemplate::new(200).set_body_json(&s.profiles),
            ("POST", "/api/v3/delayprofile") => {
                s.next += 1;
                let mut d = body;
                d["id"] = json!(s.next);
                d["order"] = json!(1);
                s.profiles.push(d.clone());
                ResponseTemplate::new(201).set_body_json(d)
            }
            ("PUT", _) => {
                s.profiles.retain(|d| d["id"] != json!(id));
                s.profiles.push(body.clone());
                s.profiles.sort_by_key(|d| d["id"].as_i64());
                ResponseTemplate::new(202).set_body_json(body)
            }
            ("DELETE", _) => {
                s.profiles.retain(|d| d["id"] != json!(id));
                ResponseTemplate::new(200)
            }
            _ => ResponseTemplate::new(404),
        }
    }
}

fn default_profile() -> Value {
    json!({ "id": 1, "enableUsenet": true, "enableTorrent": true, "preferredProtocol": "usenet", "usenetDelay": 0,
            "torrentDelay": 0, "bypassIfHighestQuality": true, "bypassIfAboveCustomFormatScore": false,
            "minimumCustomFormatScore": 0, "order": 2147483647, "tags": [] })
}

struct Setup {
    app: TestApp,
    cookie: String,
    instance: i64,
    arr: Arr,
    _server: MockServer,
}

async fn setup() -> Setup {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = arr::radarr().await;
    let arr = Arr::default();
    {
        let mut s = arr.0.lock().unwrap();
        s.tags = vec![json!({ "id": 3, "label": "german" })];
        s.profiles = vec![default_profile()];
        s.next = 20;
    }
    Mock::given(path_regex(r"^/api/v3/(tag|delayprofile)(/\d+)?$"))
        .respond_with(arr.clone())
        .with_priority(1)
        .mount(&server)
        .await;
    let instance = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    // Tag 3 selects the German target too; the fixture profiles score German DL 500.
    let target = lib::list_targets(&app.state.db).await.unwrap()[0].id;
    lib::set_assignments(
        &app.state.db,
        instance,
        &[
            AssignmentRow { arr_tag_id: Some(3), series_type: None, target_id: Some(target) },
            AssignmentRow { arr_tag_id: None, series_type: None, target_id: Some(target) },
        ],
    )
    .await
    .unwrap();
    Setup { app, cookie, instance, arr, _server: server }
}

impl Setup {
    async fn settings(&self, patch: Value) {
        let mut v = serde_json::to_value(predatarr::settings::InstanceSettings::default()).unwrap();
        for (k, x) in patch.as_object().unwrap() {
            v[k] = x.clone();
        }
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(v.to_string())
            .bind(self.instance)
            .execute(&self.app.state.db)
            .await
            .unwrap();
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/v1/instances/{}/delay{rest}", self.instance)
    }

    async fn plan(&self) -> Value {
        let r = self.app.send(get(&self.path("")).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body
    }

    async fn apply(&self) -> Resp {
        let hash = self.plan().await["plan_hash"].clone();
        self.app.send(post(&self.path("/apply"), json!({ "plan_hash": hash })).cookie(&self.cookie)).await
    }

    fn profile(&self, id: i64) -> Option<Value> {
        self.arr.0.lock().unwrap().profiles.iter().find(|d| d["id"] == id).cloned()
    }
}

#[tokio::test]
async fn the_language_tags_get_a_marked_delay_profile_bypassed_by_the_score() {
    let s = setup().await;
    s.settings(json!({ "delay_mode": "propose" })).await;
    let plan = s.plan().await;
    assert_eq!(plan["action"], "create", "{plan}");
    assert_eq!(plan["bypass_score"], 500, "the user's German DL format scores 500");
    assert_eq!(plan["tags"][0]["label"], "german");
    assert_eq!(plan["tags"][0]["covered"], true);
    assert_eq!(plan["default_uncovered"], true);
    assert!(s.arr.0.lock().unwrap().writes.is_empty(), "a preview writes nothing");

    let stale = s.app.send(post(&s.path("/apply"), json!({ "plan_hash": "x" })).cookie(&s.cookie)).await;
    assert_eq!((stale.status, stale.code()), (StatusCode::CONFLICT, "plan_changed"));

    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["in_sync"], true, "{}", r.raw);
    let marker = s.arr.0.lock().unwrap().tags.iter().find(|t| t["label"] == "predatarr-delay").unwrap()["id"].clone();
    let ours = s.arr.0.lock().unwrap().profiles.iter().find(|d| d["id"] != 1).unwrap().clone();
    assert_eq!(ours["tags"], json!([3, marker]));
    assert_eq!((ours["usenetDelay"].clone(), ours["torrentDelay"].clone()), (json!(360), json!(360)));
    assert_eq!(ours["bypassIfHighestQuality"], false);
    assert_eq!(
        (ours["bypassIfAboveCustomFormatScore"].clone(), ours["minimumCustomFormatScore"].clone()),
        (json!(true), json!(500))
    );
    assert_eq!(s.profile(1).unwrap(), default_profile(), "the default profile is the user's");

    // The default profile only with its switch, and back when it goes.
    s.settings(json!({ "delay_mode": "propose", "delay_default_profile": true, "delay_minutes": 120 })).await;
    assert_eq!(s.apply().await.status, StatusCode::OK);
    let d = s.profile(1).unwrap();
    assert_eq!((d["usenetDelay"].clone(), d["minimumCustomFormatScore"].clone()), (json!(120), json!(500)));
    assert_eq!((d["preferredProtocol"].clone(), d["order"].clone()), (json!("usenet"), json!(2147483647)));
    s.settings(json!({ "delay_mode": "propose", "delay_minutes": 120 })).await;
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(s.profile(1).unwrap(), default_profile());

    // Off keeps what was written, and the plan still says Remove has work to do.
    s.settings(json!({ "delay_mode": "off" })).await;
    assert_eq!(s.plan().await["managed"], true);

    // Remove: predatarr's profile goes, nothing else.
    let r = s.app.send(post(&s.path("/remove"), json!({})).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let left: Vec<Value> = s.arr.0.lock().unwrap().profiles.clone();
    assert_eq!(left, [default_profile()]);
    assert_eq!(s.plan().await["managed"], false);
    let audit = s.app.audit_actions().await;
    for a in ["delay_profile_created", "delay_default_changed", "delay_profile_deleted"] {
        assert!(audit.iter().any(|x| x == a), "{a} in {audit:?}");
    }
}

#[tokio::test]
async fn a_failed_write_stays_visible_until_one_works() {
    let s = setup().await;
    s.settings(json!({ "delay_mode": "auto" })).await;
    let plan = s.plan().await;
    assert_eq!(plan["last_error"], Value::Null);
    assert_eq!(plan["last_applied_at"], Value::Null);

    s.arr.0.lock().unwrap().refuse = true;
    let r = s.apply().await;
    assert_ne!(r.status, StatusCode::OK, "{}", r.raw);
    let failed = s.plan().await;
    assert!(failed["last_error"].is_string(), "{failed}");
    assert_eq!(failed["last_applied_at"], Value::Null);

    s.arr.0.lock().unwrap().refuse = false;
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["last_error"], Value::Null);
    assert!(r.body["last_applied_at"].is_i64(), "{}", r.body);
    let applied = r.body["last_applied_at"].clone();

    // A write with nothing to do clears an error too, and leaves the time of the last real one.
    sqlx::query("UPDATE arr_delay SET last_error = 'x', last_applied_at = 5").execute(&s.app.state.db).await.unwrap();
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["last_error"], Value::Null);
    assert_eq!(r.body["last_applied_at"], 5, "was {applied}");
}

#[tokio::test]
async fn off_writes_nothing_and_a_users_tag_is_left_to_its_profile() {
    let s = setup().await;
    {
        let mut st = s.arr.0.lock().unwrap();
        let mut user = default_profile();
        user["id"] = json!(2);
        user["tags"] = json!([3]);
        st.profiles.push(user);
    }
    let plan = s.plan().await;
    assert_eq!(plan["mode"], "off");
    assert_eq!(plan["tags"][0]["covered"], false);
    assert_eq!(plan["tags"][0]["why_not"], "another delay profile lists this tag");
    assert_eq!(plan["action"], "none");
    let r = s.app.send(post(&s.path("/apply"), json!({ "plan_hash": plan["plan_hash"] })).cookie(&s.cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "delay_off"));
    assert!(s.arr.0.lock().unwrap().writes.is_empty());
}
