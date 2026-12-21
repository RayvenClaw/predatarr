//! Sending a release on (docs/specs/nzb-library.md, "Sending a release on"): download clients
//! (SABnzbd, NZBGet through mock HTTP APIs) and the push to an *arr (a mock release push endpoint).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::db::nzb_library::{self as lib, Inserted, NewEntry};
use predatarr::stream::source::{seal_body, seal_password};
use predatarr::usenet::nzb::Password;
use serde_json::{Value, json};
use wiremock::matchers::{header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NZB: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1700000000" subject="[1/1] - &quot;a.mkv&quot; yEnc (1/1)"><groups><group>alt.binaries.x</group></groups><segments><segment bytes="100" number="1">a@t</segment></segments></file></nzb>"#;
const NAME: &str = "The.Show.S01E02.1080p.WEB.h264-GRP";
const SAB_KEY: &str = "sab-key-0123456789abcdef";

struct Rig {
    app: TestApp,
    cookie: String,
}

async fn rig() -> Rig {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    Rig { app, cookie }
}

impl Rig {
    async fn call(&self, m: Method, p: &str, body: Value) -> Resp {
        self.app.send(req(m, p).body(body.to_string()).cookie(&self.cookie)).await
    }

    async fn save(&self, name: &str, password: Option<&str>) -> i64 {
        let digest = predatarr::secrets::sha256(name.as_bytes());
        let key = &self.app.state.key;
        let body = seal_body(key, &digest, NZB).unwrap();
        let pw = password.map(|p| seal_password(key, &digest, &Password::new(p).unwrap()));
        let new = NewEntry {
            name,
            indexer: Some("idx"),
            digest: &digest,
            files: 1,
            posted_bytes: 4242,
            nzb_bytes: NZB.len() as i64,
            password_enc: pw.as_deref(),
            body_enc: &body,
        };
        match lib::insert(&self.app.state.db, &new, 1).await.unwrap() {
            Inserted::New(id) | Inserted::Existing(id) => id,
            Inserted::Full => panic!("full"),
        }
    }

    async fn client(&self, body: Value) -> Resp {
        self.call(Method::POST, "/api/v1/download-clients", body).await
    }
}

fn sab(url: &str) -> Value {
    json!({ "name": "sab", "kind": "sabnzbd", "base_url": url, "allow_http": true, "category": "tv", "secret": SAB_KEY })
}

async fn mock_sab() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("mode", "version"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "version": "4.3.2" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("mode", "queue"))
        .and(query_param("apikey", SAB_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "queue": { "slots": [] } })))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("mode", "queue"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "status": false, "error": "API Key Incorrect" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(query_param("mode", "addfile"))
        .and(query_param("apikey", SAB_KEY))
        .and(query_param("cat", "tv"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": true, "nzo_ids": ["SABnzbd_nzo_x"] })))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_client_is_saved_with_a_sealed_key_that_is_never_returned_and_tested() {
    let r = rig().await;
    let sab_server = mock_sab().await;
    let created = r.client(sab(&sab_server.uri())).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let id = created.body["id"].as_i64().unwrap();
    assert!(!created.raw.contains(SAB_KEY), "the key is never returned");
    let list = r.app.send(get("/api/v1/download-clients").cookie(&r.cookie)).await;
    assert!(!list.raw.contains(SAB_KEY));
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT secret_enc FROM download_client WHERE id = ?")
        .bind(id)
        .fetch_one(&r.app.state.db)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains(SAB_KEY));

    let tested = r.call(Method::POST, &format!("/api/v1/download-clients/{id}/test"), json!({})).await;
    assert_eq!(
        (tested.body["ok"].clone(), tested.body["message"].as_str().unwrap()),
        (json!(true), "Connected. Version 4.3.2.")
    );

    // A wrong key is told apart, in fixed words.
    let wrong = r.client(json!({ "name": "bad", "kind": "sabnzbd", "base_url": sab_server.uri(), "allow_http": true, "secret": "nope" })).await;
    let wrong_id = wrong.body["id"].as_i64().unwrap();
    let t = r.call(Method::POST, &format!("/api/v1/download-clients/{wrong_id}/test"), json!({})).await;
    assert_eq!(t.body["code"], "auth_failed");
    assert!(!t.raw.contains("nope") && !t.raw.contains("Incorrect"), "the client's own text is not shown: {}", t.raw);

    // Changing the address needs the key again: a stored key never goes to a new place.
    let moved = r
        .call(Method::PUT, &format!("/api/v1/download-clients/{id}"), json!({ "name": "sab", "kind": "sabnzbd", "base_url": "http://elsewhere.example:8080", "allow_http": true }))
        .await;
    assert_eq!((moved.status, moved.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    let renamed = r
        .call(Method::PUT, &format!("/api/v1/download-clients/{id}"), json!({ "name": "sab 2", "kind": "sabnzbd", "base_url": sab_server.uri(), "allow_http": true, "category": "movies" }))
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.raw);
    assert_eq!(renamed.body["category"], "movies");
    assert_eq!(
        r.call(Method::DELETE, &format!("/api/v1/download-clients/{wrong_id}"), json!(null)).await.status,
        StatusCode::NO_CONTENT
    );
    let log = r.app.audit_actions().await;
    assert!(log.iter().any(|a| a == "download_client_created") && log.iter().any(|a| a == "download_client_deleted"));
}

#[tokio::test]
async fn addresses_follow_the_indexer_rules_and_input_is_checked() {
    let r = rig().await;
    let ok = |extra: Value| {
        let mut b = json!({ "name": "c", "kind": "sabnzbd", "base_url": "https://sab.example", "secret": SAB_KEY });
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b
    };
    for (what, body) in [
        ("plain http without opt-in", ok(json!({ "base_url": "http://sab.lan:8080" }))),
        ("link-local literal", ok(json!({ "base_url": "http://169.254.169.254", "allow_http": true }))),
        ("credentials in the URL", ok(json!({ "base_url": "https://u:p@sab.example" }))),
        ("a query in the URL", ok(json!({ "base_url": "https://sab.example/?x=1" }))),
        ("another scheme", ok(json!({ "base_url": "ftp://sab.example" }))),
        ("an unclean category", ok(json!({ "category": "a/b" }))),
        ("a user name for SABnzbd", ok(json!({ "username": "u" }))),
        ("no key", json!({ "name": "c", "kind": "sabnzbd", "base_url": "https://sab.example" })),
        ("an empty SABnzbd key", ok(json!({ "secret": "" }))),
        ("a control character in the name", ok(json!({ "name": "a\u{7}b" }))),
        ("an unknown field", ok(json!({ "extra": 1 }))),
        ("a proxy that is not there", ok(json!({ "proxy_id": 99 }))),
    ] {
        let resp = r.client(body).await;
        assert_eq!(resp.status, StatusCode::BAD_REQUEST, "{what}: {}", resp.raw);
    }
    assert_eq!(r.client(ok(json!({}))).await.status, StatusCode::CREATED);
    assert_eq!(r.client(ok(json!({}))).await.status, StatusCode::CONFLICT, "the same name twice");
    for call in [
        get("/api/v1/download-clients"),
        get("/api/v1/send-targets"),
        post("/api/v1/download-clients", ok(json!({}))),
        post("/api/v1/nzb-library/1/send", json!({ "target": { "kind": "client", "id": 1 } })),
        post("/api/v1/search/send", json!({ "indexer": 1, "token": "x", "target": { "kind": "client", "id": 1 } })),
    ] {
        assert_eq!(r.app.send(call).await.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn a_redirect_from_a_client_is_not_followed() {
    let r = rig().await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/"))
        .mount(&server)
        .await;
    let id = r.client(sab(&server.uri())).await.body["id"].as_i64().unwrap();
    let t = r.call(Method::POST, &format!("/api/v1/download-clients/{id}/test"), json!({})).await;
    assert_eq!(t.body["code"], "redirected");
}

#[tokio::test]
async fn a_saved_nzb_goes_to_sabnzbd_with_its_key_in_the_name_and_leaves_no_name_in_the_audit() {
    let r = rig().await;
    let server = mock_sab().await;
    let client = r.client(sab(&server.uri())).await.body["id"].as_i64().unwrap();
    let entry = r.save(NAME, Some("pw1")).await;
    lib::set_posted_at(&r.app.state.db, entry, 1_700_000_000).await.unwrap();
    let sent = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.raw);
    assert_eq!(sent.body["ok"], true, "{}", sent.raw);
    let upload = server.received_requests().await.unwrap().into_iter().find(|q| q.method.as_str() == "POST").unwrap();
    let body = String::from_utf8_lossy(&upload.body).to_string();
    assert!(body.contains("filename=\"The.Show.S01E02.1080p.WEB.h264-GRP{{pw1}}.nzb\""), "{body}");
    assert!(body.contains("<nzb xmlns"), "the NZB is in the upload");
    assert!(!upload.url.as_str().contains("The.Show"), "the name is not in the address");

    let log = r.app.audit_actions().await;
    assert!(log.iter().any(|a| a == "nzb_library.send"));
    let details: String = sqlx::query_scalar("SELECT group_concat(coalesce(detail_json, '') || coalesce(target, ''), '|') FROM audit WHERE action LIKE '%send%'")
        .fetch_one(&r.app.state.db)
        .await
        .unwrap();
    assert!(!details.contains("Show") && !details.contains("pw1") && !details.contains(SAB_KEY), "{details}");
    let row = r.app.send(get("/api/v1/download-clients").cookie(&r.cookie)).await;
    assert!(row.body[0]["last_sent_at"].is_i64() && row.body[0]["last_error"].is_null());

    // A client that is switched off is refused before anything is read.
    sqlx::query("UPDATE download_client SET enabled = 0").execute(&r.app.state.db).await.unwrap();
    let off = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!((off.status, off.code()), (StatusCode::CONFLICT, "client_disabled"));
    let none = r
        .call(Method::POST, "/api/v1/nzb-library/999/send", json!({ "target": { "kind": "client", "id": client } }))
        .await;
    assert_eq!(none.status, StatusCode::CONFLICT, "the target is checked first");
}

#[tokio::test]
async fn a_failing_client_is_reported_in_fixed_words_and_remembered() {
    let r = rig().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "status": false, "error": "API Key Incorrect" })),
        )
        .mount(&server)
        .await;
    let client = r.client(sab(&server.uri())).await.body["id"].as_i64().unwrap();
    let entry = r.save(NAME, None).await;
    let sent = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!((sent.body["ok"].clone(), sent.body["code"].clone()), (json!(false), json!("auth_failed")));
    assert!(!sent.raw.contains("Incorrect"));
    let row = r.app.send(get("/api/v1/download-clients").cookie(&r.cookie)).await;
    assert_eq!(row.body[0]["last_error"], "auth_failed");
}

