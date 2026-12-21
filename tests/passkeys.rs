//! SPEC §8.1, passkeys: added with the password, used to sign in without it, and refused in every
//! way an answer can be wrong. The authenticator is `testutil::passkey`, which signs for real.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::testutil::passkey::{Authenticator, Kind};
use predatarr::webauthn::{b64, unb64};
use serde_json::{Value, json};

/// The site name of the test origin.
fn rp() -> String {
    ORIGIN.split("://").nth(1).unwrap().split(':').next().unwrap().to_owned()
}

fn bytes(v: &Value) -> Vec<u8> {
    unb64(v.as_str().unwrap(), 2048).unwrap()
}

async fn register_options(app: &TestApp, cookie: &str, body: Value) -> Resp {
    app.send(post("/api/v1/auth/passkeys/register/options", body).cookie(cookie)).await
}

/// Add `auth` as a passkey of the signed-in admin.
async fn add(app: &TestApp, cookie: &str, auth: &Authenticator, name: &str) -> Resp {
    let options = register_options(app, cookie, json!({ "password": PASSWORD })).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.raw);
    assert_eq!(options.body["rp"]["id"], rp().as_str());
    let made = auth.create(&bytes(&options.body["challenge"]), ORIGIN, &rp());
    app.send(
        post(
            "/api/v1/auth/passkeys/register",
            json!({ "name": name, "client_data_json": b64(&made.client_data_json),
                    "attestation_object": b64(&made.attestation_object) }),
        )
        .cookie(cookie),
    )
    .await
}

async fn login_challenge(app: &TestApp) -> Vec<u8> {
    let r = app.send(post("/api/v1/auth/passkeys/login/options", json!({}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["rp_id"], rp().as_str());
    assert!(r.body.get("allow").is_none() && r.body.get("user").is_none(), "names nobody: {}", r.raw);
    bytes(&r.body["challenge"])
}

fn login_body(auth: &mut Authenticator, challenge: &[u8], origin: &str, rp: &str) -> Value {
    let got = auth.get(challenge, origin, rp);
    json!({ "credential_id": b64(&auth.credential_id), "client_data_json": b64(&got.client_data_json),
            "authenticator_data": b64(&got.authenticator_data), "signature": b64(&got.signature) })
}

async fn sign_in(app: &TestApp, auth: &mut Authenticator) -> Resp {
    let challenge = login_challenge(app).await;
    app.send(post("/api/v1/auth/passkeys/login", login_body(auth, &challenge, ORIGIN, &rp()))).await
}

#[tokio::test]
async fn a_passkey_is_added_with_the_password_and_signs_in_without_it() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for kind in [Kind::Es256, Kind::Ed25519] {
        let mut auth = Authenticator::new(kind);
        let added = add(&app, &cookie, &auth, "  Laptop  ").await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.raw);
        assert_eq!((added.body["name"].clone(), added.body["rp_id"].clone()), (json!("Laptop"), json!(rp())));
        assert_eq!(added.body["last_used_at"], Value::Null);

        let r = sign_in(&app, &mut auth).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        assert_eq!(r.body["name"], "admin");
        let session = r.cookie();
        let me = app.send(get("/api/v1/auth/me").cookie(&session)).await;
        assert_eq!(me.status, StatusCode::OK);
        let listed = app.send(get("/api/v1/auth/passkeys").cookie(&session)).await;
        let mine = listed.body.as_array().unwrap().iter().find(|p| p["id"] == added.body["id"]).unwrap().clone();
        assert!(mine["last_used_at"].as_i64().is_some(), "{mine}");
        // The same passkey again: every sign-in takes a fresh challenge and a risen counter.
        assert_eq!(sign_in(&app, &mut auth).await.status, StatusCode::OK);
    }
    let actions = app.audit_actions().await;
    assert!(actions.iter().filter(|a| *a == "passkey_added").count() == 2, "{actions:?}");
    let detail: String =
        sqlx::query_scalar("SELECT detail_json FROM audit WHERE action = 'login' ORDER BY id DESC LIMIT 1")
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(detail.contains(r#""second_factor":"passkey""#), "{detail}");
    let users = app.send(get("/api/v1/users").cookie(&cookie)).await;
    assert_eq!(users.body[0]["passkeys"], 2, "{}", users.raw);
}

#[tokio::test]
async fn adding_takes_the_password_and_the_code_and_a_fresh_challenge() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let wrong = register_options(&app, &cookie, json!({ "password": "not the password" })).await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN, "{}", wrong.raw);
    assert_eq!(
        app.send(post("/api/v1/auth/passkeys/register/options", json!({ "password": PASSWORD }))).await.status,
        StatusCode::UNAUTHORIZED
    );

    // A challenge issued for a sign-in, or to another user, adds nothing.
    let auth = Authenticator::new(Kind::Es256);
    let other = login_challenge(&app).await;
    let made = auth.create(&other, ORIGIN, &rp());
    let body = |made: &predatarr::testutil::passkey::Made| {
        json!({ "name": "x", "client_data_json": b64(&made.client_data_json),
                "attestation_object": b64(&made.attestation_object) })
    };
    let r = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&cookie)).await;
    assert_eq!(r.code(), "two_factor_expired", "{}", r.raw);
    app.add_user("bob", PASSWORD).await;
    let bob = app.login_as("bob", PASSWORD).await;
    let options = register_options(&app, &cookie, json!({ "password": PASSWORD })).await;
    let made = auth.create(&bytes(&options.body["challenge"]), ORIGIN, &rp());
    let r = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&bob)).await;
    assert_eq!(r.code(), "two_factor_expired", "admin's challenge in bob's session: {}", r.raw);
    // Used by its owner it works once, and the same answer never twice.
    let r = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let again = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&cookie)).await;
    assert_eq!(again.code(), "two_factor_expired", "{}", again.raw);
    // The authenticator is told which credentials exist, and the same one is not stored twice.
    let options = register_options(&app, &cookie, json!({ "password": PASSWORD })).await;
    assert_eq!(options.body["exclude"], json!([b64(&auth.credential_id)]));
    let made = auth.create(&bytes(&options.body["challenge"]), ORIGIN, &rp());
    let dup = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&cookie)).await;
    assert_eq!((dup.status, dup.code()), (StatusCode::CONFLICT, "passkey_exists"), "{}", dup.raw);

    // Made for another site, at another origin, or without the user verified: not added.
    for (origin, rp_id, flags) in
        [("https://evil.example", rp(), 0x05), (ORIGIN, "evil.example".to_owned(), 0x05), (ORIGIN, rp(), 0x01)]
    {
        let mut fresh = Authenticator::new(Kind::Es256);
        fresh.flags = flags;
        let options = register_options(&app, &cookie, json!({ "password": PASSWORD })).await;
        let made = fresh.create(&bytes(&options.body["challenge"]), origin, &rp_id);
        let r = app.send(post("/api/v1/auth/passkeys/register", body(&made)).cookie(&cookie)).await;
        assert_eq!(
            (r.status, r.code()),
            (StatusCode::BAD_REQUEST, "passkey_rejected"),
            "{origin} {rp_id} {flags}: {}",
            r.raw
        );
    }
    let listed = app.send(get("/api/v1/auth/passkeys").cookie(&cookie)).await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1, "{}", listed.raw);
}

