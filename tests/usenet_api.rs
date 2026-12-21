//! `/api/v1/usenet/*`: provider settings and the connection guide (docs/specs/streaming.md §6.4).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::secrets::SecretKey;
use predatarr::usenet::mock::{MockServer, serve_tls};
use serde_json::{Value, json};

const BASE: &str = "/api/v1/usenet/providers";

struct Ctx {
    app: TestApp,
    cookie: String,
}

impl Ctx {
    async fn new() -> Self {
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        Self { app, cookie }
    }

    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        self.app.send(post(path, body).cookie(&self.cookie)).await
    }

    async fn patch(&self, path: &str, body: Value) -> Resp {
        self.app.send(patch(path, body).cookie(&self.cookie)).await
    }

    async fn delete(&self, path: &str) -> Resp {
        self.app.send(req(Method::DELETE, path).cookie(&self.cookie)).await
    }

    async fn create(&self, body: Value) -> Resp {
        self.post(BASE, body).await
    }
}

fn provider(name: &str) -> Value {
    json!({ "name": name, "host": "news.example.com", "username": "alice", "password": "s3cret-pw" })
}

#[tokio::test]
async fn every_endpoint_needs_a_login() {
    let app = app_with_user(&[]).await;
    for r in [
        get(BASE),
        get("/api/v1/usenet/guide"),
        post(BASE, provider("a")),
        post("/api/v1/usenet/providers/1/test", json!({})),
    ] {
        assert_eq!(app.send(r).await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(app.send(patch("/api/v1/usenet/providers/1", json!({}))).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(req(Method::DELETE, "/api/v1/usenet/providers/1")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_provider_is_created_listed_changed_and_deleted_without_ever_returning_the_password() {
    let c = Ctx::new().await;
    assert_eq!(c.get(BASE).await.body, json!([]));

    let r = c.create(provider("Main")).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(
        (r.body["name"].as_str(), r.body["host"].as_str(), r.body["port"].as_i64(), r.body["max_connections"].as_i64()),
        (Some("Main"), Some("news.example.com"), Some(563), Some(8))
    );
    assert_eq!(
        (r.body["pipeline_depth"].as_i64(), r.body["priority"].as_i64(), r.body["enabled"].as_bool()),
        (Some(2), Some(0), Some(true))
    );
    assert_eq!((r.body["has_password"].as_bool(), r.body["has_ca"].as_bool()), (Some(true), Some(false)));
    assert!(r.body.get("password").is_none() && !r.raw.contains("s3cret-pw"));

    // The password is stored sealed under its own id.
    let enc: Vec<u8> = sqlx::query_scalar("SELECT password_enc FROM usenet_provider WHERE id = ?")
        .bind(id)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    assert!(!enc.windows(9).any(|w| w == b"s3cret-pw"));
    let key = SecretKey::from_bytes([0; 32]);
    assert_eq!(&key.decrypt(&enc, format!("usenet_provider:{id}:password").as_bytes()).unwrap()[..], b"s3cret-pw");
    assert!(key.decrypt(&enc, b"usenet_provider:999:password").is_err(), "bound to its row");

    let list = c.get(BASE).await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert!(!list.raw.contains("s3cret-pw"));

    // Changing unrelated fields keeps the password; the same password is what test would use.
    let r = c
        .patch(
            &format!("{BASE}/{id}"),
            json!({ "max_connections": 20, "priority": 1, "enabled": false, "pipeline_depth": 4 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (
            r.body["max_connections"].as_i64(),
            r.body["priority"].as_i64(),
            r.body["enabled"].as_bool(),
            r.body["pipeline_depth"].as_i64()
        ),
        (Some(20), Some(1), Some(false), Some(4))
    );
    let enc2: Vec<u8> = sqlx::query_scalar("SELECT password_enc FROM usenet_provider WHERE id = ?")
        .bind(id)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(enc, enc2, "the stored password is untouched");

    // A new password replaces it.
    let r = c.patch(&format!("{BASE}/{id}"), json!({ "password": "another-pw" })).await;
    assert_eq!(r.status, StatusCode::OK);
    let enc3: Vec<u8> = sqlx::query_scalar("SELECT password_enc FROM usenet_provider WHERE id = ?")
        .bind(id)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(&key.decrypt(&enc3, format!("usenet_provider:{id}:password").as_bytes()).unwrap()[..], b"another-pw");

    assert_eq!(c.delete(&format!("{BASE}/{id}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(c.delete(&format!("{BASE}/{id}")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(c.patch(&format!("{BASE}/{id}"), json!({ "enabled": true })).await.status, StatusCode::NOT_FOUND);
    assert_eq!(c.get(BASE).await.body, json!([]));

    let audit = c.app.audit_actions().await;
    for a in ["usenet_provider_created", "usenet_provider_updated", "usenet_provider_deleted"] {
        assert!(audit.iter().any(|x| x == a), "{a} in {audit:?}");
    }
    let details: Vec<String> =
        sqlx::query_scalar("SELECT detail_json FROM audit").fetch_all(&c.app.state.db).await.unwrap();
    assert!(
        details.iter().all(|d| !d.contains("s3cret-pw") && !d.contains("another-pw")),
        "no password in the audit log"
    );
}

#[tokio::test]
async fn invalid_input_is_rejected() {
    let c = Ctx::new().await;
    let bad = |patch: Value| {
        let mut p = provider("x");
        for (k, v) in patch.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    for body in [
        bad(json!({ "name": "" })),
        bad(json!({ "name": "a\nb" })),
        bad(json!({ "host": "https://news.example.com" })),
        bad(json!({ "host": "news.example.com:563" })),
        bad(json!({ "host": "" })),
        bad(json!({ "port": 0 })),
        bad(json!({ "port": 70000 })),
        bad(json!({ "username": "" })),
        bad(json!({ "username": "a\r\nQUIT" })),
        bad(json!({ "password": "" })),
        bad(json!({ "password": "x".repeat(257) })),
        bad(json!({ "max_connections": 0 })),
        bad(json!({ "max_connections": 101 })),
        bad(json!({ "pipeline_depth": 5 })),
        bad(json!({ "priority": 2 })),
        bad(json!({ "ca_pem": "not a certificate" })),
        bad(json!({ "unknown_field": 1 })),
        json!({ "name": "no host" }),
    ] {
        let r = c.create(body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body} -> {}", r.raw);
        assert!(!r.raw.contains("s3cret-pw"));
    }
    // A body over the API-wide 64 KiB limit never reaches validation.
    assert_eq!(c.create(bad(json!({ "ca_pem": "a".repeat(70_000) }))).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(c.get(BASE).await.body, json!([]), "nothing was stored");

    let id = c.create(provider("one")).await.body["id"].as_i64().unwrap();
    assert_eq!(c.create(provider("one")).await.status, StatusCode::CONFLICT);
    let other = c.create(provider("two")).await.body["id"].as_i64().unwrap();
    let r = c.patch(&format!("{BASE}/{other}"), json!({ "name": "one" })).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "name_taken"));
    assert_eq!(
        c.patch(&format!("{BASE}/{id}"), json!({ "name": "one" })).await.status,
        StatusCode::OK,
        "its own name is fine"
    );
    for patch in [
        json!({ "port": 0 }),
        json!({ "host": "bad host" }),
        json!({ "max_connections": 500 }),
        json!({ "ca_pem": "junk" }),
    ] {
        assert_eq!(c.patch(&format!("{BASE}/{id}"), patch).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(c.patch(&format!("{BASE}/0"), json!({})).await.status, StatusCode::NOT_FOUND);
    assert_eq!(c.patch(&format!("{BASE}/-3"), json!({})).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_stored_password_does_not_follow_the_account_to_another_server() {
    let c = Ctx::new().await;
    let id = c.create(provider("Main")).await.body["id"].as_i64().unwrap();
    for patch in [json!({ "host": "other.example.com" }), json!({ "port": 119 }), json!({ "username": "mallory" })] {
        let r = c.patch(&format!("{BASE}/{id}"), patch).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "password_required"), "{}", r.raw);
    }
    let r = c.patch(&format!("{BASE}/{id}"), json!({ "host": "other.example.com", "password": "new-pw" })).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["host"], "other.example.com");
}

#[tokio::test]
async fn the_ca_certificate_is_set_kept_and_removed() {
    let c = Ctx::new().await;
    let (cert, _) = predatarr::tls::generate(&["x.test".to_owned()]).unwrap();
    let r = c
        .create(json!({ "name": "pem", "host": "news.example.com", "username": "u", "password": "p", "ca_pem": cert }))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(r.body["has_ca"], true);
    assert!(!r.raw.contains("BEGIN CERTIFICATE"));
    assert_eq!(
        c.patch(&format!("{BASE}/{id}"), json!({ "enabled": false })).await.body["has_ca"],
        true,
        "absent keeps it"
    );
    assert_eq!(
        c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": null })).await.body["has_ca"],
        false,
        "null removes it"
    );
    // A new CA vouches for whoever holds its key: the stored password does not follow it.
    let r = c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": cert })).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "password_required"), "{}", r.raw);
    let (other, _) = predatarr::tls::generate(&["y.test".to_owned()]).unwrap();
    let r = c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": other, "password": "p" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let r = c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": cert })).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, "password_required"), "a swapped CA too");
    assert_eq!(
        c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": other, "name": "pem2" })).await.body["has_ca"],
        true,
        "the same CA again needs nothing"
    );
    assert_eq!(
        c.patch(&format!("{BASE}/{id}"), json!({ "ca_pem": "" })).await.body["has_ca"],
        false,
        "empty removes it too"
    );
}

#[tokio::test]
async fn the_test_endpoint_logs_in_over_verified_tls_and_reports_failures_in_words() {
    let c = Ctx::new().await;
    let mock = MockServer::new();
    mock.require_auth("alice", "right-pw");
    let (port, ca) = serve_tls(&mock).await;
    let make = |name: &str, password: &str, ca: Option<&str>, port: u16| {
        let mut p =
            json!({ "name": name, "host": "localhost", "port": port, "username": "alice", "password": password });
        if let Some(ca) = ca {
            p["ca_pem"] = json!(ca);
        }
        p
    };

    let id = c.create(make("good", "right-pw", Some(&ca), port)).await.body["id"].as_i64().unwrap();
    let r = c.post(&format!("{BASE}/{id}/test"), json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["ok"], true, "{}", r.raw);
    assert!(r.body["login_ms"].as_u64().is_some() && r.body["round_trip_ms"].as_u64().is_some());

    let id = c.create(make("wrong-pw", "wrong-pw", Some(&ca), port)).await.body["id"].as_i64().unwrap();
    let r = c.post(&format!("{BASE}/{id}/test"), json!({})).await;
    assert_eq!(r.body["ok"], false);
    assert_eq!(r.body["message"], "The server refused the user name or password.");
    assert!(!r.raw.contains("wrong-pw") && !r.raw.contains("right-pw"));

    let id = c.create(make("no-ca", "right-pw", None, port)).await.body["id"].as_i64().unwrap();
    let r = c.post(&format!("{BASE}/{id}/test"), json!({})).await;
    assert_eq!(
        (r.body["ok"].as_bool(), r.body["message"].as_str()),
        (Some(false), Some("The TLS handshake failed or the certificate is not trusted."))
    );

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let id = c.create(make("closed", "right-pw", Some(&ca), free)).await.body["id"].as_i64().unwrap();
    let r = c.post(&format!("{BASE}/{id}/test"), json!({})).await;
    assert_eq!(
        (r.body["ok"].as_bool(), r.body["message"].as_str()),
        (Some(false), Some("Could not connect to the server."))
    );

    assert_eq!(c.post(&format!("{BASE}/999/test"), json!({})).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_guide_computes_connections_and_streams() {
    let c = Ctx::new().await;
    let g = c.get("/api/v1/usenet/guide").await;
    assert_eq!(g.status, StatusCode::OK, "{}", g.raw);
    assert_eq!((g.body["total_connections"].as_i64(), g.body["backup_connections"].as_i64()), (Some(0), Some(0)));
    assert_eq!(g.body["mbps_per_connection"], 0.75);
    let tier = |g: &Resp, i: usize| {
        let t = &g.body["tiers"][i];
        (
            t["name"].as_str().unwrap().to_owned(),
            t["connections_min"].as_u64().unwrap(),
            t["connections_max"].as_u64().unwrap(),
            t["streams"].as_u64().unwrap(),
        )
    };
    // ceil(1.5 × Mbit/s ÷ (0.75 MB/s × 8)) + 2 spare, at the low and the high bit rate of each tier.
    assert_eq!(tier(&g, 0), ("1080p WEB-DL".into(), 4, 6, 0));
    assert_eq!(tier(&g, 1), ("1080p remux".into(), 9, 12, 0));
    assert_eq!(tier(&g, 2), ("4K remux".into(), 17, 22, 0));
    let warning = g.body["warning"].as_str().unwrap();
    assert!(warning.contains("SABnzbd") && warning.contains("share"));

    c.create(json!({ "name": "main", "host": "a.example", "username": "u", "password": "p", "max_connections": 30 }))
        .await;
    c.create(json!({ "name": "backup", "host": "b.example", "username": "u", "password": "p", "max_connections": 10, "priority": 1 })).await;
    c.create(json!({ "name": "off", "host": "c.example", "username": "u", "password": "p", "max_connections": 50, "enabled": false })).await;
    let g = c.get("/api/v1/usenet/guide").await;
    assert_eq!((g.body["total_connections"].as_i64(), g.body["backup_connections"].as_i64()), (Some(30), Some(10)));
    assert_eq!(g.body["providers"].as_array().unwrap().len(), 2, "disabled providers are left out");
    assert_eq!((tier(&g, 0).3, tier(&g, 1).3, tier(&g, 2).3), (5, 2, 1), "30 / 6, 30 / 12, 30 / 22");

    // A measured rate of 3 MB/s per connection (24 Mbit/s) needs far fewer.
    let g = c.get("/api/v1/usenet/guide?mbps=3").await;
    assert_eq!(tier(&g, 0), ("1080p WEB-DL".into(), 3, 3, 10));
    assert_eq!(tier(&g, 2), ("4K remux".into(), 6, 7, 4));

    for bad in ["mbps=0", "mbps=-1", "mbps=51", "mbps=abc", "mbps=NaN"] {
        let r = c.get(&format!("/api/v1/usenet/guide?{bad}")).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
}

#[tokio::test]
async fn a_provider_quota_is_set_checked_audited_and_listed() {
    let c = Ctx::new().await;
    let id = c.create(provider("main")).await.body["id"].as_i64().unwrap();
    let path = format!("{BASE}/{id}/quota");
    let put = |body: Value| c.app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&c.cookie));
    let none = c.get(BASE).await;
    assert_eq!((none.body[0]["quota_gb"].as_i64(), none.body[0]["quota_days"].as_i64()), (Some(0), Some(30)));
    for bad in [
        json!({ "gb": -1, "days": 30 }),
        json!({ "gb": 1_000_001, "days": 30 }),
        json!({ "gb": 5, "days": 0 }),
        json!({ "gb": 5, "days": 367 }),
    ] {
        assert_eq!(put(bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(put(json!({ "gb": 5, "days": 30, "x": 1 })).await.status, StatusCode::BAD_REQUEST);
    let set = put(json!({ "gb": 500, "days": 7 })).await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.raw);
    assert_eq!((set.body["quota_gb"].as_i64(), set.body["quota_days"].as_i64()), (Some(500), Some(7)));
    let missing = c
        .app
        .send(
            req(Method::PUT, &format!("{BASE}/999/quota"))
                .body(json!({ "gb": 1, "days": 1 }).to_string())
                .cookie(&c.cookie),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let anon = c.app.send(req(Method::PUT, &path).body(json!({ "gb": 1, "days": 1 }).to_string())).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let audit = c.get("/api/v1/audit").await;
    let rows = audit.body.as_array().expect("audit rows");
    let quota = rows.iter().find(|r| r["action"] == "usenet_provider_quota_set").expect("quota audited");
    // Named like every other provider entry, so the audit table says "Usenet provider".
    assert_eq!(quota["target"].as_str(), Some(format!("usenet_provider:{id}").as_str()), "{quota}");
}

#[tokio::test]
async fn a_refused_settings_patch_saves_nothing_and_parallel_patches_keep_both() {
    let c = Ctx::new().await;
    let patch = |body: Value| {
        c.app.send(req(Method::PATCH, "/api/v1/usenet/settings").body(body.to_string()).cookie(&c.cookie))
    };
    let before = c.get("/api/v1/usenet/settings").await.body;
    let r = patch(
        json!({ "stream_total": 5, "convert_video": !before["convert_video"].as_bool().unwrap(), "proxy_id": 999 }),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    assert_eq!(c.get("/api/v1/usenet/settings").await.body, before, "a refused request changes nothing");

    for round in 0..20i64 {
        let total = 2 + round % 20;
        let mbps = 10 + round;
        let (a, b) =
            tokio::join!(patch(json!({ "stream_total": total })), patch(json!({ "download_limit_mbps": mbps })));
        assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK), "{} {}", a.raw, b.raw);
        let s = c.get("/api/v1/usenet/settings").await.body;
        assert_eq!(
            (s["stream_total"].as_i64(), s["download_limit_mbps"].as_i64()),
            (Some(total), Some(mbps)),
            "round {round}: {s}"
        );
    }
}

#[tokio::test]
async fn two_providers_saved_at_once_under_one_name_get_name_taken() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for round in 0..10 {
        let name = format!("News {round}");
        let (a, b) = tokio::join!(
            app.send(post(BASE, provider(&name)).cookie(&cookie)),
            app.send(post(BASE, provider(&name)).cookie(&cookie))
        );
        let mut got = [a.status, b.status];
        got.sort();
        assert_eq!(got, [StatusCode::CREATED, StatusCode::CONFLICT], "round {round}: {} {}", a.raw, b.raw);
    }
}