#[tokio::test]
async fn a_saved_nzb_goes_to_nzbget_by_json_rpc_with_basic_auth() {
    let r = rig().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header_exists("authorization"))
        .respond_with(|req: &wiremock::Request| {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            let result = match v["method"].as_str() {
                Some("version") => json!("21.1"),
                Some("append") => json!(7),
                _ => json!(0),
            };
            ResponseTemplate::new(200).set_body_json(json!({ "version": "1.1", "result": result }))
        })
        .mount(&server)
        .await;
    let created = r
        .client(json!({ "name": "get", "kind": "nzbget", "base_url": server.uri(), "allow_http": true, "username": "nzbget", "secret": "tegbzn", "category": "Movies" }))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let client = created.body["id"].as_i64().unwrap();
    let t = r.call(Method::POST, &format!("/api/v1/download-clients/{client}/test"), json!({})).await;
    assert_eq!(t.body["message"], "Connected. Version 21.1.");
    let entry = r.save(NAME, None).await;
    let sent = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!(sent.body["ok"], true, "{}", sent.raw);
    let call = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .rev()
        .find(|q| String::from_utf8_lossy(&q.body).contains("append"))
        .unwrap();
    let v: Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(v["params"][0], "The.Show.S01E02.1080p.WEB.h264-GRP.nzb");
    assert_eq!(v["params"][2], "Movies");
    use base64::Engine;
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(v["params"][1].as_str().unwrap()).unwrap(), NZB);
    // "nzbget:tegbzn"
    assert_eq!(call.headers.get("authorization").unwrap(), "Basic bnpiZ2V0OnRlZ2J6bg==");
}

