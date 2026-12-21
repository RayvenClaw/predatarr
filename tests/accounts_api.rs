//! User management, API key expiry and scope, and the session list (SPEC §8.1).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};

const PW2: &str = "another long password";

fn send_json(method: Method, path: &str, body: Value) -> Req {
    req(method, path).body(body.to_string())
}

async fn users(app: &TestApp, cookie: &str) -> Value {
    let r = app.send(get("/api/v1/users").cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

#[tokio::test]
async fn every_user_route_needs_a_session() {
    let app = app_with_user(&[]).await;
    for (m, p) in [
        (Method::GET, "/api/v1/users"),
        (Method::POST, "/api/v1/users"),
        (Method::PATCH, "/api/v1/users/1"),
        (Method::DELETE, "/api/v1/users/1"),
        (Method::DELETE, "/api/v1/users/1/two-factor"),
        (Method::POST, "/api/v1/sessions/revoke-others"),
    ] {
        let r = app.send(send_json(m.clone(), p, json!({}))).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{m} {p}");
    }
}

#[tokio::test]
async fn users_are_listed_created_renamed_reset_and_deleted_with_an_audit_trail() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let list = users(&app, &cookie).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(
        (list[0]["username"].as_str(), list[0]["current"].as_bool(), list[0]["two_factor"].as_bool()),
        (Some("admin"), Some(true), Some(false))
    );
    assert!(list[0]["last_login_at"].as_i64().unwrap() > 0, "the sign-in is recorded");
    assert!(!list.to_string().contains("hash"));
    let admin_id = list[0]["id"].as_i64().unwrap();

    for bad in [
        json!({ "username": "bad name", "password": PW2 }),
        json!({ "username": "bob", "password": "short" }),
        json!({ "username": "bob" }),
    ] {
        let r = app.send(send_json(Method::POST, "/api/v1/users", bad).cookie(&cookie)).await;
        assert!(r.status == StatusCode::BAD_REQUEST || r.status == StatusCode::UNPROCESSABLE_ENTITY, "{}", r.raw);
    }
    let r = app
        .send(send_json(Method::POST, "/api/v1/users", json!({ "username": "bob", "password": PW2 })).cookie(&cookie))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let bob = r.body["id"].as_i64().unwrap();
    let dup = app
        .send(send_json(Method::POST, "/api/v1/users", json!({ "username": "BOB", "password": PW2 })).cookie(&cookie))
        .await;
    assert_eq!((dup.status, dup.code()), (StatusCode::CONFLICT, "username_taken"));
    // The new user can sign in.
    let bob_cookie = app.login_as("bob", PW2).await;
    assert_eq!(users(&app, &bob_cookie).await.as_array().unwrap().len(), 2);

    // Rename, and a taken name.
    let r = app
        .send(
            send_json(Method::PATCH, &format!("/api/v1/users/{bob}"), json!({ "username": "robert" })).cookie(&cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    let r = app
        .send(send_json(Method::PATCH, &format!("/api/v1/users/{bob}"), json!({ "username": "Admin" })).cookie(&cookie))
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "username_taken"));
    let r = app.send(send_json(Method::PATCH, &format!("/api/v1/users/{bob}"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // A password reset signs the user out and the new password works.
    let r = app
        .send(
            send_json(Method::PATCH, &format!("/api/v1/users/{bob}"), json!({ "password": "a third long password" }))
                .cookie(&cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(app.send(get("/api/v1/users").cookie(&bob_cookie)).await.status, StatusCode::UNAUTHORIZED);
    app.login_as("robert", "a third long password").await;
    let old = app.send(post("/api/v1/auth/login", json!({ "username": "robert", "password": PW2 }))).await;
    assert_eq!(old.status, StatusCode::UNAUTHORIZED);

    // Not yourself, not a missing one; deleting removes the sessions.
    let r = app.send(send_json(Method::DELETE, &format!("/api/v1/users/{admin_id}"), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "cannot_delete_self"));
    let r = app.send(send_json(Method::DELETE, "/api/v1/users/9999", json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let sessions_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session WHERE user_id = ?")
        .bind(bob)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(sessions_before >= 1);
    let r = app.send(send_json(Method::DELETE, &format!("/api/v1/users/{bob}"), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    for table in ["session", "user_totp", "user_recovery_code", "login_challenge"] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table} WHERE user_id = {bob}")))
                .fetch_one(&app.state.db)
                .await
                .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    let actions = app.audit_actions().await;
    for a in ["user_created", "user_renamed", "password_reset", "user_deleted"] {
        assert!(actions.contains(&a.to_owned()), "{a}: {actions:?}");
    }
}

#[tokio::test]
async fn the_last_user_stays_even_for_an_api_key() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let k = app.send(send_json(Method::POST, "/api/v1/api-keys", json!({ "name": "ci" })).cookie(&cookie)).await;
    let key = k.body["key"].as_str().unwrap().to_owned();
    let id = users(&app, &cookie).await[0]["id"].as_i64().unwrap();
    let r =
        app.send(send_json(Method::DELETE, &format!("/api/v1/users/{id}"), json!({})).header("x-api-key", &key)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "last_user"), "{}", r.raw);
    assert_eq!(users(&app, &cookie).await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn an_api_key_can_expire_or_only_read() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for bad in [
        json!({ "name": "x", "expires_in_days": 0 }),
        json!({ "name": "x", "expires_in_days": 4000 }),
        json!({ "name": "x", "scope": "admin" }),
    ] {
        let r = app.send(send_json(Method::POST, "/api/v1/api-keys", bad).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    }
    let plain = app.send(send_json(Method::POST, "/api/v1/api-keys", json!({ "name": "plain" })).cookie(&cookie)).await;
    assert_eq!((plain.body["scope"].as_str(), plain.body["expires_at"].is_null()), (Some("full"), true));
    let timed = app
        .send(
            send_json(Method::POST, "/api/v1/api-keys", json!({ "name": "timed", "expires_in_days": 30 }))
                .cookie(&cookie),
        )
        .await;
    assert_eq!(timed.status, StatusCode::CREATED, "{}", timed.raw);
    let (timed_key, timed_id) = (timed.body["key"].as_str().unwrap().to_owned(), timed.body["id"].as_i64().unwrap());
    let reader = app
        .send(send_json(Method::POST, "/api/v1/api-keys", json!({ "name": "ro", "scope": "read" })).cookie(&cookie))
        .await;
    let reader_key = reader.body["key"].as_str().unwrap().to_owned();

    assert_eq!(app.send(get("/api/v1/instances").header("x-api-key", &timed_key)).await.status, StatusCode::OK);
    // A read key reads, and is refused anything else.
    assert_eq!(app.send(get("/api/v1/instances").header("x-api-key", &reader_key)).await.status, StatusCode::OK);
    let w = app
        .send(
            send_json(Method::POST, "/api/v1/targets", json!({ "name": "x", "accept": [] }))
                .header("x-api-key", &reader_key),
        )
        .await;
    assert_eq!((w.status, w.code()), (StatusCode::FORBIDDEN, "read_only_key"), "{}", w.raw);
    // The database holds every password hash and sealed secret: a GET, but more than a read.
    for path in ["/api/v1/backup/database", "/api/v1/backup/snapshots/missing.db"] {
        let d = app.send(get(path).header("x-api-key", &reader_key)).await;
        assert_eq!((d.status, d.code()), (StatusCode::FORBIDDEN, "read_only_key"), "{path}: {}", d.raw);
    }

    // Past its expiry the key is refused like a wrong one, and the list says so.
    sqlx::query("UPDATE api_key SET expires_at = ? WHERE id = ?")
        .bind(predatarr::now() - 1)
        .bind(timed_id)
        .execute(&app.state.db)
        .await
        .unwrap();
    let r = app.send(get("/api/v1/instances").header("x-api-key", &timed_key)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let list = app.send(get("/api/v1/api-keys").cookie(&cookie)).await.body;
    let row = list.as_array().unwrap().iter().find(|k| k["name"] == "timed").unwrap();
    assert_eq!((row["expired"].as_bool(), row["scope"].as_str()), (Some(true), Some("full")));
    let row = list.as_array().unwrap().iter().find(|k| k["name"] == "ro").unwrap();
    assert_eq!(row["scope"], "read");

    // AI keys take neither.
    let r = app
        .send(send_json(Method::POST, "/api/v1/ai-keys", json!({ "name": "a", "scope": "full" })).cookie(&cookie))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sessions_show_where_and_with_what_and_the_others_can_be_signed_out() {
    let app = app_with_user(&[]).await;
    let ua = "Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0";
    let login = |peer: &'static str| {
        app.send(
            post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))
                .header("user-agent", ua)
                .peer(peer),
        )
    };
    let first = login("10.0.0.9:1").await.cookie();
    let second = login("10.0.0.10:1").await.cookie();
    let list = app.send(get("/api/v1/sessions").cookie(&first)).await.body;
    let all: Vec<&Value> = list.as_array().unwrap().iter().collect();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|s| s["device"] == "Firefox on Linux"), "{list}");
    let ips: Vec<&str> = all.iter().filter_map(|s| s["ip"].as_str()).collect();
    assert!(ips.contains(&"10.0.0.9") && ips.contains(&"10.0.0.10"), "{ips:?}");
    assert!(!list.to_string().contains("Mozilla"), "the raw User-Agent is not kept");

    let r = app.send(post("/api/v1/sessions/revoke-others", json!({})).cookie(&first)).await;
    assert_eq!((r.status, r.body["revoked"].as_u64()), (StatusCode::OK, Some(1)), "{}", r.raw);
    assert_eq!(app.send(get("/api/v1/sessions").cookie(&first)).await.status, StatusCode::OK);
    assert_eq!(app.send(get("/api/v1/sessions").cookie(&second)).await.status, StatusCode::UNAUTHORIZED);
    assert!(app.audit_actions().await.contains(&"sessions_revoked_others".to_owned()));
}

#[tokio::test]
async fn sessions_that_ran_out_are_not_listed_or_counted() {
    let app = app_with_user(&[]).await;
    let me = app.login().await;
    app.login().await;
    app.login().await;
    let now = predatarr::now();
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM session ORDER BY id").fetch_all(&app.state.db).await.unwrap();
    sqlx::query("UPDATE session SET expires_at = ? WHERE id = ?")
        .bind(now - 1)
        .bind(ids[1])
        .execute(&app.state.db)
        .await
        .unwrap();
    sqlx::query("UPDATE session SET last_seen_at = ? WHERE id = ?")
        .bind(now - predatarr::http::auth::SESSION_IDLE_SECS - 1)
        .bind(ids[2])
        .execute(&app.state.db)
        .await
        .unwrap();
    // Neither signs anyone in any more; the hourly purge has not run yet, and no request with
    // them came back to delete them.
    let list = app.send(get("/api/v1/sessions").cookie(&me)).await.body;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let users = app.send(get("/api/v1/users").cookie(&me)).await.body;
    assert_eq!(users[0]["sessions"], 1, "{users}");
}

/// Seeds rows straight into `table` until it holds `n`: hashing 100 passwords would take minutes.
async fn fill(app: &TestApp, table: &str, n: i64) {
    let rows = match table {
        "user" => r#""user" (username, password_hash, created_at) SELECT 'seed' || n, 'x', 1"#,
        "api_key" => "api_key (name, key_sha256, created_at, scope) SELECT 'seed', randomblob(32), 1, 'full'",
        _ => "ai_key (name, key_sha256, created_at) SELECT 'seed', randomblob(32), 1",
    };
    let sql = format!(
        "WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < ?) INSERT INTO {rows} FROM s"
    );
    let have: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(r#"SELECT COUNT(*) FROM "{table}""#)))
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(sql)).bind(n - have).execute(&app.state.db).await.unwrap();
}

#[tokio::test]
async fn users_and_keys_stop_where_their_lists_end() {
    // The lists show 1000 rows: a key past them would work while nobody could see or revoke it.
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let add_user = |name: &str| send_json(Method::POST, "/api/v1/users", json!({ "username": name, "password": PW2 }));

    fill(&app, "user", 99).await;
    let r = app.send(add_user("last").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let r = app.send(add_user("one-more").cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "invalid_request"), "{}", r.raw);
    assert!(r.raw.contains("at most 100 users"), "{}", r.raw);
    // A taken name still says so, full or not.
    let r = app.send(add_user("LAST").cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "username_taken"), "{}", r.raw);
    assert_eq!(users(&app, &cookie).await.as_array().unwrap().len(), 100);

    for (path, table, max) in [("/api/v1/api-keys", "api_key", 500), ("/api/v1/ai-keys", "ai_key", 100)] {
        fill(&app, table, max - 1).await;
        let r = app.send(post(path, json!({ "name": "last" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{path}: {}", r.raw);
        let id = r.body["id"].as_i64().unwrap();
        let r = app.send(post(path, json!({ "name": "one more" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}: {}", r.raw);
        assert!(r.raw.contains(&format!("at most {max}")), "{}", r.raw);
        let list = app.send(get(path).cookie(&cookie)).await;
        assert_eq!(list.body.as_array().unwrap().len(), max as usize, "{path}");
        // Revoking one makes room again.
        let r = app.send(req(Method::DELETE, &format!("{path}/{id}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{path}: {}", r.raw);
        let r = app.send(post(path, json!({ "name": "again" })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{path}: {}", r.raw);
    }
}
