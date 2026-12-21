//! SPEC §8.1: TOTP and recovery codes, from the setup to the sign-in.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::auth as db;
use predatarr::secrets::SecretKey;
use serde_json::{Value, json};

/// The code an authenticator app would show now for a base32 secret. Written here independently
/// of the module under test (RFC 6238). In the last 3 seconds of a step it first waits for the
/// next one: the server accepts one step either side, so a code of the previous step computed at
/// 29.9 s was refused once the request reached the server in the step after (CI run #101).
fn code_for(base32: &str, offset_steps: i64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() % 30_000;
    if ms >= 27_000 {
        std::thread::sleep(std::time::Duration::from_millis(30_050 - ms as u64));
    }
    let mut secret = Vec::new();
    let (mut buffer, mut bits) = (0u64, 0);
    for c in base32.bytes() {
        let value = if c.is_ascii_uppercase() { c - b'A' } else { c - b'2' + 26 };
        buffer = (buffer << 5) | u64::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            secret.push((buffer >> bits) as u8);
        }
    }
    let step = predatarr::now() / 30 + offset_steps;
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(&secret).unwrap();
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let at = usize::from(digest[19] & 15);
    let word = u32::from_be_bytes(digest[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", word % 1_000_000)
}

/// A signed-in admin with two-factor on: `(cookie, secret, recovery codes)`.
async fn enrolled(app: &TestApp) -> (String, String, Vec<String>) {
    let cookie = app.login().await;
    let (secret, _) = begin(app, &cookie).await;
    // The previous step, so the test's first sign-in has an unused code.
    let code = code_for(&secret, -1);
    let r = app.send(post("/api/v1/auth/2fa/enable", json!({ "code": code })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let codes = r.body["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect();
    (cookie, secret, codes)
}

async fn begin(app: &TestApp, cookie: &str) -> (String, Value) {
    let r = app.send(post("/api/v1/auth/2fa/setup", json!({ "password": PASSWORD })).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let body = r.body;
    (body["secret"].as_str().unwrap().to_owned(), body)
}

async fn challenge(app: &TestApp) -> String {
    let r = app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    assert!(r.headers.get("set-cookie").is_none(), "no session before the code");
    r.body["challenge"].as_str().unwrap().to_owned()
}

async fn answer(app: &TestApp, challenge: &str, code: &str) -> Resp {
    app.send(post("/api/v1/auth/login/2fa", json!({ "challenge": challenge, "code": code }))).await
}

#[tokio::test]
async fn a_setup_changes_nothing_until_a_code_proves_it() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let status = app.send(get("/api/v1/auth/2fa").cookie(&cookie)).await.body;
    assert_eq!(status["enabled"], false);

    let (secret, body) = begin(&app, &cookie).await;
    assert_eq!(secret.len(), 32);
    assert!(body["uri"].as_str().unwrap().contains(&format!("secret={secret}")));
    assert!(body["qr"].as_array().unwrap().len() > 20);
    // An unfinished setup does not ask for a code.
    assert_eq!(
        app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await.status,
        StatusCode::OK
    );

    let r = app.send(post("/api/v1/auth/2fa/enable", json!({ "code": "000000x" })).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "invalid_code"));
    assert_eq!(app.send(get("/api/v1/auth/2fa").cookie(&cookie)).await.body["enabled"], false);
}

#[tokio::test]
async fn setting_up_takes_the_password_and_a_local_user() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let r = app.send(post("/api/v1/auth/2fa/setup", json!({ "password": "wrong wrong wrong" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    let r = app.send(post("/api/v1/api-keys", json!({ "name": "script" })).cookie(&cookie)).await;
    let key = r.body["key"].as_str().unwrap().to_owned();
    let req = get("/api/v1/auth/2fa").header("x-api-key", &key);
    assert_eq!(app.send(req).await.code(), "not_a_local_user");
}

#[tokio::test]
async fn sign_in_takes_a_code_once() {
    let app = app_with_user(&[]).await;
    let (_, secret, _) = enrolled(&app).await;

    let c = challenge(&app).await;
    let code = code_for(&secret, 0);
    let r = answer(&app, &c, &code).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["name"], "admin");
    assert!(r.headers.get("set-cookie").is_some());
    let session = r.cookie();
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&session)).await.status, StatusCode::OK);

    // The challenge is gone with its session, and the same code does not work a second time.
    assert_eq!(answer(&app, &c, &code).await.code(), "two_factor_expired");
    let c = challenge(&app).await;
    assert_eq!(answer(&app, &c, &code).await.code(), "invalid_code");
    // A code from earlier than the last one used is no better.
    assert_eq!(answer(&app, &c, &code_for(&secret, -1)).await.code(), "invalid_code");
}

#[tokio::test]
async fn turning_it_on_signs_out_every_other_session() {
    let app = app_with_user(&[]).await;
    let other = app.login().await;
    let (cookie, ..) = enrolled(&app).await;
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&other)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&cookie)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_challenge_runs_out_and_cannot_be_made_up() {
    let app = app_with_user(&[]).await;
    let (_, secret, _) = enrolled(&app).await;
    assert_eq!(answer(&app, "made-up", &code_for(&secret, 0)).await.code(), "two_factor_expired");

    let c = challenge(&app).await;
    sqlx::query("UPDATE login_challenge SET expires_at = 1").execute(&app.state.db).await.unwrap();
    assert_eq!(answer(&app, &c, &code_for(&secret, 0)).await.code(), "two_factor_expired");
    db::purge_two_factor(&app.state.db, predatarr::now(), 0).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM login_challenge").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn recovery_codes_work_once_however_they_are_typed() {
    let app = app_with_user(&[]).await;
    let (cookie, _, codes) = enrolled(&app).await;
    assert_eq!(codes.len(), 10);
    assert_eq!(app.send(get("/api/v1/auth/2fa").cookie(&cookie)).await.body["recovery_codes_left"], 10);

    let c = challenge(&app).await;
    let r = answer(&app, &c, &codes[3].to_lowercase().replace('-', " ")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(app.send(get("/api/v1/auth/2fa").cookie(&cookie)).await.body["recovery_codes_left"], 9);

    let c = challenge(&app).await;
    assert_eq!(answer(&app, &c, &codes[3]).await.code(), "invalid_code");
    let audit: Vec<String> = sqlx::query_scalar("SELECT action FROM audit").fetch_all(&app.state.db).await.unwrap();
    assert!(audit.iter().any(|a| a == "recovery_code_used"));
}

#[tokio::test]
async fn nothing_secret_is_stored_in_the_clear() {
    let app = app_with_user(&[]).await;
    let (_, secret, codes) = enrolled(&app).await;
    let (stored, tag): (Vec<u8>, String) = sqlx::query_as(
        "SELECT t.secret, c.code_tag FROM user_totp t JOIN user_recovery_code c ON c.user_id = t.user_id LIMIT 1",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(&secret));
    assert_eq!(tag.len(), 64);
    assert!(codes.iter().all(|c| !tag.contains(&c.replace('-', ""))));
    // The sealed secret is bound to its user and to this instance's key.
    let other = SecretKey::from_bytes([1; 32]);
    assert!(other.decrypt(&stored, b"user_totp:1").is_err());
    assert!(app.state.key.decrypt(&stored, b"user_totp:2").is_err());
    assert!(app.state.key.decrypt(&stored, b"user_totp:1").is_ok());
}

#[tokio::test]
async fn wrong_codes_lock_the_account_from_any_address() {
    let app = app_with_user(&[]).await;
    let (_, secret, codes) = enrolled(&app).await;
    let c = challenge(&app).await;
    for attempt in 0..5 {
        let peer = format!("10.0.{attempt}.1:50000");
        let r = app.send(post("/api/v1/auth/login/2fa", json!({ "challenge": c, "code": "000000" })).peer(&peer)).await;
        assert_eq!(r.code(), "invalid_code", "{attempt}");
    }
    // Locked for everyone now, the right code and a recovery code included.
    let right = json!({ "challenge": c, "code": code_for(&secret, 0) });
    let r = post("/api/v1/auth/login/2fa", right).peer("10.0.9.1:50000");
    assert_eq!(app.send(r).await.status, StatusCode::TOO_MANY_REQUESTS);
    let r = post("/api/v1/auth/login/2fa", json!({ "challenge": c, "code": codes[0] })).peer("10.0.9.2:50000");
    assert_eq!(app.send(r).await.status, StatusCode::TOO_MANY_REQUESTS);
    let locked: Vec<String> = sqlx::query_scalar("SELECT action FROM audit WHERE action = 'two_factor_locked'")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(locked.len(), 1);
    // A right password does not lift it; time does.
    let c = challenge(&app).await;
    assert_eq!(answer(&app, &c, &code_for(&secret, 0)).await.status, StatusCode::TOO_MANY_REQUESTS);
    sqlx::query("UPDATE user_totp SET locked_until = 0").execute(&app.state.db).await.unwrap();
    assert_eq!(answer(&app, &c, &code_for(&secret, 0)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_parallel_burst_gets_no_more_guesses_than_a_slow_one() {
    let app = app_with_user(&[]).await;
    let (_, secret, _) = enrolled(&app).await;
    let c = challenge(&app).await;
    // Each from its own address, past the per-address throttle.
    let guesses = (0..40).map(|n| {
        let r = post("/api/v1/auth/login/2fa", json!({ "challenge": c, "code": "000000" }));
        app.send(r.peer(&format!("10.1.{n}.1:50000")))
    });
    let answers = futures_util::future::join_all(guesses).await;
    let judged = answers.iter().filter(|r| r.status != StatusCode::TOO_MANY_REQUESTS).count();
    assert_eq!(judged, 5);
    let right = post("/api/v1/auth/login/2fa", json!({ "challenge": c, "code": code_for(&secret, 0) }));
    assert_eq!(app.send(right.peer("10.2.0.1:50000")).await.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_right_code_as_the_last_guess_opens_and_lifts_the_count() {
    let app = app_with_user(&[]).await;
    let (_, secret, _) = enrolled(&app).await;
    let c = challenge(&app).await;
    for attempt in 0..4 {
        let r = post("/api/v1/auth/login/2fa", json!({ "challenge": c, "code": "000000" }));
        assert_eq!(app.send(r.peer(&format!("10.0.{attempt}.1:50000"))).await.code(), "invalid_code");
    }
    assert_eq!(answer(&app, &c, &code_for(&secret, 0)).await.status, StatusCode::OK);
    let row: (i64, i64) =
        sqlx::query_as("SELECT failed, locked_until FROM user_totp").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(row, (0, 0));
}

#[tokio::test]
async fn turning_it_off_and_new_recovery_codes_take_password_and_code() {
    let app = app_with_user(&[]).await;
    let (cookie, secret, codes) = enrolled(&app).await;

    let wrong = json!({ "password": "wrong wrong wrong", "code": code_for(&secret, 0) });
    let r = app.send(post("/api/v1/auth/2fa/disable", wrong).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "invalid_credentials"));
    let wrong = json!({ "password": PASSWORD, "code": "000000" });
    let r = app.send(post("/api/v1/auth/2fa/disable", wrong).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "invalid_code"));

    let body = json!({ "password": PASSWORD, "code": codes[0] });
    let r = app.send(post("/api/v1/auth/2fa/recovery-codes", body).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let fresh: Vec<String> =
        r.body["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect();
    assert_eq!(fresh.len(), 10);
    let c = challenge(&app).await;
    assert_eq!(answer(&app, &c, &codes[1]).await.code(), "invalid_code", "the old set is gone");

    let body = json!({ "password": PASSWORD, "code": code_for(&secret, 0) });
    assert_eq!(app.send(post("/api/v1/auth/2fa/disable", body).cookie(&cookie)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await.status,
        StatusCode::OK
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM user_recovery_code").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn a_second_setup_cannot_replace_an_enabled_secret() {
    let app = app_with_user(&[]).await;
    let (cookie, ..) = enrolled(&app).await;
    let r = app.send(post("/api/v1/auth/2fa/setup", json!({ "password": PASSWORD })).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "two_factor_on"));
}

/// Two tabs: the code is for the first setup's secret, and the second setup replaces that secret
/// while the code is checked. The replaced secret must not be turned on, or the app the user
/// scanned never matches again.
#[tokio::test]
async fn a_code_for_a_replaced_setup_turns_nothing_on() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    app.add_user("admin", PASSWORD).await;
    let cookie = app.login().await;
    let (first, _) = begin(&app, &cookie).await;
    // Holding the write lock parks the enable after its check, right before it writes.
    let mut tx = predatarr::db::begin_write(&app.state.db).await.unwrap();
    let enable = app.send(post("/api/v1/auth/2fa/enable", json!({ "code": code_for(&first, 0) })).cookie(&cookie));
    let replace = async {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        sqlx::query("UPDATE user_totp SET secret = x'00'").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let (r, ()) = tokio::join!(enable, replace);
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "two_factor_no_setup"), "{}", r.raw);
    let on: Option<i64> =
        sqlx::query_scalar("SELECT enabled_at FROM user_totp").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(on, None, "the replaced secret stays off");
}

#[tokio::test]
async fn a_password_change_during_the_check_starts_no_challenge() {
    // On a file: readers then pass a held write lock, which only the sign-in's write waits for.
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    app.add_user("admin", PASSWORD).await;
    enrolled(&app).await;
    // Holding the write lock parks the sign-in right before it stores its challenge.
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
        sqlx::query("DELETE FROM login_challenge").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let (r, ()) = tokio::join!(sign_in, change);
    assert_eq!((r.status, r.code()), (StatusCode::UNAUTHORIZED, "invalid_credentials"), "{}", r.raw);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM login_challenge").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0, "no challenge outlives the old password");
}

#[tokio::test]
async fn a_new_password_ends_sign_ins_waiting_for_a_code() {
    let app = app_with_user(&[]).await;
    let (cookie, secret, codes) = enrolled(&app).await;

    // Someone with the old password got as far as the code; the owner then changes it.
    let c = challenge(&app).await;
    let change = json!({ "current_password": PASSWORD, "new_password": "a brand new passphrase" });
    let r = app.send(post("/api/v1/auth/password", change).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(answer(&app, &c, &code_for(&secret, 0)).await.code(), "two_factor_expired");

    // The same when an admin resets it from the users list.
    let r = app
        .send(post("/api/v1/auth/login", json!({ "username": "admin", "password": "a brand new passphrase" })))
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    let c = r.body["challenge"].as_str().unwrap().to_owned();
    let id: i64 =
        sqlx::query_scalar(r#"SELECT id FROM "user" WHERE username = 'admin'"#).fetch_one(&app.state.db).await.unwrap();
    let reset = json!({ "password": "yet another passphrase" });
    let r = app.send(patch(&format!("/api/v1/users/{id}"), reset).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(answer(&app, &c, &codes[0]).await.code(), "two_factor_expired");
}
