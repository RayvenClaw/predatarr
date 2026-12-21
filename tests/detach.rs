//! Detach (SPEC §7.15): one step takes back what predatarr wrote into the *arr, only that, and
//! pauses the instance. Against the stateful mock of the *arr's indexer API.

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr_indexers;
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::MockServer;

const PROXY_URL: &str = "https://predatarr:9797";

#[tokio::test]
async fn detach_takes_back_only_predatarrs_entries_and_pauses_the_instance() {
    let app = app_with_user(&[]).await;
    let (server, arr) = arr_indexers::start(false).await;
    let instance = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let upstream = MockServer::start().await;
    mount_ok(&upstream).await;
    let cookie = app.login().await;
    let add = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "mock", "protocol": "torrent", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    let indexer = add.body["id"].as_i64().unwrap();
    let test =
        post("/api/v1/indexers/test", json!({ "base_url": upstream.uri(), "allow_http": true, "indexer_id": indexer }));
    app.send(test.cookie(&cookie)).await;
    let link = req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{indexer}")).body("{}".into());
    assert_eq!(app.send(link.cookie(&cookie)).await.status, StatusCode::OK);
    let sync_path = format!("/api/v1/instances/{instance}/indexer-sync");
    let level = req(Method::PUT, &sync_path).body(json!({ "level": "full", "proxy_url": PROXY_URL }).to_string());
    assert_eq!(app.send(level.cookie(&cookie)).await.status, StatusCode::OK);
    let applied = app.send(post(&sync_path, json!({})).cookie(&cookie)).await;
    assert_eq!(applied.body["created"], json!(1), "{}", applied.raw);
    let foreign = arr.add_foreign("ok (Prowlarr)", "http://prowlarr:9696/1/");

    // The preview names the entry and writes nothing.
    let path = format!("/api/v1/instances/{instance}/detach");
    let preview = app.send(get(&path).cookie(&cookie)).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.raw);
    assert_eq!(preview.body["applied"], json!(false));
    let part = |body: &Value, name: &str| body["parts"].as_array().unwrap().iter().find(|p| p["part"] == name).cloned();
    assert_eq!(
        part(&preview.body, "indexers").unwrap()["items"],
        json!(["indexer entry Torrent indexers (predatarr)"])
    );
    assert!(part(&preview.body, "extra_files").is_some(), "Radarr has the extra-file part");
    let writes = arr.writes().len();
    assert_eq!(writes, 1, "only the sync's own create");

    // Without a session nothing happens.
    assert_eq!(app.send(post(&path, json!({}))).await.status, StatusCode::UNAUTHORIZED);

    let done = app.send(post(&path, json!({})).cookie(&cookie)).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert_eq!(done.body["applied"], json!(true));
    let left: Vec<i64> = arr.entries().iter().map(|e| e["id"].as_i64().unwrap()).collect();
    assert_eq!(left, vec![foreign], "only predatarr's entry is gone");

    // Paused, index sync off: nothing makes the entry again.
    let inst = app.send(get(&format!("/api/v1/instances/{instance}")).cookie(&cookie)).await;
    assert_eq!(inst.body["paused_reason"], json!("detached"));
    let sync = app.send(get(&sync_path).cookie(&cookie)).await;
    assert_eq!(sync.body["level"], json!("off"), "{}", sync.raw);
    assert!(app.audit_actions().await.contains(&"instance_detached".to_owned()));

    // Again: nothing of predatarr's is left in the indexer list.
    let again = app.send(get(&path).cookie(&cookie)).await;
    assert_eq!(part(&again.body, "indexers").unwrap()["items"], json!([]));
    drop(server);
}

#[tokio::test]
async fn an_unknown_instance_is_not_found() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let r = app.send(get("/api/v1/instances/99/detach").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