#[tokio::test]
async fn a_sign_in_answer_that_is_wrong_in_any_way_opens_nothing() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut auth = Authenticator::new(Kind::Es256);
    assert_eq!(add(&app, &cookie, &auth, "Key").await.status, StatusCode::CREATED);
    let refused = |r: &Resp| {
        assert_eq!((r.status, r.code()), (StatusCode::UNAUTHORIZED, "invalid_passkey"), "{}", r.raw);
        assert!(r.headers.get("set-cookie").is_none());
    };
    // Each from another address, so the throttle of one does not hide the next refusal.
    let send =
        |n: u8, body: Value| app.send(post("/api/v1/auth/passkeys/login", body).peer(&format!("203.0.113.{n}:5000")));

    // A challenge predatarr never issued, one that ran out, and one of another purpose.
    refused(&send(1, login_body(&mut auth, &[7; 40], ORIGIN, &rp())).await);
    let c = login_challenge(&app).await;
    let mut stale = c.clone();
    stale[16..24].copy_from_slice(&1_i64.to_be_bytes());
    refused(&send(2, login_body(&mut auth, &stale, ORIGIN, &rp())).await);
    let options = register_options(&app, &cookie, json!({ "password": PASSWORD })).await;
    refused(&send(3, login_body(&mut auth, &bytes(&options.body["challenge"]), ORIGIN, &rp())).await);
    // Signed for another origin or site, by an authenticator nobody added, or with a bent signature.
    refused(&send(4, login_body(&mut auth, &c, "https://evil.example", &rp())).await);
    refused(&send(5, login_body(&mut auth, &c, ORIGIN, "evil.example")).await);
    refused(&send(6, login_body(&mut Authenticator::new(Kind::Es256), &c, ORIGIN, &rp())).await);
    let mut bent = login_body(&mut auth, &c, ORIGIN, &rp());
    let mut sig = bytes(&bent["signature"]);
    sig[10] ^= 1;
    bent["signature"] = json!(b64(&sig));
    refused(&send(7, bent).await);
    // Someone else's user handle, the user not verified, fields that are no base64.
    let mut other_user = login_body(&mut auth, &c, ORIGIN, &rp());
    other_user["user_handle"] = json!(b64(&99_i64.to_be_bytes()));
    refused(&send(8, other_user).await);
    auth.flags = 0x01;
    refused(&send(9, login_body(&mut auth, &c, ORIGIN, &rp())).await);
    auth.flags = 0x05;
    let mut junk = login_body(&mut auth, &c, ORIGIN, &rp());
    junk["authenticator_data"] = json!("***");
    refused(&send(10, junk).await);

    // After all that the challenge is still good once, with the right user handle, and then spent.
    let mut good = login_body(&mut auth, &c, ORIGIN, &rp());
    good["user_handle"] = json!(b64(&1_i64.to_be_bytes()));
    let ok = send(11, good.clone()).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    refused(&send(12, good).await);
    // A copy of the authenticator answering with an old counter is refused; the real one goes on.
    let c = login_challenge(&app).await;
    let counter = auth.counter;
    auth.counter = 1;
    refused(&send(13, login_body(&mut auth, &c, ORIGIN, &rp())).await);
    auth.counter = counter;
    assert_eq!(sign_in(&app, &mut auth).await.status, StatusCode::OK);
    assert!(app.audit_actions().await.iter().any(|a| a == "passkey_login_failed"));
}

