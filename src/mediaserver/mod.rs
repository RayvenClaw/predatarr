//! Media servers (Jellyfin, Emby, Plex) told to look at a title again after an import replaced its
//! file (docs/specs/media-servers.md).
//!
//! The hunt cycle calls [`refresh`] with the titles whose file just changed; it never blocks and
//! does nothing until [`start`] ran. A worker answers at most once a few seconds, so a season pack
//! becomes one round. A title is found by its TMDB, TVDB or IMDb id, never by name, and what is
//! logged and stored holds counts and fixed codes only: no title, path or address.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::sync::mpsc;
use url::Url;
use utoipa::ToSchema;

use crate::arr::HttpClient;
use crate::arr::client::forbidden_ip;
use crate::db::mediaserver as db;
use crate::secrets::SecretKey;

const MAX_URL: usize = 2048;
const MAX_TOKEN: usize = 512;
/// Longest wait for one answer of a media server.
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// What the worker gathers before it asks: an import wave arrives over seconds.
const GATHER: Duration = Duration::from_secs(5);
/// Titles one round refreshes per server, so a huge import cannot hold a server for minutes. The
/// rest wait for the server's own scan.
const MAX_TITLES_PER_ROUND: usize = 100;
/// Titles waiting for the worker; more are dropped (the server's own scan finds them).
const QUEUE: usize = 512;
/// Items asked of Jellyfin or Emby per page, and the most pages read of one kind (100 000 titles).
const PAGE: usize = 1000;
const MAX_PAGES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServerKind {
    Jellyfin,
    Emby,
    Plex,
}

impl ServerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ServerKind::Jellyfin => "jellyfin",
            ServerKind::Emby => "emby",
            ServerKind::Plex => "plex",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "jellyfin" => Some(ServerKind::Jellyfin),
            "emby" => Some(ServerKind::Emby),
            "plex" => Some(ServerKind::Plex),
            _ => None,
        }
    }
}

/// Where a server is and how it is let in. Sealed in the database, write-only in the API.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// `https://jellyfin.lan:8920`, or `http://…` where the server allows it. No path, no login.
    pub url: String,
    /// An API key (Jellyfin and Emby: Dashboard → API keys) or a Plex token.
    pub token: String,
}

impl std::fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerConfig(..)")
    }
}

impl ServerConfig {
    /// Checks and tidies both fields. The message is safe to show.
    pub fn validate(&mut self, allow_http: bool) -> Result<(), &'static str> {
        let url = valid_url(&self.url, allow_http)?;
        self.url = url.as_str().trim_end_matches('/').to_owned();
        let token = self.token.trim();
        if token.is_empty() || token.len() > MAX_TOKEN || !token.bytes().all(|b| (0x21..0x7f).contains(&b)) {
            return Err("The API key or token is not valid.");
        }
        self.token = token.to_owned();
        Ok(())
    }

    /// What the GUI shows: the host, never the path, port credentials or token.
    pub fn summary(&self) -> String {
        Url::parse(&self.url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn from_json(b: &[u8]) -> Option<Self> {
        serde_json::from_slice(b).ok()
    }
}

/// The server's base address: https, or http where allowed; a host, no login, no path to follow.
fn valid_url(raw: &str, allow_http: bool) -> Result<Url, &'static str> {
    if raw.len() > MAX_URL {
        return Err("The address is too long.");
    }
    let url = Url::parse(raw.trim()).map_err(|_| "The address is not a valid URL.")?;
    match url.scheme() {
        "https" => {}
        "http" if allow_http => {}
        "http" => return Err("Use https, or allow plain http for this server."),
        _ => return Err("The address must start with https://."),
    }
    if url.host_str().is_none_or(str::is_empty) || !url.username().is_empty() || url.password().is_some() {
        return Err("The address needs a host and no login in it.");
    }
    if url.fragment().is_some() || url.query().is_some() {
        return Err("The address must have no ?query or #fragment.");
    }
    let literal = match url.host() {
        Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
        _ => None,
    };
    if literal.is_some_and(forbidden_ip) {
        return Err("Link-local, unspecified and multicast addresses are not allowed.");
    }
    Ok(url)
}

/// A title whose file changed, by the ids a media server knows it under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Title {
    /// A series (Sonarr) rather than a movie (Radarr).
    pub series: bool,
    pub tmdb: Option<i64>,
    pub tvdb: Option<i64>,
    pub imdb: Option<String>,
}

