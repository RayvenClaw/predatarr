//! Outbound proxies (SPEC §7.11): the parts of a saved proxy, and the tunnels the NNTP client opens
//! through one. HTTP traffic goes through reqwest's own proxy support; NNTP is not HTTP, so its
//! CONNECT and SOCKS5 (RFC 1928, RFC 1929) are here. TLS to the far end runs inside the tunnel and
//! is verified as on a direct connection, so a proxy sees only an encrypted stream.

use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use crate::arr::validate_proxy_url;
use crate::db::proxies as db;
use crate::secrets::{SecretKey, SecretString};
use crate::vpn::VpnSecret;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The most a proxy may say before its `CONNECT` answer ends.
const MAX_CONNECT_ANSWER: usize = 8 * 1024;
/// What the Test button fetches through a proxy: it needs no account and names the address the
/// request came from. Only that button calls it.
pub const TEST_HOST: &str = "www.cloudflare.com";
pub const TEST_PATH: &str = "/cdn-cgi/trace";
/// The most of the answer the test reads.
const MAX_TEST_ANSWER: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Http,
    Https,
    /// Names are resolved here, then only the address goes to the proxy.
    Socks5,
    /// Names are resolved at the proxy, so DNS leaves through it too.
    Socks5h,
    /// A VPN run in this process (src/vpn): a `.conf`, not an address and a login.
    Wireguard,
    /// A VPN run in this process (src/vpn): an `.ovpn`, and a login if it asks for one.
    Openvpn,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
            Self::Socks5h => "socks5h",
            Self::Wireguard => "wireguard",
            Self::Openvpn => "openvpn",
        }
    }

    pub fn is_vpn(self) -> bool {
        matches!(self, Self::Wireguard | Self::Openvpn)
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "http" => Some(Self::Http),
            "https" => Some(Self::Https),
            "socks5" => Some(Self::Socks5),
            "socks5h" => Some(Self::Socks5h),
            "wireguard" => Some(Self::Wireguard),
            "openvpn" => Some(Self::Openvpn),
            _ => None,
        }
    }
}

/// A proxy ready to dial. `Debug` shows neither its credentials nor its URL.
pub struct Endpoint {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
    username: Option<SecretString>,
    password: Option<SecretString>,
    /// With the credentials; what reqwest takes.
    url: SecretString,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Endpoint({}://{}:{})", self.scheme.as_str(), self.host, self.port)
    }
}

/// Bytes of a field a proxy protocol can carry.
const CREDENTIAL_MAX: usize = 255;

fn encode_component(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>().replace('+', "%20")
}

