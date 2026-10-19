//! The Bazarr HTTP client. Same hardening as the *arr client: https by default,
//! no redirects, link-local destinations refused, body caps, no retries of
//! anything that changes state. The key travels only in `X-API-KEY`.

use std::sync::Arc;
use std::time::Duration;

use reqwest::{Method, StatusCode, Url};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::arr::HttpClient;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_CAP: usize = 4 * 1024 * 1024;
/// Ids per list request (Bazarr takes them as repeated query parameters).
pub const MAX_IDS: usize = 50;
const MAX_MISSING: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum BazarrError {
    #[error("could not reach Bazarr: {0}")]
    Unreachable(String),
    #[error("Bazarr did not answer in time")]
    Timeout,
    #[error("Bazarr rejected the API key (HTTP {0})")]
    Auth(u16),
    #[error("Bazarr answered with a redirect, which predatarr never follows")]
    Redirect,
    #[error("Bazarr answered HTTP {0}")]
    Status(u16),
    #[error("the response is larger than {0} bytes")]
    TooLarge(usize),
    #[error("the response is not what Bazarr sends: {0}")]
    Invalid(String),
    #[error("predatarr does not send this request to Bazarr: {0}")]
    Forbidden(&'static str),
}

impl BazarrError {
    /// Stable error code for the API and the GUI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable(_) | Self::Timeout => "bazarr_unreachable",
            Self::Auth(_) => "bazarr_auth_failed",
            Self::Redirect => "bazarr_redirected",
            Self::Status(_) => "bazarr_error",
            Self::TooLarge(_) => "bazarr_response_too_large",
            Self::Invalid(_) => "bazarr_invalid_response",
            Self::Forbidden(_) => "request_forbidden",
        }
    }

    /// Generic text safe to show to users.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Unreachable(_) => "Could not reach Bazarr.",
            Self::Timeout => "Bazarr did not answer in time.",
            Self::Auth(_) => "Bazarr rejected the API key.",
            Self::Redirect => "Bazarr answered with a redirect. Use the final URL.",
            Self::Status(_) => "Bazarr answered with an error.",
            Self::TooLarge(_) => "Bazarr sent a response that is too large.",
            Self::Invalid(_) => "Bazarr sent a response predatarr does not understand.",
            Self::Forbidden(_) => "predatarr does not send this request to Bazarr.",
        }
    }
}

/// The only requests predatarr makes of Bazarr: read the state of items, and
/// ask for one subtitle in one language. Nothing else, and nothing that deletes.
fn guard(method: &Method, path: &str) -> Result<(), BazarrError> {
    let ok = match *method {
        Method::GET => matches!(
            path,
            "/api/system/status"
                | "/api/system/jobs"
                | "/api/system/languages/profiles"
                | "/api/movies"
                | "/api/episodes"
        ),
        Method::PATCH => matches!(path, "/api/movies/subtitles" | "/api/episodes/subtitles"),
        _ => false,
    };
    if ok { Ok(()) } else { Err(BazarrError::Forbidden("endpoint")) }
}

/// A language Bazarr lists for an item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BzLang {
    #[serde(default)]
    pub code2: String,
    #[serde(default)]
    pub code3: String,
    #[serde(default)]
    pub forced: bool,
    #[serde(default)]
    pub hi: bool,
}

impl BzLang {
    fn valid(&self) -> bool {
        self.code2.len() <= 8 && self.code3.len() <= 8
    }
}

fn missing_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<BzLang>, D::Error> {
    let list = Option::<Vec<BzLang>>::deserialize(d)?.unwrap_or_default();
    if list.len() > MAX_MISSING || !list.iter().all(BzLang::valid) {
        return Err(serde::de::Error::custom("implausible language list"));
    }
    Ok(list)
}

/// A movie as Bazarr lists it.
#[derive(Debug, Clone, Deserialize)]
pub struct BzMovie {
    #[serde(rename = "radarrId")]
    pub radarr_id: i64,
    #[serde(default, deserialize_with = "missing_list")]
    pub missing_subtitles: Vec<BzLang>,
    #[serde(rename = "profileId", default)]
    pub profile_id: Option<i64>,
}

/// An episode as Bazarr lists it.
#[derive(Debug, Clone, Deserialize)]
pub struct BzEpisode {
    #[serde(rename = "sonarrEpisodeId")]
    pub episode_id: i64,
    #[serde(rename = "sonarrSeriesId", default)]
    pub series_id: i64,
    #[serde(default, deserialize_with = "missing_list")]
    pub missing_subtitles: Vec<BzLang>,
    #[serde(rename = "profileId", default)]
    pub profile_id: Option<i64>,
}

