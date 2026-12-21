//! Radarr's extra-file import (docs/specs/arr-extra-files.md): a person-approved fix that changes
//! "Import Extra Files" and the extension list and nothing else, and an undo.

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

/// Radarr's defaults (probe): off, "srt"; plus a field the fix must not touch.
fn defaults() -> Value {
    json!({ "id": 1, "importExtraFiles": false, "extraFileExtensions": "nfo", "minimumFreeSpaceWhenImporting": 100,
            "recycleBin": "/recycle" })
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
async fn the_fix_changes_two_fields_after_a_look_and_undo_puts_them_back() {
    let (app, cookie, id, media, _server) = setup("radarr").await;
    let base = format!("/api/v1/instances/{id}/extra-files");
    // The preflight warns: the target accepts external German subtitles, Radarr does not list them.
    let pre = app.send(get(&format!("/api/v1/instances/{id}/preflight")).cookie(&cookie)).await;
    assert_eq!(pre.body["warnings"], json!(["extras_not_imported"]), "{}", pre.raw);

    let st = app.send(get(&base).cookie(&cookie)).await;
    assert_eq!(st.status, StatusCode::OK, "{}", st.raw);
    assert_eq!((st.body["applies"].clone(), st.body["ok"].clone()), (json!(true), json!(false)));
    assert_eq!(st.body["proposed"], json!({ "import_extra_files": true, "extra_file_extensions": "nfo,srt" }));

    // Someone changed it meanwhile: refused, nothing written.
    let stale = json!({ "expected": { "import_extra_files": true, "extra_file_extensions": "nfo" } });
    let r = app.send(post(&format!("{base}/fix"), stale).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "changed"));
    assert!(media.0.lock().unwrap().1.is_empty());

    let r = app.send(post(&format!("{base}/fix"), json!({ "expected": st.body["current"] })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["ok"], true);
    let written = media.0.lock().unwrap().1.clone();
    assert_eq!(written.len(), 1);
    let mut want = defaults();
    want["importExtraFiles"] = json!(true);
    want["extraFileExtensions"] = json!("nfo,srt");
    assert_eq!(written[0], want, "the whole object, two fields changed");
    let pre = app.send(get(&format!("/api/v1/instances/{id}/preflight")).cookie(&cookie)).await;
    assert_eq!(pre.body["warnings"], json!([]), "the warning is gone at once");
    assert!(app.audit_actions().await.iter().any(|a| a == "extra_files_fixed"));

    // Undo, with the list changed by someone since: only the switch goes back.
    media.0.lock().unwrap().0["extraFileExtensions"] = json!("nfo,srt,ass");
    let r = app.send(post(&format!("{base}/undo"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["left"], json!(["extraFileExtensions"]));
    let now = media.0.lock().unwrap().0.clone();
    assert_eq!(
        (now["importExtraFiles"].clone(), now["extraFileExtensions"].clone()),
        (json!(false), json!("nfo,srt,ass"))
    );
    assert_eq!(r.body["changed_at"], Value::Null);
}

#[tokio::test]
async fn sonarr_does_not_need_it() {
    let (app, cookie, id, media, _server) = setup("sonarr").await;
    let base = format!("/api/v1/instances/{id}/extra-files");
    assert_eq!(app.send(get(&base).cookie(&cookie)).await.body["applies"], false);
    let r = app
        .send(
            post(
                &format!("{base}/fix"),
                json!({ "expected": { "import_extra_files": false, "extra_file_extensions": "nfo" } }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_applicable"));
    assert!(media.0.lock().unwrap().1.is_empty());
}
