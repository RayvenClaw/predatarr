//! SPEC §11 "HTTP security": deny by default, CSRF, lockout, proxy header,
//! session lifecycle, API keys, error envelope and headers.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};

const PUBLIC: &[(&str, &str)] = &[
    ("post", "/api/v1/auth/login"),
    ("post", "/api/v1/auth/login/2fa"),
    ("post", "/api/v1/auth/passkeys/login/options"),
    ("post", "/api/v1/auth/passkeys/login"),
    ("get", "/api/v1/health"),
    ("get", "/api/v1/ready"),
];

/// Every (method, path) in the OpenAPI document, and whether it declares `security: [{}]`.
fn operations() -> Vec<(String, String, bool)> {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let mut ops = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let public = op["security"].as_array().is_some_and(|s| s.iter().any(|r| r == &json!({})));
            ops.push((method.clone(), path.clone(), public));
        }
    }
    assert!(ops.len() >= 10, "OpenAPI document looks incomplete: {ops:?}");
    ops
}

#[tokio::test]
async fn only_the_allowlisted_routes_are_public() {
    let public: Vec<(String, String)> =
        operations().into_iter().filter(|(_, _, p)| *p).map(|(m, p, _)| (m, p)).collect();
    let expected: Vec<(String, String)> = PUBLIC.iter().map(|(m, p)| (m.to_string(), p.to_string())).collect();
    assert_eq!(sorted(public), sorted(expected));
}

#[tokio::test]
async fn every_non_public_route_answers_401_without_credentials() {
    let app = app_with_user(&[]).await;
    let mut checked = 0;
    let extra = [
        ("get", "/api/v1/openapi.json"),
        ("get", "/api/v1/reference"),
        ("get", "/api/v1/reference.css"),
        ("get", "/api/v1/does-not-exist"),
        ("post", "/api/v2/anything"),
        ("put", "/api/v1/api-keys/1"),
        ("get", "/api/v1/auth/login"),
    ];
    let routes = operations()
        .into_iter()
        .filter(|(_, _, public)| !public)
        .map(|(m, p, _)| (m, p))
        .chain(extra.iter().map(|(m, p)| (m.to_string(), p.to_string())));
    for (method, path) in routes {
        let path = path.replace("{id}", "1");
        let method: Method = method.to_uppercase().parse().unwrap();
        // Same-origin JSON, so only the missing credentials can be the reason.
        for credentials in [
            None,
            Some(("cookie", format!("predatarr_session={}", "a".repeat(64)))),
            Some(("x-api-key", format!("pdt_1_{}", "b".repeat(64)))),
        ] {
            let mut r = req(method.clone(), &path).body("{}".into());
            if let Some((name, value)) = &credentials {
                r = r.header(name, value);
            }
            let resp = app.send(r).await;
            if path == "/api/v1/auth/login" && method == Method::GET {
                // The login path exists publicly for POST only.
                assert!(resp.status.is_client_error(), "{method} {path}: {}", resp.status);
                continue;
            }
            assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "{method} {path} with {credentials:?}: {}", resp.raw);
            assert_eq!(resp.code(), "unauthorized");
            checked += 1;
        }
    }
    assert!(checked >= 30);
}

