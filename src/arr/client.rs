//! The *arr HTTP client: https by default, no redirects, link-local
//! destinations refused, body caps, GET-only retries (SPEC §7.6, §8.2).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Method, StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::canonical_ip;
use crate::secrets::SecretString;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const LIST_TIMEOUT: Duration = Duration::from_secs(300);
/// The longest any response may go without sending a byte, on every request of the shared client:
/// a stalled or half-open connection otherwise held a request with no total timeout (the IMDb
/// download) forever. As long as [`LIST_TIMEOUT`], since an *arr may think that long before its
/// first byte.
pub const READ_STALL: Duration = LIST_TIMEOUT;
/// TCP keepalive probes on idle pooled connections, so a peer that vanished is noticed.
const TCP_KEEPALIVE: Duration = Duration::from_secs(60);
pub const BODY_CAP: usize = 4 * 1024 * 1024;
pub const LIST_BODY_CAP: usize = 512 * 1024 * 1024;
pub const POSTER_CAP: usize = 5 * 1024 * 1024;
const MAX_RETRIES: u32 = 3;
const PATH_MAX: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrKind {
    Radarr,
    Sonarr,
    Lidarr,
    Readarr,
    Chaptarr,
    /// Whisparr 2, which grew out of Sonarr: sites with scenes.
    Whisparr,
    /// Whisparr 3, which grew out of Radarr: movies and single scenes.
    WhisparrV3,
}

impl ArrKind {
    pub const ALL: [Self; 7] =
        [Self::Radarr, Self::Sonarr, Self::Lidarr, Self::Readarr, Self::Chaptarr, Self::Whisparr, Self::WhisparrV3];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Radarr => "radarr",
            Self::Sonarr => "sonarr",
            Self::Lidarr => "lidarr",
            Self::Readarr => "readarr",
            Self::Chaptarr => "chaptarr",
            Self::Whisparr => "whisparr",
            Self::WhisparrV3 => "whisparr_v3",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The major versions it works with (SPEC §1). Whisparr 2 and 3 share a name but not an API.
    pub fn majors(self) -> std::ops::RangeInclusive<u64> {
        match self {
            Self::Radarr => 5..=u64::MAX,
            Self::Sonarr => 4..=u64::MAX,
            Self::Lidarr => 1..=u64::MAX,
            Self::Readarr | Self::Chaptarr => 0..=u64::MAX,
            Self::Whisparr => 2..=2,
            Self::WhisparrV3 => 3..=u64::MAX,
        }
    }

    /// The part of the app's own address under which a title has its page.
    pub fn title_page(self) -> &'static str {
        match self {
            Self::Radarr | Self::WhisparrV3 => "movie",
            Self::Sonarr => "series",
            Self::Lidarr => "artist",
            Self::Readarr | Self::Chaptarr => "author",
            Self::Whisparr => "site",
        }
    }

    pub fn app_name(self) -> &'static str {
        match self {
            Self::Radarr => "Radarr",
            Self::Sonarr => "Sonarr",
            Self::Lidarr => "Lidarr",
            Self::Readarr => "Readarr",
            Self::Chaptarr => "Chaptarr",
            Self::Whisparr | Self::WhisparrV3 => "Whisparr",
        }
    }

    /// Its library is a list of movies (Radarr's API), not titles with parts below them. Else it is
    /// built like Sonarr's: series with episodes, artists with albums, authors with books.
    pub fn movies(self) -> bool {
        matches!(self, Self::Radarr | Self::WhisparrV3)
    }

    /// Its files are videos, which have audio and subtitle languages. Music and books have none that
    /// the app tells.
    pub fn video(self) -> bool {
        !self.works()
    }

    /// Its titles are artists or authors, and what it searches for is an album or a book.
    pub fn works(self) -> bool {
        matches!(self, Self::Lidarr | Self::Readarr | Self::Chaptarr)
    }

    /// Radarr or Sonarr itself. What predatarr knows of release names, language titles, custom
    /// formats, Bazarr and discovery holds for these two only.
    pub fn main(self) -> Option<MainKind> {
        match self {
            Self::Radarr => Some(MainKind::Radarr),
            Self::Sonarr => Some(MainKind::Sonarr),
            Self::Lidarr | Self::Readarr | Self::Chaptarr | Self::Whisparr | Self::WhisparrV3 => None,
        }
    }

    /// The app whose way of reading release names comes closest: Whisparr's versions grew out of
    /// Sonarr and Radarr. Good enough to look for a language or a group, not to predict a decision.
    pub fn reads_like(self) -> MainKind {
        if self.movies() { MainKind::Radarr } else { MainKind::Sonarr }
    }

    /// The version of its API, as in its paths.
    fn api(self) -> &'static str {
        if self.works() { "/api/v1/" } else { "/api/v3/" }
    }
}

/// Radarr or Sonarr: the two whose reading of release names predatarr reproduces ([`crate::filter`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MainKind {
    Radarr,
    Sonarr,
}

impl MainKind {
    pub fn as_str(self) -> &'static str {
        ArrKind::from(self).as_str()
    }

    /// `None` for the other apps too.
    pub fn parse(s: &str) -> Option<Self> {
        ArrKind::parse(s)?.main()
    }

    pub fn app_name(self) -> &'static str {
        ArrKind::from(self).app_name()
    }
}