async fn arr_instance(r: &Rig, server: &MockServer, push: bool) -> i64 {
    let id = arr::add_instance(&r.app.state, "radarr", &server.uri()).await;
    if push {
        let s = predatarr::settings::InstanceSettings { allow_release_push: true, ..Default::default() };
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&s).unwrap())
            .bind(id)
            .execute(&r.app.state.db)
            .await
            .unwrap();
    }
    id
}

#[tokio::test]
async fn a_push_is_off_until_the_instance_allows_it_and_then_hands_the_arr_a_link_to_the_nzb() {
    let r = rig().await;
    let radarr = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v3/release/push"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{ "approved": true, "rejected": false, "rejections": [] }])),
        )
        .mount(&radarr)
        .await;
    let off = arr_instance(&r, &radarr, false).await;
    let entry = r.save(NAME, Some("pw1")).await;
    lib::set_posted_at(&r.app.state.db, entry, 1_700_000_000).await.unwrap();
    let refused = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "arr", "id": off } }),
        )
        .await;
    assert_eq!((refused.status, refused.code()), (StatusCode::CONFLICT, "push_disabled"));
    assert!(radarr.received_requests().await.unwrap().iter().all(|q| q.url.path() != "/api/v3/release/push"));
    let targets = r.app.send(get("/api/v1/send-targets").cookie(&r.cookie)).await;
    assert_eq!(targets.body["arrs"], json!([]));

    sqlx::query("DELETE FROM instance").execute(&r.app.state.db).await.unwrap();
    let on = arr_instance(&r, &radarr, true).await;
    let targets = r.app.send(get("/api/v1/send-targets").cookie(&r.cookie)).await;
    assert_eq!(targets.body["arrs"][0]["id"], on);
    assert_eq!(targets.body["origin"], "https://predatarr.test");
    let sent = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "arr", "id": on } }),
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.raw);
    assert_eq!((sent.body["ok"].clone(), sent.body["approved"].clone()), (json!(true), json!(true)));
    let push =
        radarr.received_requests().await.unwrap().into_iter().find(|q| q.url.path() == "/api/v3/release/push").unwrap();
    let body: Value = serde_json::from_slice(&push.body).unwrap();
    assert_eq!(body["title"], format!("{NAME}{{{{pw1}}}}"));
    assert_eq!((body["protocol"].clone(), body["size"].clone()), (json!("Usenet"), json!(4242)));
    assert!(body["publishDate"].as_str().unwrap().starts_with("2023-11-14"), "the NZB's own date: {body}");
    let link = body["downloadUrl"].as_str().unwrap().to_owned();
    assert!(link.starts_with(&format!("https://predatarr.test/torznab/nzb/{on}/{entry}-")), "{link}");

    // The *arr fetches it with no login: the link is the credential.
    let local = link.strip_prefix("https://predatarr.test").unwrap().to_owned();
    let served = r.app.send(get(&local)).await;
    assert_eq!(served.status, StatusCode::OK);
    assert_eq!(served.bytes, NZB);
    // Another instance, an altered tag and a made-up one get the same 404.
    let other = local.replace(&format!("/nzb/{on}/"), &format!("/nzb/{}/", on + 1));
    let forged = format!("{}0", local);
    let made_up = format!("/torznab/nzb/{on}/{entry}-{}-{}", predatarr::now() + 100, "0".repeat(64));
    for p in [other, forged, made_up] {
        assert_eq!(r.app.send(get(&p)).await.status, StatusCode::NOT_FOUND, "{p}");
    }
    let log = r.app.audit_actions().await;
    assert!(log.iter().any(|a| a == "nzb_library.send"));
    let details: String = sqlx::query_scalar("SELECT group_concat(coalesce(detail_json, '') || coalesce(target, ''), '|') FROM audit WHERE action LIKE '%send%'")
        .fetch_one(&r.app.state.db)
        .await
        .unwrap();
    assert!(!details.contains("Show") && !details.contains("pw1") && !details.contains("torznab"), "{details}");
}

