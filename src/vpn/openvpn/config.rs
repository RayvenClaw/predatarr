//! An `.ovpn` file. Paths in it are refused, never opened, and hooks are ignored: a config comes
//! from a form, so it reads nothing from this disk and runs nothing. Directives that would change
//! what a connection means, and that predatarr does not do, are refused rather than skipped.

use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use zeroize::Zeroizing;

use super::data::Cipher;
use crate::secrets::SecretString;
use crate::vpn::wireguard::usable_server;

const STATIC_KEY_BEGIN: &str = "-----BEGIN OpenVPN Static key V1-----";
const STATIC_KEY_END: &str = "-----END OpenVPN Static key V1-----";
pub const STATIC_KEY_LEN: usize = 256;
const CREDENTIAL_MAX: usize = 255;
const DEFAULT_PORT: u16 = 1194;
const REMOTES_MAX: usize = 32;
/// OpenVPN's default.
const RENEG: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub port: u16,
    pub tcp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Both,
    Normal,
    Inverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digest {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Digest {
    fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_uppercase().replace('-', "").as_str() {
            "SHA1" => Some(Self::Sha1),
            "SHA256" => Some(Self::Sha256),
            "SHA384" => Some(Self::Sha384),
            "SHA512" => Some(Self::Sha512),
            _ => None,
        }
    }
}

/// What protects the control channel before TLS.
pub enum ControlKey {
    None,
    Auth { key: Zeroizing<Vec<u8>>, direction: Direction, digest: Digest },
    Crypt { key: Zeroizing<Vec<u8>> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameCheck {
    Exact(String),
    Prefix(String),
}

pub struct Config {
    pub remotes: Vec<Remote>,
    pub ca: Vec<CertificateDer<'static>>,
    pub cert: Vec<CertificateDer<'static>>,
    pub key: Option<Zeroizing<Vec<u8>>>,
    pub control_key: ControlKey,
    pub name_check: Option<NameCheck>,
    pub login: Option<(SecretString, SecretString)>,
    pub ciphers: Vec<Cipher>,
    /// The cipher a server without negotiation uses.
    pub fallback_cipher: Option<Cipher>,
    pub dns: Vec<std::net::IpAddr>,
    pub reneg: Duration,
}

fn tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c == '#' || c == ';' => break,
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

fn static_key(text: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let body = text
        .split_once(STATIC_KEY_BEGIN)
        .and_then(|(_, rest)| rest.split_once(STATIC_KEY_END))
        .ok_or("The static key block is not valid.")?
        .0;
    let hex: Zeroizing<String> = Zeroizing::new(body.chars().filter(|c| !c.is_whitespace()).collect());
    let key = Zeroizing::new(crate::hex::decode(&hex).ok_or("The static key block is not valid.")?);
    if key.len() != STATIC_KEY_LEN {
        return Err("The static key block is not valid.");
    }
    Ok(key)
}

fn certificates(text: &str) -> Result<Vec<CertificateDer<'static>>, &'static str> {
    let certs: Vec<_> = CertificateDer::pem_slice_iter(text.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|_| "A certificate block is not valid PEM.")?;
    if certs.is_empty() {
        return Err("A certificate block is empty.");
    }
    Ok(certs)
}

fn bad_file() -> &'static str {
    "Certificates and keys must be inline in the config, in blocks such as <ca>…</ca>: predatarr opens no files a config names."
}

fn protocol(name: &str) -> Result<bool, &'static str> {
    match name {
        "udp" | "udp4" | "udp6" => Ok(false),
        "tcp" | "tcp4" | "tcp6" | "tcp-client" | "tcp4-client" | "tcp6-client" => Ok(true),
        _ => Err("The protocol must be udp or tcp."),
    }
}

/// Everything a config says, before it is checked as a whole.
#[derive(Default)]
struct Raw {
    remotes: Vec<(String, Option<u16>, Option<bool>)>,
    port: Option<u16>,
    tcp: bool,
    ca: Option<String>,
    cert: Option<String>,
    key: Option<Zeroizing<String>>,
    tls_auth: Option<Zeroizing<Vec<u8>>>,
    tls_crypt: Option<Zeroizing<Vec<u8>>>,
    direction: Option<Direction>,
    digest: Option<Digest>,
    name_check: Option<NameCheck>,
    wants_login: bool,
    ciphers: Vec<Cipher>,
    fallback: Option<Cipher>,
    dns: Vec<std::net::IpAddr>,
    reneg: Option<Duration>,
}

