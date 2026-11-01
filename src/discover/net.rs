//! Outbound requests to the discovery sources (spec §3, §8).
//!
//! The hosts are fixed in code (`Endpoints::production`); nothing a user,
//! the environment or a response says can point predatarr elsewhere.
//! Requests reuse the *arr client's hardened `reqwest::Client`: rustls with
//! verification, no redirects, link-local destinations refused.

use std::time::Duration;

use reqwest::header::{ETAG, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Method, StatusCode, Url};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::arr::HttpClient;

pub const PAGE_CAP: usize = 2 * 1024 * 1024;
pub const ARM_CAP: usize = 1024 * 1024;
pub const LIST_CAP: usize = 32 * 1024 * 1024;
pub const COVER_CAP: usize = 5 * 1024 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);
pub const LIST_TIMEOUT: Duration = Duration::from_secs(120);

/// Image hosts the cover proxy may fetch from (seen in the source probe).
pub const COVER_HOSTS: &[&str] = &["s4.anilist.co", "media.kitsu.app", "cdn.myanimelist.net", "static.tvmaze.com"];

/// Where each source lives.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub anilist: Url,
    pub kitsu: Url,
    pub jikan: Url,
    pub arm: Url,
    pub kometa: Url,
    pub fribb: Url,
    pub tvmaze: Url,
    pub wikidata: Url,
    /// The User-Agent for Wikidata, whose policy asks for a contact.
    pub agent: String,
    /// Space requests out to the sources' rate limits (off only in tests).
    pub pace: bool,
}

fn url(s: &str) -> Url {
    Url::parse(s).expect("a valid built-in URL")
}

impl Endpoints {
    pub fn production() -> Self {
        Self {
            anilist: url("https://graphql.anilist.co/"),
            kitsu: url("https://kitsu.io/api/edge/anime"),
            jikan: url("https://api.jikan.moe/v4/seasons/upcoming"),
            arm: url("https://arm.haglund.dev/api/v2/ids"),
            kometa: url("https://raw.githubusercontent.com/Kometa-Team/Anime-IDs/master/anime_ids.json"),
            fribb: url("https://raw.githubusercontent.com/Fribb/anime-lists/master/anime-list-mini.json"),
            tvmaze: url("https://api.tvmaze.com/schedule/full"),
            wikidata: url("https://query.wikidata.org/sparql"),
            agent: concat!("predatarr/", env!("CARGO_PKG_VERSION")).to_owned(),
            pace: true,
        }
    }

    /// Every source under one mock server (integration tests).
    pub fn mock(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        Self {
            anilist: url(&format!("{b}/anilist")),
            kitsu: url(&format!("{b}/kitsu/api/edge/anime")),
            jikan: url(&format!("{b}/jikan/v4/seasons/upcoming")),
            arm: url(&format!("{b}/arm/api/v2/ids")),
            kometa: url(&format!("{b}/lists/anime_ids.json")),
            fribb: url(&format!("{b}/lists/anime-list-mini.json")),
            tvmaze: url(&format!("{b}/tvmaze/schedule/full")),
            wikidata: url(&format!("{b}/wikidata/sparql")),
            agent: "predatarr/test".to_owned(),
            pace: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("could not reach the source: {0}")]
    Unreachable(String),
    #[error("the source did not answer in time")]
    Timeout,
    #[error("the source is rate limiting us")]
    RateLimited(Option<u64>),
    #[error("the source answered HTTP {0}")]
    Status(u16),
    #[error("the response is larger than {0} bytes")]
    TooLarge(usize),
    #[error("the response is not what the source normally sends: {0}")]
    Invalid(String),
}

impl SourceError {
    /// Stable code for the API, logs and run reports.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable(_) | Self::Timeout => "source_unreachable",
            Self::RateLimited(_) => "source_rate_limited",
            Self::Status(_) => "source_error",
            Self::TooLarge(_) => "source_response_too_large",
            Self::Invalid(_) => "source_invalid_response",
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, Self::Unreachable(_) | Self::Timeout | Self::Status(500 | 502..=504))
    }
}

pub struct Response {
    pub status: StatusCode,
    pub etag: Option<String>,
    pub body: Vec<u8>,
}

/// One request: no retries, body capped at `cap`, 304 passed through.
pub async fn send(
    http: &HttpClient,
    method: Method,
    url: Url,
    json: Option<&serde_json::Value>,
    etag: Option<&str>,
    cap: usize,
    timeout: Duration,
) -> Result<Response, SourceError> {
    send_accepting("application/json", http, method, url, json, etag, cap, timeout).await
}

