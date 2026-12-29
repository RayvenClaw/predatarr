//! Putting an NZB into the library (docs/specs/nzb-library.md): one the manual search found, or one the
//! user brings as a file, pasted text or an address. Neither an NZB's text, its address nor its names
//! reach a log or the AI API.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use super::nzb_library::{NzbEntry, entry_of, name_from_title};
use super::valid_id;
use crate::db::auth::audit;
use crate::db::indexers::{self as indexer_db, IndexerRow};
use crate::db::nzb_library::{self as db, Inserted, NewEntry};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::upstream::{self, Caller, Identity, OWN_NZB_BYTES, OWN_NZB_RULES};
use crate::stream::session::StreamFailure;
use crate::stream::source::{self, NzbSource};
use crate::usenet::nzb::{self, Nzb};

const MAX_TOKEN: usize = 4096;
/// The longest address taken.
const MAX_URL: usize = 2048;
/// How long fetching an address may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);
/// A request carrying the text: the NZB inside JSON, with its quotes and line ends escaped.
pub const BODY_MAX_BYTES: usize = OWN_NZB_BYTES + OWN_NZB_BYTES / 2;
/// The path whose body limit is [`BODY_MAX_BYTES`].
pub const PATH: &str = "/api/v1/nzb-library/own";

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AddFoundIn {
    /// The indexer the release came from (`/search`).
    pub indexer: i64,
    /// The release's token from the search result (the same one the download link carries).
    pub token: String,
    /// Other indexers' copies of the same release (`SearchRelease::copies`), tried in order when the
    /// first one's file cannot be fetched. At most 4.
    #[serde(default)]
    pub alternates: Vec<FoundCopy>,
}

/// Another indexer's copy of the release.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundCopy {
    pub indexer: i64,
    pub token: String,
}

/// Copies a save may fall back on.
const MAX_ALTERNATES: usize = 4;

/// A release file to fetch: the indexer, its link and its title.
pub(super) type Source = (IndexerRow, String, Option<String>);

/// The Usenet indexer and link behind a search token, `None` when either is gone or not Usenet.
pub(super) async fn usenet_source(st: &AppState, indexer: i64, token: &str) -> Result<Option<Source>, ApiError> {
    if token.is_empty() || token.len() > MAX_TOKEN {
        return Err(ApiError::INVALID_REQUEST);
    }
    let Some(link) = st.indexers.open_manual_link(indexer, token) else { return Ok(None) };
    let Some(ix) = indexer_db::get(&st.db, indexer).await? else { return Ok(None) };
    Ok((ix.protocol == "usenet").then_some((ix, link.url, link.title)))
}

/// An NZB that arrived and parsed.
pub(super) struct Got {
    pub nzb: Nzb,
    pub source: Arc<NzbSource>,
}