impl Title {
    fn has_id(&self) -> bool {
        self.tmdb.is_some() || self.tvdb.is_some() || self.imdb.is_some()
    }

    /// Whether a server's `ProviderIds` (any case of key) holds one of this title's ids.
    fn matches(&self, ids: &serde_json::Map<String, Value>) -> bool {
        let same = |key: &str, want: &str| {
            ids.iter()
                .any(|(k, v)| k.eq_ignore_ascii_case(key) && v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(want)))
        };
        self.tmdb.is_some_and(|n| same("tmdb", &n.to_string()))
            || self.tvdb.is_some_and(|n| same("tvdb", &n.to_string()))
            || self.imdb.as_deref().is_some_and(|s| same("imdb", s))
    }
}

/// Why a call failed: a fixed code, never the server's own text (it can echo a token).
pub type Code = &'static str;

/// The words for a failure code, safe to show.
pub fn explain(code: &str) -> &'static str {
    match code {
        "timeout" => "The server did not answer in time.",
        "unreachable" => "The server could not be reached.",
        "auth_failed" => "The server refused the API key or token.",
        "redirected" => "The server answered with a redirect, which is not followed. Use the final address.",
        "rejected" => "The server refused the request.",
        "busy" => "The server is busy and asked to try later.",
        "server_error" => "The server failed to answer.",
        "protocol" => "The server's answer makes no sense. Is this the right kind of server?",
        "unreadable" => "The stored settings cannot be read with this secret key. Enter them again.",
        _ => "The request failed.",
    }
}

fn answer(r: Result<reqwest::Response, reqwest::Error>) -> Result<reqwest::Response, Code> {
    match r {
        Ok(resp) if resp.status().is_success() => Ok(resp),
        Ok(resp) if resp.status().is_redirection() => Err("redirected"),
        Ok(resp) if matches!(resp.status().as_u16(), 401 | 403) => Err("auth_failed"),
        Ok(resp) if resp.status().as_u16() == 429 => Err("busy"),
        Ok(resp) if resp.status().is_client_error() => Err("rejected"),
        Ok(_) => Err("server_error"),
        Err(e) if e.is_timeout() => Err("timeout"),
        Err(e) if e.is_connect() => Err("unreachable"),
        Err(_) => Err("unreachable"),
    }
}

fn token_header(token: &str) -> Result<HeaderValue, Code> {
    let mut v = HeaderValue::from_str(token).map_err(|_| "unreadable")?;
    v.set_sensitive(true);
    Ok(v)
}

/// One server, opened.
pub struct Server<'a> {
    pub kind: ServerKind,
    pub config: &'a ServerConfig,
    pub http: &'a HttpClient,
}