/// A language profile: the languages Bazarr keeps subtitles for.
#[derive(Debug, Clone, Deserialize)]
pub struct BzProfile {
    #[serde(rename = "profileId")]
    pub profile_id: i64,
    #[serde(default)]
    pub items: Vec<BzProfileItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BzProfileItem {
    #[serde(default)]
    pub language: String,
}

#[derive(Deserialize)]
struct Envelope<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Deserialize)]
struct StatusData {
    #[serde(default)]
    bazarr_version: String,
}

/// One subtitle to ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub code2: String,
    pub forced: bool,
    pub hi: bool,
}

#[derive(Clone)]
pub struct BazarrClient {
    http: reqwest::Client,
    base: Url,
    api_key: Arc<SecretString>,
}

impl std::fmt::Debug for BazarrClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BazarrClient").field("base", &self.base.as_str()).finish()
    }
}

fn map_reqwest(e: reqwest::Error) -> BazarrError {
    if e.is_timeout() {
        return BazarrError::Timeout;
    }
    let mut msg = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        source = s.source();
    }
    BazarrError::Unreachable(msg)
}

fn flag(b: bool) -> String {
    if b { "True" } else { "False" }.to_owned()
}

impl BazarrClient {
    pub fn new(http: &HttpClient, base: Url, api_key: SecretString) -> Self {
        Self { http: http.reqwest().clone(), base, api_key: Arc::new(api_key) }
    }

