//! `/api/v1/positions`: the place in a release travels between a viewer's devices
//! (docs/specs/streaming.md §24), and stays that viewer's.

use crate::common;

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

#[tokio::test]
async fn watched_marks_come_by_progress_or_by_hand_and_the_library_shows_them() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    sqlx::query(
        "INSERT INTO nzb_library (id, name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
         VALUES (7, 'x', zeroblob(32), 1, 1, 1, 1, zeroblob(1))",
    )
    .execute(&app.state.db)
    .await
    .unwrap();
    let key = "d".repeat(64);
    let put = |body: serde_json::Value| {
        app.send(req(Method::PUT, &format!("/api/v1/positions/{key}")).body(body.to_string()).cookie(&cookie))
    };
    assert_eq!(put(json!({ "seconds": 400, "duration": 1000, "library": 7 })).await.status, StatusCode::NO_CONTENT);
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&cookie)).await;
    assert_eq!((read.body["watched"].as_bool(), read.body["duration"].as_i64()), (Some(false), Some(1000)));
    let shelf = app.send(get("/api/v1/watch/progress").cookie(&cookie)).await;
    assert_eq!((shelf.body[0]["library_id"].as_i64(), shelf.body[0]["seconds"].as_i64()), (Some(7), Some(400)));

    put(json!({ "seconds": 950, "duration": 1000 })).await;
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&cookie)).await;
    assert_eq!(read.body["watched"], true, "nine tenths");
    put(json!({ "seconds": 950, "watched": false })).await;
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&cookie)).await;
    assert_eq!(read.body["watched"], false, "by hand");

    // A whole entry by hand, also one nobody played; a missing entry is 404; bad input is refused.
    let mark = |id: i64, on: bool| {
        app.send(
            req(Method::PUT, &format!("/api/v1/nzb-library/{id}/watched"))
                .body(json!({ "watched": on }).to_string())
                .cookie(&cookie),
        )
    };
    assert_eq!(mark(7, true).await.status, StatusCode::NO_CONTENT);
    let shelf = app.send(get("/api/v1/watch/progress").cookie(&cookie)).await;
    assert_eq!(shelf.body[0]["watched"], true);
    assert_eq!(mark(99, true).await.status, StatusCode::NOT_FOUND);
    assert_eq!(put(json!({ "seconds": 1, "duration": -1 })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(put(json!({ "seconds": 1, "library": 0 })).await.status, StatusCode::BAD_REQUEST);
    let anon = app.send(get("/api/v1/watch/progress")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn continue_watching_lists_at_most_eight_unfinished_entries_of_this_viewer() {
    let app = app_with_user(&[]).await;
    app.add_user("other", PASSWORD).await;
    let cookie = app.login().await;
    let other = app.login_as("other", PASSWORD).await;
    for id in 1..=12 {
        sqlx::query(
            "INSERT INTO nzb_library (id, name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
             VALUES (?, ?, randomblob(32), 1, 1, 1, 1, zeroblob(1))",
        )
        .bind(id)
        .bind(format!("Film {id}"))
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    // Film 11 is on its way and 12 was never downloaded: neither can be watched, so neither is listed.
    for id in 1..=11 {
        sqlx::query("INSERT INTO nzb_offline (entry_id, state, queued_at) VALUES (?, ?, 1)")
            .bind(id)
            .bind(if id == 11 { "downloading" } else { "done" })
            .execute(&app.state.db)
            .await
            .unwrap();
    }
    let save = |who: &str, id: i64, seconds: i64| {
        let key = format!("{id:064x}");
        app.send(
            req(Method::PUT, &format!("/api/v1/positions/{key}"))
                .body(json!({ "seconds": seconds, "duration": 1000, "library": id }).to_string())
                .cookie(who),
        )
    };
    assert_eq!(app.send(get("/api/v1/watch/continue").cookie(&cookie)).await.body, json!([]));
    for id in 1..=12 {
        assert_eq!(save(&cookie, id, 100 + id).await.status, StatusCode::NO_CONTENT);
    }
    // Finished (nine tenths) and not started are not shown; another viewer's are not either.
    save(&cookie, 3, 950).await;
    save(&other, 4, 500).await;
    let list = app.send(get("/api/v1/watch/continue").cookie(&cookie)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    let items = list.body.as_array().unwrap();
    assert_eq!(items.len(), 8, "{}", list.raw);
    assert!(items.iter().all(|i| i["library_id"] != 3), "a finished entry is not on the shelf");
    assert!(items.iter().all(|i| i["library_id"].as_i64() <= Some(10)), "{}", list.raw);
    assert_eq!(items[0]["name"].as_str().map(|n| n.starts_with("Film ")), Some(true));
    assert_eq!(items[0]["duration"], 1000);
    let theirs = app.send(get("/api/v1/watch/continue").cookie(&other)).await;
    assert_eq!(theirs.body.as_array().unwrap().len(), 1);
    assert_eq!(app.send(get("/api/v1/watch/continue")).await.status, StatusCode::UNAUTHORIZED);
}

async fn user_id(app: &TestApp, name: &str) -> i64 {
    sqlx::query_scalar(r#"SELECT id FROM "user" WHERE username = ?"#).bind(name).fetch_one(&app.state.db).await.unwrap()
}

#[tokio::test]
async fn positions_follow_a_rename_and_go_with_the_account() {
    let app = app_with_user(&[]).await;
    let admin = app.login().await;
    app.add_user("alice", PASSWORD).await;
    let key = "d".repeat(64);
    let alice = app.login_as("alice", PASSWORD).await;
    assert_eq!(app.send(put_seconds(&key, 100).cookie(&alice)).await.status, StatusCode::NO_CONTENT);

    // A rename, even of the case alone, keeps the place.
    let id = user_id(&app, "alice").await;
    for name in ["Alice", "bob"] {
        let r = app.send(patch(&format!("/api/v1/users/{id}"), json!({ "username": name })).cookie(&admin)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
        let me = app.login_as(name, PASSWORD).await;
        let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&me)).await;
        assert_eq!(read.body["seconds"], 100, "after the rename to {name}");
    }

    // A new account with a deleted one's name starts with nothing.
    let r = app.send(req(Method::DELETE, &format!("/api/v1/users/{id}")).cookie(&admin)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    app.add_user("bob", PASSWORD).await;
    let newcomer = app.login_as("bob", PASSWORD).await;
    let read = app.send(get(&format!("/api/v1/positions/{key}")).cookie(&newcomer)).await;
    assert_eq!(read.body["seconds"], 0);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stream_position").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0);

    // A revoked key's id can come back for the next key, so its positions go with it.
    sqlx::query("INSERT INTO stream_position (actor, resume_key, seconds, updated_at) VALUES ('api_key:7', ?, 5, 1)")
        .bind(&key)
        .execute(&app.state.db)
        .await
        .unwrap();
    predatarr::db::auth::delete_api_key(&app.state.db, 7).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stream_position").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_mark_without_seconds_keeps_the_saved_place() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let key = "e".repeat(64);
    let at = format!("/api/v1/positions/{key}");
    let mark =
        |watched: bool| app.send(req(Method::PUT, &at).body(json!({ "watched": watched }).to_string()).cookie(&cookie));
    // A mark for a release never played saves no place.
    assert_eq!(mark(true).await.status, StatusCode::NO_CONTENT);
    let read = app.send(get(&at).cookie(&cookie)).await;
    assert_eq!((read.body["seconds"].as_i64(), read.body["watched"].as_bool()), (Some(0), Some(true)));
    // The player saved 25 minutes on another device; a mark from a list read before keeps them.
    app.send(put_seconds(&key, 1500).cookie(&cookie)).await;
    assert_eq!(mark(false).await.status, StatusCode::NO_CONTENT);
    let read = app.send(get(&at).cookie(&cookie)).await;
    assert_eq!((read.body["seconds"].as_i64(), read.body["watched"].as_bool()), (Some(1500), Some(false)));
}
