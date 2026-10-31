//! What a rejected `Origin` logs. Alone in its binary, and keep it so: the capture is a thread-local
//! subscriber, and a parallel test without one reaching the same `warn!` first caches "never" for
//! that callsite across the process, which drops this test's line.

mod common;

use axum::http::StatusCode;
use common::*;
use predatarr::logs::{BufferLayer, LogBuffer};
use serde_json::json;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

#[tokio::test]
async fn a_rejected_origin_logs_what_was_compared() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;

    let logs = tracing::subscriber::set_default(tracing_subscriber::registry().with(BufferLayer));
    let request = post("/api/v1/api-keys", json!({ "name": "k" })).cookie(&cookie);
    let evil = app.send(request.header("origin", "https://evil.example")).await;
    drop(logs);
    assert_eq!(evil.status, StatusCode::FORBIDDEN);
    // A reverse proxy that rewrites Host lands every sign-in here: the log says what was compared.
    let logged = LogBuffer::global().query(Level::WARN, Some("evil.example"), None, 10);
    let entry = logged.iter().find(|e| e.message.starts_with("request origin rejected")).expect("logged");
    assert_eq!((&entry.fields["origin"], &entry.fields["expected"]), (&json!("https://evil.example"), &json!(HOST)));
    assert!(!format!("{:?}", entry.fields).contains(cookie.split_once('=').unwrap().1), "no session token");
}