#[tokio::test]
async fn the_arrs_own_verdict_and_reasons_come_back() {
    let r = rig().await;
    let radarr = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v3/release/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!([{ "approved": false, "rejected": true, "rejections": ["Not an upgrade for existing movie file"] }]),
        ))
        .mount(&radarr)
        .await;
    let on = arr_instance(&r, &radarr, true).await;
    let entry = r.save(NAME, None).await;
    let sent = r
        .call(
            Method::POST,
            &format!("/api/v1/nzb-library/{entry}/send"),
            json!({ "target": { "kind": "arr", "id": on, "origin": "http://predatarr.lan:9797" } }),
        )
        .await;
    assert_eq!((sent.body["ok"].clone(), sent.body["approved"].clone()), (json!(true), json!(false)), "{}", sent.raw);
    assert_eq!(sent.body["rejections"][0], "Not an upgrade for existing movie file");
    let push =
        radarr.received_requests().await.unwrap().into_iter().find(|q| q.url.path() == "/api/v3/release/push").unwrap();
    assert!(String::from_utf8_lossy(&push.body).contains("http://predatarr.lan:9797/torznab/nzb/"));
    for bad in ["ftp://x", "https://u:p@x.example", "http://169.254.169.254", "not a url"] {
        let r2 = r
            .call(
                Method::POST,
                &format!("/api/v1/nzb-library/{entry}/send"),
                json!({ "target": { "kind": "arr", "id": on, "origin": bad } }),
            )
            .await;
        assert_eq!(r2.status, StatusCode::BAD_REQUEST, "{bad}: {}", r2.raw);
    }
}

