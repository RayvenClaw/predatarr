//! Language custom formats (docs/specs/arr-language-formats.md): predatarr makes one format per
//! wanted language, scores it in the profiles whose items want it, raises what would stop it from
//! working, writes only what the plan showed, and takes it all back on Remove.

use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The *arr's quality profiles and custom formats, writable.
#[derive(Default)]
struct State {
    profiles: Vec<Value>,
    formats: Vec<Value>,
    next_id: i64,
    writes: Vec<(String, String, Value)>,
}

#[derive(Clone, Default)]
struct Arr(Arc<Mutex<State>>);

impl Respond for Arr {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let p = req.url.path().to_owned();
        let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        let id: Option<i64> = p.rsplit('/').next().and_then(|i| i.parse().ok());
        let m = req.method.as_str().to_owned();
        if m != "GET" {
            s.writes.push((m.clone(), p.clone(), body.clone()));
        }
        match (m.as_str(), p.as_str()) {
            ("GET", "/api/v3/qualityprofile") => ResponseTemplate::new(200).set_body_json(&s.profiles),
            ("GET", "/api/v3/customformat") => ResponseTemplate::new(200).set_body_json(&s.formats),
            ("POST", "/api/v3/customformat") => {
                s.next_id += 1;
                let mut f = body;
                f["id"] = json!(s.next_id);
                // The *arr puts a new format into every profile, at 0.
                for prof in &mut s.profiles {
                    prof["formatItems"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({ "format": f["id"], "name": f["name"], "score": 0 }));
                }
                s.formats.push(f.clone());
                ResponseTemplate::new(201).set_body_json(f)
            }
            ("DELETE", _) if p.starts_with("/api/v3/customformat/") => {
                s.formats.retain(|f| f["id"] != json!(id));
                for prof in &mut s.profiles {
                    prof["formatItems"].as_array_mut().unwrap().retain(|i| i["format"] != json!(id));
                }
                ResponseTemplate::new(200)
            }
            ("PUT", _) if p.starts_with("/api/v3/qualityprofile/") => {
                s.profiles.retain(|x| x["id"] != json!(id));
                s.profiles.push(body.clone());
                s.profiles.sort_by_key(|x| x["id"].as_i64());
                ResponseTemplate::new(202).set_body_json(body)
            }
            _ => ResponseTemplate::new(404),
        }
    }
}

impl Arr {
    fn profile(&self, id: i64) -> Value {
        self.0.lock().unwrap().profiles.iter().find(|p| p["id"] == id).unwrap().clone()
    }
    fn writes(&self) -> Vec<(String, String, Value)> {
        self.0.lock().unwrap().writes.clone()
    }
}

struct Setup {
    app: TestApp,
    cookie: String,
    instance: i64,
    arr: Arr,
    _server: MockServer,
}

/// Radarr's fixture library on a profile set up the way Radarr ships one: language Original,
/// "Upgrade Until Custom Format Score" 0, and the user's German format unscored.
async fn setup() -> Setup {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = arr::radarr().await;
    let arr = Arr::default();
    {
        let mut s = arr.0.lock().unwrap();
        s.profiles = arr::fixture("radarr", "qualityprofile").as_array().unwrap().clone();
        s.profiles[0]["language"] = json!({ "id": -2, "name": "Original" });
        s.profiles[0]["cutoffFormatScore"] = json!(0);
        s.profiles[0]["formatItems"][0]["score"] = json!(0);
        s.formats = arr::fixture("radarr", "customformat").as_array().unwrap().clone();
        s.next_id = 10;
    }
    Mock::given(path_regex(r"^/api/v3/(qualityprofile|customformat)(/\d+)?$"))
        .respond_with(arr.clone())
        .with_priority(1)
        .mount(&server)
        .await;
    let instance = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = predatarr::db::library::get_instance(&app.state.db, instance).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    Setup { app, cookie, instance, arr, _server: server }
}

impl Setup {
    async fn mode(&self, mode: &str) {
        let settings = predatarr::settings::InstanceSettings {
            formats_mode: serde_json::from_value(json!(mode)).unwrap(),
            ..Default::default()
        };
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&settings).unwrap())
            .bind(self.instance)
            .execute(&self.app.state.db)
            .await
            .unwrap();
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/v1/instances/{}/formats{rest}", self.instance)
    }

    async fn plan(&self) -> Value {
        let r = self.app.send(get(&self.path("")).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body
    }

    async fn apply(&self, hash: &str) -> Resp {
        self.app.send(post(&self.path("/apply"), json!({ "plan_hash": hash })).cookie(&self.cookie)).await
    }

    async fn blocked(&self, title: &str) -> Option<String> {
        arr::findings(&self.app.state, self.instance).await.remove(title).unwrap().blocked
    }
}

/// A full sync holds the instance's lock for minutes. Reading the plan only reads, so it answers
/// through it; a write still waits.
#[tokio::test]
async fn a_preview_does_not_wait_for_a_running_sync() {
    let s = setup().await;
    s.mode("propose").await;
    let lock = s.app.state.hunt.lock_for(s.instance);
    let _sync = lock.lock().await;
    let plan = tokio::time::timeout(Duration::from_secs(30), s.plan()).await.expect("the preview waited");
    let hash = plan["plan_hash"].as_str().unwrap().to_owned();
    let apply = tokio::time::timeout(Duration::from_millis(300), s.apply(&hash)).await;
    assert!(apply.is_err(), "a write went past the lock");
}