#[tokio::test]
async fn setup_required_until_a_user_exists() {
    let app = app(&[]).await;
    let r = app.send(get("/api/v1/auth/me")).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.code(), "setup_required");
    assert_eq!(app.send(get("/api/v1/health")).await.status, StatusCode::OK);

    app.add_user("admin", PASSWORD).await;
    assert_eq!(app.send(get("/api/v1/auth/me")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn health_reveals_nothing() {
    let app = app(&[]).await;
    let r = app.send(get("/api/v1/health")).await;
    assert_eq!(r.body, json!({ "status": "ok" }));
}

#[tokio::test]
async fn login_session_and_logout() {
    let app = app_with_user(&[]).await;
    let r = app.send(post("/api/v1/auth/login", json!({ "username": "ADMIN", "password": PASSWORD }))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, json!({ "kind": "user", "name": "admin", "role": "admin" }));
    let set_cookie = r.headers["set-cookie"].to_str().unwrap();
    for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/", "Max-Age=2592000"] {
        assert!(set_cookie.contains(attr), "{set_cookie}");
    }
    let cookie = r.cookie();

    let me = app.send(get("/api/v1/auth/me").cookie(&cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["kind"], "user");
    assert_eq!(app.send(get("/api/v1/system/status").cookie(&cookie)).await.status, StatusCode::OK);

    let out = app.send(req(Method::POST, "/api/v1/auth/logout").cookie(&cookie)).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert!(out.headers["set-cookie"].to_str().unwrap().contains("Max-Age=0"));
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::UNAUTHORIZED);
    assert!(app.audit_actions().await.contains(&"logout".to_owned()));
}

#[tokio::test]
async fn token_hash_only_is_stored() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let token = cookie.split_once('=').unwrap().1;
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT token_sha256 FROM session").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(stored, predatarr::secrets::sha256(token.as_bytes()));
}

#[tokio::test]
async fn idle_and_absolute_session_expiry() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let now = predatarr::now();
    sqlx::query("UPDATE session SET last_seen_at = ?").bind(now - 7 * 86_400).execute(&app.state.db).await.unwrap();
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::UNAUTHORIZED);

    let cookie = app.login().await;
    sqlx::query("UPDATE session SET expires_at = ?").bind(now).execute(&app.state.db).await.unwrap();
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_failed_session_touch_does_not_fail_the_request() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    // The session is due for a touch, and the write fails (as when a bulk write holds the lock).
    sqlx::query("UPDATE session SET last_seen_at = ?")
        .bind(predatarr::now() - 120)
        .execute(&app.state.db)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER refuse_touch BEFORE UPDATE ON session BEGIN SELECT RAISE(FAIL, 'database is locked'); END",
    )
    .execute(&app.state.db)
    .await
    .unwrap();
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::OK);
}

/// Another writer holding the lock (a bulk write) used to hold every request due for a touch up
/// to the 5 s busy timeout. The touch happens beside the request now.
#[tokio::test]
async fn a_session_touch_does_not_wait_for_the_write_lock() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    app.add_user("admin", PASSWORD).await;
    let cookie = app.login().await;
    let db = &app.state.db;
    let due = predatarr::now() - 120;
    sqlx::query("UPDATE session SET last_seen_at = ?").bind(due).execute(db).await.unwrap();

    let lock = predatarr::db::begin_write(db).await.unwrap();
    let started = std::time::Instant::now();
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::OK);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "waited {:?}", started.elapsed());
    lock.rollback().await.unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let seen: i64 = sqlx::query_scalar("SELECT last_seen_at FROM session").fetch_one(db).await.unwrap();
        if seen > due {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the touch never landed");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn wrong_password_and_unknown_user_look_the_same() {
    let app = app_with_user(&[]).await;
    let wrong =
        app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": "nope nope nope" }))).await;
    let unknown =
        app.send(post("/api/v1/auth/login", json!({ "username": "ghost", "password": "nope nope nope" }))).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        (wrong.status, wrong.body["error"]["message"].clone()),
        (unknown.status, unknown.body["error"]["message"].clone())
    );
    assert_eq!(wrong.code(), "invalid_credentials");
}

