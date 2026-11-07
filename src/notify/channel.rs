//! What a channel holds and how it is checked (docs/specs/notifications.md §3). The whole config is
//! sealed; [`Config::summary`] is the part the GUI shows, without anything secret.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::arr::client::{forbidden_ip, numeric_name};
use utoipa::ToSchema;

const MAX_URL: usize = 2048;
const MAX_TOKEN: usize = 512;
const MAX_ADDRESS: usize = 254;
const MAX_RECIPIENTS: usize = 10;
const MAX_HOST: usize = 253;
const MAX_LOGIN: usize = 256;

/// How the mail server is reached. There is no plain-text choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurity {
    /// TLS from the first byte (usually port 465).
    Tls,
    /// Plain greeting, then `STARTTLS` before anything else is sent (usually port 587). A server
    /// that does not offer it is not used.
    Starttls,
}

/// A channel's settings, write-only: the API never returns them.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Config {
    /// An ntfy topic: `https://ntfy.sh/<topic>` or your own server.
    Ntfy {
        url: String,
        /// An access token for a protected topic.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// A JSON `POST` to any URL.
    Webhook {
        url: String,
        /// Signs each body: `X-Predatarr-Signature: sha256=<HMAC of "<timestamp>.<body>">`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secret: Option<String>,
    },
    /// Email through your mail server.
    Email {
        host: String,
        port: u16,
        security: SmtpSecurity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
        from: String,
        to: Vec<String>,
    },
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Config({})", self.kind())
    }
}

fn printable(s: &str) -> bool {
    s.bytes().all(|b| (0x21..0x7f).contains(&b))
}

/// `user@domain`, ASCII, nothing a mail header or SMTP command could be bent with.
pub fn valid_address(a: &str) -> bool {
    let Some((local, domain)) = a.rsplit_once('@') else { return false };
    a.len() <= MAX_ADDRESS
        && !local.is_empty()
        && printable(a)
        && !a.bytes().any(|b| matches!(b, b'<' | b'>' | b',' | b';' | b'"' | b'\\' | b'(' | b')' | b'[' | b']'))
        && valid_host(domain)
        && domain.contains('.')
}

fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= MAX_HOST
        && h.split('.')
            .all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// A URL to send to: https, or http where the channel allows it; no login in it.
fn valid_url(raw: &str, allow_http: bool) -> Result<Url, &'static str> {
    if raw.len() > MAX_URL {
        return Err("The address is too long.");
    }
    let url = Url::parse(raw.trim()).map_err(|_| "The address is not a valid URL.")?;
    match url.scheme() {
        "https" => {}
        "http" if allow_http => {}
        "http" => return Err("Use https, or allow plain http for this channel."),
        _ => return Err("The address must start with https://."),
    }
    if url.host_str().is_none_or(str::is_empty) || !url.username().is_empty() || url.password().is_some() {
        return Err("The address needs a host and no login in it.");
    }
    if url.fragment().is_some() {
        return Err("The address must not have a #fragment.");
    }
    // The client's resolver refuses these addresses for a name, but an address in the URL never
    // reaches a resolver: it is refused here, as an instance's URL is.
    let literal = match url.host() {
        Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
        _ => None,
    };
    if literal.is_some_and(forbidden_ip) {
        return Err(FORBIDDEN);
    }
    Ok(url)
}

const FORBIDDEN: &str = "Link-local, unspecified and multicast addresses are not allowed.";

/// A mail server's host: a name, or an address predatarr may connect to. A name that only reads
/// as a number would reach the system's resolver as an address, past that check.
fn valid_mail_host(h: &str) -> Result<(), &'static str> {
    let invalid = "The mail server's host or port is not valid.";
    if !valid_host(h) {
        return Err(invalid);
    }
    match h.parse::<IpAddr>() {
        Ok(ip) if forbidden_ip(ip) => Err(FORBIDDEN),
        Ok(_) => Ok(()),
        Err(_) if numeric_name(h) => Err(invalid),
        Err(_) => Ok(()),
    }
}