/// The first of `sources` whose file arrives and reads as an NZB; the last failure otherwise.
async fn fetch_first(st: &AppState, sources: Vec<Source>) -> Result<Got, StreamFailure> {
    let mut last = StreamFailure::new("nzb_unreachable", "The indexer did not deliver the release file.");
    for (ix, url, title) in sources {
        match fetch_nzb(st, ix, url, title).await {
            Ok(got) => return Ok(got),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Fetches the NZB, counting against the indexer's grab budget like a manual
/// download and logged the same way.
pub(super) async fn fetch_nzb(
    st: &AppState,
    ix: IndexerRow,
    url: String,
    title: Option<String>,
) -> Result<Got, StreamFailure> {
    // Some indexers put the key at the end of the release title: `Release.Name{{key}}`. It is used for
    // the archive and kept out of the request log.
    let title_password = title.as_deref().and_then(nzb::password_in_title);
    // A kept copy first (indexer-proxy.md §8.8); else the indexer, logged as a manual grab. The key
    // goes along to be kept sealed beside the NZB.
    let fetched = match super::proxies::usenet_route(st, ix.clone()).await {
        Ok(routed) => super::kept_nzb::manual_grab(st, &routed, &url, title.as_deref()).await,
        Err(_) => Err("internal"),
    };
    let title = title.map(|t| nzb::title_without_password(&t).to_owned());
    let file = fetched.map_err(|code| match code {
        "grab_limit_reached" => {
            StreamFailure::new("grab_limit", "The indexer's download limit for today is spent.").with_detail(code)
        }
        _ => StreamFailure::new("nzb_unreachable", "The indexer did not deliver the release file.")
            .with_detail(format!("grab failed: {code}")),
    })?;
    let mut parsed = nzb::parse(&file.body).map_err(|e| {
        tracing::info!(error = %e, "an indexer's release file is not a usable NZB");
        StreamFailure::new("bad_nzb", "The indexer's release file is not a usable NZB.").with_detail(e.to_string())
    })?;
    if let Some(p) = title_password.clone() {
        parsed.offer_password(p);
    }
    let source = NzbSource::new(file.body, &parsed, title, title_password, Some(ix.name));
    Ok(Got { nzb: parsed, source: Arc::new(source) })
}

/// Puts a fetched NZB into the library: its entry, and whether that is new.
pub(super) async fn save_source(st: &AppState, src: &Arc<NzbSource>) -> Result<(i64, bool), ApiError> {
    if let Some(saved) = db::id_of(&st.db, &src.digest).await? {
        return Ok((saved, false));
    }
    let (key, sealing) = (Arc::clone(&st.key), Arc::clone(src));
    let body_enc = tokio::task::spawn_blocking(move || source::seal_body(&key, &sealing.digest, &sealing.bytes))
        .await?
        .ok_or(ApiError::INTERNAL)?;
    let password_enc = src.title_password.as_ref().map(|pw| source::seal_password(&st.key, &src.digest, pw));
    let name = name_from_title(src.title.as_deref());
    let new = NewEntry {
        name: &name,
        indexer: src.indexer.as_deref(),
        digest: &src.digest,
        files: i64::try_from(src.files).unwrap_or(i64::MAX),
        posted_bytes: i64::try_from(src.posted_bytes).unwrap_or(i64::MAX),
        nzb_bytes: i64::try_from(src.bytes.len()).unwrap_or(i64::MAX),
        password_enc: password_enc.as_deref(),
        body_enc: &body_enc,
    };
    let now = crate::now();
    match db::insert(&st.db, &new, now).await? {
        Inserted::New(entry) => {
            if let Some(at) = nzb::oldest_post_date(&src.bytes, now) {
                db::set_posted_at(&st.db, entry, at).await?;
            }
            Ok((entry, true))
        }
        Inserted::Existing(entry) => Ok((entry, false)),
        Inserted::Full => Err(ApiError::new(
            StatusCode::CONFLICT,
            "library_full",
            "The NZB library is full. Delete some entries first.",
        )),
    }
}

/// Saves an NZB a user asked to save and answers with its entry: 201 for a new one, else 200.
pub(super) async fn save_answer(
    st: &AppState,
    p: &Principal,
    src: &Arc<NzbSource>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let (entry, new) = save_source(st, src).await?;
    if new {
        audit(&st.db, crate::now(), &p.actor(), "nzb_library.save", Some(&entry.to_string()), json!({})).await?;
    }
    let status = if new { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(entry_of(st, entry).await?)))
}

/// A release file that did not arrive or is no NZB, as an answer.
fn refused(f: StreamFailure) -> ApiError {
    match f.code {
        "grab_limit" => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "grab_limit",
            "The indexer's download limit for today is spent.",
        ),
        "bad_nzb" => ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "bad_nzb", "This is not a usable NZB file."),
        _ => ApiError::new(StatusCode::BAD_GATEWAY, "nzb_unreachable", "The NZB file could not be fetched."),
    }
}

