//! SPEC §7.11: saved proxies, from the form to what may use them.

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::proxy::{self, Endpoint, Scheme};
use predatarr::secrets::SecretKey;
use serde_json::json;

fn form(name: &str) -> serde_json::Value {
    json!({ "name": name, "scheme": "socks5h", "host": "proxy.lan", "port": 1080, "username": "bob", "password": "hunter2" })
}

async fn signed_in() -> (TestApp, String) {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    (app, cookie)
}

#[tokio::test]
async fn a_proxy_keeps_its_password_to_itself() {
    let (app, cookie) = signed_in().await;
    let made = app.send(post("/api/v1/proxies", form("out")).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["has_password"], json!(true));
    assert_eq!(made.body["username"], json!("bob"));
    assert!(!made.raw.contains("hunter2"));

    let listed = app.send(get("/api/v1/proxies").cookie(&cookie)).await;
    assert!(!listed.raw.contains("hunter2"));
    let sealed: Vec<u8> =
        sqlx::query_scalar("SELECT url_enc FROM proxy_server").fetch_one(&app.state.db).await.unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("hunter2"), "sealed at rest");

    let id = made.body["id"].as_i64().unwrap();
    let opened = proxy::open(&app.state.key, id, &sealed).unwrap();
    assert_eq!(opened.password(), Some("hunter2"));
    assert!(proxy::open(&SecretKey::from_bytes([1; 32]), id, &sealed).is_none());
    assert!(proxy::open(&app.state.key, id + 1, &sealed).is_none(), "bound to its row");
}

#[tokio::test]
async fn editing_keeps_the_password_only_for_the_same_user_at_the_same_host() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "socks5h://bob:hunter2@proxy.lan:1080").await;
    let path = format!("/api/v1/proxies/{id}");
    let stored = async |app: &TestApp| {
        let sealed: Vec<u8> =
            sqlx::query_scalar("SELECT url_enc FROM proxy_server").fetch_one(&app.state.db).await.unwrap();
        proxy::open(&app.state.key, id, &sealed).unwrap()
    };

    let mut body = form("renamed");
    body.as_object_mut().unwrap().remove("password");
    let r = app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(stored(&app).await.password(), Some("hunter2"));

    // The saved password never goes to a host it was not typed for.
    let mut moved = body.clone();
    moved["host"] = json!("elsewhere.lan");
    app.send(req(Method::PUT, &path).body(moved.to_string()).cookie(&cookie)).await;
    assert_eq!(stored(&app).await.password(), None);
    assert_eq!(app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0]["has_password"], json!(false));
}

#[tokio::test]
async fn a_password_does_not_follow_a_changed_port_or_scheme() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "socks5h://bob:hunter2@proxy.lan:1080").await;
    let path = format!("/api/v1/proxies/{id}");
    for (field, value) in [("port", json!(1081)), ("scheme", json!("http"))] {
        let mut body = form("out");
        body.as_object_mut().unwrap().remove("password");
        body[field] = value;
        let r = app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        assert_eq!(
            app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0]["has_password"],
            json!(false),
            "{field}"
        );
        // Typed again for the next round.
        let r = app.send(req(Method::PUT, &path).body(form("out").to_string()).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    }
}