fn optional(v: &mut Option<String>, max: usize, what: &'static str) -> Result<(), &'static str> {
    if let Some(s) = v {
        let t = s.trim();
        if t.is_empty() {
            *v = None;
        } else if t.len() > max || !printable(t) {
            return Err(what);
        } else {
            *s = t.to_owned();
        }
    }
    Ok(())
}

impl Config {
    pub fn kind(&self) -> &'static str {
        match self {
            Config::Ntfy { .. } => "ntfy",
            Config::Webhook { .. } => "webhook",
            Config::Email { .. } => "email",
        }
    }

    /// Checks and tidies every field. The message is safe to show.
    pub fn validate(&mut self, allow_http: bool) -> Result<(), &'static str> {
        match self {
            Config::Ntfy { url, token } => {
                let u = valid_url(url, allow_http)?;
                if u.path().trim_matches('/').is_empty() {
                    return Err("The ntfy address needs a topic, as in https://ntfy.sh/my-topic.");
                }
                *url = u.to_string();
                optional(token, MAX_TOKEN, "The access token is not valid.")
            }
            Config::Webhook { url, secret } => {
                *url = valid_url(url, allow_http)?.to_string();
                optional(secret, MAX_TOKEN, "The signing secret is not valid.")
            }
            Config::Email { host, port, username, password, from, to, .. } => {
                *host = host.trim().to_ascii_lowercase();
                valid_mail_host(host)?;
                if *port == 0 {
                    return Err("The mail server's host or port is not valid.");
                }
                optional(username, MAX_LOGIN, "The mail login is not valid.")?;
                if let Some(p) = password.as_ref()
                    && (p.is_empty() || p.len() > MAX_LOGIN || p.chars().any(char::is_control))
                {
                    return Err("The mail password is not valid.");
                }
                if password.is_some() != username.is_some() {
                    return Err("Give the mail login and its password, or neither.");
                }
                *from = from.trim().to_owned();
                if !valid_address(from) {
                    return Err("The sender address is not valid.");
                }
                for a in to.iter_mut() {
                    *a = a.trim().to_owned();
                }
                // Each address once, wherever it repeats: the mail goes to it once.
                let mut seen = std::collections::HashSet::new();
                to.retain(|a| !a.is_empty() && seen.insert(a.clone()));
                if to.is_empty() || to.len() > MAX_RECIPIENTS || !to.iter().all(|a| valid_address(a)) {
                    return Err("Give 1–10 valid recipient addresses.");
                }
                Ok(())
            }
        }
    }

    /// What the GUI shows: the server, never a topic, path, token or address.
    pub fn summary(&self) -> String {
        let host = |u: &str| Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
        match self {
            Config::Ntfy { url, .. } | Config::Webhook { url, .. } => host(url),
            Config::Email { host, port, to, .. } => {
                let n = to.len();
                format!("{host}:{port}, {n} recipient{}", if n == 1 { "" } else { "s" })
            }
        }
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn from_json(b: &[u8]) -> Option<Self> {
        serde_json::from_slice(b).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email(to: &[&str]) -> Config {
        Config::Email {
            host: "Mail.Example.org".into(),
            port: 465,
            security: SmtpSecurity::Tls,
            username: Some("me".into()),
            password: Some("pw".into()),
            from: "predatarr@example.org".into(),
            to: to.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn urls_need_https_unless_allowed_and_no_login() {
        let mut c = Config::Ntfy { url: "https://ntfy.sh/secret-topic".into(), token: Some(" ".into()) };
        c.validate(false).unwrap();
        assert!(matches!(&c, Config::Ntfy { token: None, .. }));
        assert_eq!(c.summary(), "ntfy.sh", "the topic is a secret");
        let mut plain = Config::Ntfy { url: "http://10.0.0.2/t".into(), token: None };
        assert!(plain.validate(false).is_err());
        plain.validate(true).unwrap();
        for bad in ["https://ntfy.sh/", "https://u:p@ntfy.sh/t", "ftp://x/t", "https://x/t#f", "nope"] {
            assert!(Config::Ntfy { url: bad.into(), token: None }.validate(true).is_err(), "{bad}");
        }
        let mut hook = Config::Webhook { url: "https://hooks.example/a?b=c".into(), secret: Some("s3".into()) };
        hook.validate(false).unwrap();
        assert_eq!(hook.summary(), "hooks.example");
    }

    #[test]
    fn no_channel_sends_to_a_link_local_or_unspecified_address() {
        for url in [
            "http://169.254.169.254/latest/meta-data",
            "https://[fe80::1]/x",
            "https://[::ffff:169.254.169.254]/x",
            "http://2852039166/x",
            "http://0.0.0.0/x",
            "https://224.0.0.1/x",
        ] {
            assert!(Config::Webhook { url: url.into(), secret: None }.validate(true).is_err(), "{url}");
            assert!(Config::Ntfy { url: format!("{url}/topic"), token: None }.validate(true).is_err(), "{url}");
        }
        for host in ["169.254.169.254", "0.0.0.0", "2852039166", "0xa9fea9fe"] {
            let mut c = email(&["a@b.example"]);
            if let Config::Email { host: h, .. } = &mut c {
                *h = host.into();
            }
            assert!(c.validate(false).is_err(), "{host}");
        }
        // The local network stays allowed: a self-hosted ntfy or mail server lives there.
        Config::Webhook { url: "http://192.168.1.5:8080/hook".into(), secret: None }.validate(true).unwrap();
        let mut lan = email(&["a@b.example"]);
        if let Config::Email { host, .. } = &mut lan {
            *host = "192.168.1.5".into();
        }
        lan.validate(false).unwrap();
    }

    #[test]
    fn mail_addresses_cannot_carry_header_or_command_tricks() {
        let mut ok = email(&[" a@b.example ", "c@d.example", "a@b.example"]);
        ok.validate(false).unwrap();
        assert_eq!(ok.summary(), "mail.example.org:465, 2 recipients");
        for bad in [
            "a@b.example\r\nBcc: x@y.example",
            "<a@b.example>",
            "a@b.example>,c@d.example",
            "nodomain",
            "a@localhost",
            "a b@c.example",
            "ä@b.example",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
            assert!(email(&[bad]).validate(false).is_err());
        }
        assert!(email(&[]).validate(false).is_err());
        let many: Vec<String> = (0..11).map(|i| format!("u{i}@x.example")).collect();
        assert!(email(&many.iter().map(String::as_str).collect::<Vec<_>>()).validate(false).is_err());
    }

    #[test]
    fn a_login_comes_whole_and_debug_shows_no_secret() {
        let mut half = email(&["a@b.example"]);
        if let Config::Email { password, .. } = &mut half {
            *password = None;
        }
        assert!(half.validate(false).is_err());
        let c = Config::Webhook { url: "https://h/x".into(), secret: Some("topsecret".into()) };
        assert_eq!(format!("{c:?}"), "Config(webhook)");
        let back = Config::from_json(&c.to_json()).unwrap();
        assert!(matches!(back, Config::Webhook { secret: Some(s), .. } if s == "topsecret"));
    }
}