/// Saves the NZB of a release from the manual search. Saving the same NZB again answers with its entry.
#[utoipa::path(
    post, path = "/api/v1/nzb-library", tag = "nzb-library", request_body = AddFoundIn,
    responses(
        (status = 201, body = NzbEntry),
        (status = 200, body = NzbEntry, description = "This NZB was already saved"),
        (status = 400, body = ErrorBody, description = "Not a Usenet release"),
        (status = 404, body = ErrorBody, description = "The release link expired"),
        (status = 409, body = ErrorBody, description = "The library is full"),
        (status = 422, body = ErrorBody, description = "The indexer's file is not a usable NZB"),
        (status = 429, body = ErrorBody, description = "The indexer's download limit for today is spent"),
        (status = 502, body = ErrorBody, description = "The indexer did not deliver the file"),
    ),
)]
pub async fn add_found_nzb(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(body): ApiJson<AddFoundIn>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let indexer_id = valid_id(body.indexer)?;
    if body.token.is_empty() || body.token.len() > MAX_TOKEN || body.alternates.len() > MAX_ALTERNATES {
        return Err(ApiError::INVALID_REQUEST);
    }
    let link = st.indexers.open_manual_link(indexer_id, &body.token).ok_or(ApiError::NOT_FOUND)?;
    let ix = indexer_db::get(&st.db, indexer_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if ix.protocol != "usenet" {
        return Err(ApiError::invalid("Only Usenet releases can be saved."));
    }
    let mut sources = vec![(ix, link.url, link.title)];
    // Copies whose link expired or that are not Usenet are left out, not refused: the first decides.
    for alt in &body.alternates {
        if let Some(source) = usenet_source(&st, valid_id(alt.indexer)?, &alt.token).await? {
            sources.push(source);
        }
    }
    let got = fetch_first(&st, sources).await.map_err(refused)?;
    save_answer(&st, &p, &got.source).await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AddOwnIn {
    /// The NZB itself: an uploaded file's text, or pasted text. Up to 16 MiB. Give this or `url`.
    pub text: Option<String>,
    /// An https address that serves an NZB. It must lead to a public address, and a redirect may only
    /// stay on its host, as for an indexer's release link.
    pub url: Option<String>,
    /// A saved proxy to fetch `url` through (Settings, Proxies).
    pub proxy: Option<i64>,
    /// A name for the entry, 1 to 255 characters. Default: the first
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

/// The NZB the user brought, read. Parsing runs off the async threads.
async fn read_own(bytes: Vec<u8>, name: Option<String>) -> Result<NzbSource, StreamFailure> {
    let bad = |detail: String| StreamFailure::new("bad_nzb", "This is not a usable NZB file.").with_detail(detail);
    let parsed = tokio::task::spawn_blocking(move || nzb::parse(&bytes).map(|p| (p, bytes)))
        .await
        .map_err(|_| bad("the parser stopped".into()))?;
    let (parsed, bytes) = parsed.map_err(|e| bad(e.to_string()))?;
    let title = name.or_else(|| {
        let first = parsed.files.iter().find_map(|f| f.name_from_subject())?;
        Some(name_from_title(Some(first)))
    });
    Ok(NzbSource::new(bytes, &parsed, title, None, None))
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

/// Saves an NZB given as text or as an address. Saving the same NZB again answers with its entry.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/own", tag = "nzb-library", request_body = AddOwnIn,
    responses(
        (status = 201, body = NzbEntry),
        (status = 200, body = NzbEntry, description = "This NZB was already saved"),
        (status = 400, body = ErrorBody, description = "Neither or both of text and address, or an address that may not be fetched"),
        (status = 409, body = ErrorBody, description = "The library is full"),
        (status = 413, body = ErrorBody, description = "The text is larger than 16 MiB"),
        (status = 422, body = ErrorBody, description = "Not a usable NZB"),
        (status = 502, body = ErrorBody, description = "The address did not deliver a file"),
    ),
)]
pub async fn add_own_nzb(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(body): ApiJson<AddOwnIn>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let name = body.name.as_deref().map(typed_name).transpose()?;
    let bytes = match (body.text, body.url) {
        (Some(text), None) => {
            if text.trim().is_empty() {
                return Err(ApiError::invalid("The NZB is empty."));
            }
            if text.len() > OWN_NZB_BYTES {
                return Err(ApiError::PAYLOAD_TOO_LARGE);
            }
            text.into_bytes()
        }
        (None, Some(raw)) => {
            let url = checked_url(&raw)?;
            let proxy = match body.proxy {
                Some(id) => {
                    let id = valid_id(id).map_err(|_| ApiError::invalid("That proxy does not exist."))?;
                    Some(super::proxies::saved_endpoint(&st, id).await?.url().to_owned())
                }
                None => None,
            };
            download(&st, &url, proxy).await.map_err(refused)?
        }
        _ => return Err(ApiError::invalid("Give the NZB as text or as an address, not both.")),
    };
    let src = read_own(bytes, name).await.map_err(refused)?;
    save_answer(&st, &p, &Arc::new(src)).await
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