async fn newznab(nzb: &[u8], title: &str) -> MockServer {
    let server = MockServer::start().await;
    let host = server.uri();
    let xml =
        |b: String| ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(b);
    let caps = r#"<?xml version="1.0"?><caps><server title="mock"/><limits max="100" default="100"/><searching><search available="yes" supportedParams="q"/></searching><categories><category id="2000" name="Movies"/></categories></caps>"#;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(caps.into()))
        .mount(&server)
        .await;
    let feed = format!(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title><item><title>{title}</title><guid>n</guid><link>{host}/nzb/0.nzb?apikey=K</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500</size><category>2000</category><enclosure url="{host}/nzb/0.nzb?apikey=K" length="1500" type="application/x-nzb"/></item></channel></rss>"#
    );
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "search"))
        .respond_with(xml(feed))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/nzb/0.nzb"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_bytes(nzb.to_vec()),
        )
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_search_result_goes_to_a_client_and_to_an_arr_through_the_library() {
    let r = rig().await;
    let upstream = newznab(NZB, "The.Show.S01E02.1080p.WEB.h264-GRP{{pw9}}").await;
    let created = r
        .call(Method::POST, "/api/v1/indexers", json!({ "name": "nzb", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": "K" }))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let indexer = created.body["id"].as_i64().unwrap();
    let found = run_search(&r.app, &r.cookie, json!({ "q": "The Show" })).await;
    let token = found.body["releases"][0]["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();

    let sab_server = mock_sab().await;
    let client = r.client(sab(&sab_server.uri())).await.body["id"].as_i64().unwrap();
    let sent = r
        .call(
            Method::POST,
            "/api/v1/search/send",
            json!({ "indexer": indexer, "token": token, "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!((sent.body["ok"].clone(), sent.body["entry_id"].clone()), (json!(true), Value::Null), "{}", sent.raw);
    let upload =
        sab_server.received_requests().await.unwrap().into_iter().find(|q| q.method.as_str() == "POST").unwrap();
    assert!(String::from_utf8_lossy(&upload.body).contains("{{pw9}}.nzb"), "the key from the title goes along");
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nzb_library").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(kept, 0, "a client needs no copy in the library");

    let radarr = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v3/release/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "approved": true, "rejections": [] }])))
        .mount(&radarr)
        .await;
    let on = arr_instance(&r, &radarr, true).await;
    let pushed = r
        .call(
            Method::POST,
            "/api/v1/search/send",
            json!({ "indexer": indexer, "token": token, "target": { "kind": "arr", "id": on } }),
        )
        .await;
    assert_eq!(pushed.body["approved"], true, "{}", pushed.raw);
    let entry = pushed.body["entry_id"].as_i64().unwrap();
    let saved = lib::get(&r.app.state.db, entry).await.unwrap().unwrap();
    assert_eq!((saved.name.as_str(), saved.folder_id), ("The.Show.S01E02.1080p.WEB.h264-GRP", lib::UNSORTED));
    let again = r
        .call(
            Method::POST,
            "/api/v1/search/send",
            json!({ "indexer": indexer, "token": token, "target": { "kind": "arr", "id": on } }),
        )
        .await;
    assert_eq!(again.body["entry_id"], json!(entry), "the same NZB is one entry");

    let bad = r
        .call(
            Method::POST,
            "/api/v1/search/send",
            json!({ "indexer": indexer, "token": "zz", "target": { "kind": "client", "id": client } }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_export_names_a_client_without_its_address_or_key_and_a_restore_changes_only_category_and_switch() {
    let r = rig().await;
    let server = mock_sab().await;
    let id = r.client(sab(&server.uri())).await.body["id"].as_i64().unwrap();
    let export = r.app.send(get("/api/v1/backup/config").cookie(&r.cookie)).await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.raw);
    assert_eq!(
        export.body["download_clients"],
        json!([{ "name": "sab", "kind": "sabnzbd", "category": "tv", "enabled": true }])
    );
    assert!(!export.raw.contains(SAB_KEY) && !export.raw.contains(&server.uri()), "no key and no address in the file");

    let mut file = export.body.clone();
    file["download_clients"] = json!([
        { "name": "SAB", "kind": "sabnzbd", "category": "movies", "enabled": false },
        { "name": "other", "kind": "nzbget", "category": null, "enabled": true },
    ]);
    let done = r.call(Method::POST, "/api/v1/backup/config", file.clone()).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert_eq!(done.body["download_clients_restored"], json!(["sab"]));
    assert_eq!(
        done.body["download_clients_skipped"],
        json!(["other"]),
        "a client is never created from a file: its key is a secret"
    );
    let now = r.app.send(get("/api/v1/download-clients").cookie(&r.cookie)).await;
    assert_eq!(now.body.as_array().unwrap().len(), 1);
    assert_eq!(
        (now.body[0]["category"].clone(), now.body[0]["enabled"].clone(), now.body[0]["id"].clone()),
        (json!("movies"), json!(false), json!(id))
    );
    assert_eq!(now.body[0]["base_url"], format!("{}/", server.uri()), "the address stays");
    // The key still works: a restore did not touch it.
    sqlx::query("UPDATE download_client SET enabled = 1").execute(&r.app.state.db).await.unwrap();
    let t = r.call(Method::POST, &format!("/api/v1/download-clients/{id}/test"), json!({})).await;
    assert_eq!(t.body["ok"], true, "{}", t.raw);

    let mut bad = file;
    bad["download_clients"] = json!([{ "name": "x", "kind": "sabnzbd", "category": "a/b", "enabled": true }]);
    assert_eq!(r.call(Method::POST, "/api/v1/backup/config", bad).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_restore_never_switches_the_release_push_on() {
    let r = rig().await;
    let radarr = MockServer::start().await;
    let on = arr_instance(&r, &radarr, false).await;
    let mut export = r.app.send(get("/api/v1/backup/config").cookie(&r.cookie)).await.body;
    export["instances"][0]["settings"]["allow_release_push"] = json!(true);
    let done = r.call(Method::POST, "/api/v1/backup/config", export).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    let targets = r.app.send(get("/api/v1/send-targets").cookie(&r.cookie)).await;
    assert_eq!(targets.body["arrs"], json!([]), "instance {on} stays closed");
}

#[tokio::test]
async fn saves_at_once_keep_the_client_cap_and_the_names_apart() {
    let r = rig().await;
    let sab_server = mock_sab().await;
    let named = |name: &str| {
        let mut b = sab(&sab_server.uri());
        b["name"] = json!(name);
        b
    };
    // Seven at once, two of them with the same name: five fit, the name is taken once.
    let bodies = ["a", "b", "c", "d", "e", "f", "a"].map(named);
    let all = futures_util::future::join_all(bodies.iter().map(|b| r.client(b.clone()))).await;
    let statuses: Vec<StatusCode> = all.iter().map(|x| x.status).collect();
    assert!(!statuses.contains(&StatusCode::INTERNAL_SERVER_ERROR), "{statuses:?}");
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM download_client").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(count, 5, "{statuses:?}");
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::CREATED).count(), 5, "{statuses:?}");
}