#[tokio::test]
async fn repeated_failures_lock_passkey_sign_in_for_the_address_only() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut auth = Authenticator::new(Kind::Es256);
    assert_eq!(add(&app, &cookie, &auth, "Key").await.status, StatusCode::CREATED);
    let mut stranger = Authenticator::new(Kind::Es256);
    let mut last = StatusCode::OK;
    for _ in 0..8 {
        let c = login_challenge(&app).await;
        last = app.send(post("/api/v1/auth/passkeys/login", login_body(&mut stranger, &c, ORIGIN, &rp()))).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // The real passkey is locked out from that address too, not from another, and the password works.
    assert_eq!(sign_in(&app, &mut auth).await.status, StatusCode::TOO_MANY_REQUESTS);
    let c = login_challenge(&app).await;
    let elsewhere = app
        .send(post("/api/v1/auth/passkeys/login", login_body(&mut auth, &c, ORIGIN, &rp())).peer("203.0.113.50:5000"))
        .await;
    assert_eq!(elsewhere.status, StatusCode::OK, "{}", elsewhere.raw);
    app.login().await;
}

#[tokio::test]
async fn passkeys_are_renamed_removed_and_reset_and_go_with_their_user() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    app.add_user("bob", PASSWORD).await;
    let bob = app.login_as("bob", PASSWORD).await;
    let mut mine = Authenticator::new(Kind::Es256);
    let mut bobs = Authenticator::new(Kind::Ed25519);
    let id = add(&app, &cookie, &mine, "Mine").await.body["id"].as_i64().unwrap();
    // bob's own challenge, so the helper's admin password check is not what is tested here.
    let options = register_options(&app, &bob, json!({ "password": PASSWORD })).await;
    let made = bobs.create(&bytes(&options.body["challenge"]), ORIGIN, &rp());
    let added = app
        .send(
            post(
                "/api/v1/auth/passkeys/register",
                json!({ "name": "Bob's", "client_data_json": b64(&made.client_data_json),
                        "attestation_object": b64(&made.attestation_object) }),
            )
            .cookie(&bob),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.raw);
    let bob_key = added.body["id"].as_i64().unwrap();
    let signed = sign_in(&app, &mut bobs).await;
    assert_eq!(signed.body["name"], "bob", "a passkey signs in its own user: {}", signed.raw);

    // Nobody touches another user's passkey; names are validated.
    let r =
        app.send(patch(&format!("/api/v1/auth/passkeys/{bob_key}"), json!({ "name": "Stolen" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = app.send(req(Method::DELETE, &format!("/api/v1/auth/passkeys/{bob_key}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    for bad in ["", "   ", &"x".repeat(65), "a\u{7}b"] {
        let r = app.send(patch(&format!("/api/v1/auth/passkeys/{id}"), json!({ "name": bad })).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad:?}");
    }
    let r = app.send(patch(&format!("/api/v1/auth/passkeys/{id}"), json!({ "name": "Phone" })).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    let listed = app.send(get("/api/v1/auth/passkeys").cookie(&cookie)).await;
    assert_eq!(listed.body, json!([listed.body[0].clone()]), "only the caller's own");
    assert_eq!(listed.body[0]["name"], "Phone");

    // Removed, it signs nobody in.
    let r = app.send(req(Method::DELETE, &format!("/api/v1/auth/passkeys/{id}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(sign_in(&app, &mut mine).await.status, StatusCode::UNAUTHORIZED);
    // An admin resets another user's; deleting a user takes theirs along.
    let users = app.send(get("/api/v1/users").cookie(&cookie)).await;
    let bob_id =
        users.body.as_array().unwrap().iter().find(|u| u["username"] == "bob").unwrap()["id"].as_i64().unwrap();
    let r = app
        .send(req(Method::DELETE, &format!("/api/v1/users/{bob_id}/passkeys")).body("{}".into()).cookie(&cookie))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(sign_in(&app, &mut bobs).await.status, StatusCode::UNAUTHORIZED);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM passkey").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0);
    let actions = app.audit_actions().await;
    for want in ["passkey_renamed", "passkey_removed", "passkeys_reset"] {
        assert!(actions.iter().any(|a| a == want), "{want}: {actions:?}");
    }
}

#[tokio::test]
async fn an_address_is_no_site_name_and_api_keys_have_no_passkeys() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    // Opened by address: the browser would refuse, so predatarr says why first.
    for (host, origin) in [("192.168.1.100:9797", "https://192.168.1.100:9797"), ("[::1]:9797", "https://[::1]:9797")] {
        let r = app
            .send(post("/api/v1/auth/passkeys/login/options", json!({})).header("host", host).header("origin", origin))
            .await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "passkeys_need_name"), "{host}: {}", r.raw);
    }
    let key = app.send(post("/api/v1/api-keys", json!({ "name": "k" })).cookie(&cookie)).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.raw);
    let token = key.body["key"].as_str().unwrap();
    let r = app.send(get("/api/v1/auth/passkeys").header("x-api-key", token)).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "not_a_local_user"), "{}", r.raw);
}

#[tokio::test]
async fn with_two_factor_on_adding_takes_a_code_and_a_passkey_sign_in_takes_none() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let setup = app.send(post("/api/v1/auth/2fa/setup", json!({ "password": PASSWORD })).cookie(&cookie)).await;
    let secret = setup.body["secret"].as_str().unwrap().to_owned();
    let enable = app.send(post("/api/v1/auth/2fa/enable", json!({ "code": totp(&secret, -1) })).cookie(&cookie)).await;
    assert_eq!(enable.status, StatusCode::OK, "{}", enable.raw);
    let recovery = enable.body["recovery_codes"][0].as_str().unwrap().to_owned();

    let no_code = register_options(&app, &cookie, json!({ "password": PASSWORD })).await;
    assert_eq!((no_code.status, no_code.code()), (StatusCode::FORBIDDEN, "invalid_code"), "{}", no_code.raw);
    let wrong = register_options(&app, &cookie, json!({ "password": PASSWORD, "code": "000000" })).await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN, "{}", wrong.raw);
    let options = register_options(&app, &cookie, json!({ "password": PASSWORD, "code": recovery })).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.raw);
    let mut auth = Authenticator::new(Kind::Es256);
    let made = auth.create(&bytes(&options.body["challenge"]), ORIGIN, &rp());
    let added = app
        .send(
            post(
                "/api/v1/auth/passkeys/register",
                json!({ "name": "Key", "client_data_json": b64(&made.client_data_json),
                        "attestation_object": b64(&made.attestation_object) }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.raw);
    // The password alone still stops at the code; the passkey opens the session by itself.
    let password = app.send(post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD }))).await;
    assert_eq!(password.status, StatusCode::ACCEPTED);
    let r = sign_in(&app, &mut auth).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&r.cookie())).await.status, StatusCode::OK);
}

/// The code an authenticator app shows for a base32 secret, `offset` steps from now (RFC 6238).
fn totp(base32: &str, offset: i64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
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
    let step = predatarr::now() / 30 + offset;
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(&secret).unwrap();
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let at = usize::from(digest[19] & 15);
    let word = u32::from_be_bytes(digest[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", word % 1_000_000)
}
