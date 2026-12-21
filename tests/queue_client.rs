//! A saved download client linked to an instance: its queue is read (read-only), explains the *arr's
//! downloads in the queue view, and a paused client holds automatic searches back
//! (docs/specs/queue-automation.md §5.10). Against a mock SABnzbd answering as its API documents.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SAB_KEY: &str = "0123456789abcdef0123456789abcdef";

async fn sab(paused: bool) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("mode", "queue"))
        .and(query_param("apikey", SAB_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "queue": {
            "paused": paused, "kbpersec": "0.00", "mbleft": "308224.00", "diskspace1": "120.5",
            "slots": [
                { "nzo_id": "SABnzbd_nzo_big", "status": "Downloading", "mbleft": "307200.00" },
                { "nzo_id": "SABnzbd_nzo_ours", "status": "Queued", "mbleft": "1024.00" }
            ] } })))
        .mount(&server)
        .await;
    server
}

async fn setup(paused: bool) -> (TestApp, String, i64, i64, MockServer) {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = sab(paused).await;
    let arr_server = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr_server.uri()).await;
    std::mem::forget(arr_server);
    let body =
        json!({ "name": "sab", "kind": "sabnzbd", "base_url": server.uri(), "allow_http": true, "secret": SAB_KEY });
    let created = app.send(req(Method::POST, "/api/v1/download-clients").body(body.to_string()).cookie(&cookie)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let client = created.body["id"].as_i64().unwrap();
    (app, cookie, instance, client, server)
}

fn link(instance: i64, client: Value) -> Req {
    req(Method::PUT, &format!("/api/v1/instances/{instance}/queue-client"))
        .body(json!({ "client_id": client }).to_string())
}

#[tokio::test]
async fn a_linked_client_is_read_and_explains_the_queue() {
    let (app, cookie, instance, client, _server) = setup(false).await;
    let none = app.send(get(&format!("/api/v1/instances/{instance}/queue-client")).cookie(&cookie)).await;
    assert_eq!((none.status, none.body["client_id"].clone()), (StatusCode::OK, Value::Null), "{}", none.raw);

    let bad = app.send(link(instance, json!(999)).cookie(&cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let r = app.send(link(instance, json!(client)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["client_id"].clone(), r.body["paused"].clone()), (json!(client), json!(false)));
    assert_eq!(
        (r.body["items"].clone(), r.body["held"].clone(), r.body["error"].clone()),
        (json!(2), Value::Null, Value::Null)
    );
    assert!(!r.raw.contains(SAB_KEY));

    // A download of the *arr behind the big one: its place and the bytes ahead of it.
    let note = predatarr::sendto::queue::note(instance, "SABnzbd_nzo_ours", predatarr::now()).unwrap();
    assert_eq!((note.state.as_str(), note.position, note.bytes_ahead), ("queued", Some(2), Some(307_200 << 20)));

    // The AI API reads the last reading without calling out.
    let unlinked = app.send(link(instance, Value::Null).cookie(&cookie)).await;
    assert_eq!(unlinked.body["client_id"], Value::Null);
    assert!(predatarr::sendto::queue::last(instance).is_none());
    drop(app);
    paused_client_holds_searches_back().await;
}

/// Run after the test above, never beside it: the last reading is kept per instance id in memory.
async fn paused_client_holds_searches_back() {
    let (app, cookie, instance, client, _server) = setup(true).await;
    let r = app.send(link(instance, json!(client)).cookie(&cookie)).await;
    assert_eq!((r.body["held"].clone(), r.body["paused"].clone()), (json!("paused"), json!(true)), "{}", r.raw);
    let settings = predatarr::settings::InstanceSettings::default();
    let now = predatarr::now();
    assert_eq!(
        predatarr::arrcfg::health::client_holds(instance, &settings, now),
        Some(predatarr::arrcfg::health::GateReason::ClientPaused)
    );
    let off = settings.patched(&json!({ "client_gate": false })).unwrap();
    assert_eq!(predatarr::arrcfg::health::client_holds(instance, &off, now), None);
    let problems = predatarr::sysmon::problems(&app.state.db, std::path::Path::new("."), None).await.unwrap();
    let p = problems.iter().find(|p| p.kind == "download_client_held").expect("listed");
    assert_eq!(p.detail.as_deref(), Some("paused"));
    let note = predatarr::sendto::queue::note(instance, "SABnzbd_nzo_ours", now).unwrap();
    assert_eq!(note.state, "paused");
}
