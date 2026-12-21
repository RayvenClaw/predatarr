//! Every documented endpoint, called as a signed-in user: none may answer 5xx, and
//! every `GET …/{id}` answers 404 for an id that can't exist.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;

/// Streams never finish, so a oneshot call would hang.
/// The snapshot needs a real data directory and database file; tests/backup_api.rs covers it.
const STREAMS: &[&str] = &["/api/v1/events", "/api/v1/backup/database"];
/// Writes a snapshot into the data directory, which an in-memory install has none of;
/// tests/backup_api.rs covers it.
const NEEDS_DISK: &[(&str, &str)] = &[("post", "/api/v1/backup/snapshots")];
/// Calls that end the credentials the sweep itself uses.
const SELF_DESTRUCTIVE: &[(&str, &str)] =
    &[("post", "/api/v1/auth/logout"), ("delete", "/api/v1/sessions/{id}"), ("delete", "/api/v1/api-keys/{id}")];
/// Paths whose `{id}` is an opaque string (a stream session, a manual search), not an i64: a malformed one is a plain 404,
/// never an error that says more (docs/specs/streaming.md §9.3).
const STRING_IDS: &[&str] = &["/api/v1/stream/{id}", "/api/v1/search/{id}"];

fn operations() -> Vec<(String, String)> {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let mut ops = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            ops.push((method.clone(), path.clone()));
        }
    }
    ops
}

#[tokio::test]
async fn no_endpoint_answers_5xx_for_an_empty_install() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut checked = 0;
    for (method, path) in operations() {
        let op = (method.as_str(), path.as_str());
        if STREAMS.contains(&path.as_str()) || SELF_DESTRUCTIVE.contains(&op) || NEEDS_DISK.contains(&op) {
            continue;
        }
        let m: Method = method.to_uppercase().parse().unwrap();
        // Empty bodies and ids that don't exist: each call must be refused cleanly.
        for id in ["1", "0", "-1", "9999999999999999999"] {
            let url = path.replace("{id}", id);
            let r = app.send(req(m.clone(), &url).body("{}".into()).cookie(&cookie)).await;
            assert!(r.status.as_u16() < 500, "{m} {url}: {} {}", r.status, r.raw);
            // Outbound calls to a Sonarr/Radarr that doesn't exist are the only 502s.
            if path.ends_with("/{id}") && !STRING_IDS.contains(&path.as_str()) && id != "1" && m == Method::GET {
                // An id that isn't an i64 is a malformed request rather than a missing record.
                let want = if id.len() > 10 { StatusCode::BAD_REQUEST } else { StatusCode::NOT_FOUND };
                assert_eq!(r.status, want, "{m} {url}: {}", r.raw);
            }
            checked += 1;
        }
    }
    assert!(checked >= 120, "only {checked} calls");
    // The sweep must not have signed the user out or broken the login.
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::OK);
}