#[tokio::test]
async fn login_locks_out_after_five_failures() {
    let app = app_with_user(&[]).await;
    let bad = json!({ "username": "admin", "password": "wrong password!" });
    for _ in 0..5 {
        assert_eq!(app.send(post("/api/v1/auth/login", bad.clone())).await.status, StatusCode::UNAUTHORIZED);
    }
    let good = json!({ "username": "admin", "password": PASSWORD });
    let locked = app.send(post("/api/v1/auth/login", good.clone())).await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(locked.code(), "too_many_attempts");
    assert!(app.audit_actions().await.contains(&"login_locked".to_owned()));
    // Another client IP is not locked out.
    assert_eq!(app.send(post("/api/v1/auth/login", good).peer("10.0.0.10:1")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn parallel_guesses_cannot_outrun_the_lockout() {
    let app = app_with_user(&[]).await;
    let bad = json!({ "username": "admin", "password": "wrong password!" });
    let guesses = (0..12).map(|_| app.send(post("/api/v1/auth/login", bad.clone())));
    let statuses: Vec<_> = futures_util::future::join_all(guesses).await.into_iter().map(|r| r.status).collect();
    let checked = statuses.iter().filter(|s| **s == StatusCode::UNAUTHORIZED).count();
    assert_eq!(checked, 5, "only five guesses reach the password check: {statuses:?}");
}

#[tokio::test]
async fn failed_logins_for_made_up_names_are_audited_once_a_minute_per_address() {
    let app = app_with_user(&[]).await;
    for i in 0..4 {
        let r = app
            .send(post("/api/v1/auth/login", json!({ "username": format!("ghost{i}"), "password": "nope nope nope" })));
        assert_eq!(r.await.status, StatusCode::UNAUTHORIZED);
    }
    let bad = json!({ "username": "admin", "password": "wrong password!" });
    assert_eq!(app.send(post("/api/v1/auth/login", bad)).await.status, StatusCode::UNAUTHORIZED);
    let failed = app.audit_actions().await.into_iter().filter(|a| a == "login_failed").count();
    assert_eq!(failed, 2, "one for the made-up names, one for the real one");
}

#[tokio::test]
async fn csrf_requires_json_and_same_origin() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let body = json!({ "name": "k" });

    let no_origin = app.send(post("/api/v1/api-keys", body.clone()).cookie(&cookie).without("origin")).await;
    assert_eq!((no_origin.status, no_origin.code()), (StatusCode::FORBIDDEN, "origin_rejected"));
    let evil =
        app.send(post("/api/v1/api-keys", body.clone()).cookie(&cookie).header("origin", "https://evil.example")).await;
    assert_eq!(evil.status, StatusCode::FORBIDDEN);
    // A reverse proxy that rewrites Host lands every sign-in here: the answer names the fix.
    let message = evil.body["error"]["message"].as_str().unwrap();
    assert!(message.contains("PREDATARR_PUBLIC_ORIGIN"), "{message}");
    let form =
        app.send(post("/api/v1/api-keys", body.clone()).cookie(&cookie).header("content-type", "text/plain")).await;
    assert_eq!(form.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let ok = app.send(post("/api/v1/api-keys", body).cookie(&cookie)).await;
    assert_eq!(ok.status, StatusCode::CREATED);

    // Login CSRF too.
    let login = post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }));
    assert_eq!(app.send(login.header("origin", "https://evil.example")).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn csrf_uses_public_origin_when_set() {
    let app = app_with_user(&[("PREDATARR_PUBLIC_ORIGIN", "https://arr.example.com")]).await;
    let login = || post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }));
    assert_eq!(app.send(login()).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.send(login().header("origin", "https://arr.example.com")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn api_keys_are_shown_once_and_revocable() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app.send(post("/api/v1/api-keys", json!({ "name": "script" })).cookie(&cookie)).await;
    assert_eq!(created.status, StatusCode::CREATED);
    let key = created.body["key"].as_str().unwrap().to_owned();
    let id = created.body["id"].as_i64().unwrap();
    assert!(key.starts_with(&format!("pdt_{id}_")) && key.len() == format!("pdt_{id}_").len() + 64);
    let secret = key.rsplit('_').next().unwrap();

    let me = app.send(get("/api/v1/auth/me").header("x-api-key", &key)).await;
    assert_eq!(me.body, json!({ "kind": "api_key", "name": "script", "role": "admin" }));
    // API-key clients aren't browsers: no Origin needed, JSON still is.
    let via_key = app
        .send(post("/api/v1/api-keys", json!({ "name": "second" })).header("x-api-key", &key).without("origin"))
        .await;
    assert_eq!(via_key.status, StatusCode::CREATED);

    let list = app.send(get("/api/v1/api-keys").cookie(&cookie)).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);
    assert!(!list.raw.contains(secret));
    assert!(list.body[0]["last_used_at"].is_i64());

    let tampered = format!("{}{}", &key[..key.len() - 1], if key.ends_with('0') { '1' } else { '0' });
    assert_eq!(app.send(get("/api/v1/auth/me").header("x-api-key", &tampered)).await.status, StatusCode::UNAUTHORIZED);

    let del = app.send(req(Method::DELETE, &format!("/api/v1/api-keys/{id}")).cookie(&cookie)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert_eq!(app.send(get("/api/v1/auth/me").header("x-api-key", &key)).await.status, StatusCode::UNAUTHORIZED);
    let again = app.send(req(Method::DELETE, &format!("/api/v1/api-keys/{id}")).cookie(&cookie)).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    for action in ["api_key_created", "api_key_revoked"] {
        assert!(app.audit_actions().await.contains(&action.to_owned()));
    }
}

#[tokio::test]
async fn api_key_names_are_validated() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for name in [json!(""), json!("   "), json!("x".repeat(65)), json!("a\u{7}b"), json!(5)] {
        let r = app.send(post("/api/v1/api-keys", json!({ "name": name })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name}");
    }
    let r = app.send(post("/api/v1/api-keys", json!({ "name": "k", "admin": true })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "unknown fields are rejected");
}

#[tokio::test]
async fn password_change_revokes_other_sessions() {
    let app = app_with_user(&[]).await;
    let a = app.login().await;
    let b = app.login().await;
    let new = "a much better passphrase";

    let wrong = app
        .send(
            post("/api/v1/auth/password", json!({ "current_password": "not it at all", "new_password": new }))
                .cookie(&a),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    let short = app
        .send(
            post("/api/v1/auth/password", json!({ "current_password": PASSWORD, "new_password": "short" })).cookie(&a),
        )
        .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);

    let ok = app
        .send(post("/api/v1/auth/password", json!({ "current_password": PASSWORD, "new_password": new })).cookie(&a))
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.raw);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&a)).await.status, StatusCode::OK);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&b)).await.status, StatusCode::UNAUTHORIZED);
    app.login_as("admin", new).await;
}

