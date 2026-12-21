//! The human-readable API reference: signed-in only, built from the OpenAPI document.

use crate::common;

use axum::http::StatusCode;
use common::*;

#[tokio::test]
async fn the_reference_needs_a_session_and_lists_every_operation() {
    let app = app_with_user(&[]).await;
    assert_eq!(app.send(get("/api/v1/reference")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(get("/api/v1/reference.css")).await.status, StatusCode::UNAUTHORIZED);
    let cookie = app.login().await;

    let page = app.send(get("/api/v1/reference").cookie(&cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.headers["content-type"].to_str().unwrap().starts_with("text/html"));
    let csp = page.headers["content-security-policy"].to_str().unwrap();
    assert!(!csp.contains("script-src 'unsafe") && !page.raw.contains("<script"), "no script, no inline style: {csp}");
    assert!(page.raw.contains("href=\"reference.css\""));

    // Every operation of the document is on the page.
    let doc = app.send(get("/api/v1/openapi.json").cookie(&cookie)).await.body;
    let mut checked = 0;
    for (path, item) in doc["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            let needle = format!("<span class=\"method\">{}</span> <code>{path}</code>", method.to_uppercase());
            assert!(page.raw.contains(&needle), "{method} {path} is missing from the reference");
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked}");
    assert!(page.raw.contains("id=\"schema-SystemStatus\""));
    // The health route says it is public; the rest need a sign-in.
    assert!(page.raw.contains("Public: no sign-in needed."));

    let css = app.send(get("/api/v1/reference.css").cookie(&cookie)).await;
    assert_eq!(css.status, StatusCode::OK);
    assert!(css.headers["content-type"].to_str().unwrap().starts_with("text/css"));
}