/// A host as stored: lower case, an IPv6 address without its brackets.
pub fn bare_host(host: &str) -> String {
    host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

impl Endpoint {
    /// From the fields of the form. Everything is checked here: this is the trust boundary.
    pub fn new(
        scheme: Scheme,
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
    ) -> Result<Self, &'static str> {
        let host = host.trim();
        let plain_host = !host.is_empty()
            && host.len() <= 253
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']'));
        if !plain_host {
            return Err("The host is not valid.");
        }
        if port == 0 {
            return Err("The port is 1–65535.");
        }
        for value in [username, password].into_iter().flatten() {
            if value.is_empty() || value.len() > CREDENTIAL_MAX || value.chars().any(char::is_control) {
                return Err("A proxy user or password is 1–255 bytes, with no control characters.");
            }
        }
        if password.is_some() && username.is_none() {
            return Err("A proxy password needs a user.");
        }
        let auth = match (username, password) {
            (Some(u), Some(p)) => format!("{}:{}@", encode_component(u), encode_component(p)),
            (Some(u), None) => format!("{}@", encode_component(u)),
            _ => String::new(),
        };
        // Stored bare, as the list shows it and the edit form sends it back: an IPv6 address gets
        // its brackets in the URL either way.
        let host = bare_host(host);
        let in_url = if host.contains(':') { format!("[{host}]") } else { host.clone() };
        let url = Zeroizing::new(format!("{}://{auth}{in_url}:{port}", scheme.as_str()));
        validate_proxy_url(&url)?;
        Ok(Self {
            scheme,
            host,
            port,
            username: username.map(SecretString::from),
            password: password.map(SecretString::from),
            url: SecretString::from(url.as_str()),
        })
    }

    /// From a URL as stored or as the old per-indexer field held it.
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        let url = validate_proxy_url(raw)?;
        let scheme = Scheme::parse(url.scheme()).ok_or("The proxy URL is not valid.")?;
        let host = url.host_str().ok_or("The proxy URL needs a host.")?.to_owned();
        let port = url.port_or_known_default().unwrap_or(1080);
        let decode = |s: &str| percent_decode(s);
        let username = (!url.username().is_empty()).then(|| decode(url.username()));
        let password = url.password().map(decode);
        Self::new(scheme, &host, port, username.as_deref(), password.as_deref())
    }

    pub fn url(&self) -> &str {
        self.url.expose_secret()
    }

    pub fn username(&self) -> Option<&str> {
        self.username.as_ref().map(|u| u.expose_secret())
    }

    pub fn password(&self) -> Option<&str> {
        self.password.as_ref().map(|p| p.expose_secret())
    }

    pub fn summary(&self) -> Summary<'_> {
        Summary {
            scheme: self.scheme,
            host: &self.host,
            port: self.port,
            username: self.username(),
            has_password: self.password.is_some(),
        }
    }
}

/// What the list of proxies shows of one, unsealed.
pub struct Summary<'a> {
    pub scheme: Scheme,
    pub host: &'a str,
    pub port: u16,
    pub username: Option<&'a str>,
    pub has_password: bool,
}

