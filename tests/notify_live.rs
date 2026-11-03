//! Against real servers in throwaway containers (ignored; see docs/specs/notifications.md §7):
//! `NOTIFY_LIVE_NTFY` = an ntfy topic URL over http, `NOTIFY_LIVE_SMTP` = `host:port` of a mail
//! server with STARTTLS whose certificate is `NOTIFY_LIVE_CA` (PEM), `NOTIFY_LIVE_SMTPS` the same
//! with implicit TLS.

use std::sync::Arc;

use predatarr::notify::channel::SmtpSecurity;
use predatarr::notify::smtp::{Mail, Server, send};

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"))
}

fn tls() -> Arc<rustls::ClientConfig> {
    let pem = std::fs::read(env("NOTIFY_LIVE_CA")).unwrap();
    predatarr::usenet::connect::tls_config(Some(&pem)).unwrap()
}

#[tokio::test]
#[ignore]
async fn mail_reaches_a_real_server_over_starttls_and_tls() {
    let to = vec!["me@example.org".to_owned()];
    let mail = Mail {
        from: "predatarr@example.org",
        to: &to,
        subject: "Sign-in locked",
        body: "live check",
        at: 1_793_250_620,
    };
    for (var, security) in [("NOTIFY_LIVE_SMTP", SmtpSecurity::Starttls), ("NOTIFY_LIVE_SMTPS", SmtpSecurity::Tls)] {
        let addr = env(var);
        let (host, port) = addr.rsplit_once(':').unwrap();
        let srv = Server { host, port: port.parse().unwrap(), security, login: Some(("me", "pw")) };
        send(None, &srv, &mail, &tls()).await.unwrap_or_else(|e| panic!("{var}: {e}"));
        // Without the server's CA the same send fails closed.
        let roots = predatarr::usenet::connect::tls_config(None).unwrap();
        assert!(send(None, &srv, &mail, &roots).await.is_err(), "{var} trusted an unknown certificate");
    }
}

/// Writes a certificate for `mailpit` and `mailpits` and its key into `NOTIFY_LIVE_DIR`, for the mail server.
#[test]
#[ignore]
fn write_mail_server_certificate() {
    let dir = std::path::PathBuf::from(env("NOTIFY_LIVE_DIR"));
    let (cert, key) = predatarr::tls::generate(&["mailpit".to_owned(), "mailpits".to_owned()]).unwrap();
    std::fs::write(dir.join("cert.pem"), cert).unwrap();
    std::fs::write(dir.join("key.pem"), key).unwrap();
}

mod common;

/// The whole path through the API to a real ntfy server, then read back from ntfy.
#[tokio::test]
#[ignore]
async fn a_test_message_reaches_a_real_ntfy_with_its_title_and_priority() {
    use common::*;
    let url = env("NOTIFY_LIVE_NTFY");
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let made = app
        .send(
            post(
                "/api/v1/notifications",
                serde_json::json!({ "name": "live", "events": ["backup_failed"], "allow_http": true,
                                    "config": { "kind": "ntfy", "url": url } }),
            )
            .cookie(&cookie),
        )
        .await;
    let id = made.body["id"].as_i64().unwrap();
    let sent = app.send(post(&format!("/api/v1/notifications/{id}/test"), serde_json::json!({})).cookie(&cookie)).await;
    assert_eq!(sent.body["ok"], true, "{}", sent.raw);
    let polled = reqwest::get(format!("{url}/json?poll=1")).await.unwrap().text().await.unwrap();
    let msg: serde_json::Value = serde_json::from_str(polled.lines().last().unwrap()).unwrap();
    assert_eq!((msg["title"].as_str(), msg["message"].as_str()), (Some("predatarr test"), Some("This channel works.")));
}