impl Server<'_> {
    fn get(&self, path: &str) -> Result<reqwest::RequestBuilder, Code> {
        let url = format!("{}{path}", self.config.url);
        let token = token_header(&self.config.token)?;
        let req = self.http.reqwest().get(url).timeout(CALL_TIMEOUT).header(ACCEPT, "application/json");
        Ok(match self.kind {
            ServerKind::Plex => req.header("X-Plex-Token", token),
            ServerKind::Jellyfin | ServerKind::Emby => req.header("X-Emby-Token", token),
        })
    }

    fn post(&self, path: &str) -> Result<reqwest::RequestBuilder, Code> {
        let url = format!("{}{path}", self.config.url);
        let token = token_header(&self.config.token)?;
        let req = self.http.reqwest().post(url).timeout(CALL_TIMEOUT).header(ACCEPT, "application/json");
        Ok(match self.kind {
            ServerKind::Plex => req.header("X-Plex-Token", token),
            ServerKind::Jellyfin | ServerKind::Emby => req.header("X-Emby-Token", token),
        })
    }

    async fn json(&self, req: Result<reqwest::RequestBuilder, Code>) -> Result<Value, Code> {
        let mut resp = answer(req?.send().await)?;
        // Bounded as it arrives: a server (or whatever answers at that address) must not make
        // predatarr buffer without end, and need not say how much it sends.
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| "protocol")? {
            if body.len() + chunk.len() > MAX_ANSWER {
                return Err("protocol");
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| "protocol")
    }

    /// Whether the server answers and takes the key.
    pub async fn check(&self) -> Result<(), Code> {
        match self.kind {
            ServerKind::Plex => {
                let v = self.json(self.get("/library/sections")).await?;
                v.pointer("/MediaContainer").map(|_| ()).ok_or("protocol")
            }
            ServerKind::Jellyfin | ServerKind::Emby => {
                let v = self.json(self.get("/System/Info")).await?;
                v.get("Version").map(|_| ()).ok_or("protocol")
            }
        }
    }

    /// Tells the server to look at the titles again: `(refreshed, not found)`.
    pub async fn refresh(&self, titles: &[Title]) -> Result<(i64, i64), Code> {
        match self.kind {
            ServerKind::Plex => self.refresh_plex(titles).await,
            ServerKind::Jellyfin | ServerKind::Emby => self.refresh_items(titles).await,
        }
    }

    /// Jellyfin and Emby: read the library's ids, match the titles page by page, refresh each match (and
    /// what is under it, so the episodes of a series are read again). The server's own filter
    /// (`AnyProviderIdEquals`) is not used: a real Jellyfin 10.10.7 ignores it and answers whatever
    /// it lists first.
    async fn refresh_items(&self, titles: &[Title]) -> Result<(i64, i64), Code> {
        let want: Vec<&Title> = titles.iter().filter(|t| t.has_id()).collect();
        let mut found: Vec<Option<String>> = vec![None; want.len()];
        for (series, kind) in [(false, "Movie"), (true, "Series")] {
            if want.iter().any(|t| t.series == series) {
                self.find_ids(kind, series, &want, &mut found).await?;
            }
        }
        let (mut done, mut missing) = (0, 0);
        for id in found {
            match id {
                None => missing += 1,
                Some(id) => {
                    let path = format!(
                        "/Items/{}/Refresh?Recursive=true&MetadataRefreshMode=Default&ImageRefreshMode=None\
                         &ReplaceAllMetadata=false&ReplaceAllImages=false",
                        id
                    );
                    answer(self.post(&path)?.send().await)?;
                    done += 1;
                }
            }
        }
        Ok((done, missing))
    }

    /// Looks through every movie or series of the server, a page at a time, and puts the id of the first
    /// that is `want[n]` into `found[n]`. Nothing else of the library is kept.
    async fn find_ids(
        &self,
        kind: &str,
        series: bool,
        want: &[&Title],
        found: &mut [Option<String>],
    ) -> Result<(), Code> {
        for page in 0..MAX_PAGES {
            let path = format!(
                "/Items?Recursive=true&IncludeItemTypes={kind}&Fields=ProviderIds&EnableImages=false\
                 &EnableUserData=false&SortBy=SortName&StartIndex={}&Limit={PAGE}",
                page * PAGE
            );
            let v = self.json(self.get(&path)).await?;
            let items = v.get("Items").and_then(Value::as_array).ok_or("protocol")?;
            for item in items {
                let id = item.get("Id").and_then(Value::as_str);
                let ids = item.get("ProviderIds").and_then(Value::as_object);
                if let (Some(id), Some(ids)) = (id, ids)
                    && id.len() <= 64
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    for (t, slot) in want.iter().zip(found.iter_mut()) {
                        if slot.is_none() && t.series == series && t.matches(ids) {
                            *slot = Some(id.to_owned());
                        }
                    }
                }
            }
            let total = v.get("TotalRecordCount").and_then(Value::as_u64).unwrap_or(0);
            if items.is_empty() || ((page + 1) * PAGE) as u64 >= total {
                break;
            }
        }
        Ok(())
    }

    /// Plex: scan the libraries of the kind (movies or shows) once. Plex's scan reads what changed
    /// on disk and re-reads the streams of changed files; it has no cheap lookup by external id.
    async fn refresh_plex(&self, titles: &[Title]) -> Result<(i64, i64), Code> {
        let series = titles.iter().any(|t| t.series);
        let movies = titles.iter().any(|t| !t.series);
        let v = self.json(self.get("/library/sections")).await?;
        let sections = v.pointer("/MediaContainer/Directory").and_then(Value::as_array).ok_or("protocol")?;
        let mut done = 0;
        for s in sections {
            let kind = s.get("type").and_then(Value::as_str).unwrap_or_default();
            let wanted = (kind == "movie" && movies) || (kind == "show" && series);
            let Some(key) = s.get("key").and_then(Value::as_str).filter(|k| k.bytes().all(|b| b.is_ascii_digit()))
            else {
                continue;
            };
            if wanted && !key.is_empty() && key.len() <= 12 {
                answer(self.get(&format!("/library/sections/{key}/refresh"))?.send().await)?;
                done += 1;
            }
        }
        // Plex is not asked per title, so every title counts as refreshed when a library was.
        Ok((if done > 0 { i64::try_from(titles.len()).unwrap_or(i64::MAX) } else { 0 }, 0))
    }
}

