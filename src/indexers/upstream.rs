//! Requests to the real indexers (spec §9). Reuses the hardened shared client: rustls with
//! verification, no redirects, link-local destinations refused. Errors never carry the request
//! URL, because it holds the indexer's API key.

use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, LOCATION, RETRY_AFTER, USER_AGENT};
use reqwest::{StatusCode, Url};

use crate::arr::HttpClient;
use crate::arr::client::{forbidden_ip, local_ip};
use crate::indexers::xml::magnet_ok;
use crate::secrets::SecretString;

pub const PAGE_CAP: usize = 5 * 1024 * 1024;
pub const CAPS_CAP: usize = 1024 * 1024;
pub const TORRENT_CAP: usize = 5 * 1024 * 1024;
pub const NZB_CAP: usize = 50 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    #[error("could not reach the indexer")]
    Unreachable,
    #[error("the indexer did not answer in time")]
    Timeout,
    /// 429, or a Newznab "request limit" (500) or "download limit" (501) error; with the seconds
    /// the indexer asked us to wait.
    #[error("the indexer is rate limiting predatarr")]
    RateLimited(Option<u64>),
    /// The indexer refused predatarr's credentials.
    #[error("the indexer refused the API key")]
    Auth,
    #[error("the indexer answered HTTP {0}")]
    Status(u16),
    #[error("the answer is larger than allowed")]
    TooLarge,
    #[error("the answer is not what an indexer sends")]
    Invalid,
    #[error("the indexer answered with error {0}")]
    Api(u16),
    /// A release link predatarr will not fetch, with the reason. Never sent to the indexer, so
    /// this says nothing about its answer; the link itself stays out, it holds the API key.
    #[error("the indexer's download link was refused: {0}")]
    LinkRefused(&'static str),
}

impl FetchError {
    /// Stable code for the API, the GUI and logs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable | Self::Timeout => "indexer_unreachable",
            Self::RateLimited(_) => "indexer_rate_limited",
            Self::Auth => "indexer_auth_failed",
            Self::Status(_) | Self::Api(_) => "indexer_error",
            Self::TooLarge => "indexer_response_too_large",
            Self::Invalid => "indexer_invalid_response",
            Self::LinkRefused(_) => "indexer_link_refused",
        }
    }

    /// A Newznab error code inside a 200 answer, as a failure.
    pub fn from_api_code(code: u16) -> Self {
        match code {
            100..=199 => Self::Auth,
            429 | 500 | 501 => Self::RateLimited(None),
            c => Self::Api(c),
        }
    }
}

/// The Sonarr named when none is connected, or its version is unknown: the current one when this
/// was written.
const SONARR_VERSION: &str = "4.0.20.3014";
/// The system Sonarr names after its version, as its container image sends it.
const SONARR_SYSTEM: &str = "alpine 3.24.4";
/// What Sonarr accepts as a feed.
const SONARR_ACCEPT: &str = "application/rss+xml, text/rss+xml, application/xml, text/xml";
const FEED_ACCEPT: &str = "application/rss+xml, application/xml, text/xml";

/// Who predatarr says it is to an indexer: itself, or Sonarr for one that answers only the programs
/// on its list (spec §9.1).
#[derive(Debug, Clone, Default)]
pub struct Identity(Option<HeaderValue>);

impl Identity {
    /// Sonarr, at `version` when that reads as one. It comes from a connected instance and goes into
    /// a header, so anything but dotted numbers is replaced.
    pub fn sonarr(version: Option<&str>) -> Self {
        let dotted = |v: &&str| {
            v.len() <= 32 && v.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        };
        let version = version.filter(dotted).unwrap_or(SONARR_VERSION);
        Self(HeaderValue::from_str(&format!("Sonarr/{version} ({SONARR_SYSTEM})")).ok())
    }

    /// The identity saved for an indexer.
    pub fn of(ix: &crate::db::indexers::IndexerRow) -> Self {
        if ix.identify_as_sonarr { Self::sonarr(ix.sonarr_version.as_deref()) } else { Self::default() }
    }

    fn accept_feed(&self) -> &'static str {
        if self.0.is_some() { SONARR_ACCEPT } else { FEED_ACCEPT }
    }

    /// `req` under this name; as itself, the client's own `User-Agent` stays.
    fn sign(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.0 {
            Some(agent) => req.header(USER_AGENT, agent.clone()),
            None => req,
        }
    }
}