#[tokio::test]
async fn propose_shows_the_plan_and_apply_writes_exactly_it() {
    let s = setup().await;
    // An English film with French audio, whose target wants German (or English with German
    // subtitles): no format scores German, and the cutoff score is 0.
    assert_eq!(s.blocked("French").await.as_deref(), Some("profile_ignores_language"));

    s.mode("propose").await;
    let plan = s.plan().await;
    assert_eq!(plan["in_sync"], false);
    assert_eq!(plan["formats"], json!([{ "action": "create", "name": "German Audio (predatarr)" }]));
    let row = plan["rows"].as_array().unwrap().iter().find(|r| r["profile_id"] == 1).unwrap().clone();
    assert_eq!((row["language"].clone(), row["score_after"].clone()), (json!("deu"), json!(1000)));
    assert_eq!((row["cutoff_before"].clone(), row["cutoff_after"].clone()), (json!(0), json!(1000)));
    assert_eq!((row["language_before"].clone(), row["language_after"].clone()), (json!("Original"), json!("Any")));
    assert_eq!(row["fixable_after"], true);
    // The Frozen profile scores German through the user's own format: predatarr adds nothing there.
    let frozen = plan["rows"].as_array().unwrap().iter().find(|r| r["profile_id"] == 2).unwrap().clone();
    assert_eq!(frozen["scored_by"], "German DL");
    assert_eq!(frozen["score_after"], 0);
    assert!(s.arr.writes().is_empty(), "a preview writes nothing");

    // A stale plan is refused.
    let r = s.apply("0123").await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "plan_changed"), "{}", r.raw);
    assert!(s.arr.writes().is_empty());

    let before = s.arr.profile(1);
    let r = s.apply(plan["plan_hash"].as_str().unwrap()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["in_sync"], true, "{}", r.raw);
    let writes = s.arr.writes();
    assert_eq!(writes[0].0, "POST");
    assert_eq!(writes[0].2["name"], "German Audio (predatarr)");
    assert_eq!(writes[0].2["specifications"][0]["fields"][0]["value"], 4);
    assert_eq!((writes[1].0.as_str(), writes[1].1.as_str()), ("PUT", "/api/v3/qualityprofile/1"));
    assert_eq!(writes.len(), 2, "one format, one profile: {writes:?}");
    // The profile came back whole, changed only where predatarr may write.
    let after = s.arr.profile(1);
    for k in before.as_object().unwrap().keys() {
        if !["formatItems", "cutoffFormatScore", "language"].contains(&k.as_str()) {
            assert_eq!(before[k], after[k], "{k}");
        }
    }
    let ours = after["formatItems"].as_array().unwrap().iter().find(|i| i["format"] == 11).unwrap().clone();
    assert_eq!(ours["score"], 1000);
    assert_eq!(after["formatItems"][0]["score"], 0, "the user's format keeps its score");
    assert_eq!(after["cutoffFormatScore"], 1000);
    assert_eq!(after["language"]["id"], -1);
    // The finding is no longer blocked: the *arr will now grab and import a German release.
    assert_eq!(s.blocked("French").await, None);
    let audit = s.app.audit_actions().await;
    assert!(
        audit.iter().any(|a| a == "formats_format_created") && audit.iter().any(|a| a == "formats_profile_changed")
    );

    // Remove: the format goes, the cutoff and the language come back.
    let r = s.app.send(post(&s.path("/remove"), json!({})).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let back = s.arr.profile(1);
    assert_eq!(back["cutoffFormatScore"], 0);
    assert_eq!(back["language"]["id"], -2);
    assert!(back["formatItems"].as_array().unwrap().iter().all(|i| i["format"] != 11));
    assert!(s.arr.0.lock().unwrap().formats.iter().all(|f| f["name"] != "German Audio (predatarr)"));
    assert_eq!(s.plan().await["managed"], false);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM arr_change").fetch_one(&s.app.state.db).await.unwrap();
    assert_eq!(left, 0);
    assert_eq!(s.blocked("French").await.as_deref(), Some("profile_ignores_language"));
    assert!(s.app.audit_actions().await.iter().any(|a| a == "formats_format_deleted"));
}

#[tokio::test]
async fn off_writes_nothing_and_auto_applies_after_a_sync() {
    let s = setup().await;
    let plan = s.plan().await;
    assert_eq!(plan["mode"], "off");
    assert_eq!(plan["in_sync"], false, "off still shows what switching on would do");
    let r = s.apply(plan["plan_hash"].as_str().unwrap()).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "formats_off"));
    assert!(s.arr.writes().is_empty());

    s.mode("auto").await;
    let inst = predatarr::db::library::get_instance(&s.app.state.db, s.instance).await.unwrap().unwrap();
    s.app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(s.arr.profile(1)["cutoffFormatScore"], 1000);
    assert_eq!(s.plan().await["in_sync"], true);
    assert_eq!(s.blocked("French").await, None);
    // Someone lowers the cutoff again: the next sync repairs it.
    s.arr.0.lock().unwrap().profiles[0]["cutoffFormatScore"] = json!(10);
    s.app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(s.arr.profile(1)["cutoffFormatScore"], 1000);
    // A restore keeps the local mode.
    let export = s.app.send(get("/api/v1/backup/config").cookie(&s.cookie)).await;
    let mut backup = export.body.clone();
    backup["instances"][0]["settings"]["formats_mode"] = json!("off");
    let r = s.app.send(req(Method::POST, "/api/v1/backup/config").body(backup.to_string()).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    for _ in 0..100 {
        let settings: String = sqlx::query_scalar("SELECT settings_json FROM instance WHERE id = ?")
            .bind(s.instance)
            .fetch_one(&s.app.state.db)
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&settings).unwrap();
        assert_eq!(v["formats_mode"], "auto");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}
