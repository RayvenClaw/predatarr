//! `POST /stream/nzb`: play an NZB that did not come from a search (docs/specs/streaming.md §28): a
//! file someone uploaded, text they pasted, or an address that serves one. It starts the same session
//! as the search does, so everything after the start (state, media, save, files) is the same routes.
//! Neither the NZB's text, its address nor its names reach a log or the AI API.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use utoipa::ToSchema;

use super::nzb_library::{keeper, name_from_title};
use super::stream::{begin, info_of};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::upstream::{self, Caller, Identity, OWN_NZB_BYTES, OWN_NZB_RULES};
use crate::stream::session::{StreamFailure, StreamInfo};
use crate::stream::source::{Fetched, NzbSource};
use crate::usenet::nzb;

/// The longest address taken.
const MAX_URL: usize = 2048;
/// How long fetching an address may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);
/// A request carrying the text: the NZB inside JSON, with its quotes and line ends escaped.
pub const BODY_MAX_BYTES: usize = OWN_NZB_BYTES + OWN_NZB_BYTES / 2;
/// The path whose body limit is [`BODY_MAX_BYTES`].
pub const PATH: &str = "/api/v1/stream/nzb";

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StartNzbIn {
    /// The NZB itself: an uploaded file's text, or pasted text. Up to 16 MiB. Give this or `url`.
    pub text: Option<String>,
    /// An https address that serves an NZB. It must lead to a public address, and a redirect may only
    /// stay on its host, as for an indexer's release link.
    pub url: Option<String>,
    /// A saved proxy to fetch `url` through (Settings, Proxies).
    pub proxy: Option<i64>,
    /// A name for the stream and for the library entry, 1 to 255 characters. Default: the first
    /// file's name in the NZB.
    pub name: Option<String>,
}

/// The address, when it may be fetched at all: https, a host, no credentials, no public-only
/// literal violations (those are checked again by the fetch at every hop).
fn checked_url(raw: &str) -> Result<reqwest::Url, ApiError> {
    let bad = || ApiError::invalid("That is not an https address that predatarr may fetch.");
    if raw.is_empty() || raw.len() > MAX_URL || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(bad());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| bad())?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.host().is_none() {
        return Err(bad());
    }
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => crate::arr::client::local_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => crate::arr::client::local_ip(ip.into()),
        _ => false,
    };
    if local {
        return Err(bad());
    }
    Ok(url)
}

fn typed_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("A name has 1 to 255 characters and no control characters."));
    }
    Ok(name.to_owned())
}

/// The NZB's own words made into a session start. Parsing runs off the async threads.
async fn prepare(st: AppState, bytes: Vec<u8>, name: Option<String>) -> Result<Fetched, StreamFailure> {
    let bad = |detail: String| StreamFailure::new("bad_nzb", "This is not a usable NZB file.").with_detail(detail);
    let parsed = tokio::task::spawn_blocking(move || nzb::parse(&bytes).map(|p| (p, bytes)))
        .await
        .map_err(|_| bad("the parser stopped".into()))?;
    let (parsed, bytes) = parsed.map_err(|e| bad(e.to_string()))?;
    let title = name.or_else(|| {
        let first = parsed.files.iter().find_map(|f| f.name_from_subject())?;
        Some(name_from_title(Some(first)))
    });
    let source = NzbSource::new(bytes, &parsed, title, None, None);
    let keep = Some(keeper(&st, source.digest));
    Ok(Fetched { nzb: parsed, source: Some(Arc::new(source)), recall: None, keep, unlocked: None })
}

/// Fetches `url` under the indexers' release-file rules, public addresses only.
async fn download(st: &AppState, url: &reqwest::Url, proxy: Option<String>) -> Result<Vec<u8>, StreamFailure> {
    let unreachable = |detail: String| {
        StreamFailure::new("nzb_unreachable", "The address did not deliver an NZB file.").with_detail(detail)
    };
    let http = st.indexers.typed_address_client(proxy.as_deref()).ok_or_else(|| unreachable("no client".into()))?;
    let client = Caller { http, identity: Identity::default() };
    // Through a proxy the proxy resolves the name, so `download` itself refuses a name that can only be
    // local; direct, the client's resolver drops local answers.
    let got = upstream::download(&client, url.as_str(), url, false, true, FETCH_TIMEOUT, &OWN_NZB_RULES)
        .await
        .map_err(|e| unreachable(e.code().to_owned()))?;
    Ok(got.body)
}

/// Starts playing an NZB given as text or as an address.
#[utoipa::path(
    post, path = "/api/v1/stream/nzb", tag = "streaming",
    request_body = StartNzbIn,
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "Neither or both of text and address, an address that may not be fetched, or no Usenet provider"),
        (status = 413, body = ErrorBody, description = "The text is larger than 16 MiB"),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn start_own_nzb(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(body): ApiJson<StartNzbIn>,
) -> Result<Json<StreamInfo>, ApiError> {
    let name = body.name.as_deref().map(typed_name).transpose()?;
    let session = match (body.text, body.url) {
        (Some(text), None) => {
            if text.trim().is_empty() {
                return Err(ApiError::invalid("The NZB is empty."));
            }
            if text.len() > OWN_NZB_BYTES {
                return Err(ApiError::PAYLOAD_TOO_LARGE);
            }
            let bytes = text.into_bytes();
            // One stream per NZB and user: the same file again joins the running one.
            let key = format!("own:{}", crate::hex::encode(crate::secrets::sha256(&bytes)));
            begin(&st, &p, 0, &key, prepare(st.clone(), bytes, name)).await?
        }
        (None, Some(raw)) => {
            let url = checked_url(&raw)?;
            let proxy = match body.proxy {
                Some(id) => {
                    let id = super::valid_id(id).map_err(|_| ApiError::invalid("That proxy does not exist."))?;
                    Some(super::proxies::saved_endpoint(&st, id).await?.url().to_owned())
                }
                None => None,
            };
            let key = format!("url:{}", crate::hex::encode(crate::secrets::sha256(url.as_str().as_bytes())));
            let fetching = st.clone();
            let task = async move {
                let bytes = download(&fetching, &url, proxy).await?;
                prepare(fetching, bytes, name).await
            };
            begin(&st, &p, 0, &key, task).await?
        }
        _ => return Err(ApiError::invalid("Give the NZB as text or as an address, not both.")),
    };
    Ok(Json(info_of(&st, &session).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_public_https_address_passes() {
        for ok in ["https://example.org/a.nzb", "https://203.0.113.9/x?id=1", "https://[2606:4700::1111]/n"] {
            assert!(checked_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "http://example.org/a.nzb",
            "ftp://example.org/a",
            "https://user:pw@example.org/a",
            "https://127.0.0.1/a",
            "https://192.168.1.5:8989/a",
            "https://10.0.0.1/a",
            "https://169.254.169.254/latest",
            "https://[::1]/a",
            "https://[fd00::1]/a",
            "https://example.org/a b",
            "not a url",
        ] {
            assert!(checked_url(bad).is_err(), "{bad}");
        }
        assert!(checked_url(&format!("https://example.org/{}", "a".repeat(MAX_URL))).is_err());
    }

    #[test]
    fn a_typed_name_is_trimmed_and_checked() {
        assert_eq!(typed_name("  Film ").unwrap(), "Film");
        assert!(typed_name(" ").is_err());
        assert!(typed_name("a\nb").is_err());
        assert!(typed_name(&"x".repeat(256)).is_err());
    }
}