fn percent_decode(s: &str) -> String {
    // `Url` keeps user and password percent-encoded; form decoding would turn `+` into a space.
    let plus_safe = s.replace('+', "%2B");
    url::form_urlencoded::parse(format!("x={}", plus_safe.replace('&', "%26")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

pub fn aad(id: i64) -> Vec<u8> {
    format!("proxy_server:{id}").into_bytes()
}

pub fn seal(key: &SecretKey, id: i64, endpoint: &Endpoint) -> Vec<u8> {
    key.encrypt(endpoint.url().as_bytes(), &aad(id))
}

pub fn seal_vpn(key: &SecretKey, id: i64, secret: &VpnSecret) -> Vec<u8> {
    key.encrypt(&secret.to_json(), &aad(id))
}

/// What proxy `id` holds, unsealed, and nothing started from it.
pub enum Saved {
    Url(Endpoint),
    Vpn(VpnSecret),
}

pub fn read(key: &SecretKey, id: i64, sealed: &[u8]) -> Option<Saved> {
    let plain = key.decrypt(sealed, &aad(id)).ok()?;
    if let Some(secret) = VpnSecret::from_json(&plain) {
        return Some(Saved::Vpn(secret));
    }
    Endpoint::parse(std::str::from_utf8(&plain).ok()?).ok().map(Saved::Url)
}

/// Proxy `id`, ready to dial. A VPN is its tunnel's door on loopback, so a caller cannot tell it
/// from any other `socks5h` proxy. `None`: it cannot be read, and nothing may use it.
pub fn open(key: &SecretKey, id: i64, sealed: &[u8]) -> Option<Endpoint> {
    match read(key, id, sealed)? {
        Saved::Url(endpoint) => Some(endpoint),
        Saved::Vpn(secret) => Endpoint::parse(crate::vpn::saved(sealed, &secret)?.endpoint().url()).ok(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DialError {
    #[error("could not connect")]
    Tcp,
    #[error("timed out")]
    Timeout,
    /// The target's name cannot be sent or resolved.
    #[error("not a valid server name")]
    BadHost,
    #[error("the proxy could not be reached")]
    ProxyUnreachable,
    #[error("the proxy refused the user or password")]
    ProxyAuth,
    #[error("the proxy would not connect to the server")]
    ProxyRefused,
    #[error("the proxy's TLS certificate is not valid")]
    ProxyTls,
    #[error("the proxy's answer makes no sense")]
    ProxyProtocol,
}

impl DialError {
    /// Stable code for the API.
    pub fn code(self) -> &'static str {
        match self {
            Self::Tcp | Self::BadHost => "unreachable",
            Self::Timeout => "proxy_timeout",
            Self::ProxyUnreachable => "proxy_unreachable",
            Self::ProxyAuth => "proxy_auth_failed",
            Self::ProxyRefused => "proxy_refused",
            Self::ProxyTls => "proxy_tls_failed",
            Self::ProxyProtocol => "proxy_protocol",
        }
    }
}

pub trait Tunnel: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Tunnel for T {}

pub type Stream = Box<dyn Tunnel>;

/// A connection to `host:port`, direct or through `proxy`. No fallback: a proxy that fails is a
/// failed connection, never a direct one.
pub async fn dial(proxy: Option<&Endpoint>, host: &str, port: u16) -> Result<Stream, DialError> {
    let Some(proxy) = proxy else {
        let tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port)))
            .await
            .map_err(|_| DialError::Timeout)?
            .map_err(|_| DialError::Tcp)?;
        // Small commands and pipelined requests must not wait for Nagle.
        let _ = tcp.set_nodelay(true);
        return Ok(Box::new(tcp));
    };
    if host.is_empty() || host.len() > 253 || host.bytes().any(|b| b <= b' ' || matches!(b, b'/' | b'@')) {
        return Err(DialError::BadHost);
    }
    timeout(CONNECT_TIMEOUT, through(proxy, host, port)).await.map_err(|_| DialError::Timeout)?
}

async fn through(proxy: &Endpoint, host: &str, port: u16) -> Result<Stream, DialError> {
    let tcp = TcpStream::connect((proxy.host.as_str(), proxy.port)).await.map_err(|_| DialError::ProxyUnreachable)?;
    let _ = tcp.set_nodelay(true);
    match proxy.scheme {
        Scheme::Http => {
            let mut tcp = tcp;
            http_connect(&mut tcp, proxy, host, port).await?;
            Ok(Box::new(tcp))
        }
        Scheme::Https => {
            let config = crate::usenet::connect::tls_config(None).map_err(|_| DialError::ProxyTls)?;
            let name = ServerName::try_from(proxy.host.clone()).map_err(|_| DialError::ProxyTls)?;
            let mut tls =
                TlsConnector::from(Arc::clone(&config)).connect(name, tcp).await.map_err(|_| DialError::ProxyTls)?;
            http_connect(&mut tls, proxy, host, port).await?;
            Ok(Box::new(tls))
        }
        Scheme::Socks5 | Scheme::Socks5h => {
            let mut tcp = tcp;
            socks5(&mut tcp, proxy, host, port).await?;
            Ok(Box::new(tcp))
        }
        // Never built: a VPN opens as `socks5h`.
        Scheme::Wireguard | Scheme::Openvpn => Err(DialError::ProxyProtocol),
    }
}

fn authority(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut S,
    proxy: &Endpoint,
    host: &str,
    port: u16,
) -> Result<(), DialError> {
    let target = authority(host, port);
    let mut request = Zeroizing::new(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n"));
    if let Some(user) = proxy.username() {
        let pair = Zeroizing::new(format!("{user}:{}", proxy.password().unwrap_or("")));
        let token = base64::engine::general_purpose::STANDARD.encode(pair.as_bytes());
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    io.write_all(request.as_bytes()).await.map_err(|_| DialError::ProxyUnreachable)?;
    io.flush().await.map_err(|_| DialError::ProxyUnreachable)?;

    // One byte at a time: what follows the blank line belongs to the tunnel, not to this answer.
    let mut answer = Vec::with_capacity(128);
    while !answer.ends_with(b"\r\n\r\n") {
        if answer.len() >= MAX_CONNECT_ANSWER {
            return Err(DialError::ProxyProtocol);
        }
        let byte = io.read_u8().await.map_err(|_| DialError::ProxyProtocol)?;
        answer.push(byte);
    }
    let status = answer.split(|b| *b == b' ').nth(1).and_then(|s| std::str::from_utf8(s).ok());
    if !answer.starts_with(b"HTTP/1.") {
        return Err(DialError::ProxyProtocol);
    }
    match status.and_then(|s| s.parse::<u16>().ok()) {
        Some(200..=299) => Ok(()),
        Some(407) => Err(DialError::ProxyAuth),
        Some(_) => Err(DialError::ProxyRefused),
        None => Err(DialError::ProxyProtocol),
    }
}

const SOCKS_VERSION: u8 = 5;
const NO_AUTH: u8 = 0;
const USER_PASS: u8 = 2;
const NO_METHOD: u8 = 0xff;
const ATYP_V4: u8 = 1;
const ATYP_NAME: u8 = 3;
const ATYP_V6: u8 = 4;

async fn socks5<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut S,
    proxy: &Endpoint,
    host: &str,
    port: u16,
) -> Result<(), DialError> {
    let wrote = |_| DialError::ProxyUnreachable;
    let read = |_| DialError::ProxyProtocol;
    let offer: &[u8] =
        if proxy.username().is_some() { &[SOCKS_VERSION, 2, NO_AUTH, USER_PASS] } else { &[SOCKS_VERSION, 1, NO_AUTH] };
    io.write_all(offer).await.map_err(wrote)?;
    let mut choice = [0u8; 2];
    io.read_exact(&mut choice).await.map_err(read)?;
    if choice[0] != SOCKS_VERSION {
        return Err(DialError::ProxyProtocol);
    }
    match choice[1] {
        NO_AUTH => {}
        USER_PASS => {
            let (Some(user), password) = (proxy.username(), proxy.password().unwrap_or("")) else {
                return Err(DialError::ProxyAuth);
            };
            let mut login = Zeroizing::new(Vec::with_capacity(3 + user.len() + password.len()));
            login.push(1);
            login.push(u8::try_from(user.len()).map_err(|_| DialError::ProxyAuth)?);
            login.extend_from_slice(user.as_bytes());
            login.push(u8::try_from(password.len()).map_err(|_| DialError::ProxyAuth)?);
            login.extend_from_slice(password.as_bytes());
            io.write_all(&login).await.map_err(wrote)?;
            let mut status = [0u8; 2];
            io.read_exact(&mut status).await.map_err(read)?;
            if status[1] != 0 {
                return Err(DialError::ProxyAuth);
            }
        }
        NO_METHOD => return Err(DialError::ProxyAuth),
        _ => return Err(DialError::ProxyProtocol),
    }

    let mut request = vec![SOCKS_VERSION, 1, 0];
    let literal = host.parse::<IpAddr>().ok();
    let address = match (literal, proxy.scheme) {
        (Some(ip), _) => Some(ip),
        (None, Scheme::Socks5h) => None,
        (None, _) => {
            let found = tokio::net::lookup_host((host, port)).await.map_err(|_| DialError::Tcp)?.next();
            Some(found.ok_or(DialError::Tcp)?.ip())
        }
    };
    match address {
        Some(IpAddr::V4(ip)) => {
            request.push(ATYP_V4);
            request.extend_from_slice(&ip.octets());
        }
        Some(IpAddr::V6(ip)) => {
            request.push(ATYP_V6);
            request.extend_from_slice(&ip.octets());
        }
        None => {
            request.push(ATYP_NAME);
            request.push(u8::try_from(host.len()).map_err(|_| DialError::BadHost)?);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    io.write_all(&request).await.map_err(wrote)?;

    let mut head = [0u8; 4];
    io.read_exact(&mut head).await.map_err(read)?;
    if head[0] != SOCKS_VERSION {
        return Err(DialError::ProxyProtocol);
    }
    if head[1] != 0 {
        return Err(DialError::ProxyRefused);
    }
    let skip = match head[3] {
        ATYP_V4 => 4 + 2,
        ATYP_V6 => 16 + 2,
        ATYP_NAME => usize::from(io.read_u8().await.map_err(read)?) + 2,
        _ => return Err(DialError::ProxyProtocol),
    };
    let mut bound = vec![0u8; skip];
    io.read_exact(&mut bound).await.map_err(read)?;
    Ok(())
}

/// What a proxy test found.
pub struct Probe {
    pub exit_ip: Option<IpAddr>,
    pub latency_ms: u64,
}

/// Tunnel to `host:443` through `proxy`, TLS verified by `config`, and ask `path` where the request
/// came from: the same path NNTP takes, so a pass means Usenet works through it too.
pub async fn probe(
    proxy: &Endpoint,
    host: &str,
    path: &str,
    port: u16,
    config: &Arc<rustls::ClientConfig>,
) -> Result<Probe, DialError> {
    let started = std::time::Instant::now();
    let tunnel = dial(Some(proxy), host, port).await?;
    let name = ServerName::try_from(host.to_owned()).map_err(|_| DialError::BadHost)?;
    let work = async {
        let mut tls =
            TlsConnector::from(Arc::clone(config)).connect(name, tunnel).await.map_err(|_| DialError::ProxyRefused)?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: predatarr\r\n\r\n");
        tls.write_all(request.as_bytes()).await.map_err(|_| DialError::ProxyRefused)?;
        let mut answer = Vec::new();
        // Servers may end TLS without a close_notify; what arrived before that is the answer.
        let _ = (&mut tls).take(MAX_TEST_ANSWER as u64).read_to_end(&mut answer).await;
        Ok::<_, DialError>(answer)
    };
    let answer = timeout(CONNECT_TIMEOUT, work).await.map_err(|_| DialError::Timeout)??;
    if !answer.starts_with(b"HTTP/1.1 2") && !answer.starts_with(b"HTTP/1.0 2") {
        return Err(DialError::ProxyRefused);
    }
    let text = String::from_utf8_lossy(&answer);
    let exit_ip = text.lines().find_map(|l| l.strip_prefix("ip=")).and_then(|ip| ip.trim().parse().ok());
    Ok(Probe { exit_ip, latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX) })
}

/// Tell the running tunnels which saved VPN backs which (`backup_id`), at start and after every
/// change. `gone` is a VPN that was changed or deleted: its tunnel ends first.
pub async fn link_backups(pool: &sqlx::SqlitePool, key: &SecretKey, gone: Option<&[u8]>) -> Result<(), sqlx::Error> {
    // One at a time: a slower run must not put back what a later change took away.
    static LINKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = LINKING.lock().await;
    if let Some(gone) = gone {
        crate::vpn::forget(gone);
    }
    let rows = db::list(pool).await?;
    for row in &rows {
        let backup = rows.iter().find(|b| Some(b.id) == row.backup_id);
        let backup = backup.and_then(|b| match read(key, b.id, &b.url_enc) {
            Some(Saved::Vpn(secret)) => Some((b.url_enc.as_slice(), secret)),
            _ => None,
        });
        crate::vpn::set_backup(&row.url_enc, backup);
    }
    Ok(())
}

/// Turn each indexer's old sealed proxy URL into a saved proxy, once, at start. Indexers with the
/// same address share one. One that cannot be read stays as it is, and its indexer stays unusable.
pub async fn adopt_legacy(pool: &sqlx::SqlitePool, key: &SecretKey, now: i64) -> Result<(), sqlx::Error> {
    for (id, name, sealed) in db::legacy_indexers(pool).await? {
        let endpoint = key
            .decrypt(&sealed, &crate::db::indexers::outbound_proxy_aad(id))
            .ok()
            .and_then(|plain| Endpoint::parse(std::str::from_utf8(&plain).ok()?).ok());
        let Some(endpoint) = endpoint else {
            tracing::error!(indexer = id, "an indexer's proxy cannot be read; enter it again under Settings → Proxies");
            continue;
        };
        let mut found = None;
        for row in db::list(pool).await? {
            let known = read(key, row.id, &row.url_enc);
            if matches!(known, Some(Saved::Url(known)) if known.url() == endpoint.url()) {
                found = Some(row.id);
                break;
            }
        }
        let proxy = match found {
            Some(proxy) => proxy,
            None => {
                db::insert(
                    pool,
                    &legacy_name(id, &name),
                    &endpoint.summary(),
                    None,
                    |new| seal(key, new, &endpoint),
                    now,
                )
                .await?
            }
        };
        db::adopt(pool, id, proxy).await?;
        tracing::info!(indexer = id, proxy, "moved an indexer's proxy to the saved proxies");
    }
    Ok(())
}

/// A name for a proxy adopted from indexer `id`, within the 64-character limit. Indexer names are
/// unique, and the id keeps it so when one was cut short.
fn legacy_name(id: i64, indexer: &str) -> String {
    let short: String = indexer.chars().take(40).collect();
    format!("{short} proxy {id}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub(crate) mod tests {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    use super::*;

    fn endpoint(scheme: Scheme, port: u16, auth: Option<(&str, &str)>) -> Endpoint {
        Endpoint::new(scheme, "127.0.0.1", port, auth.map(|a| a.0), auth.map(|a| a.1)).unwrap()
    }

    /// One-shot echo target: whatever a tunnel reaches it, it answers `pong`.
    async fn target() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4];
                    if tcp.read_exact(&mut buf).await.is_ok() {
                        let _ = tcp.write_all(b"pong").await;
                    }
                });
            }
        });
        port
    }

    /// A bare HTTP CONNECT proxy that wants `auth`, and records what it was sent.
    async fn http_proxy(auth: Option<&'static str>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut reader = BufReader::new(tcp);
                    let mut head = Vec::new();
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).await.unwrap();
                        if line == "\r\n" {
                            break;
                        }
                        head.push(line);
                    }
                    let mut tcp = reader.into_inner();
                    let target = head[0].split(' ').nth(1).unwrap().to_owned();
                    if let Some(want) = auth
                        && !head.iter().any(|l| l.trim_end() == format!("Proxy-Authorization: Basic {want}"))
                    {
                        tcp.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await.unwrap();
                        return;
                    }
                    if target.ends_with(":1") {
                        tcp.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await.unwrap();
                        return;
                    }
                    let mut far = TcpStream::connect(&target).await.unwrap();
                    tcp.write_all(b"HTTP/1.1 200 Connection established\r\nVia: test\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut far).await;
                });
            }
        });
        port
    }

    /// A SOCKS5 proxy, RFC 1928 and 1929, that wants `auth` and resolves names itself.
    pub(crate) async fn socks_proxy(
        auth: Option<(&'static str, &'static str)>,
    ) -> (u16, Arc<std::sync::Mutex<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let mut hello = [0u8; 2];
                    tcp.read_exact(&mut hello).await.unwrap();
                    let mut methods = vec![0u8; hello[1] as usize];
                    tcp.read_exact(&mut methods).await.unwrap();
                    if let Some((user, pass)) = auth {
                        if !methods.contains(&USER_PASS) {
                            tcp.write_all(&[5, NO_METHOD]).await.unwrap();
                            return;
                        }
                        tcp.write_all(&[5, USER_PASS]).await.unwrap();
                        let mut head = [0u8; 2];
                        tcp.read_exact(&mut head).await.unwrap();
                        let mut u = vec![0u8; head[1] as usize];
                        tcp.read_exact(&mut u).await.unwrap();
                        let plen = tcp.read_u8().await.unwrap();
                        let mut p = vec![0u8; plen as usize];
                        tcp.read_exact(&mut p).await.unwrap();
                        let ok = u == user.as_bytes() && p == pass.as_bytes();
                        tcp.write_all(&[1, u8::from(!ok)]).await.unwrap();
                        if !ok {
                            return;
                        }
                    } else {
                        tcp.write_all(&[5, NO_AUTH]).await.unwrap();
                    }
                    let mut req = [0u8; 4];
                    tcp.read_exact(&mut req).await.unwrap();
                    log.lock().unwrap().push(req[3]);
                    let host = match req[3] {
                        ATYP_V4 => {
                            let mut ip = [0u8; 4];
                            tcp.read_exact(&mut ip).await.unwrap();
                            IpAddr::from(ip).to_string()
                        }
                        ATYP_NAME => {
                            let n = tcp.read_u8().await.unwrap();
                            let mut name = vec![0u8; n as usize];
                            tcp.read_exact(&mut name).await.unwrap();
                            String::from_utf8(name).unwrap()
                        }
                        ATYP_V6 => {
                            let mut ip = [0u8; 16];
                            tcp.read_exact(&mut ip).await.unwrap();
                            IpAddr::from(ip).to_string()
                        }
                        _ => panic!("unexpected address type"),
                    };
                    let port = tcp.read_u16().await.unwrap();
                    let far = TcpStream::connect((host.as_str(), port)).await;
                    let Ok(mut far) = far else {
                        tcp.write_all(&[5, 5, 0, ATYP_V4, 0, 0, 0, 0, 0, 0]).await.unwrap();
                        return;
                    };
                    tcp.write_all(&[5, 0, 0, ATYP_V4, 127, 0, 0, 1, 0, 80]).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut far).await;
                });
            }
        });
        (port, seen)
    }

    async fn ping(mut stream: Stream) {
        stream.write_all(b"ping").await.unwrap();
        let mut answer = [0u8; 4];
        stream.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"pong");
    }

    #[tokio::test]
    async fn tunnels_through_http_connect() {
        let far = target().await;
        let open = http_proxy(None).await;
        ping(dial(Some(&endpoint(Scheme::Http, open, None)), "127.0.0.1", far).await.unwrap()).await;

        // "bob:secret"
        let locked = http_proxy(Some("Ym9iOnNlY3JldA==")).await;
        let good = endpoint(Scheme::Http, locked, Some(("bob", "secret")));
        ping(dial(Some(&good), "127.0.0.1", far).await.unwrap()).await;
        let bad = endpoint(Scheme::Http, locked, Some(("bob", "wrong")));
        assert_eq!(dial(Some(&bad), "127.0.0.1", far).await.err(), Some(DialError::ProxyAuth));
        assert_eq!(dial(Some(&good), "127.0.0.1", 1).await.err(), Some(DialError::ProxyRefused));
    }

    #[tokio::test]
    async fn tunnels_through_socks5() {
        let far = target().await;
        let (open, _) = socks_proxy(None).await;
        ping(dial(Some(&endpoint(Scheme::Socks5, open, None)), "127.0.0.1", far).await.unwrap()).await;

        let (locked, _) = socks_proxy(Some(("bob", "secret"))).await;
        let good = endpoint(Scheme::Socks5, locked, Some(("bob", "secret")));
        ping(dial(Some(&good), "127.0.0.1", far).await.unwrap()).await;
        let bad = endpoint(Scheme::Socks5, locked, Some(("bob", "wrong")));
        assert_eq!(dial(Some(&bad), "127.0.0.1", far).await.err(), Some(DialError::ProxyAuth));
        let none = endpoint(Scheme::Socks5, locked, None);
        assert_eq!(dial(Some(&none), "127.0.0.1", far).await.err(), Some(DialError::ProxyAuth));
        assert_eq!(dial(Some(&good), "127.0.0.1", 1).await.err(), Some(DialError::ProxyRefused));
    }

    #[tokio::test]
    async fn only_socks5h_leaves_the_name_to_the_proxy() {
        let far = target().await;
        let (port, seen) = socks_proxy(None).await;
        ping(dial(Some(&endpoint(Scheme::Socks5h, port, None)), "localhost", far).await.unwrap()).await;
        // Whether this one connects depends on which address `localhost` gives first: `target` is v4.
        let _ = dial(Some(&endpoint(Scheme::Socks5, port, None)), "localhost", far).await;
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], ATYP_NAME);
        assert_ne!(seen[1], ATYP_NAME, "resolved here");
    }

    #[tokio::test]
    async fn a_dead_proxy_never_means_a_direct_connection() {
        let far = target().await;
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        for scheme in [Scheme::Http, Scheme::Socks5, Scheme::Socks5h] {
            assert_eq!(
                dial(Some(&endpoint(scheme, free, None)), "127.0.0.1", far).await.err(),
                Some(DialError::ProxyUnreachable)
            );
        }
    }

    #[tokio::test]
    async fn nonsense_from_a_proxy_is_an_error_not_a_hang() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let _ = tcp.write_all(&[b'x'; MAX_CONNECT_ANSWER + 10]).await;
            }
        });
        assert_eq!(
            dial(Some(&endpoint(Scheme::Http, port, None)), "127.0.0.1", 80).await.err(),
            Some(DialError::ProxyProtocol)
        );
        assert_eq!(
            dial(Some(&endpoint(Scheme::Socks5, port, None)), "127.0.0.1", 80).await.err(),
            Some(DialError::ProxyProtocol)
        );
    }

    #[test]
    fn fields_become_a_url_and_back() {
        let e = Endpoint::new(Scheme::Socks5h, "Proxy.Example", 1080, Some("a b+c"), Some("p@ss:w/rd&")).unwrap();
        let back = Endpoint::parse(e.url()).unwrap();
        assert_eq!(back.username(), Some("a b+c"));
        assert_eq!(back.password(), Some("p@ss:w/rd&"));
        assert_eq!((back.scheme, back.host.as_str(), back.port), (Scheme::Socks5h, "proxy.example", 1080));

        let v6 = Endpoint::new(Scheme::Http, "[::1]", 3128, None, None).unwrap();
        assert_eq!(v6.host, "::1");
        assert_eq!(Endpoint::parse(v6.url()).unwrap().port, 3128);
    }

    #[test]
    fn bad_fields_are_refused() {
        for host in ["", "a b", "a/b", "user@host", "a\r\nb", &"x".repeat(254)] {
            assert!(Endpoint::new(Scheme::Http, host, 80, None, None).is_err(), "{host:?}");
        }
        assert!(Endpoint::new(Scheme::Http, "x.test", 0, None, None).is_err());
        assert!(Endpoint::new(Scheme::Http, "169.254.169.254", 80, None, None).is_err(), "link-local");
        assert!(Endpoint::new(Scheme::Http, "x.test", 80, None, Some("pw")).is_err(), "a password alone");
        assert!(Endpoint::new(Scheme::Http, "x.test", 80, Some("a\nb"), None).is_err());
        assert!(Endpoint::new(Scheme::Http, "x.test", 80, Some(&"x".repeat(256)), None).is_err());
    }

    #[test]
    fn debug_shows_no_credentials() {
        let e = Endpoint::new(Scheme::Http, "x.test", 80, Some("bob"), Some("hunter2")).unwrap();
        let shown = format!("{e:?}");
        assert!(!shown.contains("hunter2") && !shown.contains("bob"), "{shown}");
    }
}