#[tokio::test]
async fn a_proxy_that_sees_a_plain_key_does_not_move() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "socks5h://bob:hunter2@proxy.lan:1080").await;
    let path = format!("/api/v1/proxies/{id}");
    let made = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "plain", "protocol": "usenet", "base_url": "https://indexer.example", "api_key": "k" }),
            )
            .cookie(&cookie),
        )
        .await;
    sqlx::query("UPDATE indexer SET proxy_id = ?, base_url = 'http://indexer.example/' WHERE id = ?")
        .bind(id)
        .bind(made.body["id"].as_i64().unwrap())
        .execute(&app.state.db)
        .await
        .unwrap();

    let mut moved = form("out");
    moved["host"] = json!("elsewhere.lan");
    let r = app.send(req(Method::PUT, &path).body(moved.to_string()).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"));
    // A new name is no move.
    let r = app.send(req(Method::PUT, &path).body(form("renamed").to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    // Nor does an https indexer hand its key to the proxy.
    sqlx::query("UPDATE indexer SET base_url = 'https://indexer.example/'").execute(&app.state.db).await.unwrap();
    let r = app.send(req(Method::PUT, &path).body(moved.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    // Unless allow_http lets it fetch links in the clear (the indexer form asks for the key then).
    sqlx::query("UPDATE indexer SET allow_http = 1").execute(&app.state.db).await.unwrap();
    let mut again = form("renamed");
    again["host"] = json!("third.lan");
    let r = app.send(req(Method::PUT, &path).body(again.to_string()).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"), "{}", r.raw);
    sqlx::query("UPDATE indexer SET proxy_id = NULL").execute(&app.state.db).await.unwrap();
    // A notification channel on plain http hands its token over just the same.
    let ch = app
        .send(
            post(
                "/api/v1/notifications",
                json!({ "name": "Phone", "events": [], "allow_http": true, "proxy_id": id,
                        "config": { "kind": "ntfy", "url": "http://ntfy.lan/topic", "token": "tk" } }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(ch.status, StatusCode::CREATED, "{}", ch.raw);
    // The list says what still uses it.
    let listed = app.send(get("/api/v1/proxies").cookie(&cookie)).await;
    assert_eq!(
        (listed.body[0]["notify_channels"].as_i64(), listed.body[0]["download_clients"].as_i64()),
        (Some(1), Some(0))
    );
    let r = app.send(req(Method::PUT, &path).body(again.to_string()).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"), "{}", r.raw);
}

#[tokio::test]
async fn bad_forms_are_refused() {
    let (app, cookie) = signed_in().await;
    for (field, value) in [
        ("name", json!("")),
        ("name", json!("x".repeat(65))),
        ("name", json!("a\nb\u{7}")),
        ("host", json!("a b")),
        ("host", json!("169.254.169.254")),
        ("host", json!("a/b")),
        ("password", json!("x\ny")),
    ] {
        let mut body = form("out");
        body[field] = value;
        let r = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}: {}", r.raw);
    }
    for (field, value) in [("scheme", json!("socks4")), ("port", json!(70000))] {
        let mut body = form("out");
        body[field] = value;
        let r = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await;
        assert!(r.status.is_client_error(), "{field}: {}", r.raw);
    }
    app.add_proxy(&cookie, "out", "http://proxy.lan:3128").await;
    let twin = app.send(post("/api/v1/proxies", form("OUT")).cookie(&cookie)).await;
    assert_eq!((twin.status, twin.code()), (StatusCode::CONFLICT, "proxy_name_taken"));
}

#[tokio::test]
async fn nothing_in_use_can_be_deleted() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "http://proxy.lan:3128").await;
    let path = format!("/api/v1/proxies/{id}");
    let set = |proxy| req(Method::PATCH, "/api/v1/usenet/settings").body(json!({ "proxy_id": proxy }).to_string());

    assert_eq!(app.send(set(json!(id)).cookie(&cookie)).await.body["proxy_id"], json!(id));
    assert_eq!(app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0]["usenet"], json!(true));
    let r = app.send(req(Method::DELETE, &path).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_in_use"));

    assert_eq!(app.send(set(json!(null)).cookie(&cookie)).await.body["proxy_id"], json!(null));
    let made = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": "https://indexer.example", "api_key": "k", "proxy_id": id }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0]["indexers"], json!(1));
    let r = app.send(req(Method::DELETE, &path).cookie(&cookie)).await;
    assert_eq!(r.code(), "proxy_in_use");

    let ix = made.body["id"].as_i64().unwrap();
    let off = json!({ "name": "nzb", "protocol": "usenet", "base_url": "https://indexer.example", "proxy_id": null });
    app.send(req(Method::PUT, &format!("/api/v1/indexers/{ix}")).body(off.to_string()).cookie(&cookie)).await;
    assert_eq!(app.send(req(Method::DELETE, &path).cookie(&cookie)).await.status, StatusCode::NO_CONTENT);

    let unknown = app.send(set(json!(id)).cookie(&cookie)).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.raw);
}

#[tokio::test]
async fn a_test_of_a_dead_proxy_says_so_and_changes_only_what_it_tested() {
    let (app, cookie) = signed_in().await;
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{free}");
    let id = app.add_proxy(&cookie, "dead", &url).await;

    // A form that was not saved leaves the saved proxy's record alone.
    let draft = json!({ "scheme": "socks5", "host": "127.0.0.1", "port": free });
    let r = app.send(post("/api/v1/proxies/test", draft).cookie(&cookie)).await;
    assert_eq!((r.body["ok"].clone(), r.body["code"].clone()), (json!(false), json!("proxy_unreachable")), "{}", r.raw);
    assert_eq!(app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0]["last_test_at"], json!(null));

    let r = app.send(post("/api/v1/proxies/test", json!({ "id": id })).cookie(&cookie)).await;
    assert_eq!(r.body["ok"], json!(false));
    let row = &app.send(get("/api/v1/proxies").cookie(&cookie)).await.body[0];
    assert_eq!(row["last_test_ok"], json!(false));
    assert!(row["last_test_at"].is_i64());

    let r = app.send(post("/api/v1/proxies/test", json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

/// An indexer with an old per-indexer proxy, as a database from before saved proxies holds it.
async fn legacy_indexer(app: &TestApp, cookie: &str, name: &str, sealed_with: Option<&str>) -> i64 {
    let made = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": name, "protocol": "usenet", "base_url": "https://indexer.example", "api_key": "k" }),
            )
            .cookie(cookie),
        )
        .await;
    let id = made.body["id"].as_i64().unwrap();
    let sealed = match sealed_with {
        Some(url) => app.state.key.encrypt(url.as_bytes(), &predatarr::db::indexers::outbound_proxy_aad(id)),
        None => vec![1, 2, 3],
    };
    sqlx::query("UPDATE indexer SET legacy_proxy_url_enc = ? WHERE id = ?")
        .bind(sealed)
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn old_indexer_proxies_become_saved_ones_and_a_broken_one_stays_shut() {
    let (app, cookie) = signed_in().await;
    let url = "socks5h://bob:hu%40nter2@proxy.lan:1080";
    let a = legacy_indexer(&app, &cookie, "A", Some(url)).await;
    let b = legacy_indexer(&app, &cookie, "B", Some(url)).await;
    let broken = legacy_indexer(&app, &cookie, "C", None).await;

    let row = predatarr::db::indexers::get(&app.state.db, broken).await.unwrap().unwrap();
    assert!(app.state.indexers.client_for(&row).is_none(), "not adopted yet: no direct connection");

    proxy::adopt_legacy(&app.state.db, &app.state.key, 1).await.unwrap();
    proxy::adopt_legacy(&app.state.db, &app.state.key, 2).await.unwrap();

    let saved = app.send(get("/api/v1/proxies").cookie(&cookie)).await;
    assert_eq!(saved.body.as_array().unwrap().len(), 1, "one address, one proxy: {}", saved.raw);
    assert_eq!(saved.body[0]["indexers"], json!(2));
    let id = saved.body[0]["id"].as_i64().unwrap();
    let ix = |n| predatarr::db::indexers::get(&app.state.db, n);
    for n in [a, b] {
        let row = ix(n).await.unwrap().unwrap();
        assert_eq!(row.proxy_id, Some(id));
        assert!(row.legacy_proxy_url_enc.is_none());
        assert!(app.state.indexers.client_for(&row).is_some());
    }
    let sealed = ix(a).await.unwrap().unwrap().proxy_url_enc.unwrap();
    assert_eq!(proxy::open(&app.state.key, id, &sealed).unwrap().password(), Some("hu@nter2"));
    assert!(app.state.indexers.client_for(&ix(broken).await.unwrap().unwrap()).is_none(), "still shut");
}

#[tokio::test]
async fn a_proxy_that_cannot_be_read_never_means_going_direct() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "http://proxy.lan:3128").await;
    let made = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": "https://indexer.example", "api_key": "k", "proxy_id": id }),
            )
            .cookie(&cookie),
        )
        .await;
    let ix = made.body["id"].as_i64().unwrap();
    sqlx::query("UPDATE proxy_server SET url_enc = x'0102'").execute(&app.state.db).await.unwrap();
    let row = predatarr::db::indexers::get(&app.state.db, ix).await.unwrap().unwrap();
    assert!(app.state.indexers.client_for(&row).is_none());
}

#[test]
fn the_form_and_the_old_url_read_the_same() {
    let form = Endpoint::new(Scheme::Socks5h, "proxy.lan", 1080, Some("bob"), Some("p@ss")).unwrap();
    let url = Endpoint::parse("socks5h://bob:p%40ss@proxy.lan:1080").unwrap();
    assert_eq!(form.url(), url.url());
}

fn wg_conf(endpoint: &str) -> String {
    format!(
        "[Interface]\nPrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\nAddress = 10.0.0.2/32\n\
         [Peer]\nPublicKey = AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=\nEndpoint = {endpoint}\nAllowedIPs = 0.0.0.0/0\n"
    )
}

fn ovpn_conf(remote: &str) -> String {
    let (cert, _) = predatarr::tls::generate(&["ca.test".to_owned()]).unwrap();
    format!("client\nremote {remote} 1194 udp\nauth-user-pass\n<ca>\n{cert}</ca>\n")
}

async fn sealed_of(app: &TestApp) -> Vec<u8> {
    sqlx::query_scalar("SELECT url_enc FROM proxy_server").fetch_one(&app.state.db).await.unwrap()
}

#[tokio::test]
async fn a_vpn_keeps_its_config_to_itself() {
    let (app, cookie) = signed_in().await;
    let body = json!({ "name": "tunnel", "scheme": "wireguard", "config": wg_conf("vpn.example:51820") });
    let made = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["scheme"], json!("wireguard"));
    assert_eq!((&made.body["host"], &made.body["port"]), (&json!("vpn.example"), &json!(51820)));
    assert!(!made.raw.contains("PrivateKey") && !made.raw.contains("AAAAAAAA"));
    let listed = app.send(get("/api/v1/proxies").cookie(&cookie)).await;
    assert!(!listed.raw.contains("AAAAAAAA"));
    assert!(!String::from_utf8_lossy(&sealed_of(&app).await).contains("PrivateKey"), "sealed at rest");
}

/// Everything that uses a proxy gets a door on loopback. There is no other way out of a VPN.
#[tokio::test]
async fn a_saved_vpn_opens_as_a_local_socks_door() {
    let (app, cookie) = signed_in().await;
    let body = json!({ "name": "tunnel", "scheme": "wireguard", "config": wg_conf("vpn.example:51820") });
    let id = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await.body["id"].as_i64().unwrap();
    let sealed = sealed_of(&app).await;
    let door = proxy::open(&app.state.key, id, &sealed).unwrap();
    assert_eq!((door.scheme, door.host.as_str()), (Scheme::Socks5h, "127.0.0.1"));
    assert!(door.username().is_some() && door.password().is_some(), "the door has a login");
    let again = proxy::open(&app.state.key, id, &sealed).unwrap();
    assert_eq!(door.port, again.port, "one tunnel per VPN");
    assert!(proxy::open(&SecretKey::from_bytes([1; 32]), id, &sealed).is_none());
    assert!(proxy::open(&app.state.key, id + 1, &sealed).is_none(), "bound to its row");
}

#[tokio::test]
async fn editing_a_vpn_keeps_its_config_and_login_only_while_they_are_what_they_were() {
    let (app, cookie) = signed_in().await;
    let config = ovpn_conf("vpn.example");
    let body =
        json!({ "name": "tunnel", "scheme": "openvpn", "config": config, "username": "bob", "password": "hunter2" });
    let made = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["has_password"], json!(true));
    let id = made.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/proxies/{id}");
    let secret = async |app: &TestApp| match proxy::read(&app.state.key, id, &sealed_of(app).await).unwrap() {
        proxy::Saved::Vpn(secret) => secret,
        proxy::Saved::Url(_) => panic!("not a VPN"),
    };

    // A rename touches neither.
    let rename = json!({ "name": "renamed", "scheme": "openvpn", "username": "bob" });
    let r = app.send(req(Method::PUT, &path).body(rename.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let kept = secret(&app).await;
    assert_eq!((kept.config.as_str(), kept.password.as_deref()), (config.trim(), Some("hunter2")));

    // A new config for the same servers under the same CA keeps the password.
    let same = format!("{config}verb 3\n");
    let body = json!({ "name": "renamed", "scheme": "openvpn", "username": "bob", "config": same });
    let r = app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(secret(&app).await.password.as_deref(), Some("hunter2"));

    // The password was typed for that server and that user: it follows neither away.
    let moved =
        json!({ "name": "renamed", "scheme": "openvpn", "username": "bob", "config": ovpn_conf("evil.example") });
    let r = app.send(req(Method::PUT, &path).body(moved.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    let widened = format!("{config}remote evil.example 1194 udp\n");
    let moved = json!({ "name": "renamed", "scheme": "openvpn", "username": "bob", "config": widened });
    let r = app.send(req(Method::PUT, &path).body(moved.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "one more server: {}", r.raw);
    let new_ca =
        json!({ "name": "renamed", "scheme": "openvpn", "username": "bob", "config": ovpn_conf("vpn.example") });
    let r = app.send(req(Method::PUT, &path).body(new_ca.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "another CA at that address: {}", r.raw);
    let other = json!({ "name": "renamed", "scheme": "openvpn", "username": "eve" });
    let r = app.send(req(Method::PUT, &path).body(other.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    assert_eq!(secret(&app).await.password.as_deref(), Some("hunter2"), "a refused edit changes nothing");

    // Nor does a stored config become another kind of VPN, or a plain proxy's blob.
    let wg = json!({ "name": "renamed", "scheme": "wireguard" });
    let r = app.send(req(Method::PUT, &path).body(wg.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
}

#[tokio::test]
async fn bad_vpn_configs_are_refused_with_what_is_wrong() {
    let (app, cookie) = signed_in().await;
    let cases = [
        ("wireguard", "nonsense".to_owned()),
        ("wireguard", wg_conf("169.254.169.254:51820")),
        ("openvpn", "client\nremote x.test\nca /etc/passwd\n".to_owned()),
        ("openvpn", ovpn_conf("x.test")),
        ("wireguard", format!("{}{}", wg_conf("x.test:1"), "#".repeat(70_000))),
    ];
    for (scheme, config) in cases {
        let body = json!({ "name": "x", "scheme": scheme, "config": config });
        let r = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    }
    let none = json!({ "name": "x", "scheme": "wireguard" });
    assert_eq!(app.send(post("/api/v1/proxies", none).cookie(&cookie)).await.status, StatusCode::BAD_REQUEST);
    let empty = json!({ "name": "x", "scheme": "socks5h" });
    assert_eq!(app.send(post("/api/v1/proxies", empty).cookie(&cookie)).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_proxy_row_may_be_a_vpn_after_the_migration() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "plain", "socks5h://bob:hunter2@proxy.lan:1080").await;
    let scheme: String = sqlx::query_scalar("SELECT scheme FROM proxy_server WHERE id = ?")
        .bind(id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(scheme, "socks5h");
    let refused =
        sqlx::query("UPDATE proxy_server SET scheme = 'ftp' WHERE id = ?").bind(id).execute(&app.state.db).await;
    assert!(refused.is_err(), "the column still has its CHECK");
}

/// The rule for a proxy that sees a plain http indexer's key holds for a VPN, whose exit sees it too.
#[tokio::test]
async fn a_vpn_config_cannot_change_under_a_plain_http_indexer() {
    let (app, cookie) = signed_in().await;
    let config = wg_conf("vpn.example:51820");
    let body = json!({ "name": "tunnel", "scheme": "wireguard", "config": config });
    let id = app.send(post("/api/v1/proxies", body).cookie(&cookie)).await.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/proxies/{id}");
    let indexer = json!({
        "name": "plain", "protocol": "usenet", "base_url": "https://indexer.example/", "api_key": "k",
    });
    let made = app.send(post("/api/v1/indexers", indexer).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    sqlx::query("UPDATE indexer SET proxy_id = ?, base_url = 'http://indexer.example/' WHERE id = ?")
        .bind(id)
        .bind(made.body["id"].as_i64().unwrap())
        .execute(&app.state.db)
        .await
        .unwrap();

    // The same address with another peer key is another party.
    let other_peer = config.replace("AQEBAQEB", "AgICAgIC");
    let edit = json!({ "name": "tunnel", "scheme": "wireguard", "config": other_peer });
    let r = app.send(req(Method::PUT, &path).body(edit.to_string()).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"));
    let rename = json!({ "name": "renamed", "scheme": "wireguard" });
    let r = app.send(req(Method::PUT, &path).body(rename.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
}

#[tokio::test]
async fn two_proxies_saved_at_once_under_one_name_get_name_taken() {
    let (app, cookie) = signed_in().await;
    for round in 0..10 {
        let (a, b) = tokio::join!(
            app.send(post("/api/v1/proxies", form(&format!("Out {round}"))).cookie(&cookie)),
            app.send(post("/api/v1/proxies", form(&format!("out {round}"))).cookie(&cookie))
        );
        let mut got = [a.status, b.status];
        got.sort();
        assert_eq!(got, [StatusCode::CREATED, StatusCode::CONFLICT], "round {round}: {} {}", a.raw, b.raw);
    }
}

#[tokio::test]
async fn an_ipv6_proxy_saves_again_from_its_own_form_and_keeps_its_password() {
    let (app, cookie) = signed_in().await;
    let mut body = form("v6");
    body["host"] = json!("[2001:DB8::5]");
    let made = app.send(post("/api/v1/proxies", body.clone()).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["host"], json!("2001:db8::5"));
    let path = format!("/api/v1/proxies/{}", made.body["id"]);

    // The edit form sends the host back as the list showed it, with or without brackets.
    body.as_object_mut().unwrap().remove("password");
    for host in ["2001:db8::5", "[2001:db8::5]"] {
        body["host"] = json!(host);
        let r = app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{host}: {}", r.raw);
        assert_eq!(r.body["has_password"], json!(true), "{host}");
    }
    let sealed = sealed_of(&app).await;
    let opened = proxy::open(&app.state.key, made.body["id"].as_i64().unwrap(), &sealed).unwrap();
    assert_eq!(opened.url(), "socks5h://bob:hunter2@[2001:db8::5]:1080");
}

#[tokio::test]
async fn a_rename_keeps_the_proxy_its_tunnel_and_its_last_test() {
    let (app, cookie) = signed_in().await;
    let id = app.add_proxy(&cookie, "out", "socks5h://bob:hunter2@proxy.lan:1080").await;
    let path = format!("/api/v1/proxies/{id}");
    sqlx::query("UPDATE proxy_server SET last_test_at = 5, last_test_ok = 1, last_exit_ip = '203.0.113.9'")
        .execute(&app.state.db)
        .await
        .unwrap();
    let before = sealed_of(&app).await;

    let mut body = form("renamed");
    body.as_object_mut().unwrap().remove("password");
    let r = app.send(req(Method::PUT, &path).body(body.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["name"].as_str(), r.body["last_test_ok"].as_bool()), (Some("renamed"), Some(true)));
    assert_eq!(r.body["last_exit_ip"], json!("203.0.113.9"));
    // Not sealed again: a VPN's tunnel is found by what is sealed, so it would start over.
    assert_eq!(sealed_of(&app).await, before);

    // Typing the same password again is no change either.
    let r = app.send(req(Method::PUT, &path).body(form("renamed").to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(sealed_of(&app).await, before);

    // A new password is: sealed again, and the old test no longer says anything.
    let mut changed = form("renamed");
    changed["password"] = json!("other");
    let r = app.send(req(Method::PUT, &path).body(changed.to_string()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["last_test_ok"], json!(null));
    assert_ne!(sealed_of(&app).await, before);
}

async fn add_vpn(app: &TestApp, cookie: &str, name: &str, backup: serde_json::Value) -> i64 {
    let config = wg_conf(&format!("{name}.example:51820"));
    let body = json!({ "name": name, "scheme": "wireguard", "config": config, "backup_id": backup });
    let made = app.send(post("/api/v1/proxies", body).cookie(cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["backup_id"], backup);
    made.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn a_vpn_names_another_vpn_as_its_backup() {
    let (app, cookie) = signed_in().await;
    let spare = add_vpn(&app, &cookie, "spare", json!(null)).await;
    let main = add_vpn(&app, &cookie, "main", json!(spare)).await;
    let plain = app.add_proxy(&cookie, "plain", "socks5h://proxy.lan:1080").await;
    let row = async |id: i64| {
        let list = app.send(get("/api/v1/proxies").cookie(&cookie)).await.body;
        list.as_array().unwrap().iter().find(|r| r["id"] == json!(id)).unwrap().clone()
    };
    let put = async |id: i64, body: serde_json::Value| {
        app.send(req(Method::PUT, &format!("/api/v1/proxies/{id}")).body(body.to_string()).cookie(&cookie)).await
    };
    assert_eq!(row(spare).await["backup_for"], json!(1));
    assert_eq!(row(main).await["on_backup"], json!(false));

    // What backs another cannot go away, nor stop being a VPN.
    let r = app.send(req(Method::DELETE, &format!("/api/v1/proxies/{spare}")).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_in_use"));
    let r = put(spare, form("spare")).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_in_use"), "{}", r.raw);

    let edit = |backup: serde_json::Value| json!({ "name": "main", "scheme": "wireguard", "backup_id": backup });
    for bad in [json!(main), json!(plain), json!(9999)] {
        let r = put(main, edit(bad.clone())).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let mut proxy_with_backup = form("plain");
    proxy_with_backup["backup_id"] = json!(spare);
    assert_eq!(put(plain, proxy_with_backup).await.status, StatusCode::BAD_REQUEST);

    // Left out, the choice stays; null ends it. Each may back the other.
    let r = put(main, json!({ "name": "renamed", "scheme": "wireguard" })).await;
    assert_eq!((r.status, &r.body["backup_id"]), (StatusCode::OK, &json!(spare)), "{}", r.raw);
    let r = put(spare, json!({ "name": "spare", "scheme": "wireguard", "backup_id": main })).await;
    assert_eq!((r.status, &r.body["backup_id"]), (StatusCode::OK, &json!(main)), "{}", r.raw);
    let r = put(main, edit(json!(null))).await;
    assert_eq!(r.body["backup_id"], json!(null), "{}", r.raw);
    let r = app.send(req(Method::DELETE, &format!("/api/v1/proxies/{spare}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
}

/// A backup sees the traffic too, so it is chosen and changed under the same rule as the proxy itself.
#[tokio::test]
async fn a_backup_does_not_get_around_the_rule_for_plain_keys() {
    let (app, cookie) = signed_in().await;
    let spare = add_vpn(&app, &cookie, "spare", json!(null)).await;
    let main = add_vpn(&app, &cookie, "main", json!(null)).await;
    let indexer =
        json!({ "name": "plain", "protocol": "usenet", "base_url": "https://indexer.example/", "api_key": "k" });
    let made = app.send(post("/api/v1/indexers", indexer).cookie(&cookie)).await;
    let plain = async |on: bool| {
        sqlx::query("UPDATE indexer SET proxy_id = ?, allow_http = ? WHERE id = ?")
            .bind(main)
            .bind(on)
            .bind(made.body["id"].as_i64().unwrap())
            .execute(&app.state.db)
            .await
            .unwrap();
    };
    let put = async |id: i64, body: serde_json::Value| {
        app.send(req(Method::PUT, &format!("/api/v1/proxies/{id}")).body(body.to_string()).cookie(&cookie)).await
    };
    let choose = json!({ "name": "main", "scheme": "wireguard", "backup_id": spare });
    plain(true).await;
    let r = put(main, choose.clone()).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"), "{}", r.raw);
    plain(false).await;
    let r = put(main, choose.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);

    plain(true).await;
    let moved = json!({ "name": "spare", "scheme": "wireguard", "config": wg_conf("elsewhere.example:51820") });
    let r = put(spare, moved).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "proxy_carries_plain_key"), "{}", r.raw);
    // The same choice again, or none, shows the key to no one new.
    assert_eq!(put(main, choose).await.status, StatusCode::OK);
    let r = put(main, json!({ "name": "main", "scheme": "wireguard", "backup_id": null })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
}
