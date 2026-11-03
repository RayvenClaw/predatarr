//! `/api/v1/positions`: the place in a release travels between a viewer's devices
//! (docs/specs/streaming.md §24), and stays that viewer's.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::json;

fn put_seconds(key: &str, seconds: i64) -> Req {
    req(Method::PUT, &format!("/api/v1/positions/{key}")).body(json!({ "seconds": seconds }).to_string())
}

#[tokio::test]
async fn a_position_saved_on_one_device_is_read_on_another() {
    let app = app_with_user(&[]).await;
    let phone = app.login().await;
    let tv = app.login().await;
    let key = "a".repeat(64);

    let none = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&tv)).await;
    assert_eq!((none.body["seconds"].as_i64(), none.body["updated_at"].as_i64()), (Some(0), Some(0)));

    let saved = app.send(put_seconds(&key, 2472).cookie(&phone)).await;
    assert_eq!(saved.status, StatusCode::NO_CONTENT);
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&tv)).await;
    assert_eq!(read.body["seconds"], 2472);
    assert!(read.body["updated_at"].as_i64().unwrap() > 0);

    app.send(put_seconds(&key, 0).cookie(&tv)).await;
    let cleared = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&phone)).await;
    assert_eq!(cleared.body["seconds"], 0);
    assert!(cleared.body["updated_at"].as_i64().unwrap() > 0, "finished is news for the other device");
}

#[tokio::test]
async fn another_account_sees_nothing() {
    let app = app_with_user(&[]).await;
    app.add_user("other", PASSWORD).await;
    let mine = app.login().await;
    let theirs = app.login_as("other", PASSWORD).await;
    let key = "b".repeat(64);
    app.send(put_seconds(&key, 100).cookie(&mine)).await;
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&theirs)).await;
    assert_eq!(read.body["seconds"], 0);
}

#[tokio::test]
async fn bad_input_and_no_login_are_refused() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let key = "c".repeat(64);
    for bad in ["short", &"C".repeat(64), &"g".repeat(64), &"a".repeat(65)] {
        assert_eq!(app.send(put_seconds(bad, 5).cookie(&cookie)).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    for seconds in [-1, 2_592_001] {
        assert_eq!(app.send(put_seconds(&key, seconds).cookie(&cookie)).await.status, StatusCode::BAD_REQUEST);
    }
    let extra = req(Method::PUT, &format!("/api/v1/positions/{key}")).body(r#"{"seconds":1,"title":"x"}"#.to_owned());
    assert_eq!(app.send(extra.cookie(&cookie)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.send(put_seconds(&key, 5)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(get(&format!("/api/v1/positions/{key}"))).await.status, StatusCode::UNAUTHORIZED);
}
