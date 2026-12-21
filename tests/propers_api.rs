//! "Propers and Repacks" (the `file_revision` warning's fix): a person-approved write that sets
//! it to "Do not Prefer" and changes nothing else, and an undo.

use crate::common;

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Clone)]
struct Media(Arc<Mutex<(Value, Vec<Value>)>>);

impl Respond for Media {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        if req.method.as_str() == "PUT" {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            s.1.push(body.clone());
            s.0 = body;
        }
        ResponseTemplate::new(if req.method.as_str() == "PUT" { 202 } else { 200 }).set_body_json(&s.0)
    }
}

fn defaults() -> Value {
    json!({ "id": 1, "downloadPropersAndRepacks": "preferAndUpgrade", "importExtraFiles": true,
            "extraFileExtensions": "srt", "minimumFreeSpaceWhenImporting": 100 })
}

async fn setup(kind: &str) -> (TestApp, String, i64, Media, MockServer) {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = if kind == "radarr" { arr::radarr().await } else { arr::sonarr(false).await };
    let media = Media(Arc::new(Mutex::new((defaults(), vec![]))));
    Mock::given(path_regex(r"^/api/v3/config/mediamanagement(/\d+)?$"))
        .respond_with(media.clone())
        .with_priority(1)
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, kind, &server.uri()).await;
    let inst = predatarr::db::library::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    (app, cookie, id, media, server)
}

#[tokio::test]
async fn the_fix_sets_do_not_prefer_after_a_look_and_undo_puts_it_back() {
    for kind in ["sonarr", "radarr"] {
        let (app, cookie, id, media, _server) = setup(kind).await;
        let base = format!("/api/v1/instances/{id}/propers");
        let st = app.send(get(&base).cookie(&cookie)).await;
        assert_eq!(st.status, StatusCode::OK, "{}", st.raw);
        assert_eq!(st.body["current"], "preferAndUpgrade");
        assert_eq!(st.body["proposed"], "doNotPrefer");

        // Someone changed it meanwhile: refused, nothing written.
        let r = app.send(post(&format!("{base}/fix"), json!({ "expected": "doNotUpgrade" })).cookie(&cookie)).await;
        assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "changed"), "{kind}");
        let r = app.send(post(&format!("{base}/fix"), json!({ "expected": "bogus" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{kind}");
        assert!(media.0.lock().unwrap().1.is_empty());

        let r = app.send(post(&format!("{base}/fix"), json!({ "expected": "preferAndUpgrade" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        assert_eq!((r.body["current"].clone(), r.body["proposed"].clone()), (json!("doNotPrefer"), Value::Null));
        assert!(r.body["changed_at"].is_i64());
        let written = media.0.lock().unwrap().1.clone();
        let mut want = defaults();
        want["downloadPropersAndRepacks"] = json!("doNotPrefer");
        assert_eq!(written, vec![want], "the whole object, one field changed");
        assert!(app.audit_actions().await.iter().any(|a| a == "propers_fixed"));

        // Undo while someone changed it since: left alone.
        media.0.lock().unwrap().0["downloadPropersAndRepacks"] = json!("doNotUpgrade");
        let r = app.send(post(&format!("{base}/undo"), json!({})).cookie(&cookie)).await;
        assert_eq!((r.status, r.body["left"].clone()), (StatusCode::OK, json!(true)), "{}", r.raw);
        assert_eq!(media.0.lock().unwrap().1.len(), 1, "nothing written");

        // Fix again, then undo: back to what it was.
        let r = app.send(post(&format!("{base}/fix"), json!({ "expected": "doNotUpgrade" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        let r = app.send(post(&format!("{base}/undo"), json!({})).cookie(&cookie)).await;
        assert_eq!((r.status, r.body["left"].clone()), (StatusCode::OK, json!(false)), "{}", r.raw);
        assert_eq!(media.0.lock().unwrap().0["downloadPropersAndRepacks"], "doNotUpgrade");
        assert_eq!(r.body["changed_at"], Value::Null);
    }
}

#[tokio::test]
async fn nothing_to_fix_writes_nothing() {
    let (app, cookie, id, media, _server) = setup("sonarr").await;
    media.0.lock().unwrap().0["downloadPropersAndRepacks"] = json!("doNotPrefer");
    let base = format!("/api/v1/instances/{id}/propers");
    let st = app.send(get(&base).cookie(&cookie)).await;
    assert_eq!((st.body["current"].clone(), st.body["proposed"].clone()), (json!("doNotPrefer"), Value::Null));
    let r = app.send(post(&format!("{base}/fix"), json!({ "expected": "doNotPrefer" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(media.0.lock().unwrap().1.is_empty());
}