impl From<MainKind> for ArrKind {
    fn from(k: MainKind) -> Self {
        match k {
            MainKind::Radarr => Self::Radarr,
            MainKind::Sonarr => Self::Sonarr,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ArrError {
    #[error("could not reach the instance: {0}")]
    Unreachable(String),
    #[error("the instance did not answer in time")]
    Timeout,
    #[error("the instance rejected the API key (HTTP {0})")]
    Auth(u16),
    #[error("the instance answered with a redirect, which predatarr never follows")]
    Redirect,
    #[error("the instance answered HTTP {0}")]
    Status(u16),
    #[error("the response is larger than {0} bytes")]
    TooLarge(usize),
    #[error("the response is not what a {0} instance sends: {1}")]
    Invalid(&'static str, String),
    #[error("this is {0}, which predatarr does not support")]
    UnsupportedVersion(String),
    #[error("predatarr never deletes files, series or movies: {0}")]
    Forbidden(&'static str),
}

impl ArrError {
    /// Stable error code for the API and the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable(_) | Self::Timeout => "instance_unreachable",
            Self::Auth(_) => "instance_auth_failed",
            Self::Redirect => "instance_redirected",
            Self::Status(_) => "instance_error",
            Self::TooLarge(_) => "instance_response_too_large",
            Self::Invalid(..) => "instance_invalid_response",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::Forbidden(_) => "request_forbidden",
        }
    }

    /// Generic text safe to show to users.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Unreachable(_) => "Could not reach the instance.",
            Self::Timeout => "The instance did not answer in time.",
            Self::Auth(_) => "The instance rejected the API key.",
            Self::Redirect => "The instance answered with a redirect. Use the final URL.",
            Self::Status(_) => "The instance answered with an error.",
            Self::TooLarge(_) => "The instance sent a response that is too large.",
            Self::Invalid(..) => "The instance sent a response predatarr does not understand.",
            Self::UnsupportedVersion(_) => {
                "This app or version does not match the chosen type (see the supported versions)."
            }
            Self::Forbidden(_) => "Predatarr never deletes files, series or movies.",
        }
    }

    fn retryable(&self) -> bool {
        self.unanswered()
    }

    /// No answer of the *arr itself: whether it took the request is not known.
    pub fn unanswered(&self) -> bool {
        matches!(self, Self::Unreachable(_) | Self::Timeout | Self::Status(502..=504))
    }

    /// The *arr cannot do it now but may later: it is away, restarting or busy (with its database
    /// locked it answers 500).
    pub fn temporary(&self) -> bool {
        self.unanswered() || matches!(self, Self::Status(408 | 425 | 429 | 500..=599))
    }
}

/// The IPv4 address inside a NAT64 (64:ff9b::/96), 6to4 (2002::/16) or IPv4-compatible (::/96)
/// address. A gateway on the network would turn such an address into that one.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let o = v6.octets();
    match v6.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, ..] => Some(Ipv4Addr::new(o[12], o[13], o[14], o[15])),
        // :: and ::1 are this host's own, not addresses in another form.
        [0, 0, 0, 0, 0, 0, g, h] if g != 0 || h > 1 => Some(Ipv4Addr::new(o[12], o[13], o[14], o[15])),
        [0x2002, ..] => Some(Ipv4Addr::new(o[2], o[3], o[4], o[5])),
        _ => None,
    }
}

/// Addresses predatarr never connects to: link-local (cloud metadata lives
/// at 169.254.169.254), unspecified, multicast, broadcast, and the same behind an IPv6 prefix.
pub fn forbidden_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V6(v6) if let Some(v4) = embedded_v4(v6) => forbidden_ip(v4.into()),
        IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80 || v6.is_unspecified() || v6.is_multicast(),
    }
}

/// Validate and normalize an instance base URL (SPEC §8.2).
pub fn validate_base_url(raw: &str, allow_http: bool) -> Result<Url, &'static str> {
    if raw.len() > 512 {
        return Err("The URL is too long.");
    }
    let url = Url::parse(raw.trim()).map_err(|_| "The URL is not valid.")?;
    match url.scheme() {
        "https" => {}
        "http" if allow_http => {}
        "http" => return Err("Plain http needs the explicit allow_http opt-in."),
        _ => return Err("The URL must start with https:// (or http:// with allow_http)."),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The URL must not contain a username or password.");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("The URL must not contain a query or fragment.");
    }
    if url.path().len() > PATH_MAX {
        return Err("The URL path is too long.");
    }
    match url.host() {
        None => return Err("The URL needs a host."),
        Some(url::Host::Ipv4(ip)) if forbidden_ip(IpAddr::V4(ip)) => {
            return Err("Link-local, unspecified and multicast addresses are not allowed.");
        }
        Some(url::Host::Ipv6(ip)) if forbidden_ip(IpAddr::V6(ip)) => {
            return Err("Link-local, unspecified and multicast addresses are not allowed.");
        }
        _ => {}
    }
    let mut url = url;
    let trimmed = url.path().trim_end_matches('/').to_owned();
    url.set_path(&trimmed);
    Ok(url)
}

/// Validate an outbound proxy URL: http(s) or socks5(h), a host, no query or fragment. Credentials
/// are allowed here (and only here); link-local literals are refused like everywhere else.
pub fn validate_proxy_url(raw: &str) -> Result<Url, &'static str> {
    if raw.len() > 512 {
        return Err("The proxy URL is too long.");
    }
    let url = Url::parse(raw.trim()).map_err(|_| "The proxy URL is not valid.")?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err("The proxy URL must start with http://, https://, socks5:// or socks5h://.");
    }
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return Err("The proxy URL must be only a scheme, optional credentials, host and port.");
    }
    // From the text, not `url.host()`: `socks5` is no scheme the URL parser knows, so it would call
    // any address there an opaque name.
    let host = url.host_str().ok_or("The proxy URL needs a host.")?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse().is_ok_and(forbidden_ip) {
        return Err("Link-local, unspecified and multicast addresses are not allowed.");
    }
    if bare.parse::<IpAddr>().is_err() && numeric_name(bare) {
        return Err("The proxy host is not a valid name or address.");
    }
    Ok(url)
}