impl Raw {
    fn directive(&mut self, words: &[String]) -> Result<(), &'static str> {
        let Some((name, args)) = words.split_first() else { return Ok(()) };
        let arg = |n: usize| args.get(n).map(String::as_str);
        match name.as_str() {
            "remote" => {
                let host = arg(0).ok_or("A remote needs a host.")?.to_ascii_lowercase();
                let port = arg(1).map(|p| p.parse().map_err(|_| "A remote's port is not valid.")).transpose()?;
                let proto = arg(2).map(protocol).transpose()?;
                self.remotes.push((host, port, proto));
            }
            "port" | "rport" => {
                self.port = Some(arg(0).and_then(|p| p.parse().ok()).ok_or("The port is not valid.")?);
            }
            "proto" => self.tcp = protocol(arg(0).unwrap_or(""))?,
            "dev" | "dev-type" => {
                if arg(0).is_some_and(|d| d.starts_with("tap")) {
                    return Err("Only tun configs work here, not tap.");
                }
            }
            "ca" | "cert" | "key" | "tls-crypt" if arg(0).is_some_and(|a| a != "[inline]") => return Err(bad_file()),
            "tls-auth" if arg(0).is_some_and(|a| a != "[inline]" && a != "0" && a != "1") => return Err(bad_file()),
            "tls-auth" => {
                if let Some(direction) = args.last().map(String::as_str) {
                    self.key_direction(direction)?;
                }
            }
            "key-direction" => self.key_direction(arg(0).unwrap_or(""))?,
            "auth" => {
                if let Some(digest) = arg(0).filter(|d| !d.eq_ignore_ascii_case("none")) {
                    self.digest = Some(Digest::parse(digest).ok_or("That auth digest is not supported.")?);
                }
            }
            "cipher" => self.fallback = arg(0).and_then(Cipher::parse),
            "data-ciphers" | "ncp-ciphers" => {
                self.ciphers = arg(0).unwrap_or("").split(':').filter_map(Cipher::parse).collect();
            }
            "auth-user-pass" => self.wants_login = true,
            "verify-x509-name" => {
                let value = arg(0).ok_or("verify-x509-name needs a name.")?;
                self.name_check = Some(match arg(1) {
                    Some("name-prefix") => NameCheck::Prefix(value.to_owned()),
                    Some("name") => NameCheck::Exact(value.to_owned()),
                    None | Some("subject") => NameCheck::Exact(common_name(value)?.to_owned()),
                    Some(_) => return Err("That verify-x509-name type is not known."),
                });
            }
            "dhcp-option" => {
                if matches!(arg(0), Some("DNS" | "DNS6")) {
                    self.dns.extend(arg(1).and_then(|ip| ip.parse::<std::net::IpAddr>().ok()));
                }
            }
            "reneg-sec" => {
                let seconds: u64 = arg(0).and_then(|s| s.parse().ok()).ok_or("reneg-sec is not valid.")?;
                self.reneg = Some(Duration::from_secs(seconds));
            }
            "tls-crypt-v2" => return Err("tls-crypt-v2 is not supported. Use a tls-crypt or tls-auth config."),
            "pkcs12" => return Err("Use the certificate and key as PEM blocks, not pkcs12."),
            "secret" => return Err("Static-key mode is not supported: it has no TLS and no forward secrecy."),
            "fragment" => return Err("The fragment option is not supported."),
            "http-proxy" | "socks-proxy" => return Err("A VPN behind another proxy is not supported."),
            "peer-fingerprint" | "verify-hash" => {
                return Err("Certificate pinning options are not supported. Use a <ca>.");
            }
            "tls-server" | "server" | "mode" | "tcp-server" => return Err("That is a server config."),
            _ => {}
        }
        Ok(())
    }

    fn key_direction(&mut self, value: &str) -> Result<(), &'static str> {
        self.direction = Some(match value {
            "0" => Direction::Normal,
            "1" => Direction::Inverse,
            "" | "[inline]" => return Ok(()),
            _ => return Err("The key direction is 0 or 1."),
        });
        Ok(())
    }

    fn block(&mut self, name: &str, body: &str) -> Result<(), &'static str> {
        match name {
            "ca" => self.ca = Some(body.to_owned()),
            "cert" => self.cert = Some(body.to_owned()),
            "key" => self.key = Some(Zeroizing::new(body.to_owned())),
            "tls-auth" => self.tls_auth = Some(static_key(body)?),
            "tls-crypt" => self.tls_crypt = Some(static_key(body)?),
            "tls-crypt-v2" => return Err("tls-crypt-v2 is not supported. Use a tls-crypt or tls-auth config."),
            "pkcs12" => return Err("Use the certificate and key as PEM blocks, not pkcs12."),
            _ => {}
        }
        Ok(())
    }
}