/// The password changes while a sign-in with the old one is past its check but has not opened its
/// session yet: the change wins, so "a new password signs everyone else out" holds.
#[tokio::test]
async fn a_sign_in_checked_before_a_password_change_opens_no_session() {
    // On a file: readers then pass a held write lock, which only the sign-in's write waits for.
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    app.add_user("admin", PASSWORD).await;
    // Holding the write lock parks the sign-in right before its session insert.
    let mut tx = predatarr::db::begin_write(&app.state.db).await.unwrap();
    let sign_in = app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD })));
    let change = async {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        let hash = predatarr::users::hash_password("a brand new passphrase");
        sqlx::query(r#"UPDATE "user" SET password_hash = ? WHERE username = 'admin'"#)
            .bind(hash)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM session").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let (r, ()) = tokio::join!(sign_in, change);
    assert_eq!((r.status, r.code()), (StatusCode::UNAUTHORIZED, "invalid_credentials"), "{}", r.raw);
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(sessions, 0, "no session outlives the old password");
    app.login_as("admin", "a brand new passphrase").await;
}

#[tokio::test]
async fn sessions_can_be_listed_and_revoked() {
    let app = app_with_user(&[]).await;
    let a = app.login().await;
    let b = app.login().await;
    let list = app.send(get("/api/v1/sessions").cookie(&a)).await;
    let sessions = list.body.as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions.iter().filter(|s| s["current"] == true).count(), 1);
    assert!(!list.raw.contains(b.split_once('=').unwrap().1));
    let other = sessions.iter().find(|s| s["current"] == false).unwrap()["id"].as_i64().unwrap();
    let del = app.send(req(Method::DELETE, &format!("/api/v1/sessions/{other}")).cookie(&a)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&b)).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn proxy_header_only_from_trusted_peers() {
    let app = app(&[("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "10.0.0.1/32")]).await;
    let trusted = app.send(get("/api/v1/auth/me").header("remote-user", "alice").peer("10.0.0.1:443")).await;
    assert_eq!(trusted.status, StatusCode::OK);
    assert_eq!(trusted.body, json!({ "kind": "proxy", "name": "alice", "role": "admin" }));

    let spoofed = app.send(get("/api/v1/auth/me").header("remote-user", "alice").peer("10.0.0.9:443")).await;
    assert_eq!(spoofed.status, StatusCode::UNAUTHORIZED);
    assert!(app.audit_actions().await.contains(&"proxy_header_rejected".to_owned()));

    let junk = app.send(get("/api/v1/auth/me").header("remote-user", "a b").peer("10.0.0.1:443")).await;
    assert_eq!(junk.status, StatusCode::UNAUTHORIZED);
    // Proxy users have no password to change.
    let pw = app
        .send(
            post("/api/v1/auth/password", json!({ "current_password": "x", "new_password": "y" }))
                .header("remote-user", "alice")
                .peer("10.0.0.1:443"),
        )
        .await;
    assert_eq!((pw.status, pw.code()), (StatusCode::FORBIDDEN, "not_a_local_user"));
}

#[tokio::test]
async fn proxy_header_is_ignored_in_local_mode() {
    let app = app_with_user(&[("PREDATARR_TRUSTED_PROXIES", "10.0.0.9/32")]).await;
    let r = app.send(get("/api/v1/auth/me").header("remote-user", "admin")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn errors_use_the_envelope_and_headers_are_hardened() {
    let app = app_with_user(&[]).await;
    let r = app.send(get("/api/v1/auth/me").header("x-request-id", "forged")).await;
    let request_id = r.headers["x-request-id"].to_str().unwrap();
    assert_ne!(request_id, "forged");
    assert_eq!(r.body["error"]["request_id"], request_id);
    assert_eq!(r.body["error"]["message"], "Authentication required.");
    assert_eq!(r.headers["content-type"], "application/json");
    assert_eq!(r.headers["cache-control"], "no-store");
    assert_eq!(r.headers["x-content-type-options"], "nosniff");
    assert_eq!(r.headers["referrer-policy"], "no-referrer");
    assert_eq!(r.headers["cross-origin-opener-policy"], "same-origin");
    // It would cover every port on the host, other plain-http services included (SPEC §8.2).
    assert!(r.headers.get("strict-transport-security").is_none(), "HSTS is deliberately not sent");
    let csp = r.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'"));

    // Framework rejections are enveloped too.
    let cookie = app.login().await;
    let bad_id = app.send(req(Method::DELETE, "/api/v1/api-keys/abc").cookie(&cookie)).await;
    assert_eq!(bad_id.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id.code(), "invalid_request");
    let not_json = app.send(post("/api/v1/auth/login", Value::Null).body("{".into())).await;
    assert_eq!(not_json.code(), "invalid_request");
}

#[tokio::test]
async fn request_bodies_are_capped() {
    let app = app_with_user(&[]).await;
    let big = json!({ "username": "admin", "password": "x".repeat(70 * 1024) });
    let r = app.send(post("/api/v1/auth/login", big)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.code(), "payload_too_large");

    // A configuration restore gets 4 MiB (tests/backup_api.rs), under the base path too; it still
    // needs credentials like everything else.
    let app = app_with_user(&[("PREDATARR_BASE_PATH", "/predatarr")]).await;
    let body = "x".repeat(100 * 1024);
    let sized =
        |path: &str| post(path, Value::Null).body(body.clone()).header("content-length", &body.len().to_string());
    assert_eq!(app.send(sized("/predatarr/api/v1/backup/config")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(sized("/predatarr/api/v1/targets")).await.status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// The *arr's webhook call carries no `Origin` and maybe no JSON type; under a base path it must
/// still reach its own credential check, not stop at the CSRF guard.
#[tokio::test]
async fn webhooks_pass_the_csrf_guard_under_a_base_path() {
    let app = app_with_user(&[("PREDATARR_BASE_PATH", "/predatarr")]).await;
    let hook = req(Method::POST, "/predatarr/hooks/1").without("origin").header("content-type", "text/plain");
    let r = app.send(hook.body("{}".to_owned())).await;
    assert_eq!((r.status, r.code()), (StatusCode::UNAUTHORIZED, "unauthorized"), "{}", r.raw);
    // Everything else under the base path is still guarded.
    let other = req(Method::POST, "/predatarr/api/v1/targets").without("origin");
    assert_eq!(app.send(other.body("{}".to_owned())).await.code(), "origin_rejected");
}

#[tokio::test]
async fn base_path_prefixes_everything() {
    let app = app_with_user(&[("PREDATARR_BASE_PATH", "/predatarr/")]).await;
    assert_eq!(app.send(get("/predatarr/api/v1/health")).await.status, StatusCode::OK);
    assert_eq!(app.send(get("/api/v1/health")).await.status, StatusCode::NOT_FOUND);
    let r = app.send(post("/predatarr/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await;
    assert!(r.headers["set-cookie"].to_str().unwrap().contains("Path=/predatarr;"));
}

fn sorted(mut v: Vec<(String, String)>) -> Vec<(String, String)> {
    v.sort();
    v
}

#[tokio::test]
async fn key_use_is_written_at_most_once_a_minute() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app.send(post("/api/v1/api-keys", json!({ "name": "poller" })).cookie(&cookie)).await;
    let key = created.body["key"].as_str().unwrap().to_owned();
    let id = created.body["id"].as_i64().unwrap();
    let used = || async {
        sqlx::query_scalar::<_, Option<i64>>("SELECT last_used_at FROM api_key WHERE id = ?")
            .bind(id)
            .fetch_one(&app.state.db)
            .await
            .unwrap()
    };
    assert_eq!(app.send(get("/api/v1/auth/me").header("x-api-key", &key)).await.status, StatusCode::OK);
    assert!(used().await.is_some(), "the first use is recorded");
    sqlx::query("UPDATE api_key SET last_used_at = 1 WHERE id = ?").bind(id).execute(&app.state.db).await.unwrap();
    for _ in 0..5 {
        assert_eq!(app.send(get("/api/v1/auth/me").header("x-api-key", &key)).await.status, StatusCode::OK);
    }
    assert_eq!(used().await, Some(1), "polling within the minute writes nothing");
}

#[tokio::test]
async fn a_rejected_proxy_header_is_audited_once_per_peer_and_period() {
    let app = app(&[("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "10.0.0.1/32")]).await;
    for peer in ["10.0.0.9:443", "10.0.0.9:444", "10.0.0.9:445", "10.0.0.8:443"] {
        let r = app.send(get("/api/v1/auth/me").header("remote-user", "alice").peer(peer)).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    }
    let rejected = app.audit_actions().await.into_iter().filter(|a| a == "proxy_header_rejected").count();
    assert_eq!(rejected, 2, "one row for each of the two peers");
}

#[tokio::test]
async fn wrong_hook_secrets_do_not_fill_the_login_throttle() {
    let app = app_with_user(&[]).await;
    for instance in 1..=20 {
        let r = app.send(req(Method::POST, &format!("/hooks/{instance}")).body("{}".to_owned())).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.raw);
    }
    assert_eq!(app.state.throttle.tracked(), 0);
    assert_eq!(app.state.key_throttle.tracked(), 20);
}