/// Whether a host only reads as a number, like `2852039166` or `0xa9.0xfe.0xa9.0xfe`. Not a name
/// any DNS holds, and the system's resolver reads it as an address, past the check above. The URL
/// parser leaves such hosts alone under `socks5`, which is no scheme it knows.
pub fn numeric_name(host: &str) -> bool {
    let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or_default();
    let hex = last.strip_prefix("0x").or_else(|| last.strip_prefix("0X"));
    (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
        || hex.is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Addresses on this host or the local network: loopback, private (RFC 1918), shared (RFC 6598),
/// protocol assignments, benchmarking and reserved space, unique and site local IPv6, the same
/// behind an IPv6 prefix, and everything [`forbidden_ip`] refuses.
pub fn local_ip(ip: IpAddr) -> bool {
    forbidden_ip(ip)
        || match canonical_ip(ip) {
            IpAddr::V6(v6) if let Some(v4) = embedded_v4(v6) => local_ip(v4.into()),
            IpAddr::V4(v4) => {
                let o = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || (o[0] == 100 && (o[1] & 0xc0) == 64)
                    || o[0] == 0
                    || (o[0], o[1], o[2]) == (192, 0, 0)
                    || (o[0] == 198 && (o[1] & 0xfe) == 18)
                    || o[0] >= 240
            }
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || (v6.segments()[0] & 0xffc0) == 0xfec0,
        }
}

/// Resolves names but drops the addresses `refused` names, so a hostname can't point the client
/// there after validation (or by changing its DNS answer later).
struct GuardedResolver(fn(IpAddr) -> bool);

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let refused = self.0;
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| !refused(a.ip())).collect();
            if addrs.is_empty() {
                return Err("the host resolves only to forbidden addresses".into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// The shared outbound HTTP client (one connection pool for all instances). Keeps the extra CA it
/// was built with, for the clients made from it that go through a proxy.
#[derive(Clone)]
pub struct HttpClient(reqwest::Client, Option<Arc<[u8]>>);

impl HttpClient {
    /// The shared hardened client, for non-*arr sources (anime discovery).
    pub(crate) fn reqwest(&self) -> &reqwest::Client {
        &self.0
    }

    /// `extra_ca_pem`: PEM bundle added to the built-in roots; verification stays on.
    pub fn new(extra_ca_pem: Option<&[u8]>) -> Result<Self, String> {
        Self::build(extra_ca_pem, None, READ_STALL, forbidden_ip)
    }

    /// The same hardened client, with its extra CA, reaching the world through an http(s) or
    /// socks5 proxy (`socks5h` resolves names at the proxy). For indexers behind a proxy. Built
    /// without the CA, as it was, such an indexer failed TLS verification where it passed direct.
    pub fn through(&self, proxy_url: &str) -> Result<Self, String> {
        Self::build(self.1.as_deref(), Some(proxy_url), READ_STALL, forbidden_ip)
    }

    /// The same hardened client, connecting to public addresses only ([`local_ip`] refused). For
    /// addresses a remote party chose, such as a public indexer's release links.
    pub fn public_only(&self) -> Result<Self, String> {
        Self::build(self.1.as_deref(), None, READ_STALL, local_ip)
    }

    /// `read_stall`: longest wait for the next bytes of a response, whatever its total timeout.
    fn build(
        extra_ca_pem: Option<&[u8]>,
        proxy_url: Option<&str>,
        read_stall: Duration,
        refused: fn(IpAddr) -> bool,
    ) -> Result<Self, String> {
        // reqwest has no provider of its own here and panics without one.
        crate::tls::install_provider();
        // The bundled Mozilla roots plus the extra CA, never the host's store: the trust set is
        // the same on every host and in the distroless image.
        let mut roots = Vec::with_capacity(webpki_root_certs::TLS_SERVER_ROOT_CERTS.len());
        for der in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
            roots.push(reqwest::Certificate::from_der(der).map_err(|_| "a bundled root certificate is unusable")?);
        }
        if let Some(pem) = extra_ca_pem {
            let certs = reqwest::Certificate::from_pem_bundle(pem).map_err(|_| "the extra CA file is not PEM")?;
            if certs.is_empty() {
                return Err("the extra CA file holds no certificates".into());
            }
            roots.extend(certs);
        }
        let mut builder = reqwest::Client::builder()
            // Only the proxy a user saved is a route out; HTTP_PROXY and ALL_PROXY of the environment
            // are not. One would also resolve names at the proxy, past the address guard below.
            .no_proxy()
            .tls_backend_rustls()
            .tls_certs_only(roots)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(read_stall)
            .tcp_keepalive(TCP_KEEPALIVE)
            .dns_resolver(Arc::new(GuardedResolver(refused)))
            .user_agent(format!("predatarr/{}", crate::version::VERSION))
            .pool_idle_timeout(Duration::from_secs(60));
        if let Some(url) = proxy_url {
            builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| "the proxy URL is not usable")?);
        }
        let extra_ca = extra_ca_pem.map(Arc::from);
        builder.build().map(|c| Self(c, extra_ca)).map_err(|e| format!("building the HTTP client failed: {e}"))
    }
}

/// A client bound to one instance. The API key travels only in `X-Api-Key`.
#[derive(Clone)]
pub struct ArrClient {
    http: reqwest::Client,
    base: Url,
    api_key: Arc<SecretString>,
    pub kind: ArrKind,
}

impl std::fmt::Debug for ArrClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArrClient").field("kind", &self.kind).field("base", &self.base.as_str()).finish()
    }
}

/// Size class of a request: library lists get longer timeouts and bigger caps.
#[derive(Clone, Copy)]
pub enum Size {
    Normal,
    List,
}

impl ArrClient {
    pub fn new(http: &HttpClient, kind: ArrKind, base: Url, api_key: SecretString) -> Self {
        Self { http: http.0.clone(), base, api_key: Arc::new(api_key), kind }
    }

    /// The same instance, asked in the other version of the API.
    pub fn other_api(&self) -> Self {
        let kind = if self.kind.api() == ArrKind::Lidarr.api() { ArrKind::Sonarr } else { ArrKind::Lidarr };
        Self { kind, ..self.clone() }
    }

    fn url(&self, path: &str, query: &[(&str, String)]) -> Url {
        let mut url = self.base.clone();
        // Callers write Radarr's and Sonarr's paths; Lidarr and the Readarr family have the same ones
        // under another version.
        let path = match path.strip_prefix("/api/v3/") {
            Some(rest) => format!("{}{rest}", self.kind.api()),
            None => path.to_owned(),
        };
        let joined = format!("{}{path}", self.base.path().trim_end_matches('/'));
        url.set_path(&joined);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        url
    }

    async fn send_once(
        &self,
        method: Method,
        url: &Url,
        body: Option<&serde_json::Value>,
        size: Size,
        cap: usize,
    ) -> Result<Vec<u8>, ArrError> {
        self.exchange(method, url, body, size, cap, false).await.map(|(_, body)| body)
    }

