//! Sending one message on one channel (docs/specs/notifications.md §4): ntfy and the webhook through
//! the shared hardened HTTP client, email through [`super::smtp`]; all of them through the channel's
//! proxy when it has one, and never directly instead when that proxy cannot be used.

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};

use super::channel::Config;
use super::smtp::{self, Mail, Server};
use super::{Message, Sender};
use crate::db::notify::{ChannelRow, config_aad};
use crate::proxy::Endpoint;

/// The channel's settings and its proxy, opened.
fn open(sender: &Sender, row: &ChannelRow) -> Result<(Config, Option<Endpoint>), &'static str> {
    let plain = sender.key.decrypt(&row.config_enc, &config_aad(row.id)).map_err(|_| "unreadable")?;
    let config = Config::from_json(&plain).ok_or("unreadable")?;
    let proxy = match row.proxy_id {
        None => None,
        Some(id) => Some(
            row.proxy_url_enc
                .as_deref()
                .and_then(|enc| crate::proxy::open(&sender.key, id, enc))
                .ok_or("proxy_unusable")?,
        ),
    };
    Ok((config, proxy))
}

pub async fn send(sender: &Sender, row: &ChannelRow, msg: &Message) -> Result<(), &'static str> {
    let (config, proxy) = open(sender, row)?;
    if config.kind() != row.kind {
        return Err("unreadable");
    }
    match config {
        Config::Ntfy { url, token } => {
            let mut req = client(sender, proxy.as_ref())?
                .post(&url)
                .header("Title", msg.title.as_str())
                .header("Priority", if msg.urgent { "high" } else { "default" })
                .header("Tags", if msg.urgent { "warning" } else { "information_source" })
                .header(CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(msg.body.clone());
            if let Some(link) = &msg.link {
                req = req.header("Click", link.as_str());
            }
            if let Some(token) = token {
                req = req.header(AUTHORIZATION, bearer(&token)?);
            }
            answer(req.send().await)
        }
        Config::Webhook { url, secret } => {
            let body = serde_json::to_vec(msg).map_err(|_| "failed")?;
            // The time of this try, not of the message: a receiver refuses an old one as a replay.
            let at = crate::now();
            let mut req = client(sender, proxy.as_ref())?
                .post(&url)
                .header(CONTENT_TYPE, "application/json")
                .header("X-Predatarr-Timestamp", at.to_string());
            if let Some(secret) = secret {
                req = req.header("X-Predatarr-Signature", signature(&secret, at, &body));
            }
            answer(req.body(body).send().await)
        }
        Config::Email { host, port, security, username, password, from, to } => {
            let tls = crate::usenet::connect::tls_config(None).map_err(|_| "tls")?;
            let login = username.as_deref().zip(password.as_deref());
            let server = Server { host: &host, port, security, login };
            let subject = format!("predatarr: {}", msg.title);
            let mut body = msg.body.clone();
            if let Some(link) = &msg.link {
                body.push_str("\n\n");
                body.push_str(link);
            }
            let mail = Mail { from: &from, to: &to, subject: &subject, body: &body, at: msg.at };
            smtp::send(proxy.as_ref(), &server, &mail, &tls).await.map_err(smtp::SmtpError::code)
        }
    }
}

fn client(sender: &Sender, proxy: Option<&Endpoint>) -> Result<reqwest::Client, &'static str> {
    match proxy {
        None => Ok(sender.http.reqwest().clone()),
        Some(p) => sender.http.through(p.url()).map(|c| c.reqwest().clone()).map_err(|_| "proxy_unusable"),
    }
}

fn bearer(token: &str) -> Result<HeaderValue, &'static str> {
    let mut v = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "unreadable")?;
    v.set_sensitive(true);
    Ok(v)
}

/// `sha256=<hex HMAC-SHA256 of "<timestamp>.<body>">`, as the receiver recomputes it.
pub fn signature(secret: &str, at: i64, body: &[u8]) -> String {
    let mut mac = crate::hash::Hmac::sha256(secret.as_bytes());
    mac.update(at.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("sha256={}", crate::hex::encode(mac.finalize()))
}

/// A 2xx is delivered; anything else is a stable code, never the receiver's own text.
fn answer(r: Result<reqwest::Response, reqwest::Error>) -> Result<(), &'static str> {
    match r {
        Ok(resp) if resp.status().is_success() => Ok(()),
        Ok(resp) if resp.status().is_redirection() => Err("redirected"),
        Ok(resp)
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED
                || resp.status() == reqwest::StatusCode::FORBIDDEN =>
        {
            Err("auth_failed")
        }
        Ok(resp) if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS => Err("busy"),
        Ok(resp) if resp.status().is_client_error() => Err("rejected"),
        Ok(_) => Err("server_error"),
        Err(e) if e.is_timeout() => Err("timeout"),
        Err(e) if e.is_connect() => Err("unreachable"),
        Err(_) => Err("failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_covers_time_and_body() {
        let a = signature("k", 100, b"{}");
        assert!(a.starts_with("sha256=") && a.len() == 7 + 64);
        assert_ne!(a, signature("k", 101, b"{}"));
        assert_ne!(a, signature("k", 100, b"{ }"));
        assert_ne!(a, signature("j", 100, b"{}"));
        // Computed apart with Node's crypto.createHmac.
        assert_eq!(
            signature("secret", 1700000000, br#"{"event":"test"}"#),
            "sha256=e6a22eb66e93669c75e7a035a110d9a2ccfa7cdef62d0ecb361671b92718ee9f"
        );
    }
}