/// The most a media server's answer may be.
const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// What the worker needs: the database, the secret key and the shared HTTP client.
#[derive(Clone)]
pub struct Sender {
    pub db: SqlitePool,
    pub key: std::sync::Arc<SecretKey>,
    pub http: HttpClient,
}

impl Sender {
    /// A server's settings, opened; `None` when they cannot be read.
    pub fn open(&self, row: &db::ServerRow) -> Option<(ServerKind, ServerConfig)> {
        let kind = ServerKind::parse(&row.kind)?;
        let plain = self.key.decrypt(&row.config_enc, &db::config_aad(row.id)).ok()?;
        Some((kind, ServerConfig::from_json(&plain)?))
    }

    /// Asks one server; the outcome is stored on its row.
    async fn round(&self, row: &db::ServerRow, titles: &[Title]) {
        let outcome = match self.open(row) {
            None => Err("unreadable"),
            Some((kind, config)) => {
                let server = Server { kind, config: &config, http: &self.http };
                server.refresh(titles).await
            }
        };
        let (done, missing, error) = match outcome {
            Ok((d, m)) => (d, m, None),
            Err(code) => (0, 0, Some(code)),
        };
        if let Err(e) = db::record(&self.db, row.id, done, missing, error, crate::now()).await {
            tracing::warn!(error = %e, "could not record a media server refresh");
        }
        tracing::debug!(server = row.id, refreshed = done, not_found = missing, error, "media server refresh");
    }
}

/// The running worker's queue. A later [`start`] replaces it (a test starts one per app).
static TX: Mutex<Option<mpsc::Sender<Title>>> = Mutex::new(None);

/// Titles whose file just changed. Never blocks; a full queue drops the title (the server's own
/// scan finds it), and nothing happens before [`start`].
pub fn refresh(titles: impl IntoIterator<Item = Title>) {
    let Some(tx) = TX.lock().ok().and_then(|g| g.clone()) else { return };
    for t in titles {
        if t.has_id() && tx.try_send(t).is_err() {
            break;
        }
    }
}

/// Starts the worker.
pub fn start(sender: Sender) {
    let (tx, mut rx) = mpsc::channel::<Title>(QUEUE);
    if let Ok(mut slot) = TX.lock() {
        *slot = Some(tx);
    }
    tokio::spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            // Gather the wave.
            let _ = tokio::time::timeout(GATHER, async {
                while let Some(t) = rx.recv().await {
                    batch.push(t);
                    if batch.len() >= QUEUE {
                        break;
                    }
                }
            })
            .await;
            let mut seen = HashSet::new();
            batch.retain(|t| seen.insert(t.clone()));
            batch.truncate(MAX_TITLES_PER_ROUND);
            let servers = match db::list_enabled(&sender.db).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "could not read the media servers");
                    continue;
                }
            };
            for row in &servers {
                sender.round(row, &batch).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(url: &str, token: &str) -> ServerConfig {
        ServerConfig { url: url.into(), token: token.into() }
    }

    #[test]
    fn the_address_is_a_host_without_login_query_or_secret_hosts() {
        let mut c = config("https://jelly.lan:8920/", " abc123 ");
        c.validate(false).unwrap();
        assert_eq!((c.url.as_str(), c.token.as_str()), ("https://jelly.lan:8920", "abc123"));
        assert_eq!(c.summary(), "jelly.lan");
        assert!(config("http://10.0.0.2:8096", "k").validate(false).is_err());
        config("http://10.0.0.2:8096", "k").validate(true).unwrap();
        for bad in [
            "ftp://x",
            "https://u:p@x",
            "https://x/?api_key=1",
            "https://x/#f",
            "http://169.254.169.254",
            "http://[fe80::1]",
            "nope",
        ] {
            assert!(config(bad, "k").validate(true).is_err(), "{bad}");
        }
        for bad in ["", "has space", "a\tb"] {
            assert!(config("https://x", bad).validate(true).is_err(), "{bad:?}");
        }
        assert!(format!("{:?}", config("https://x", "secret")).find("secret").is_none());
    }

    #[test]
    fn a_failure_is_a_fixed_code() {
        for code in ["timeout", "unreachable", "auth_failed", "redirected", "rejected", "busy", "server_error"] {
            assert_ne!(explain(code), explain("other"), "{code}");
        }
    }
}