    /// One request. With `client_errors`, 4xx (other than 401/403) come back
    /// with their body instead of as `ArrError::Status`.
    async fn exchange(
        &self,
        method: Method,
        url: &Url,
        body: Option<&serde_json::Value>,
        size: Size,
        cap: usize,
        client_errors: bool,
    ) -> Result<(StatusCode, Vec<u8>), ArrError> {
        guard_request(&method, url, body)?;
        let timeout = match size {
            Size::Normal => REQUEST_TIMEOUT,
            Size::List => LIST_TIMEOUT,
        };
        let mut req = self
            .http
            .request(method, url.clone())
            .header("X-Api-Key", self.api_key.expose_secret())
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(timeout);
        if let Some(body) = body {
            req = req.json(body);
        }
        let mut resp = req.send().await.map_err(map_reqwest)?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(ArrError::Redirect);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ArrError::Auth(status.as_u16()));
        }
        if !(status.is_success() || (client_errors && status.is_client_error())) {
            return Err(ArrError::Status(status.as_u16()));
        }
        if resp.content_length().is_some_and(|len| len > cap as u64) {
            return Err(ArrError::TooLarge(cap));
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
            if body.len() + chunk.len() > cap {
                return Err(ArrError::TooLarge(cap));
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, body))
    }

    /// GET with up to three jittered retries on connect errors, timeouts and 502/503/504.
    pub async fn get_bytes(
        &self,
        path: &str,
        query: &[(&str, String)],
        size: Size,
        cap: usize,
    ) -> Result<Vec<u8>, ArrError> {
        let url = self.url(path, query);
        let mut attempt = 0;
        loop {
            match self.send_once(Method::GET, &url, None, size, cap).await {
                Err(e) if e.retryable() && attempt < MAX_RETRIES => {
                    attempt += 1;
                    tracing::debug!(path, attempt, error = %e, "retrying *arr request");
                    tokio::time::sleep(backoff(attempt)).await;
                }
                other => return other,
            }
        }
    }

    /// GET that is never retried: for requests that make the *arr query its
    /// indexers (`/release`), where a retry would repeat the searches.
    pub async fn get_once<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        cap: usize,
    ) -> Result<T, ArrError> {
        let bytes = self.send_once(Method::GET, &self.url(path, query), None, Size::List, cap).await?;
        self.decode(&bytes)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T, ArrError> {
        let bytes = self.get_bytes(path, query, Size::Normal, BODY_CAP).await?;
        self.decode(&bytes)
    }

    /// GET a library list: 300 s timeout, 512 MiB cap.
    pub async fn get_list<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, ArrError> {
        let bytes = self.get_bytes(path, query, Size::List, LIST_BODY_CAP).await?;
        // Off the async workers: a library list runs to hundreds of MB, and parsing it held a
        // worker for seconds, stalling the requests (the indexer proxy among them) queued on it.
        let app = self.kind.app_name();
        tokio::task::spawn_blocking(move || {
            serde_json::from_slice(&bytes).map_err(|e| ArrError::Invalid(app, e.to_string()))
        })
        .await
        .map_err(|_| ArrError::Invalid(app, "decoding the list did not finish".to_owned()))?
    }

    /// POST a JSON body. Never retried: a command must not be sent twice.
    pub async fn post<T: DeserializeOwned, B: Serialize>(&self, path: &str, body: &B) -> Result<T, ArrError> {
        let body = serde_json::to_value(body).map_err(|e| ArrError::Invalid(self.kind.app_name(), e.to_string()))?;
        let bytes = self.send_once(Method::POST, &self.url(path, &[]), Some(&body), Size::Normal, BODY_CAP).await?;
        self.decode(&bytes)
    }

    /// A JSON write (POST/PUT) that is never retried. Returns the status and
    /// body for 2xx and 4xx, so callers can read validation errors; 401/403
    /// are still `ArrError::Auth`, 5xx `ArrError::Status`.
    pub async fn write(
        &self,
        method: Method,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<(u16, Vec<u8>), ArrError> {
        let (status, bytes) =
            self.exchange(method, &self.url(path, &[]), Some(body), Size::Normal, BODY_CAP, true).await?;
        Ok((status.as_u16(), bytes))
    }

    /// [`Self::write`] for an entry that Chaptarr may only warn about, as it does for every webhook
    /// to a private address, which is where predatarr is. Its answer looks like a refusal, so it is
    /// sent once more with `forceSave`, which real errors do not pass.
    pub async fn write_despite_warnings(
        &self,
        method: Method,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<(u16, Vec<u8>), ArrError> {
        let first = self.write(method.clone(), path, body).await?;
        if first.0 != 400 || self.kind != ArrKind::Chaptarr {
            return Ok(first);
        }
        let url = self.url(path, &[("forceSave", "true".to_owned())]);
        let (status, bytes) = self.exchange(method, &url, Some(body), Size::Normal, BODY_CAP, true).await?;
        Ok((status.as_u16(), bytes))
    }

    /// Remove one entry from the *arr download queue (`DELETE /api/v3/queue/{id}`).
    /// Never retried. `Ok(false)` means the entry was already gone.
    pub async fn remove_queue_item(&self, id: i64, opts: RemoveOptions) -> Result<bool, ArrError> {
        if id <= 0 {
            return Err(ArrError::Forbidden("endpoint"));
        }
        let flag = |b: bool| if b { "true" } else { "false" }.to_owned();
        let query = [
            ("removeFromClient", flag(opts.remove_from_client)),
            ("blocklist", flag(opts.blocklist)),
            ("skipRedownload", flag(opts.skip_redownload)),
            ("changeCategory", flag(false)),
        ];
        let url = self.url(&format!("/api/v3/queue/{id}"), &query);
        let (status, _) = self.exchange(Method::DELETE, &url, None, Size::Normal, BODY_CAP, true).await?;
        match status.as_u16() {
            200..=299 => Ok(true),
            404 => Ok(false),
            other => Err(ArrError::Status(other)),
        }
    }

    /// Remove one indexer entry (`DELETE /api/v3/indexer/{id}`). Never retried.
    /// `Ok(false)` means it was already gone.
    pub async fn delete_indexer(&self, id: i64) -> Result<bool, ArrError> {
        if id <= 0 {
            return Err(ArrError::Forbidden("endpoint"));
        }
        let url = self.url(&format!("/api/v3/indexer/{id}"), &[]);
        let (status, _) = self.exchange(Method::DELETE, &url, None, Size::Normal, BODY_CAP, true).await?;
        match status.as_u16() {
            200..=299 => Ok(true),
            404 => Ok(false),
            other => Err(ArrError::Status(other)),
        }
    }

    /// Remove one notification entry (`DELETE /api/v3/notification/{id}`): only predatarr's webhook.
    /// Never retried. `Ok(false)` means it was already gone.
    pub async fn delete_notification(&self, id: i64) -> Result<bool, ArrError> {
        self.delete_one("/api/v3/notification/", id).await
    }

    /// Remove one custom format (`DELETE /api/v3/customformat/{id}`): only predatarr's own.
    /// Never retried. `Ok(false)` means it was already gone.
    pub async fn delete_custom_format(&self, id: i64) -> Result<bool, ArrError> {
        self.delete_one("/api/v3/customformat/", id).await
    }

    /// Remove one delay profile (`DELETE /api/v3/delayprofile/{id}`): only predatarr's own.
    /// Never retried. `Ok(false)` means it was already gone.
    pub async fn delete_delay_profile(&self, id: i64) -> Result<bool, ArrError> {
        self.delete_one("/api/v3/delayprofile/", id).await
    }

    async fn delete_one(&self, prefix: &str, id: i64) -> Result<bool, ArrError> {
        if id <= 0 {
            return Err(ArrError::Forbidden("endpoint"));
        }
        let url = self.url(&format!("{prefix}{id}"), &[]);
        let (status, _) = self.exchange(Method::DELETE, &url, None, Size::Normal, BODY_CAP, true).await?;
        match status.as_u16() {
            200..=299 => Ok(true),
            404 => Ok(false),
            other => Err(ArrError::Status(other)),
        }
    }

    fn decode<T: DeserializeOwned>(&self, bytes: &[u8]) -> Result<T, ArrError> {
        serde_json::from_slice(bytes).map_err(|e| ArrError::Invalid(self.kind.app_name(), e.to_string()))
    }
}

fn map_reqwest(e: reqwest::Error) -> ArrError {
    if e.is_timeout() {
        ArrError::Timeout
    } else {
        // reqwest's text names the URL (never the key, which is a header) and the cause.
        let mut msg = e.to_string();
        let mut source = std::error::Error::source(&e);
        while let Some(s) = source {
            msg.push_str(": ");
            msg.push_str(&s.to_string());
            source = s.source();
        }
        ArrError::Unreachable(msg)
    }
}

/// 250 ms → 500 ms → 1 s (capped at 2 s), each scaled by a random 50–100 %.
/// `/api/v3/command` names predatarr may send. The searches and rescans
/// delete nothing; `ManualImport` hands a finished download to the *arr (which,
/// as for any upgrade, moves the file it replaces to its own recycle bin or
/// removes it), and is only accepted for files inside a tracked download.
const ALLOWED_COMMANDS: &[&str] = &[
    "MoviesSearch",
    "EpisodeSearch",
    "SeasonSearch",
    // Add a title: search a whole series at once (docs/specs/add-titles.md).
    "SeriesSearch",
    // Lidarr, and Readarr with Chaptarr.
    "AlbumSearch",
    "BookSearch",
    "RescanMovie",
    "RescanSeries",
    "ManualImport",
];

/// Query keys `DELETE /api/v3/queue/{id}` may carry. `deleteFiles` is not one.
const QUEUE_REMOVAL_PARAMS: &[&str] = &["removefromclient", "blocklist", "skipredownload", "changecategory"];

/// What happens to a download taken out of the *arr queue.
#[derive(Debug, Clone, Copy)]
pub struct RemoveOptions {
    /// Also remove the download (and its data) from the download client.
    pub remove_from_client: bool,
    /// Add the release to the *arr blocklist so it is not grabbed again.
    pub blocklist: bool,
    /// Do not let the *arr search for a replacement.
    pub skip_redownload: bool,
}

/// Refuses every request that could delete a library file, series or movie:
/// any method other than GET/POST/PUT (the one exception is removing a single
/// queue entry, below), `/bulk`, `/editor` and file endpoints, commands
/// outside the allowlist, and bodies that ask for `deleteFiles`. Checked on
/// every request, whatever the caller.
fn guard_request(method: &Method, url: &Url, body: Option<&serde_json::Value>) -> Result<(), ArrError> {
    // Lidarr's and Readarr's version of the API is held to the same rules.
    let whole = url.path().to_ascii_lowercase().replacen("/api/v1/", "/api/v3/", 1);
    // The *arr's own part of the address. What a user put before it is no endpoint: an *arr under
    // `/files/radarr` could not be sent a single command.
    let path = whole.find("/api/v3/").map_or(whole.as_str(), |at| &whole[at..]);
    match *method {
        Method::GET => return Ok(()),
        Method::DELETE if path.contains("/api/v3/indexer/") => {
            return guard_id_deletion(path, url, "/api/v3/indexer/");
        }
        Method::DELETE if path.contains("/api/v3/notification/") => {
            return guard_id_deletion(path, url, "/api/v3/notification/");
        }
        Method::DELETE if path.contains("/api/v3/customformat/") => {
            return guard_id_deletion(path, url, "/api/v3/customformat/");
        }
        Method::DELETE if path.contains("/api/v3/delayprofile/") => {
            return guard_id_deletion(path, url, "/api/v3/delayprofile/");
        }
        Method::DELETE => return guard_queue_removal(path, url),
        Method::POST | Method::PUT => {}
        _ => return Err(ArrError::Forbidden("method")),
    }
    // A quality profile is written whole, by id (arr-language-formats.md §5.1); "profile" holds "file".
    let profile_put = (*method == Method::PUT
        && (ends_with_id(path, "/api/v3/qualityprofile/") || ends_with_id(path, "/api/v3/delayprofile/")))
        || (*method == Method::POST && path.ends_with("/api/v3/delayprofile"));
    if path.ends_with("/bulk") || path.contains("/editor") || (path.contains("file") && !profile_put) {
        return Err(ArrError::Forbidden("endpoint"));
    }
    if path.ends_with("/api/v3/command") {
        let name = body.and_then(|b| b.get("name")).and_then(|n| n.as_str());
        match name {
            Some(n) if ALLOWED_COMMANDS.contains(&n) => {}
            _ => return Err(ArrError::Forbidden("command")),
        }
        if name == Some("ManualImport") && !body.is_some_and(manual_import_ok) {
            return Err(ArrError::Forbidden("command"));
        }
    }
    // Custom formats: only predatarr's own (arr-language-formats.md §5.1).
    if path.contains("/api/v3/customformat")
        && !body.and_then(|b| b.get("name")).and_then(|n| n.as_str()).is_some_and(|n| n.ends_with(" (predatarr)"))
    {
        return Err(ArrError::Forbidden("body"));
    }
    // Notifications: only predatarr's webhook (docs/specs/arr-webhook.md §6.6).
    if path.contains("/api/v3/notification")
        && body.and_then(|b| b.get("implementation")).and_then(|i| i.as_str()) != Some("Webhook")
    {
        return Err(ArrError::Forbidden("body"));
    }
    if body.is_some_and(asks_to_delete) {
        return Err(ArrError::Forbidden("body"));
    }
    Ok(())
}

/// Does `path` end in `<prefix><digits>`?
fn ends_with_id(path: &str, prefix: &str) -> bool {
    path.rsplit_once(prefix)
        .is_some_and(|(_, id)| (1..=18).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}

/// `DELETE <prefix>{id}`: one entry by numeric id, no query. predatarr only sends it for entries
/// it created (indexer-proxy.md §6.4, arr-webhook.md §6.3).
fn guard_id_deletion(path: &str, url: &Url, prefix: &str) -> Result<(), ArrError> {
    let id = path.rsplit_once(prefix).map(|(_, id)| id);
    let numeric = id.is_some_and(|id| (1..=18).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()));
    if numeric && url.query().is_none() { Ok(()) } else { Err(ArrError::Forbidden("method")) }
}

/// `DELETE /api/v3/queue/{id}` with only the known switches: it removes a
/// queue entry (and, if asked, the download client's copy), never library files.
fn guard_queue_removal(path: &str, url: &Url) -> Result<(), ArrError> {
    let id = path.rsplit_once("/api/v3/queue/").map(|(_, id)| id);
    if !id.is_some_and(|id| (1..=18).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())) {
        return Err(ArrError::Forbidden("method"));
    }
    let known = url.query_pairs().all(|(k, v)| {
        QUEUE_REMOVAL_PARAMS.contains(&k.to_ascii_lowercase().as_str()) && matches!(&*v, "true" | "false")
    });
    if known { Ok(()) } else { Err(ArrError::Forbidden("endpoint")) }
}

/// A `ManualImport` body names only `files` (each inside a tracked download:
/// it carries a `downloadId` and a path without `..`) and an import mode.
fn manual_import_ok(body: &serde_json::Value) -> bool {
    let Some(obj) = body.as_object() else { return false };
    if !obj.keys().all(|k| matches!(k.as_str(), "name" | "files" | "importMode")) {
        return false;
    }
    if !obj.get("importMode").and_then(|m| m.as_str()).is_some_and(|m| matches!(m, "auto" | "move" | "copy")) {
        return false;
    }
    let Some(files) = obj.get("files").and_then(|f| f.as_array()) else { return false };
    !files.is_empty()
        && files.len() <= 100
        && files.iter().all(|f| {
            let path = f.get("path").and_then(|p| p.as_str()).unwrap_or("");
            let download = f.get("downloadId").and_then(|d| d.as_str()).unwrap_or("");
            (1..=4096).contains(&path.len())
                && !path.contains('\0')
                && !path.split(['/', '\\']).any(|seg| seg == "..")
                && (1..=256).contains(&download.len())
        })
}

/// True if any key anywhere in the body is `deleteFiles` or `deleteFile` and set.
fn asks_to_delete(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Object(m) => m.iter().any(|(k, v)| {
            let k = k.to_ascii_lowercase();
            ((k == "deletefiles" || k == "deletefile") && *v != serde_json::Value::Bool(false)) || asks_to_delete(v)
        }),
        serde_json::Value::Array(a) => a.iter().any(asks_to_delete),
        _ => false,
    }
}