/// [`send`] for a source that insists on its own media type (Kitsu answers 406 to plain JSON).
#[allow(clippy::too_many_arguments)]
pub async fn send_accepting(
    accept: &'static str,
    http: &HttpClient,
    method: Method,
    url: Url,
    json: Option<&serde_json::Value>,
    etag: Option<&str>,
    cap: usize,
    timeout: Duration,
) -> Result<Response, SourceError> {
    let mut req = http.reqwest().request(method, url).header(reqwest::header::ACCEPT, accept).timeout(timeout);
    if let Some(body) = json {
        req = req.json(body);
    }
    if let Some(tag) = etag.filter(|t| t.len() <= 256 && t.is_ascii()) {
        req = req.header(IF_NONE_MATCH, tag);
    }
    let mut resp = req.send().await.map_err(map_reqwest)?;
    let status = resp.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        let after = resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        return Err(SourceError::RateLimited(after));
    }
    if status == StatusCode::NOT_MODIFIED {
        return Ok(Response { status, etag: None, body: Vec::new() });
    }
    if !status.is_success() {
        return Err(SourceError::Status(status.as_u16()));
    }
    let etag = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()).filter(|v| v.len() <= 256).map(str::to_owned);
    if resp.content_length().is_some_and(|len| len > cap as u64) {
        return Err(SourceError::TooLarge(cap));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
        if body.len() + chunk.len() > cap {
            return Err(SourceError::TooLarge(cap));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Response { status, etag, body })
}

/// Send a built request; its body, capped at `cap`. For a source that needs headers of its own.
pub async fn read_capped(request: reqwest::RequestBuilder, cap: usize) -> Result<Vec<u8>, SourceError> {
    let mut resp = request.send().await.map_err(map_reqwest)?;
    let status = resp.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(SourceError::RateLimited(None));
    }
    if !status.is_success() {
        return Err(SourceError::Status(status.as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
        if body.len() + chunk.len() > cap {
            return Err(SourceError::TooLarge(cap));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn map_reqwest(e: reqwest::Error) -> SourceError {
    if e.is_timeout() {
        return SourceError::Timeout;
    }
    let mut msg = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        source = s.source();
    }
    SourceError::Unreachable(msg)
}

/// Spaces requests to one source at least `interval` apart.
pub struct Pacer {
    next: Mutex<Option<Instant>>,
    interval: Duration,
    enabled: bool,
}

impl Pacer {
    pub fn new(interval: Duration, enabled: bool) -> Self {
        Self { next: Mutex::new(None), interval, enabled }
    }

    /// One request per minute divided by `per_minute`.
    pub fn per_minute(per_minute: u32, enabled: bool) -> Self {
        Self::new(Duration::from_millis(60_000 / u64::from(per_minute.max(1))), enabled)
    }

    pub async fn wait(&self) {
        if !self.enabled {
            return;
        }
        let mut next = self.next.lock().await;
        let now = Instant::now();
        if let Some(at) = *next
            && at > now
        {
            tokio::time::sleep_until(at).await;
        }
        *next = Some(Instant::now() + self.interval);
    }
}

/// Retry `op` on transient failures: up to 3 more attempts, 1 s → 4 s.
/// Rate limiting is not retried here; callers decide (AniList waits).
pub async fn with_retries<T, F, Fut>(pace: bool, mut op: F) -> Result<T, SourceError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, SourceError>>,
{
    let mut attempt = 0u32;
    loop {
        match op().await {
            Err(e) if e.retryable() && attempt < 3 => {
                attempt += 1;
                tracing::debug!(attempt, error = %e, "retrying a discovery source");
                if pace {
                    tokio::time::sleep(Duration::from_secs(1 << (attempt - 1).min(2))).await;
                }
            }
            other => return other,
        }
    }
}

/// An integer out of loosely typed JSON (some sources send ids as strings).
pub fn int(v: Option<&serde_json::Value>) -> Option<i64> {
    match v? {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) if s.len() <= 12 => s.parse().ok(),
        _ => None,
    }
}

/// True if `url` may be fetched by the cover proxy.
pub fn cover_allowed(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.host_str().is_some_and(|h| COVER_HOSTS.contains(&h))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_endpoints_are_https_on_the_allowlist() {
        let e = Endpoints::production();
        for u in [&e.anilist, &e.kitsu, &e.jikan, &e.arm, &e.kometa, &e.fribb] {
            assert_eq!(u.scheme(), "https", "{u}");
            assert!(
                ["graphql.anilist.co", "kitsu.io", "api.jikan.moe", "arm.haglund.dev", "raw.githubusercontent.com"]
                    .contains(&u.host_str().unwrap()),
                "{u}"
            );
        }
        assert!(e.pace);
    }

    #[test]
    fn cover_allowlist() {
        assert!(cover_allowed("https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/bx1.jpg"));
        assert!(cover_allowed("https://media.kitsu.app/anime/1/poster_image/small.jpg"));
        for bad in [
            "http://s4.anilist.co/a.jpg",
            "https://s4.anilist.co:8443/a.jpg",
            "https://evil.example/a.jpg",
            "https://s4.anilist.co.evil.example/a.jpg",
            "https://user@s4.anilist.co/a.jpg",
            "https://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
        ] {
            assert!(!cover_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn loose_ints() {
        assert_eq!(int(Some(&serde_json::json!(5))), Some(5));
        assert_eq!(int(Some(&serde_json::json!("46917"))), Some(46917));
        assert_eq!(int(Some(&serde_json::json!("x"))), None);
        assert_eq!(int(Some(&serde_json::json!(1.5))), None);
        assert_eq!(int(None), None);
    }
}