/// The name in a `verify-x509-name` subject: `CN=x`, alone or in a longer subject.
fn common_name(value: &str) -> Result<&str, &'static str> {
    value
        .split([',', '/'])
        .map(str::trim)
        .find_map(|part| part.strip_prefix("CN=").or_else(|| part.strip_prefix("CN = ")))
        .filter(|name| !name.is_empty())
        .ok_or("verify-x509-name needs a CN.")
}

fn credential(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.is_empty() && v.len() <= CREDENTIAL_MAX && !v.chars().any(char::is_control))
}

impl Config {
    pub fn parse(text: &str, username: Option<&str>, password: Option<&str>) -> Result<Self, &'static str> {
        let mut raw = Raw::default();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let line = line.trim();
            if line == "<connection>" || line == "</connection>" {
                continue;
            }
            if let Some(name) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')).filter(|n| !n.starts_with('/'))
            {
                let close = format!("</{name}>");
                let mut body = Zeroizing::new(String::new());
                loop {
                    let Some(next) = lines.next() else { return Err("A block in the config never ends.") };
                    if next.trim() == close {
                        break;
                    }
                    body.push_str(next);
                    body.push('\n');
                }
                raw.block(name, &body)?;
                continue;
            }
            raw.directive(&tokens(line))?;
        }
        Self::from_raw(raw, username, password)
    }

    fn from_raw(raw: Raw, username: Option<&str>, password: Option<&str>) -> Result<Self, &'static str> {
        if raw.remotes.is_empty() {
            return Err("The config has no remote.");
        }
        if raw.remotes.len() > REMOTES_MAX {
            return Err("The config has too many remotes.");
        }
        let mut remotes = Vec::with_capacity(raw.remotes.len());
        for (host, port, tcp) in raw.remotes {
            let port = port.or(raw.port).unwrap_or(DEFAULT_PORT);
            if port == 0 {
                return Err("The port is not valid.");
            }
            usable_server(&host, port)?;
            remotes.push(Remote { host, port, tcp: tcp.unwrap_or(raw.tcp) });
        }
        let ca = certificates(raw.ca.as_deref().ok_or("The config has no <ca>.")?)?;
        let cert = raw.cert.as_deref().map(certificates).transpose()?.unwrap_or_default();
        let key = raw
            .key
            .as_ref()
            .map(|pem| {
                if pem.contains("ENCRYPTED") {
                    return Err("The private key is encrypted. Paste it decrypted: it is stored encrypted here.");
                }
                let der =
                    PrivateKeyDer::from_pem_slice(pem.as_bytes()).map_err(|_| "The private key is not valid PEM.")?;
                Ok(Zeroizing::new(der.secret_der().to_vec()))
            })
            .transpose()?;
        if cert.is_empty() != key.is_none() {
            return Err("A client certificate needs its key, and a key its certificate.");
        }
        let login = match (credential(username), credential(password)) {
            (Some(user), Some(pass)) => Some((SecretString::from(user), SecretString::from(pass))),
            (None, None) if username.is_none() && password.is_none() => None,
            _ => return Err("A VPN user and password are 1–255 bytes, with no control characters."),
        };
        if raw.wants_login && login.is_none() {
            return Err("This config asks for a user and password.");
        }
        if login.is_none() && cert.is_empty() {
            return Err("The config has neither a client certificate nor a user and password.");
        }
        let control_key = match (raw.tls_crypt, raw.tls_auth) {
            (Some(_), Some(_)) => return Err("A config has tls-auth or tls-crypt, not both."),
            (Some(key), None) => ControlKey::Crypt { key },
            (None, Some(key)) => ControlKey::Auth {
                key,
                direction: raw.direction.unwrap_or(Direction::Both),
                digest: raw.digest.unwrap_or(Digest::Sha1),
            },
            (None, None) => ControlKey::None,
        };
        let ciphers = if raw.ciphers.is_empty() { Cipher::ALL.to_vec() } else { raw.ciphers };
        Ok(Self {
            remotes,
            ca,
            cert,
            key,
            control_key,
            name_check: raw.name_check,
            login,
            ciphers,
            fallback_cipher: raw.fallback,
            dns: raw.dns,
            reneg: raw.reneg.unwrap_or(RENEG),
        })
    }

    /// The same servers, checked the same way.
    pub fn same_party(&self, other: &Self) -> bool {
        self.remotes == other.remotes && self.ca == other.ca && self.name_check == other.name_check
    }

    pub fn server(&self) -> (&str, u16) {
        self.remotes.first().map_or(("", 0), |r| (r.host.as_str(), r.port))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    pub(crate) fn key_block() -> String {
        let hex = "00112233445566778899aabbccddeeff".repeat(16);
        format!("{STATIC_KEY_BEGIN}\n{hex}\n{STATIC_KEY_END}\n")
    }

    fn ca() -> String {
        crate::tls::generate(&["ca.test".to_owned()]).unwrap().0
    }

    fn good() -> String {
        format!(
            "client\ndev tun\nproto udp\nremote VPN.example 1195\nremote b.example 443 tcp\nauth-user-pass\n\
             auth SHA256\ncipher AES-256-CBC\ndata-ciphers AES-256-GCM:AES-128-CBC\nscript-security 2\nup /bin/evil\n\
             verify-x509-name 'C=US, CN=srv.example' subject\ndhcp-option DNS 10.8.0.1\nkey-direction 1\n\
             <ca>\n{}</ca>\n<tls-auth>\n{}</tls-auth>\n",
            ca(),
            key_block()
        )
    }

    fn parse(text: &str) -> Result<Config, &'static str> {
        Config::parse(text, Some("bob"), Some("hunter2"))
    }

    #[test]
    fn reads_a_provider_style_config() {
        let c = parse(&good()).unwrap();
        assert_eq!(c.server(), ("vpn.example", 1195));
        assert!(!c.remotes[0].tcp);
        assert_eq!(c.remotes[1], Remote { host: "b.example".into(), port: 443, tcp: true });
        assert!(matches!(
            c.control_key,
            ControlKey::Auth { direction: Direction::Inverse, digest: Digest::Sha256, .. }
        ));
        assert_eq!(c.ciphers, vec![Cipher::Aes256Gcm], "the CBC one is dropped");
        assert_eq!(c.fallback_cipher, None);
        assert_eq!(c.name_check, Some(NameCheck::Exact("srv.example".into())));
        assert_eq!(c.dns, vec!["10.8.0.1".parse::<std::net::IpAddr>().unwrap()]);
    }

    #[test]
    fn opens_no_files() {
        let g = good();
        for line in ["ca /etc/passwd", "cert /etc/passwd", "key /etc/shadow", "tls-auth ta.key 1", "tls-crypt tc.key"] {
            assert_eq!(parse(&format!("{g}{line}\n")).err(), Some(bad_file()), "{line}");
        }
    }

    #[test]
    fn refuses_what_it_does_not_do() {
        let g = good();
        for line in [
            "dev tap0",
            "tls-crypt-v2 x",
            "pkcs12 x",
            "secret x",
            "fragment 1300",
            "socks-proxy 1.2.3.4 1080",
            "http-proxy 1.2.3.4 8080",
            "verify-hash AA",
            "peer-fingerprint AA",
            "mode server",
            "remote 169.254.169.254 1194",
            "proto icmp",
            "auth MD5",
        ] {
            assert!(parse(&format!("{g}{line}\n")).is_err(), "{line}");
        }
    }

    #[test]
    fn needs_a_whole_identity() {
        let g = good();
        assert!(Config::parse(&g, None, None).is_err(), "auth-user-pass with no login");
        assert!(Config::parse(&g, Some("a\nb"), Some("c")).is_err());
        assert!(Config::parse(&g, Some("bob"), None).is_err());
        assert!(parse(&g.replace("<ca>", "<x>").replace("</ca>", "</x>")).is_err(), "no ca");
        assert!(parse(&g.replace("remote ", "#remote ")).is_err(), "no remote");
        assert!(parse(&format!("{g}<cert>\n{}</cert>\n", ca())).is_err(), "certificate without its key");
        assert!(parse(&format!("{g}<ca>\nnever closed")).is_err());
    }

    #[test]
    fn tls_crypt_and_a_bad_static_key() {
        let g = good().replace("tls-auth>", "tls-crypt>");
        assert!(matches!(parse(&g).unwrap().control_key, ControlKey::Crypt { .. }));
        assert!(parse(&g.replace(&"00112233445566778899aabbccddeeff".repeat(16), "00")).is_err());
    }

    #[test]
    fn splits_words_like_openvpn() {
        assert_eq!(tokens(r#"a "b c" 'd' # e"#), ["a", "b c", "d"]);
        assert_eq!(tokens("  ; all comment"), Vec::<String>::new());
    }
}