/// 250 ms → 500 ms → 1 s (capped at 2 s), each scaled by a random 50–100 %.
fn backoff(attempt: u32) -> Duration {
    let base = (250u64 << (attempt.saturating_sub(1)).min(3)).min(2000);
    let jitter = 50 + u64::from(crate::secrets::random_bytes::<1>()[0]) % 51;
    Duration::from_millis(base * jitter / 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD: &str = "PREDATARR_TEST_AMBIENT_PROXY_CHILD";

    /// Runs in a child process that has `HTTP_PROXY` set: the parent below listens there.
    #[tokio::test]
    async fn ambient_proxy_child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let client = HttpClient::new(None).unwrap();
        let _ = client.reqwest().get("http://203.0.113.9/").timeout(Duration::from_secs(2)).send().await;
    }

    /// The environment's proxy variables are not a route out: a direct client goes where its settings
    /// say, with its address guard on the names it resolves, or nowhere.
    #[tokio::test]
    async fn a_direct_client_ignores_the_proxy_variables_of_its_environment() {
        let ambient = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", ambient.local_addr().unwrap());
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "arr::client::tests::ambient_proxy_child", "--test-threads", "1"])
            .env(CHILD, "1")
            .env("HTTP_PROXY", &url)
            .env("http_proxy", &url)
            .env("ALL_PROXY", &url)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let reached = tokio::time::timeout(Duration::from_secs(5), ambient.accept()).await.is_ok();
        let _ = tokio::task::spawn_blocking(move || child.wait()).await;
        assert!(!reached, "the client connected to the proxy named by the environment");
    }

    /// The other half: a saved proxy is still the way out for the client made to use it.
    #[tokio::test]
    async fn a_client_made_for_a_proxy_still_goes_through_it() {
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", proxy.local_addr().unwrap());
        let client = HttpClient::new(None).unwrap().through(&url).unwrap();
        let send = client.reqwest().get("http://203.0.113.9/").timeout(Duration::from_secs(2)).send();
        let (accepted, _) = tokio::join!(tokio::time::timeout(Duration::from_secs(5), proxy.accept()), send);
        assert!(accepted.is_ok(), "the proxy was not used");
    }
    #[test]
    fn addresses_behind_an_ipv6_prefix_count_as_what_they_hold() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for hidden in ["64:ff9b::169.254.169.254", "2002:a9fe:a9fe::1", "::169.254.169.254"] {
            assert!(forbidden_ip(ip(hidden)), "{hidden}");
        }
        for local in
            ["64:ff9b::10.0.0.1", "2002:c0a8:1::1", "::192.168.0.1", "fec0::1", "198.18.0.1", "192.0.0.8", "240.0.0.1"]
        {
            assert!(local_ip(ip(local)), "{local}");
            assert!(!forbidden_ip(ip(local)), "{local}");
        }
        for public in ["64:ff9b::8.8.8.8", "2002:808:808::1", "2001:4860:4860::8888", "8.8.8.8", "198.20.0.1"] {
            assert!(!local_ip(ip(public)), "{public}");
        }
    }

    #[test]
    fn a_proxy_host_that_is_only_a_number_is_refused() {
        for bad in ["socks5://2852039166:1080", "socks5://0xa9.0xfe.0xa9.0xfe:1080", "socks5h://1.2.3.4.5:1080"] {
            assert!(validate_proxy_url(bad).is_err(), "{bad}");
        }
        for good in [
            "socks5://proxy.example:1080",
            "socks5://8.8.8.8:1080",
            "socks5://[2001:db8::1]:1080",
            "http://0x.example:8080",
        ] {
            assert!(validate_proxy_url(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn local_addresses() {
        for local in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.0.10",
            "100.64.0.1",
            "0.0.0.0",
            "169.254.169.254",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(local_ip(local.parse().unwrap()), "{local}");
        }
        for public in ["203.0.113.9", "8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!local_ip(public.parse().unwrap()), "{public}");
        }
    }

    /// The public-only client can't be sent to the local network by a name either.
    #[tokio::test]
    async fn the_public_client_refuses_names_that_resolve_locally() {
        crate::tls::install_provider();
        let public = HttpClient::new(None).unwrap().public_only().unwrap();
        let err = public.0.get("http://localhost:9/").send().await.unwrap_err();
        assert!(format!("{err:?}").contains("forbidden addresses"), "{err:?}");
    }

    #[test]
    fn a_proxied_client_keeps_the_extra_ca() {
        let (cert, _) = crate::tls::generate(&["ca.test".to_owned()]).unwrap();
        let http = HttpClient::new(Some(cert.as_bytes())).unwrap();
        let proxied = http.through("socks5h://127.0.0.1:1080").unwrap();
        assert_eq!(proxied.1.as_deref(), Some(cert.as_bytes()));
        assert!(HttpClient::new(None).unwrap().through("http://127.0.0.1:3128").unwrap().1.is_none());
        assert!(http.through("not a url").is_err());
    }

    /// One thread for every task: a list decoded on it would stop the ticker for the whole parse.
    #[tokio::test(flavor = "current_thread")]
    async fn a_big_list_is_decoded_beside_the_other_tasks() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let item = r#"{"id":1,"title":"Some Series","path":"/tv/Some Series","monitored":true,"tags":[1,2,3]},"#;
        let mut body = String::from("[");
        for _ in 0..60_000 {
            body.push_str(item);
        }
        body.pop();
        body.push(']');
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut conn, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = conn.read(&mut request).await;
            let head =
                format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n", body.len());
            conn.write_all(head.as_bytes()).await.unwrap();
            conn.write_all(body.as_bytes()).await.unwrap();
        });
        let http = HttpClient::new(None).unwrap();
        let base = Url::parse(&format!("http://{addr}/")).unwrap();
        let client = ArrClient::new(&http, ArrKind::Sonarr, base, SecretString::from("k".to_owned()));
        let ticks = Arc::new(std::sync::Mutex::new(Vec::<std::time::Instant>::new()));
        let ticker = {
            let ticks = ticks.clone();
            tokio::spawn(async move {
                loop {
                    ticks.lock().unwrap().push(std::time::Instant::now());
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
        };
        let started = std::time::Instant::now();
        let list: Vec<serde_json::Value> = client.get_list("/api/v3/series", &[]).await.unwrap();
        let took = started.elapsed();
        ticker.abort();
        // The gap up to now counts too: a parse on this thread ends the call with no tick after it.
        ticks.lock().unwrap().push(std::time::Instant::now());
        assert_eq!(list.len(), 60_000);
        let ticks = ticks.lock().unwrap();
        let worst = ticks.windows(2).map(|w| w[1] - w[0]).max().unwrap_or_default();
        assert!(worst * 3 < took, "the ticker stood still for {worst:?} of {took:?}");
    }

    #[tokio::test]
    async fn a_response_that_stops_sending_is_given_up() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut conn, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = conn.read(&mut request).await;
            let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\npartial").await;
            // Never another byte, never a close.
            tokio::time::sleep(Duration::from_secs(60)).await;
            drop(conn);
        });
        let http = HttpClient::build(None, None, Duration::from_millis(500), forbidden_ip).unwrap();
        let started = std::time::Instant::now();
        // No total timeout on the request, as the IMDb download has none.
        let resp = http.reqwest().get(format!("http://{addr}/")).send().await.unwrap();
        let body = tokio::time::timeout(Duration::from_secs(10), resp.bytes()).await.expect("the read stall fires");
        assert!(body.is_err(), "a short body is an error");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn base_url_rules() {
        let ok = |s, h| validate_base_url(s, h).map(|u| u.to_string());
        assert_eq!(ok("https://radarr.example.com/", false).unwrap(), "https://radarr.example.com/");
        assert_eq!(ok("https://arr.lan:7878/radarr/", false).unwrap(), "https://arr.lan:7878/radarr");
        assert_eq!(ok("http://radarr:7878", true).unwrap(), "http://radarr:7878/");
        assert!(ok("http://radarr:7878", false).is_err());
        for bad in [
            "ftp://radarr",
            "https://user:pw@radarr",
            "https://radarr/?apikey=x",
            "https://radarr/#x",
            "https://169.254.169.254/",
            "https://[fe80::1]/",
            "https://0.0.0.0/",
            "https://[::ffff:169.254.1.1]/",
            "not a url",
            "file:///etc/passwd",
        ] {
            assert!(validate_base_url(bad, true).is_err(), "{bad}");
        }
        let long = format!("https://radarr/{}", "a".repeat(300));
        assert!(validate_base_url(&long, false).is_err());
    }

    #[test]
    fn forbidden_ranges() {
        for ip in ["169.254.0.1", "fe80::1", "febf::1", "0.0.0.0", "::", "224.0.0.1", "255.255.255.255", "ff02::1"] {
            assert!(forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "::1", "fec0::1", "8.8.8.8"] {
            assert!(!forbidden_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn deleting_requests_are_refused() {
        use serde_json::json;
        let forbidden = |m: Method, p: &str, b: Option<serde_json::Value>| {
            let url = Url::parse(&format!("https://arr.test{p}")).unwrap();
            matches!(guard_request(&m, &url, b.as_ref()), Err(ArrError::Forbidden(_)))
        };
        assert!(forbidden(Method::DELETE, "/api/v3/series/1", None));
        assert!(forbidden(Method::DELETE, "/api/v3/moviefile/1", None));
        assert!(forbidden(Method::PATCH, "/api/v3/series/1", None));
        assert!(forbidden(Method::PUT, "/api/v3/series/editor", Some(json!({}))));
        assert!(forbidden(Method::DELETE, "/api/v3/movie/editor", Some(json!({}))));
        assert!(forbidden(Method::POST, "/api/v3/episodefile/bulk", Some(json!({}))));
        assert!(forbidden(Method::POST, "/api/v3/command", Some(json!({ "name": "DeleteFiles" }))));
        assert!(forbidden(Method::POST, "/api/v3/command", Some(json!({}))));
        assert!(forbidden(Method::PUT, "/api/v3/series/1", Some(json!({ "x": [{ "deleteFiles": true }] }))));
        assert!(!forbidden(Method::GET, "/api/v3/series", None));
        assert!(!forbidden(Method::POST, "/api/v3/command", Some(json!({ "name": "MoviesSearch", "movieIds": [1] }))));
        assert!(!forbidden(Method::POST, "/api/v3/series", Some(json!({ "title": "x", "deleteFiles": false }))));
        assert!(!forbidden(Method::PUT, "/api/v3/series/1", Some(json!({ "monitored": true }))));
        // Notifications: the webhook only, deleted one by id.
        assert!(!forbidden(Method::POST, "/api/v3/notification", Some(json!({ "implementation": "Webhook" }))));
        assert!(!forbidden(Method::PUT, "/api/v3/notification/3", Some(json!({ "implementation": "Webhook" }))));
        assert!(forbidden(Method::POST, "/api/v3/notification", Some(json!({ "implementation": "CustomScript" }))));
        assert!(forbidden(Method::POST, "/api/v3/notification/test", Some(json!({}))));
        assert!(!forbidden(Method::DELETE, "/api/v3/notification/3", None));
        assert!(forbidden(Method::DELETE, "/api/v3/notification/x", None));
        assert!(forbidden(Method::DELETE, "/api/v3/notification/3?force=true", None));
        // Quality profiles: a whole profile by id, never created; formats: predatarr's only.
        assert!(!forbidden(Method::PUT, "/api/v3/qualityprofile/3", Some(json!({ "id": 3 }))));
        assert!(forbidden(Method::POST, "/api/v3/qualityprofile", Some(json!({}))));
        assert!(forbidden(Method::PUT, "/api/v3/qualityprofile/3/x", Some(json!({}))));
        assert!(!forbidden(Method::PUT, "/api/v3/delayprofile/3", Some(json!({ "tags": [1] }))));
        assert!(!forbidden(Method::POST, "/api/v3/delayprofile", Some(json!({ "tags": [1] }))));
        assert!(!forbidden(Method::DELETE, "/api/v3/delayprofile/3", None));
        assert!(forbidden(Method::PUT, "/api/v3/delayprofile/reorder/3", Some(json!({}))));
        let mine = json!({ "name": "German Audio (predatarr)" });
        assert!(!forbidden(Method::POST, "/api/v3/customformat", Some(mine.clone())));
        assert!(!forbidden(Method::PUT, "/api/v3/customformat/4", Some(mine)));
        assert!(forbidden(Method::POST, "/api/v3/customformat", Some(json!({ "name": "German DL" }))));
        assert!(!forbidden(Method::DELETE, "/api/v3/customformat/4", None));
        assert!(forbidden(Method::DELETE, "/api/v3/qualityprofile/4", None));
        assert!(!forbidden(Method::PUT, "/api/v3/config/mediamanagement/1", Some(json!({ "id": 1 }))));
    }

    /// What stands before the *arr's API in its address is the user's own, not an endpoint.
    #[test]
    fn a_url_base_is_no_endpoint() {
        use serde_json::json;
        for base in ["/files/radarr", "/editor", "/profiles/Sonarr", "/a/bulk"] {
            let forbidden = |m: Method, p: &str, b: Option<serde_json::Value>| {
                let url = Url::parse(&format!("https://arr.test{base}{p}")).unwrap();
                matches!(guard_request(&m, &url, b.as_ref()), Err(ArrError::Forbidden(_)))
            };
            let search = json!({ "name": "MoviesSearch", "movieIds": [1] });
            assert!(!forbidden(Method::POST, "/api/v3/command", Some(search)), "{base}");
            assert!(!forbidden(Method::PUT, "/api/v3/series/1", Some(json!({ "monitored": true }))), "{base}");
            assert!(!forbidden(Method::DELETE, "/api/v3/queue/12", None), "{base}");
            assert!(forbidden(Method::POST, "/api/v3/episodefile/bulk", Some(json!({}))), "{base}");
            assert!(forbidden(Method::PUT, "/api/v3/series/editor", Some(json!({}))), "{base}");
            assert!(forbidden(Method::DELETE, "/api/v3/moviefile/1", None), "{base}");
            assert!(forbidden(Method::POST, "/api/v3/command", Some(json!({ "name": "DeleteFiles" }))), "{base}");
        }
    }

    #[test]
    fn only_queue_entries_may_be_removed() {
        use serde_json::json;
        let forbidden = |m: Method, p: &str, b: Option<serde_json::Value>| {
            let url = Url::parse(&format!("https://arr.test{p}")).unwrap();
            matches!(guard_request(&m, &url, b.as_ref()), Err(ArrError::Forbidden(_)))
        };
        let q = "/api/v3/queue/12?removeFromClient=true&blocklist=false&skipRedownload=true&changeCategory=false";
        assert!(!forbidden(Method::DELETE, q, None));
        assert!(!forbidden(Method::DELETE, "/radarr/api/v3/queue/12", None));
        for bad in [
            "/api/v3/queue/bulk",
            "/api/v3/queue/bulk?removeFromClient=true",
            "/api/v3/queue/12?deleteFiles=true",
            "/api/v3/queue/12?removeFromClient=maybe",
            "/api/v3/queue/",
            "/api/v3/queue/1a",
            "/api/v3/queue",
            "/api/v3/movie/12",
            "/api/v3/queue/12/../../movie/3",
            "/api/v3/moviefile/12",
        ] {
            assert!(forbidden(Method::DELETE, bad, None), "{bad}");
        }
        assert!(forbidden(Method::PATCH, "/api/v3/queue/12", None));

        let import = |files: serde_json::Value, mode: &str| {
            Some(json!({ "name": "ManualImport", "files": files, "importMode": mode }))
        };
        let file = json!({ "path": "/downloads/Movie/movie.mkv", "downloadId": "ABC", "movieId": 3 });
        assert!(!forbidden(Method::POST, "/api/v3/command", import(json!([file]), "auto")));
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([file]), "delete")));
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([]), "auto")));
        let no_download = json!({ "path": "/media/movies/a.mkv" });
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([no_download]), "auto")));
        let escape = json!({ "path": "/downloads/../media/a.mkv", "downloadId": "ABC" });
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([escape]), "auto")));
        let win_escape = json!({ "path": "C:\\dl\\..\\a.mkv", "downloadId": "ABC" });
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([win_escape]), "auto")));
        let deleting = json!({ "path": "/d/a.mkv", "downloadId": "ABC", "deleteFiles": true });
        assert!(forbidden(Method::POST, "/api/v3/command", import(json!([deleting]), "auto")));
        let extra = Some(json!({ "name": "ManualImport", "files": [file], "importMode": "auto", "deleteFiles": true }));
        assert!(forbidden(Method::POST, "/api/v3/command", extra));
    }

    #[test]
    fn backoff_is_bounded() {
        for attempt in 1..=10 {
            let d = backoff(attempt);
            assert!(d >= Duration::from_millis(125) && d <= Duration::from_millis(2000), "{d:?}");
        }
    }
}