/// The client to call an indexer with, and the name to call it under.
#[derive(Clone)]
pub struct Caller {
    /// The shared hardened client, or one that goes through the indexer's proxy.
    pub http: HttpClient,
    pub identity: Identity,
}

/// Everything needed to call one indexer.
pub struct Target {
    pub client: Caller,
    pub base: Url,
    pub api_path: String,
    pub key: SecretString,
    pub timeout: Duration,
}

impl Target {
    fn url(&self, pairs: &[(&str, String)]) -> Url {
        let mut url = self.base.clone();
        let joined = format!("{}{}", self.base.path().trim_end_matches('/'), self.api_path);
        url.set_path(&joined);
        {
            let mut q = url.query_pairs_mut();
            for (k, v) in pairs {
                q.append_pair(k, v);
            }
            q.append_pair("apikey", self.key.expose_secret());
        }
        url
    }
}

fn map_reqwest(e: reqwest::Error) -> FetchError {
    // `without_url`: the URL carries the key. Nothing else from the error is shown either.
    let e = e.without_url();
    if e.is_timeout() { FetchError::Timeout } else { FetchError::Unreachable }
}

fn retry_after(resp: &reqwest::Response) -> Option<u64> {
    resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok())
}

async fn read_capped(mut resp: reqwest::Response, cap: usize) -> Result<Vec<u8>, FetchError> {
    if resp.content_length().is_some_and(|len| len > cap as u64) {
        return Err(FetchError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
        if body.len() + chunk.len() > cap {
            return Err(FetchError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn check_status(resp: &reqwest::Response) -> Result<(), FetchError> {
    let s = resp.status();
    match s {
        s if s.is_success() => Ok(()),
        StatusCode::TOO_MANY_REQUESTS => Err(FetchError::RateLimited(retry_after(resp))),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(FetchError::Auth),
        s => Err(FetchError::Status(s.as_u16())),
    }
}

/// The rate limit an answer's headers report (`X-RateLimit-*`, or the standard `RateLimit-*`).
/// Numbers only, each believed when it is a whole number up to ten billion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateHeaders {
    pub limit: Option<i64>,
    pub remaining: Option<i64>,
    /// As sent: seconds until the window resets, or a Unix time.
    pub reset: Option<i64>,
}

impl RateHeaders {
    pub fn is_empty(&self) -> bool {
        *self == RateHeaders::default()
    }

    /// Seconds from `now` until the window resets: the header is a Unix time when it is above one
    /// billion, else a number of seconds.
    pub fn reset_in(&self, now: i64) -> Option<i64> {
        self.reset.map(|r| if r > 1_000_000_000 { r - now } else { r }).filter(|s| *s >= 0)
    }
}

fn header_number(h: &HeaderMap, names: &[&str]) -> Option<i64> {
    names
        .iter()
        .find_map(|n| h.get(*n))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            let first = v.split([',', ';']).next()?.trim();
            first.parse::<i64>().ok()
        })
        .filter(|n| (0..=10_000_000_000).contains(n))
}

fn rate_headers(h: &HeaderMap) -> RateHeaders {
    RateHeaders {
        limit: header_number(h, &["x-ratelimit-limit", "ratelimit-limit"]),
        remaining: header_number(h, &["x-ratelimit-remaining", "ratelimit-remaining"]),
        reset: header_number(h, &["x-ratelimit-reset", "ratelimit-reset"]),
    }
}

/// `GET <base><api_path>?<pairs>&apikey=…`, body capped.
pub async fn get_xml(target: &Target, pairs: &[(&str, String)], cap: usize) -> Result<Vec<u8>, FetchError> {
    get_xml_rated(target, pairs, cap).await.map(|(body, _)| body)
}

/// [`get_xml`], and the rate limit the answer's headers report.
pub async fn get_xml_rated(
    target: &Target,
    pairs: &[(&str, String)],
    cap: usize,
) -> Result<(Vec<u8>, RateHeaders), FetchError> {
    let Caller { http, identity } = &target.client;
    let resp = identity
        .sign(http.reqwest().get(target.url(pairs)))
        .header(ACCEPT, identity.accept_feed())
        .timeout(target.timeout)
        .send()
        .await
        .map_err(map_reqwest)?;
    check_status(&resp)?;
    let rate = rate_headers(resp.headers());
    Ok((read_capped(resp, cap).await?, rate))
}

/// What a release file must look like, by the indexer's protocol. The content type only rules out
/// pages (an expired-key HTML page or a JSON error); the body itself has to look like the file.
pub struct DownloadRules {
    pub cap: usize,
    pub looks_right: fn(&[u8]) -> bool,
    pub content_type: &'static str,
    /// Whether a magnet can stand in for the file.
    pub magnet: bool,
}

/// The content type of a [`Download`] that is a magnet URI, not a file.
pub const MAGNET_TYPE: &str = "x-scheme-handler/magnet";

fn is_torrent(body: &[u8]) -> bool {
    // A bencoded dictionary with an info or announce key.
    body.first() == Some(&b'd')
        && (body.windows(6).any(|w| w == b"4:info") || body.windows(8).any(|w| w == b"announce"))
}

fn is_nzb(body: &[u8]) -> bool {
    let head = &body[..body.len().min(2048)];
    let text = String::from_utf8_lossy(head);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    (t.starts_with("<?xml") || t.starts_with("<nzb")) && text.contains("<nzb")
}

pub const TORRENT_RULES: DownloadRules =
    DownloadRules { cap: TORRENT_CAP, looks_right: is_torrent, content_type: "application/x-bittorrent", magnet: true };
pub const NZB_RULES: DownloadRules =
    DownloadRules { cap: NZB_CAP, looks_right: is_nzb, content_type: "application/x-nzb", magnet: false };
/// The most an NZB someone typed the address of may weigh.
pub const OWN_NZB_BYTES: usize = 16 << 20;
/// An NZB at an address someone typed in (docs/specs/streaming.md §28): a release file like any other,
/// only smaller.
pub const OWN_NZB_RULES: DownloadRules =
    DownloadRules { cap: OWN_NZB_BYTES, looks_right: is_nzb, content_type: "application/x-nzb", magnet: false };

/// Larger than any Newznab `<error>` answer; a bigger body is not parsed for one.
const ERROR_MAX: usize = 4096;

/// The failure a Newznab `<error code=…>` answer names when it comes instead of a release file:
/// a spent download limit is `501` with HTTP 200.
fn api_error_in(body: &[u8]) -> Option<FetchError> {
    if body.len() > ERROR_MAX {
        return None;
    }
    match super::xml::parse_page(body) {
        Err(super::xml::ParseError::Api { code }) => Some(FetchError::from_api_code(code)),
        _ => None,
    }
}

const PAGE_TYPES: &[&str] = &["text/html", "application/xhtml+xml", "application/json", "text/javascript"];

pub struct Download {
    pub body: Vec<u8>,
    pub content_type: &'static str,
}

/// Whether `url`'s host is an IP literal the download may not connect to. The client's resolver
/// guards names only; a literal never reaches it.
fn refused_literal(url: &Url, public_only: bool) -> bool {
    let refused = if public_only { local_ip } else { forbidden_ip };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => refused(ip.into()),
        Some(url::Host::Ipv6(ip)) => refused(ip.into()),
        _ => false,
    }
}

/// Whether `url`'s host is a name only a local resolver can answer. For links through a proxy, whose
/// resolver `local_ip` never sees: behind it such a name reaches whatever the proxy can reach.
fn local_name(url: &Url) -> bool {
    const LOCAL_SUFFIXES: [&str; 7] = [".local", ".localhost", ".lan", ".internal", ".intranet", ".home", ".home.arpa"];
    let Some(url::Host::Domain(name)) = url.host() else { return false };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    !name.contains('.') || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Move a plain http link on the indexer's own https address to https. Newznab sites build links
/// from the URL they are configured with, which often still says http behind a TLS proxy, and the
/// link holds the API key: it must not cross the network in clear, even with `allow_http` on. Only
/// the scheme is in doubt, so another port is left alone (and then refused unless `allow_http`).
fn upgrade_to_https(url: &mut Url, base: &Url) {
    let same_port = url.port().is_none() || url.port() == base.port_or_known_default();
    if url.scheme() == "http" && base.scheme() == "https" && url.host() == base.host() && same_port {
        // Neither fails for an http URL with a host.
        let _ = url.set_scheme("https");
        let _ = url.set_port(base.port());
    }
}

/// Fetch a release file. Follows up to three redirects, to the same host only, each re-checked.
/// `base` is the indexer's stored address (`upgrade_to_https`). `public_only`: the link came from a
/// public indexer and leads elsewhere, so it must not reach the local network
/// (`Indexers::download_client`).
pub async fn download(
    client: &Caller,
    url: &str,
    base: &Url,
    allow_http: bool,
    public_only: bool,
    timeout: Duration,
    rules: &DownloadRules,
) -> Result<Download, FetchError> {
    let mut url = Url::parse(url).map_err(|_| FetchError::Invalid)?;
    let origin_host = url.host_str().map(str::to_owned).ok_or(FetchError::Invalid)?;
    for _ in 0..=MAX_REDIRECTS {
        upgrade_to_https(&mut url, base);
        if !(url.scheme() == "https" || (url.scheme() == "http" && allow_http)) {
            return Err(FetchError::LinkRefused("it is not https"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(FetchError::LinkRefused("it carries credentials"));
        }
        if url.host_str() != Some(origin_host.as_str()) {
            return Err(FetchError::LinkRefused("it leads to another host"));
        }
        if refused_literal(&url, public_only) || (public_only && url.host() != base.host() && local_name(&url)) {
            return Err(FetchError::LinkRefused("it leads to a refused address"));
        }
        let mut req = client.identity.sign(client.http.reqwest().get(url.clone()));
        // Sonarr asks for a torrent file by type, and for an NZB without one.
        if client.identity.0.is_some() && rules.magnet {
            req = req.header(ACCEPT, rules.content_type);
        }
        let resp = req.timeout(timeout).send().await.map_err(map_reqwest)?;
        if resp.status().is_redirection() {
            let location = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()).ok_or(FetchError::Invalid)?;
            // Some indexers answer a file link with the release's magnet.
            if rules.magnet
                && let Some(magnet) = magnet_ok(location)
            {
                return Ok(Download { body: magnet.into_bytes(), content_type: MAGNET_TYPE });
            }
            url = url.join(location).map_err(|_| FetchError::Invalid)?;
            continue;
        }
        check_status(&resp)?;
        let ctype = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .unwrap_or_default();
        // An HTML or JSON answer is a login or error page, not a release file; anything else must
        // look like the file when it arrives.
        if PAGE_TYPES.contains(&ctype.as_str()) {
            return Err(FetchError::Invalid);
        }
        let body = read_capped(resp, rules.cap).await?;
        if !(rules.looks_right)(&body) {
            return Err(api_error_in(&body).unwrap_or(FetchError::Invalid));
        }
        return Ok(Download { body, content_type: rules.content_type });
    }
    Err(FetchError::Invalid)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn itself(http: HttpClient) -> Caller {
        Caller { http, identity: Identity::default() }
    }

    #[test]
    fn sonarrs_name_carries_a_version_only_when_it_reads_as_one() {
        let name = |v| Identity::sonarr(v).0.unwrap().to_str().unwrap().to_owned();
        assert_eq!(name(Some("4.0.21.3100")), "Sonarr/4.0.21.3100 (alpine 3.24.4)");
        let long = "1.".repeat(40) + "1";
        for bad in [None, Some(""), Some("4..1"), Some("4.0-beta"), Some("4.0\r\nX-Evil: 1"), Some(long.as_str())] {
            assert_eq!(name(bad), "Sonarr/4.0.20.3014 (alpine 3.24.4)", "{bad:?}");
        }
    }

    #[test]
    fn ip_literal_links_are_checked_on_every_hop() {
        let refused = |u: &str, public_only| refused_literal(&Url::parse(u).unwrap(), public_only);
        // Cloud metadata and other link-local space: never, whoever sent the link.
        assert!(refused("http://169.254.169.254/latest/meta-data/", false));
        assert!(refused("http://[fe80::1]/x", false));
        assert!(refused("http://[::ffff:169.254.169.254]/x", false));
        // The local network: only when the link came from a public indexer.
        for local in ["http://192.168.0.1/reboot", "http://127.0.0.1:8989/", "http://10.0.0.1/", "http://[fd00::1]/"] {
            assert!(!refused(local, false), "{local}");
            assert!(refused(local, true), "{local}");
        }
        assert!(!refused("https://203.0.113.9/dl/1", true));
        assert!(!refused("https://tracker.example/dl/1", true), "names are left to the resolver");
    }

    #[tokio::test]
    async fn a_refused_link_is_never_requested() {
        let http = itself(HttpClient::new(None).unwrap());
        let fetch = |u: &'static str, public_only| {
            let http = http.clone();
            let base = Url::parse("https://idx.example/").unwrap();
            async move {
                download(&http, u, &base, true, public_only, Duration::from_secs(1), &TORRENT_RULES).await.map(|_| ())
            }
        };
        let address = Err(FetchError::LinkRefused("it leads to a refused address"));
        assert_eq!(fetch("http://169.254.169.254/x", false).await, address);
        assert_eq!(fetch("http://127.0.0.1:9/x", true).await, address);
        let credentials = Err(FetchError::LinkRefused("it carries credentials"));
        assert_eq!(fetch("https://user@idx.example/x", false).await, credentials);
        assert_eq!(fetch("https://:secret@idx.example/x", false).await, credentials);
        assert_eq!(fetch("ftp://idx.example/x", false).await, Err(FetchError::LinkRefused("it is not https")));
    }

    #[test]
    fn names_only_a_local_resolver_answers_are_told_apart() {
        for local in ["http://router/x", "http://localhost/x", "https://nas.lan/x", "https://a.b.internal./x"] {
            assert!(local_name(&Url::parse(local).unwrap()), "{local}");
        }
        for public in ["https://files.example.com/x", "https://203.0.113.9/x", "https://lan.example/x"] {
            assert!(!local_name(&Url::parse(public).unwrap()), "{public}");
        }
    }

    #[test]
    fn only_the_indexers_own_https_address_upgrades_a_link() {
        let upgraded = |link: &str, base: &str| {
            let mut url = Url::parse(link).unwrap();
            upgrade_to_https(&mut url, &Url::parse(base).unwrap());
            url.to_string()
        };
        let base = "https://api.idx.example/";
        assert_eq!(upgraded("http://api.idx.example/api?t=get&id=1", base), "https://api.idx.example/api?t=get&id=1");
        assert_eq!(upgraded("http://API.idx.example:80/x", base), "https://api.idx.example/x");
        assert_eq!(upgraded("http://idx.example:8443/x", "https://idx.example:8443/"), "https://idx.example:8443/x");
        assert_eq!(upgraded("http://idx.example/x", "https://idx.example:8443/"), "https://idx.example:8443/x");
        // Another service, another name, or an indexer that is plain http itself.
        for (link, base) in [
            ("http://api.idx.example:8080/x", base),
            ("http://cdn.idx.example/x", base),
            ("http://idx.example/x", base),
            ("http://prowlarr:9696/1/download", "http://prowlarr:9696/"),
        ] {
            assert_eq!(upgraded(link, base), link);
        }
    }

    /// A TLS server for `localhost` that gives one connection each to `responses` (told its port),
    /// and a client that trusts it. The count is of requests that came through TLS.
    async fn tls_server(responses: impl FnOnce(u16) -> Vec<String>) -> (Caller, u16, Arc<AtomicUsize>) {
        use rustls::pki_types::pem::PemObject;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        crate::tls::install_provider();
        let (cert_pem, key_pem) = crate::tls::generate(&["localhost".to_owned()]).unwrap();
        let certs: Vec<_> = CertificateDer::pem_slice_iter(cert_pem.as_bytes()).collect::<Result<_, _>>().unwrap();
        let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).unwrap();
        let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&served);
        let answers = responses(port);
        tokio::spawn(async move {
            for response in answers {
                let Ok((tcp, _)) = listener.accept().await else { return };
                let Ok(mut tls) = acceptor.accept(tcp).await else { continue };
                let mut buf = [0u8; 4096];
                let _ = tls.read(&mut buf).await;
                count.fetch_add(1, Ordering::SeqCst);
                let _ = tls.write_all(response.as_bytes()).await;
                let _ = tls.shutdown().await;
            }
        });
        (itself(HttpClient::new(Some(cert_pem.as_bytes())).unwrap()), port, served)
    }

    const NZB_ANSWER: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/x-nzb\r\nConnection: close\r\n\
                              Content-Length: 12\r\n\r\n<nzb></nzb>\n";

    #[tokio::test]
    async fn an_http_link_on_an_https_indexer_is_fetched_over_https() {
        // With `allow_http` on too: a plain request would fail the handshake, and leak the key.
        for allow_http in [false, true] {
            let (http, port, served) = tls_server(|_| vec![NZB_ANSWER.to_owned()]).await;
            let base = Url::parse(&format!("https://localhost:{port}/")).unwrap();
            let link = format!("http://localhost:{port}/api?t=get&id=1");
            let got = download(&http, &link, &base, allow_http, false, Duration::from_secs(5), &NZB_RULES).await;
            assert_eq!(got.unwrap().body, b"<nzb></nzb>\n");
            assert_eq!(served.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn only_a_torrent_link_may_end_in_a_magnet() {
        let hop = "HTTP/1.1 302 Found\r\nLocation: magnet:?xt=urn:btih:abc\r\nConnection: close\r\n\
                   Content-Length: 0\r\n\r\n";
        let (http, port, served) = tls_server(|_| vec![hop.to_owned(), hop.to_owned()]).await;
        let base = Url::parse(&format!("https://localhost:{port}/")).unwrap();
        let link = format!("https://localhost:{port}/dl");
        let got = download(&http, &link, &base, false, false, Duration::from_secs(5), &TORRENT_RULES).await.unwrap();
        assert_eq!((got.body.as_slice(), got.content_type), (&b"magnet:?xt=urn:btih:abc"[..], MAGNET_TYPE));
        let refused = download(&http, &link, &base, false, false, Duration::from_secs(5), &NZB_RULES).await;
        assert_eq!(refused.map(|_| ()).unwrap_err().code(), "indexer_link_refused");
        assert_eq!(served.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_redirect_back_to_http_stays_on_https() {
        let (http, port, served) = tls_server(|port| {
            let hop = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/file\r\nConnection: close\r\n\
                 Content-Length: 0\r\n\r\n"
            );
            vec![hop, NZB_ANSWER.to_owned()]
        })
        .await;
        let base = Url::parse(&format!("https://localhost:{port}/")).unwrap();
        let link = format!("https://localhost:{port}/dl");
        let got = download(&http, &link, &base, false, false, Duration::from_secs(5), &NZB_RULES).await;
        assert_eq!(got.unwrap().body, b"<nzb></nzb>\n");
        assert_eq!(served.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn an_http_link_elsewhere_is_refused_without_a_request() {
        let upstream = wiremock::MockServer::start().await;
        let http = itself(HttpClient::new(None).unwrap());
        let link = format!("{}/dl", upstream.uri());
        // Another port and another host: the indexer's https says nothing of them.
        for base in ["https://127.0.0.1:1/", "https://localhost:1/"] {
            let base = Url::parse(base).unwrap();
            let got = download(&http, &link, &base, false, false, Duration::from_secs(1), &NZB_RULES).await;
            assert_eq!(got.map(|_| ()), Err(FetchError::LinkRefused("it is not https")));
        }
        assert!(upstream.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn a_refused_link_has_its_own_code_and_never_names_the_link() {
        let e = FetchError::LinkRefused("it is not https");
        assert_eq!(e.code(), "indexer_link_refused");
        assert_eq!(e.to_string(), "the indexer's download link was refused: it is not https");
    }

    #[test]
    fn a_newznab_error_in_place_of_a_file_is_the_failure_it_names() {
        let limit = br#"<?xml version="1.0"?><error code="501" description="Download limit reached"/>"#;
        assert_eq!(api_error_in(limit), Some(FetchError::RateLimited(None)));
        assert_eq!(api_error_in(br#"<error code="100" description="x"/>"#), Some(FetchError::Auth));
        assert_eq!(api_error_in(br#"<error code="300"/>"#), Some(FetchError::Api(300)));
        assert_eq!(api_error_in(b"<html>login</html>"), None);
        assert_eq!(api_error_in(b"not a torrent"), None);
        let mut big = br#"<error code="501"/>"#.to_vec();
        big.resize(ERROR_MAX + 1, b' ');
        assert_eq!(api_error_in(&big), None, "a large body is not searched for an error");
    }
}