    fn url(&self, path: &str, query: &[(&str, String)]) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}{}", self.base.path().trim_end_matches('/'), path));
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        url
    }

    /// One request, never retried. `path` is relative to the base URL.
    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<(StatusCode, Vec<u8>), BazarrError> {
        guard(&method, path)?;
        let mut resp = self
            .http
            .request(method, self.url(path, query))
            .header("X-API-KEY", self.api_key.expose_secret())
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(map_reqwest)?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(BazarrError::Redirect);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(BazarrError::Auth(status.as_u16()));
        }
        if resp.content_length().is_some_and(|len| len > BODY_CAP as u64) {
            return Err(BazarrError::TooLarge(BODY_CAP));
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
            if body.len() + chunk.len() > BODY_CAP {
                return Err(BazarrError::TooLarge(BODY_CAP));
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, body))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T, BazarrError> {
        let (status, body) = self.send(Method::GET, path, query).await?;
        if !status.is_success() {
            return Err(BazarrError::Status(status.as_u16()));
        }
        serde_json::from_slice(&body).map_err(|e| BazarrError::Invalid(e.to_string()))
    }

    /// Bazarr's version; also proves the key works.
    pub async fn status(&self) -> Result<String, BazarrError> {
        #[derive(Deserialize)]
        struct Out {
            data: StatusData,
        }
        let out: Out = self.get("/api/system/status", &[]).await?;
        let v: String = out.data.bazarr_version.chars().filter(|c| c.is_ascii_graphic()).take(32).collect();
        if v.is_empty() { Err(BazarrError::Invalid("no version".into())) } else { Ok(v) }
    }

    /// The movies with these Radarr ids (up to `MAX_IDS`); unknown ids are left out.
    pub async fn movies(&self, ids: &[i64]) -> Result<Vec<BzMovie>, BazarrError> {
        if ids.is_empty() || ids.len() > MAX_IDS {
            return Err(BazarrError::Forbidden("id count"));
        }
        let query: Vec<(&str, String)> = ids.iter().map(|id| ("radarrid[]", id.to_string())).collect();
        Ok(self.get::<Envelope<BzMovie>>("/api/movies", &query).await?.data)
    }

    /// The episodes with these Sonarr ids (up to `MAX_IDS`); unknown ids are left out.
    pub async fn episodes(&self, ids: &[i64]) -> Result<Vec<BzEpisode>, BazarrError> {
        if ids.is_empty() || ids.len() > MAX_IDS {
            return Err(BazarrError::Forbidden("id count"));
        }
        let query: Vec<(&str, String)> = ids.iter().map(|id| ("episodeid[]", id.to_string())).collect();
        Ok(self.get::<Envelope<BzEpisode>>("/api/episodes", &query).await?.data)
    }

    pub async fn profiles(&self) -> Result<Vec<BzProfile>, BazarrError> {
        self.get("/api/system/languages/profiles", &[]).await
    }

    /// Whether Bazarr's job queue holds nothing pending or running; `None` when
    /// this Bazarr has no job queue (older than 1.5).
    pub async fn idle(&self) -> Result<Option<bool>, BazarrError> {
        #[derive(Deserialize)]
        struct Job {
            #[serde(default)]
            status: String,
        }
        match self.get::<Envelope<Job>>("/api/system/jobs", &[]).await {
            Ok(jobs) => Ok(Some(!jobs.data.iter().any(|j| matches!(j.status.as_str(), "pending" | "running")))),
            Err(BazarrError::Status(404 | 405)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Ask Bazarr to download one subtitle for a movie. Bazarr answers at once
    /// and searches in the background (since 1.5), or searches before answering.
    pub async fn download_movie(&self, radarr_id: i64, want: &Want) -> Result<(), BazarrError> {
        let query = [
            ("radarrid", radarr_id.to_string()),
            ("language", want.code2.clone()),
            ("forced", flag(want.forced)),
            ("hi", flag(want.hi)),
        ];
        self.patch("/api/movies/subtitles", &query).await
    }

    pub async fn download_episode(&self, series_id: i64, episode_id: i64, want: &Want) -> Result<(), BazarrError> {
        let query = [
            ("seriesid", series_id.to_string()),
            ("episodeid", episode_id.to_string()),
            ("language", want.code2.clone()),
            ("forced", flag(want.forced)),
            ("hi", flag(want.hi)),
        ];
        self.patch("/api/episodes/subtitles", &query).await
    }

    async fn patch(&self, path: &str, query: &[(&str, String)]) -> Result<(), BazarrError> {
        let (status, _) = self.send(Method::PATCH, path, query).await?;
        match status.as_u16() {
            200..=299 => Ok(()),
            other => Err(BazarrError::Status(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reads_and_per_language_downloads_are_allowed() {
        for (m, p) in [
            (Method::GET, "/api/system/status"),
            (Method::GET, "/api/movies"),
            (Method::GET, "/api/episodes"),
            (Method::GET, "/api/system/jobs"),
            (Method::GET, "/api/system/languages/profiles"),
            (Method::PATCH, "/api/movies/subtitles"),
            (Method::PATCH, "/api/episodes/subtitles"),
        ] {
            assert!(guard(&m, p).is_ok(), "{m} {p}");
        }
        for (m, p) in [
            (Method::DELETE, "/api/movies/subtitles"),
            (Method::DELETE, "/api/episodes/subtitles"),
            (Method::POST, "/api/movies/subtitles"),
            (Method::POST, "/api/system/settings"),
            (Method::GET, "/api/system/settings"),
            (Method::PATCH, "/api/movies"),
            (Method::PATCH, "/api/series"),
            (Method::PATCH, "/api/system/jobs"),
            (Method::PUT, "/api/movies"),
            (Method::GET, "/api/movies/../system/settings"),
        ] {
            assert!(matches!(guard(&m, p), Err(BazarrError::Forbidden(_))), "{m} {p}");
        }
    }

    #[test]
    fn parses_what_bazarr_sends() {
        let movies: Envelope<BzMovie> = serde_json::from_value(serde_json::json!({
            "data": [{
                "radarrId": 7, "profileId": 1, "title": "Test Movie", "subtitles": [],
                "missing_subtitles": [{"name": "German", "code2": "de", "code3": "deu", "forced": false, "hi": false}]
            }, {"radarrId": 8, "profileId": null, "missing_subtitles": null}],
            "total": 2
        }))
        .unwrap();
        assert_eq!(
            movies.data[0].missing_subtitles,
            [BzLang { code2: "de".into(), code3: "deu".into(), forced: false, hi: false }]
        );
        assert_eq!((movies.data[1].profile_id, movies.data[1].missing_subtitles.len()), (None, 0));
        let ep: Envelope<BzEpisode> = serde_json::from_value(serde_json::json!({
            "data": [{"sonarrEpisodeId": 3, "sonarrSeriesId": 2, "profileId": 1, "missing_subtitles": []}]
        }))
        .unwrap();
        assert_eq!((ep.data[0].episode_id, ep.data[0].series_id), (3, 2));
        let long = serde_json::json!({ "radarrId": 1, "missing_subtitles": [{"code2": "waytoolongcode"}] });
        assert!(serde_json::from_value::<BzMovie>(long).is_err(), "implausible values are refused");
    }

    #[test]
    fn errors_have_codes_and_generic_texts() {
        let e = BazarrError::Unreachable("tcp connect error: secret-host.lan".into());
        assert_eq!((e.code(), e.message()), ("bazarr_unreachable", "Could not reach Bazarr."));
        assert!(!e.message().contains("secret-host"));
    }
}
