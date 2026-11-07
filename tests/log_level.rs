//! The log level changes at run time. Its own binary: it installs the process's logger.

use predatarr::logger::{self, Filter, Logger, ReloadError};
use predatarr::logs::LogBuffer;
use tracing::Level;

fn seen(marker: &str) -> bool {
    !LogBuffer::global().query(Level::TRACE, Some(marker), None, 10).is_empty()
}

mod common;

use common::*;
use serde_json::json;

#[tokio::test]
async fn reload_changes_what_is_logged_without_a_restart() {
    assert_eq!(logger::reload("debug"), Err(ReloadError::NoLogger), "no logger yet");
    Logger::new(Filter::parse("info").unwrap(), None).init().unwrap();

    tracing::debug!("marker-before-reload");
    tracing::info!("marker-info-before");
    assert!(!seen("marker-before-reload"), "debug is off at the start");
    assert!(seen("marker-info-before"));

    assert_eq!(logger::reload("info=loud"), Err(ReloadError::Unreadable));
    tracing::debug!("marker-after-bad-reload");
    assert!(!seen("marker-after-bad-reload"), "a refused change keeps the filter");
    assert_eq!(logger::active_filter(), None);

    logger::reload("debug").unwrap();
    tracing::debug!("marker-after-reload");
    assert!(seen("marker-after-reload"), "debug is on after the change");
    assert_eq!(logger::active_filter().as_deref(), Some("debug"));

    logger::reload("warn").unwrap();
    tracing::info!("marker-info-after-warn");
    tracing::warn!("marker-warn-after-warn");
    assert!(!seen("marker-info-after-warn"));
    assert!(seen("marker-warn-after-warn"));
    // The same callsite flips both ways.
    for _ in 0..2 {
        logger::reload("debug").unwrap();
        tracing::debug!("marker-loop-on");
        logger::reload("info").unwrap();
        tracing::debug!("marker-loop-off");
    }
    assert!(seen("marker-loop-on") && !seen("marker-loop-off"));

    // The endpoint does the same, for a signed-in user, and writes the audit log.
    let app = app_with_user(&[("PREDATARR_LOG", "info")]).await;
    let cookie = app.login().await;
    let put = |body| app.send(req(axum::http::Method::PUT, "/api/v1/logs/level").body(body).cookie(&cookie));
    logger::reload("info").unwrap();
    let r = put(json!({ "filter": "predatarr=debug" }).to_string()).await;
    assert_eq!(r.status, axum::http::StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["filter"].as_str(), r.body["changed"].as_bool()), (Some("predatarr=debug"), Some(true)));
    tracing::debug!(target: "predatarr::t", "marker-endpoint-on");
    assert!(seen("marker-endpoint-on"));
    assert!(app.audit_actions().await.contains(&"log_level_changed".to_owned()));
    // null returns to the default.
    let r = put(json!({ "filter": null }).to_string()).await;
    assert_eq!(r.body["filter"], "info");
    // ... and no longer counts as changed, so "Back to info" goes away.
    assert_eq!(r.body["changed"], false, "{}", r.raw);
    assert_eq!(logger::active_filter(), None);
    tracing::debug!(target: "predatarr::t", "marker-endpoint-off");
    assert!(!seen("marker-endpoint-off"));
}
