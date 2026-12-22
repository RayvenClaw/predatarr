//! `/stream`: in-browser playback of a release found with the manual search
//! (docs/specs/streaming.md §9.3). Every principal is an admin in v1, so a valid session or API key is
//! the whole authorisation; a stream belongs to whoever started it and nobody else can see it. The
//! media routes are GET-only and cookie-authenticated, so `<video>` and hls.js need no headers.

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use futures_util::stream;
use tokio::sync::watch;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_RANGE,
    RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::search::file_name;
use super::valid_id;
use crate::db::indexers::{self as indexer_db, IndexerRow};
use crate::db::usenet::{self as db, password_aad};
use crate::http::auth::{Principal, still_valid, stream_outlived};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::remux::vtt;
use crate::secrets::SecretString;
use crate::stream::hub::HubError;
use crate::stream::session::{
    CreateError, Download, DownloadError, SegmentError, Session, StreamFailure, StreamInfo, StreamProvider, UnlockError,
};
use crate::stream::source::{Fetched, NzbSource};
use crate::usenet::dialer::ProviderConfig;
use crate::usenet::nzb;

const MAX_TOKEN: usize = 4096;
/// Audio tracks a file can offer; anything above is not a track.
const MAX_AUDIO_INDEX: usize = 255;

const PLAYLIST: &str = "application/vnd.apple.mpegurl";
/// Read per step of a download: at most this much of a film sits here per client.
const DOWNLOAD_CHUNK: u64 = 4 << 20;
/// The longest extension taken from a file's name.
const MAX_EXTENSION: usize = 8;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StartIn {
    /// The indexer the release came from (`/search`).
    pub indexer: i64,
    /// The release's token from the search result (the same one the download link carries).
    pub token: String,
    /// Other indexers' copies of the same release (`SearchRelease::copies`), tried in order when the
    /// first one's file cannot be fetched. At most 4.
    #[serde(default)]
    pub alternates: Vec<StartCopy>,
}

/// Another indexer's copy of the release to start.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StartCopy {
    pub indexer: i64,
    pub token: String,
}

/// Copies a start may fall back on.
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

/// The first of `sources` whose file arrives and reads as an NZB; the last failure otherwise.
async fn fetch_first(st: AppState, sources: Vec<Source>) -> Result<Fetched, StreamFailure> {
    let mut last = StreamFailure::new("nzb_unreachable", "The indexer did not deliver the release file.");
    for (ix, url, title) in sources {
        match fetch_nzb(st.clone(), ix, url, title).await {
            Ok(f) => return Ok(f),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[derive(Deserialize, IntoParams)]
pub struct AudioQuery {
    /// Index into the session's audio list; absent = video only.
    pub audio: Option<usize>,
}

/// The providers as configured, with their passwords opened.
pub(super) async fn load_providers(st: &AppState) -> Result<Vec<ProviderConfig>, ApiError> {
    let proxy = super::proxies::usenet_endpoint(st).await?;
    let mut out = Vec::new();
    for r in db::list(&st.db).await?.into_iter().filter(|r| r.enabled) {
        let plain = st.key.decrypt(&r.password_enc, &password_aad(r.id)).map_err(|_| {
            tracing::error!(provider = r.id, "a provider password cannot be decrypted");
            ApiError::INTERNAL
        })?;
        let password = SecretString::from(String::from_utf8(plain.to_vec()).map_err(|_| ApiError::INTERNAL)?);
        let quota = r.quota_config();
        out.push(ProviderConfig {
            name: r.name,
            host: r.host,
            port: u16::try_from(r.port).map_err(|_| ApiError::INTERNAL)?,
            username: r.username,
            password,
            ca_pem: r.ca_pem,
            max_connections: usize::try_from(r.max_connections).unwrap_or(1),
            pipeline_depth: usize::try_from(r.pipeline_depth).unwrap_or(1),
            backup: r.priority != 0,
            proxy: proxy.clone(),
            quota,
        });
    }
    Ok(out)
}

/// Fetches the NZB inside the session, counting against the indexer's grab budget like a manual
/// download and logged the same way.
pub(super) async fn fetch_nzb(
    st: AppState,
    ix: IndexerRow,
    url: String,
    title: Option<String>,
) -> Result<Fetched, StreamFailure> {
    // Some indexers put the key at the end of the release title: `Release.Name{{key}}`. It is used for
    // the archive and kept out of the request log.
    let title_password = title.as_deref().and_then(nzb::password_in_title);
    // A kept copy first (indexer-proxy.md §8.8); else the indexer, logged as a manual grab. The key
    // goes along to be kept sealed beside the NZB.
    let fetched = match super::proxies::usenet_route(&st, ix.clone()).await {
        Ok(routed) => super::kept_nzb::manual_grab(&st, &routed, &url, title.as_deref()).await,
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
    let keep = Some(super::nzb_library::keeper(&st, source.digest));
    Ok(Fetched { nzb: parsed, source: Some(Arc::new(source)), recall: None, keep, unlocked: None })
}

/// Starts the session `key`, or joins the one running: the checks every start shares, then `nzb`
/// runs inside the session.
pub(super) async fn begin<F>(
    st: &AppState,
    p: &Principal,
    indexer_id: i64,
    key: &str,
    nzb: F,
) -> Result<Arc<Session>, ApiError>
where
    F: Future<Output = Result<Fetched, StreamFailure>> + Send + 'static,
{
    let providers = load_providers(st).await?;
    let sessions = st.streams.sessions(&providers).await.map_err(|e| match e {
        HubError::NoProviders => ApiError::invalid("Set up a Usenet provider in the settings first."),
        HubError::Unusable => ApiError::invalid("None of the Usenet providers can be used. Check their settings."),
    })?;
    start(st, p, &sessions, indexer_id, key, nzb).await
}

/// [`begin`] for a release whose copy is on this server: it needs no provider, so nothing about
/// them can keep it from playing.
pub(super) async fn begin_saved<F>(st: &AppState, p: &Principal, key: &str, nzb: F) -> Result<Arc<Session>, ApiError>
where
    F: Future<Output = Result<Fetched, StreamFailure>> + Send + 'static,
{
    let sessions = match load_providers(st).await {
        Ok(providers) => st.streams.saved_sessions(&providers).await,
        // Settings that cannot be read (a proxy, a password) end no stream that is running.
        Err(_) => match st.streams.current().await {
            Some(running) => Ok(running),
            None => st.streams.saved_sessions(&[]).await,
        },
    };
    start(st, p, &sessions.map_err(|_| ApiError::INTERNAL)?, 0, key, nzb).await
}

async fn start<F>(
    st: &AppState,
    p: &Principal,
    sessions: &Arc<crate::stream::session::Sessions<crate::usenet::dialer::TlsDialer>>,
    indexer_id: i64,
    key: &str,
    nzb: F,
) -> Result<Arc<Session>, ApiError>
where
    F: Future<Output = Result<Fetched, StreamFailure>> + Send + 'static,
{
    // The settings are read per stream: changing them needs no restart.
    sessions.set_convert_video(crate::db::usenet::convert_video(&st.db).await?);
    apply_limits(st, sessions).await?;
    sessions.create(&p.actor(), indexer_id, key, nzb).map_err(limit_error)
}

/// Puts the saved stream limits and bandwidth caps into the registry and the serving cap.
pub(super) async fn apply_limits(
    st: &AppState,
    sessions: &crate::stream::session::Sessions<crate::usenet::dialer::TlsDialer>,
) -> Result<(), ApiError> {
    use std::time::Duration;
    let l = crate::db::usenet::stream_limits(&st.db).await?;
    let secs = |v: i64| Duration::from_secs(u64::try_from(v).unwrap_or(0));
    let now = sessions.limits();
    sessions.set_limits(crate::stream::session::Limits {
        per_user: usize::try_from(l.per_user).unwrap_or(1),
        total: usize::try_from(l.total).unwrap_or(3),
        idle: secs(l.idle_s),
        detach_grace: secs(l.detach_s),
        segment_cache: now.segment_cache,
    });
    // Megabits per second to bytes per second.
    let bytes = |mbps: i64| u64::try_from(mbps).unwrap_or(0).saturating_mul(125_000);
    sessions.set_download_limit(bytes(l.download_mbps));
    st.streams.serve().set_rate(bytes(l.serve_mbps));
    Ok(())
}

/// A stream that would go over a limit.
pub(super) fn limit_error(e: CreateError) -> ApiError {
    match e {
        CreateError::UserLimit => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "stream_limit",
            "You already have a stream running. Stop it first.",
        ),
        CreateError::TotalLimit => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "stream_server_limit",
            "The server is already streaming as many releases as its limit allows (Settings, Usenet).",
        ),
    }
}

/// The keys a video's place is kept under (streaming.md §43): per film or episode when its name says
/// which (`suggest::item_key`), and the release's own (the only key before). Both are keyed digests.
pub(super) fn resume_keys(st: &AppState, name: &str) -> (String, String) {
    let release = st.key.tag("stream-resume", name.as_bytes());
    let item = crate::suggest::item_key(name).map(|k| st.key.tag("stream-item", k.as_bytes()));
    (item.unwrap_or_else(|| release.clone()), release)
}

/// Pairs already looked at by [`adopt_once`], at most this many before the memory starts over.
const ADOPTED_MAX: usize = 10_000;

/// A place saved under the release's key before places were kept per film or episode moves to the
/// film's or episode's key, unless one is saved there already. Once per user, key and process: a
/// polling page writes nothing after the first answer. A failure only leaves the old place behind.
pub(super) async fn adopt_once(st: &AppState, actor: &str, from: &str, to: &str) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static DONE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if from == to {
        return;
    }
    {
        let mut done = DONE.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if done.len() >= ADOPTED_MAX {
            done.clear();
        }
        // Digests and the actor only: nothing here names a release.
        if !done.insert(format!("{actor}:{from}:{to}")) {
            return;
        }
    }
    if let Err(e) = crate::db::positions::adopt(&st.db, actor, from, to).await {
        tracing::warn!(error = %e, "a saved place could not move to its film's key");
    }
}

/// A session's state and whether its NZB is in the library. The entry can go at any time, so it is
/// read on each answer rather than kept in the session.
pub(super) async fn info_of(st: &AppState, s: &Session) -> Result<StreamInfo, ApiError> {
    let mut info = s.info();
    // Which providers there are is the admins' business (SPEC §8.1.2).
    let for_viewer = match s.owner().split_once(':') {
        Some(("user" | "proxy", name)) => crate::db::auth::is_viewer(&st.db, name).await?,
        _ => false,
    };
    if !for_viewer && let Some(sessions) = st.streams.current().await {
        let fetch = sessions.fetch_snapshot();
        info.progress.articles_in_flight = fetch.in_flight;
        info.progress.providers = fetch
            .providers
            .into_iter()
            .map(|p| StreamProvider {
                name: p.name,
                in_use: p.pool.in_use,
                max_connections: p.pool.max_connections,
                breaker: p.pool.breaker,
                retry_in_ms: p.pool.breaker_retry_in_ms,
                hold_ms: p.pool.dial_hold_retry_in_ms,
                dials_failed: p.pool.dials_failed,
            })
            .collect();
    }
    if let Some(ready) = &mut info.ready {
        let (item, release) = resume_keys(st, &ready.release_name);
        adopt_once(st, s.owner(), &release, &item).await;
        // Where the viewer stopped is where most go on: it is fetched while the page asks them.
        if s.start_unknown() {
            let place = crate::db::positions::get(&st.db, s.owner(), &item).await?;
            s.expect_at(place.and_then(|p| u64::try_from(p.seconds).ok()).unwrap_or(0).saturating_mul(1000));
        }
        ready.resume_key = item;
        ready.copy_key = release;
    }
    if let Some(source) = s.source()
        && let Some((id, poster)) = crate::db::nzb_library::saved_as(&st.db, &source.digest).await?
    {
        info.library_id = Some(id);
        info.library_poster = poster;
    }
    Ok(info)
}

/// Starts preparing a release for playback, or returns the stream already running for it.
#[utoipa::path(
    post, path = "/api/v1/stream", tag = "streaming",
    request_body = StartIn,
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "Not a Usenet release, or no usable Usenet provider is set up"),
        (status = 404, body = ErrorBody, description = "The release link expired"),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn start_stream(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(body): ApiJson<StartIn>,
) -> Result<Json<StreamInfo>, ApiError> {
    let indexer_id = valid_id(body.indexer)?;
    if body.token.is_empty() || body.token.len() > MAX_TOKEN || body.alternates.len() > MAX_ALTERNATES {
        return Err(ApiError::INVALID_REQUEST);
    }
    let link = st.indexers.open_manual_link(indexer_id, &body.token).ok_or(ApiError::NOT_FOUND)?;
    let (url, title) = (link.url, link.title);
    let ix = indexer_db::get(&st.db, indexer_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if ix.protocol != "usenet" {
        return Err(ApiError::invalid("Only Usenet releases can be streamed."));
    }
    // One stream per release and user: the same release again joins the running one.
    let key = session_key(indexer_id, &url);
    let mut sources = vec![(ix, url, title)];
    // Copies whose link expired or that are not Usenet are left out, not refused: the first decides.
    for alt in &body.alternates {
        if let Some(source) = usenet_source(&st, valid_id(alt.indexer)?, &alt.token).await? {
            sources.push(source);
        }
    }
    let session = begin(&st, &p, indexer_id, &key, fetch_first(st.clone(), sources)).await?;
    Ok(Json(info_of(&st, &session).await?))
}

/// The registry key of a stream of the release behind `url` on indexer `indexer_id`.
pub(super) fn session_key(indexer_id: i64, url: &str) -> String {
    let digest = crate::secrets::sha256(url.as_bytes());
    format!("{indexer_id}:{}", crate::hex::encode(digest))
}

/// The session `id` of this principal, or 404.
pub(super) async fn session_of(st: &AppState, p: &Principal, id: &str) -> Result<Arc<Session>, ApiError> {
    if id.is_empty() || id.len() > 128 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(ApiError::NOT_FOUND);
    }
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    sessions.get(id, &p.actor()).ok_or(ApiError::NOT_FOUND)
}

fn audio_of(q: &AudioQuery) -> Result<Option<usize>, ApiError> {
    match q.audio {
        Some(a) if a > MAX_AUDIO_INDEX => Err(ApiError::INVALID_REQUEST),
        other => Ok(other),
    }
}

/// A segment that could not be built (a provider failed, an article was missing): not a missing
/// resource, so the player does not take it for the end of the stream.
fn build_failed() -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "segment_failed", "The segment could not be built. Try again.")
}

pub(super) fn not_ready() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "not_ready", "The stream is not ready yet.")
}

fn media(body: impl Into<Body>, content_type: &'static str, cache: &'static str) -> Response {
    let mut resp = Response::new(body.into());
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    h.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp
}

/// What a `Range` header asks of a body of `len` bytes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Slice {
    /// No usable range: send everything.
    Whole,
    /// Bytes `start..=end`.
    Part(u64, u64),
    /// A single range that lies outside the body.
    Unsatisfiable,
}

/// Parses `bytes=a-b`, `bytes=a-` or `bytes=-n`. Anything else, including several ranges, is
/// [`Slice::Whole`]: a server may ignore a Range it does not understand.
pub(crate) fn parse_range(header: Option<&str>, len: u64) -> Slice {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Slice::Whole };
    if spec.contains(',') {
        return Slice::Whole;
    }
    let Some((a, b)) = spec.split_once('-') else { return Slice::Whole };
    let (a, b) = (a.trim(), b.trim());
    let last = len.saturating_sub(1);
    let first = a.parse::<u64>().ok();
    let second = b.parse::<u64>().ok();
    let (start, end) = match (a.is_empty(), b.is_empty(), first, second) {
        // The last n bytes (n = 0 selects nothing).
        (true, false, _, Some(0)) => return Slice::Unsatisfiable,
        (true, false, _, Some(n)) => (len.saturating_sub(n), last),
        // From a byte to the end, or between two bytes.
        (false, true, Some(start), _) => (start, last),
        (false, false, Some(start), Some(end)) if start <= end => (start, end.min(last)),
        // Anything else is not a range this server understands.
        _ => return Slice::Whole,
    };
    if len == 0 || start >= len { Slice::Unsatisfiable } else { Slice::Part(start, end) }
}

/// A built segment as a response body, without a copy.
struct Segment(Arc<Vec<u8>>);

impl AsRef<[u8]> for Segment {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// A media response honouring a single `Range`.
pub(super) fn ranged(headers: &HeaderMap, body: Bytes, content_type: &'static str, cache: &'static str) -> Response {
    let len = body.len() as u64;
    let asked = headers.get(RANGE).and_then(|v| v.to_str().ok());
    match parse_range(asked, len) {
        Slice::Whole => media(body, content_type, cache),
        Slice::Part(a, b) => {
            let part = usize::try_from(a)
                .ok()
                .zip(usize::try_from(b).ok())
                .filter(|&(a, b)| a <= b && b < body.len())
                .map(|(a, b)| body.slice(a..=b));
            match part {
                Some(part) => {
                    let mut resp = media(part, content_type, cache);
                    *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                    if let Ok(v) = HeaderValue::from_str(&format!("bytes {a}-{b}/{len}")) {
                        resp.headers_mut().insert(CONTENT_RANGE, v);
                    }
                    resp
                }
                None => media(body, content_type, cache),
            }
        }
        Slice::Unsatisfiable => {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                resp.headers_mut().insert(CONTENT_RANGE, v);
            }
            resp
        }
    }
}

/// How far along a stream is, and what it offers once ready.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}", tag = "streaming",
    params(("id" = String, Path)),
    responses((status = 200, body = StreamInfo), (status = 404, body = ErrorBody)),
)]
pub async fn get_stream(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<Json<StreamInfo>, ApiError> {
    Ok(Json(info_of(&st, &*session_of(&st, &p, &id).await?).await?))
}

/// Stops a stream and frees its connections.
#[utoipa::path(
    delete, path = "/api/v1/stream/{id}", tag = "streaming",
    params(("id" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn stop_stream(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    if sessions.remove(&id, &p.actor()) { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::NOT_FOUND) }
}

/// The page of a stream was closed or reloaded: the stream stays for a short while, for the same
/// user to come back to it (docs/specs/streaming.md §29). Asking for the stream again takes this
/// back; so does anything else the owner requests of it. Leaving by navigation is `DELETE`.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/detach", tag = "streaming",
    params(("id" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn detach_stream(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    if sessions.detach(&id, &p.actor()) { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::NOT_FOUND) }
}

/// The HLS master playlist.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/master.m3u8", tag = "streaming",
    params(("id" = String, Path), AudioQuery),
    responses((status = 200, content_type = "application/vnd.apple.mpegurl"), (status = 409, body = ErrorBody)),
)]
pub async fn master_playlist(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Query(q): Query<AudioQuery>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    master_response(&s, &q)
}

fn master_response(s: &Session, q: &AudioQuery) -> Result<Response, ApiError> {
    let text = s.master_playlist(audio_of(q)?).ok_or_else(not_ready)?;
    Ok(media(text, PLAYLIST, "no-store"))
}

/// The HLS media playlist for an audio track.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/index.m3u8", tag = "streaming",
    params(("id" = String, Path), AudioQuery),
    responses((status = 200, content_type = "application/vnd.apple.mpegurl"), (status = 409, body = ErrorBody)),
)]
pub async fn media_playlist(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Query(q): Query<AudioQuery>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    index_response(&s, &q)
}

fn index_response(s: &Session, q: &AudioQuery) -> Result<Response, ApiError> {
    let text = s.media_playlist(audio_of(q)?).ok_or_else(not_ready)?;
    Ok(media(text, PLAYLIST, "no-store"))
}

/// The initialization segment for an audio track.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/init.mp4", tag = "streaming",
    params(("id" = String, Path), AudioQuery),
    responses((status = 200, content_type = "video/mp4"), (status = 409, body = ErrorBody)),
)]
pub async fn init_segment(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<AudioQuery>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    init_response(&s, &headers, &q)
}

fn init_response(s: &Session, headers: &HeaderMap, q: &AudioQuery) -> Result<Response, ApiError> {
    let bytes = s.init_segment(audio_of(q)?).ok_or_else(not_ready)?.map_err(|e| {
        tracing::warn!(session = %s.id, error = %e, "init segment failed");
        if matches!(e, crate::remux::segmenter::StreamError::NoSuchAudio(_)) {
            ApiError::NOT_FOUND
        } else {
            build_failed()
        }
    })?;
    Ok(ranged(headers, bytes.into(), "video/mp4", "private, max-age=3600"))
}

/// A media segment, built when asked for. `file` is `<n>.m4s`.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/seg/{file}", tag = "streaming",
    params(("id" = String, Path), ("file" = String, Path, description = "`<n>.m4s`"), AudioQuery),
    responses((status = 200, content_type = "video/mp4"), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn media_segment(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, file)): Path<(String, String)>,
    Query(q): Query<AudioQuery>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    served(&st, segment_response(&s, &headers, &file, &q).await?).await
}

/// Holds a response back until the serving cap (Settings, Usenet) lets its bytes go: the debt is
/// paid before the response starts, so the average rate holds. A no-op while no cap is set.
pub(super) async fn served(st: &AppState, resp: Response) -> Result<Response, ApiError> {
    use axum::body::HttpBody;
    if st.streams.serve().rate() > 0
        && let Some(len) = resp.body().size_hint().exact()
    {
        st.streams.serve().take(usize::try_from(len).unwrap_or(usize::MAX)).await;
    }
    Ok(resp)
}

async fn segment_response(s: &Session, headers: &HeaderMap, file: &str, q: &AudioQuery) -> Result<Response, ApiError> {
    let n: usize = file.strip_suffix(".m4s").and_then(|n| n.parse().ok()).ok_or(ApiError::NOT_FOUND)?;
    let built = s.segment(n, audio_of(q)?).await.ok_or_else(not_ready)?;
    let bytes = built.map_err(|e| match e {
        SegmentError::Missing => ApiError::NOT_FOUND,
        SegmentError::Failed => build_failed(),
    })?;
    // Shared with the session's cache: a segment is a few MB, a high-bitrate one up to 384 MiB.
    Ok(ranged(headers, Bytes::from_owner(Segment(bytes)), "video/mp4", "private, max-age=3600"))
}

/// The picture a segment starts with, for the preview over the seek bar (docs/specs/streaming.md
/// §44): `<n>.m4s`, a media segment of that one keyframe and no sound, to decode after
/// `init.mp4` without `audio`. Read beside the film: it does not move the read-ahead and waits
/// behind the film's own reads. 404 where `ready.previews` is false.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/preview/{file}", tag = "streaming",
    params(("id" = String, Path), ("file" = String, Path, description = "`<n>.m4s`")),
    responses((status = 200, content_type = "video/mp4"), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn seek_preview(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, file)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    let n = segment_number(&file)?;
    let bytes = s.preview(n).await.ok_or_else(not_ready)?.map_err(|e| match e {
        SegmentError::Missing => ApiError::NOT_FOUND,
        SegmentError::Failed => build_failed(),
    })?;
    served(&st, ranged(&headers, bytes.into(), "video/mp4", "private, max-age=3600")).await
}

/// The `n` of `<n>.m4s`: digits only, so `+7` and the like are no second name for a segment.
fn segment_number(file: &str) -> Result<usize, ApiError> {
    let digits =
        file.strip_suffix(".m4s").filter(|d| !d.is_empty() && d.len() <= 9 && d.bytes().all(|b| b.is_ascii_digit()));
    digits.and_then(|d| d.parse().ok()).ok_or(ApiError::NOT_FOUND)
}

/// A subtitle track: `<k>.m3u8` (its playlist) or `<k>-<n>.vtt` (the WebVTT document of segment `n`).
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/subs/{file}", tag = "streaming",
    params(("id" = String, Path), ("file" = String, Path, description = "`<k>.m3u8` or `<k>-<n>.vtt`")),
    responses((status = 200), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn subtitles(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path((id, file)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    subtitle_file(&s, &headers, &file).await
}

async fn subtitle_file(s: &Session, headers: &HeaderMap, file: &str) -> Result<Response, ApiError> {
    if let Some(k) = file.strip_suffix(".m3u8").and_then(|k| k.parse::<usize>().ok()) {
        let text = s.subtitle_playlist(k).ok_or(ApiError::NOT_FOUND)?;
        return Ok(media(text, PLAYLIST, "no-store"));
    }
    let (k, n) = file.strip_suffix(".vtt").and_then(|f| f.split_once('-')).ok_or(ApiError::NOT_FOUND)?;
    let (k, n): (usize, usize) = k.parse().ok().zip(n.parse().ok()).ok_or(ApiError::NOT_FOUND)?;
    let doc = s.subtitle_segment(k, n).await.ok_or(ApiError::NOT_FOUND)?;
    Ok(subtitle_response(headers, doc))
}

/// What the stream's own media routes answer for `file` (`master.m3u8`, `index.m3u8`, `init.mp4`,
/// `seg/<n>.m4s`, `subs/…`), for a caller that proved itself some other way than a session
/// (the cast link, docs/specs/streaming.md §27).
pub(super) async fn serve_media(
    s: &Session,
    headers: &HeaderMap,
    file: &str,
    q: &AudioQuery,
) -> Result<Response, ApiError> {
    match file {
        "master.m3u8" => master_response(s, q),
        "index.m3u8" => index_response(s, q),
        "init.mp4" => init_response(s, headers, q),
        f if f.starts_with("seg/") => segment_response(s, headers, &f["seg/".len()..], q).await,
        f if f.starts_with("subs/") => subtitle_file(s, headers, &f["subs/".len()..]).await,
        _ => Err(ApiError::NOT_FOUND),
    }
}

/// One picture of an image subtitle, placed on a frame of the cue's size.
#[derive(Serialize, ToSchema)]
pub struct PicturePlace {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// The picture as a `data:image/png;base64,…` URL.
    pub src: String,
}

/// What shows from `start_ms` (on the player's clock): its pictures, none to clear the screen.
#[derive(Serialize, ToSchema)]
pub struct PictureCue {
    pub start_ms: u64,
    /// Absent: until the next cue.
    pub end_ms: Option<u64>,
    pub frame_width: u32,
    pub frame_height: u32,
    pub pictures: Vec<PicturePlace>,
}

#[derive(Serialize, ToSchema)]
pub struct PictureSegmentOut {
    /// The stretch of the film this answer covers, in milliseconds.
    pub from_ms: u64,
    pub to_ms: u64,
    /// False when the pictures could not be had in time: ask again.
    pub complete: bool,
    pub cues: Vec<PictureCue>,
}

#[derive(Deserialize, IntoParams)]
pub struct PictureQuery {
    /// A time in the film, in milliseconds; the answer covers the segment that holds it.
    pub at: u64,
}

/// Thirty days: no film runs that long.
const MAX_AT_MS: u64 = 2_592_000_000;

/// Image subtitle track `k` (PGS, VobSub) around a time, as placed pictures
/// (docs/specs/streaming.md §25).
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/pictures/{k}", tag = "streaming",
    params(("id" = String, Path), ("k" = usize, Path), PictureQuery),
    responses((status = 200, body = PictureSegmentOut), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn image_subtitles(
    State(st): State<AppState>,
    p: Principal,
    Path((id, k)): Path<(String, usize)>,
    Query(q): Query<PictureQuery>,
) -> Result<Response, ApiError> {
    if q.at > MAX_AT_MS {
        return Err(ApiError::INVALID_REQUEST);
    }
    let s = session_of(&st, &p, &id).await?;
    let seg = s.picture_segment(k, q.at).await.ok_or(ApiError::NOT_FOUND)?;
    use base64::Engine as _;
    let b64 = &base64::engine::general_purpose::STANDARD;
    let complete = seg.cues.is_ok();
    let cues = seg
        .cues
        .unwrap_or_default()
        .into_iter()
        .map(|c| PictureCue {
            start_ms: c.start_ms,
            end_ms: c.end_ms,
            frame_width: c.frame_width,
            frame_height: c.frame_height,
            pictures: c
                .pictures
                .into_iter()
                .map(|p| PicturePlace {
                    x: p.x,
                    y: p.y,
                    width: p.width,
                    height: p.height,
                    src: format!("data:image/png;base64,{}", b64.encode(&p.png)),
                })
                .collect(),
        })
        .collect();
    let body = serde_json::to_vec(&PictureSegmentOut { from_ms: seg.from_ms, to_ms: seg.to_ms, complete, cues })
        .map_err(ApiError::internal)?;
    let cache = if complete { "private, max-age=3600" } else { "no-store" };
    Ok(media(body, "application/json", cache))
}

/// Always a document: hls.js ends the whole film over a subtitle it cannot load, and with one variant
/// it has nothing to switch to (docs/specs/streaming.md §10).
fn subtitle_response(headers: &HeaderMap, doc: Result<String, ()>) -> Response {
    const VTT: &str = "text/vtt; charset=utf-8";
    match doc {
        Ok(doc) => ranged(headers, Bytes::from(doc), VTT, "private, max-age=3600"),
        Err(()) => media(vtt::EMPTY, VTT, "no-store"),
    }
}

/// The name a download is saved under: the indexer's title if there is one, since posted file names
/// are often obfuscated, with the extension of the file itself.
pub(super) fn video_name(title: Option<&str>, file: &str, container: &str) -> String {
    let stem_and_extension = file.rsplit_once('.').filter(|(stem, ext)| {
        !stem.is_empty() && ext.len() <= MAX_EXTENSION && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    });
    let (stem, ext) = stem_and_extension.unwrap_or((file, container));
    // Matroska and WebM share a kind; the first is what nearly every release is.
    let ext = if ext == "ebml" { "mkv".to_owned() } else { ext.to_ascii_lowercase() };
    let ext = if ext.is_empty() || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) { "bin" } else { &ext };
    file_name(Some(title.unwrap_or(stem)), ext)
}

/// What one response of a download reads from.
struct Sending {
    file: Download,
    next: u64,
    /// One past the last byte to send.
    end: u64,
    shutdown: watch::Receiver<bool>,
    opened: Instant,
    checked: Instant,
    st: AppState,
    headers: HeaderMap,
    principal: Principal,
}

impl Sending {
    /// The next chunk; `None` at the end. An error cuts the response short of its length, which is
    /// how the browser learns that the file is not whole.
    async fn chunk(&mut self) -> Option<Result<Bytes, std::io::Error>> {
        let left = self.end.saturating_sub(self.next);
        if left == 0 {
            return None;
        }
        if self.checked.elapsed() >= self.st.stream_recheck {
            self.checked = Instant::now();
            let valid = still_valid(&self.st, &self.headers, &self.principal).await;
            if !matches!(valid, Ok(true)) || stream_outlived(&self.principal, self.opened.elapsed()) {
                return Some(Err(std::io::Error::other("the credentials no longer hold")));
            }
        }
        let want = usize::try_from(left.min(DOWNLOAD_CHUNK)).unwrap_or(0);
        // The serving cap, before the next piece is read.
        self.st.streams.serve().take(want).await;
        let mut buf = vec![0u8; want];
        let read = tokio::select! {
            r = self.file.read(self.next, &mut buf) => r,
            // A graceful shutdown waits for every response to finish, this one included.
            _ = async { self.shutdown.wait_for(|down| *down).await.is_ok() } => Err(DownloadError::Ended),
        };
        match read {
            Ok(n) if n == want => {
                self.next = self.next.saturating_add(n as u64);
                Some(Ok(Bytes::from(buf)))
            }
            Ok(_) | Err(_) => Some(Err(std::io::Error::other("the download stopped"))),
        }
    }
}

/// The media file itself, unpacked but not converted (docs/specs/streaming.md §20).
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/download", tag = "streaming",
    params(("id" = String, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream"),
        (status = 206, content_type = "application/octet-stream"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The stream is not ready yet"),
        (status = 416, description = "The range lies outside the file"),
        (status = 429, body = ErrorBody, description = "The stream already has as many downloads as it allows"),
    ),
)]
pub async fn download_video(
    State(st): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let s = session_of(&st, &principal, &id).await?;
    let file = s.download().ok_or_else(not_ready)?.map_err(|_| {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "download_limit",
            "This video is already downloading. Wait for that download first.",
        )
    })?;
    let name = video_name(s.source().and_then(|n| n.title.clone()).as_deref(), &file.file_name, &file.container);
    let etag = format!("\"{}\"", s.id);
    send_download(st, principal, headers, &etag, &name, file)
}

/// A password for an encrypted release, typed by its owner.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StreamPassword {
    /// Tried in place of what the indexer offered. Never logged, and kept only if the NZB is saved.
    #[schema(max_length = 256)]
    pub password: String,
}

/// Prepares an encrypted release again with a typed password.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/password", tag = "streaming",
    params(("id" = String, Path)), request_body = StreamPassword,
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The stream is not waiting for a password"),
        (status = 429, body = ErrorBody, description = "Too many tries, or the user has another stream running"),
    ),
)]
pub async fn unlock_stream(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    ApiJson(req): ApiJson<StreamPassword>,
) -> Result<Json<StreamInfo>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let password = nzb::Password::new(&req.password).ok_or(ApiError::invalid("Enter the password."))?;
    let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
    let digest = session.source().map(|src| src.digest);
    let keep = digest.map(|d| super::nzb_library::keeper(&st, d));
    let store = digest.map(|d| super::nzb_library::password_store(&st, d));
    sessions.unlock(&session, password, keep, store).map_err(|e| match e {
        UnlockError::NotLocked => {
            ApiError::new(StatusCode::CONFLICT, "not_locked", "This stream is not waiting for a password.")
        }
        UnlockError::TooManyTries => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_tries",
            "That was too many tries for this stream. Start it again to try more.",
        ),
        UnlockError::Limit(c) => limit_error(c),
    })?;
    Ok(Json(info_of(&st, &session).await?))
}

/// Sends `file` as a download, a range of it when one is asked for.
pub(super) fn send_download(
    st: AppState,
    principal: Principal,
    headers: HeaderMap,
    etag: &str,
    name: &str,
    file: Download,
) -> Result<Response, ApiError> {
    let len = file.len();
    // A file that may have changed would need sending whole; this one cannot change.
    let same = headers.get(IF_RANGE).is_none_or(|v| v.as_bytes() == etag.as_bytes());
    let asked = headers.get(RANGE).filter(|_| same).and_then(|v| v.to_str().ok());
    let (start, end, partial) = match parse_range(asked, len) {
        Slice::Whole => (0, len, false),
        Slice::Part(a, b) => (a, b.saturating_add(1), true),
        Slice::Unsatisfiable => {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                resp.headers_mut().insert(CONTENT_RANGE, v);
            }
            return Ok(resp);
        }
    };
    let sending = Sending {
        file,
        next: start,
        end,
        shutdown: st.on_shutdown(),
        opened: Instant::now(),
        checked: Instant::now(),
        st,
        headers,
        principal,
    };
    let body = stream::unfold(sending, |mut d| async move { d.chunk().await.map(|c| (c, d)) });
    let mut resp = Response::new(Body::from_stream(body));
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    h.insert(CONTENT_LENGTH, HeaderValue::from(end.saturating_sub(start)));
    h.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        h.insert(CONTENT_DISPOSITION, v);
    }
    if partial {
        *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{len}", end.saturating_sub(1))) {
            resp.headers_mut().insert(CONTENT_RANGE, v);
        }
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_takes_the_title_and_the_extension_of_the_file() {
        assert_eq!(video_name(Some("Film (2020) 1080p"), "a8f3.mkv", "mkv"), "Film_2020_1080p.mkv");
        assert_eq!(video_name(None, "Film.2020.MP4", "mp4"), "Film.2020.mp4");
        assert_eq!(video_name(Some("Film"), "a8f3", "ebml"), "Film.mkv");
        assert_eq!(video_name(Some("Film"), "a.b c", "ts"), "Film.ts");
        assert_eq!(video_name(Some("Film"), "a8f3", ""), "Film.bin");
        assert_eq!(video_name(None, "../../etc\"passwd.mkv", "mkv"), "etc_passwd.mkv");
    }

    #[test]
    fn a_subtitle_that_failed_is_an_empty_document_nobody_keeps() {
        let failed = subtitle_response(&HeaderMap::new(), Err(()));
        assert_eq!(failed.status(), StatusCode::OK, "any error would end the film in hls.js");
        assert_eq!(failed.headers()[CACHE_CONTROL], "no-store");
        assert_eq!(failed.headers()[CONTENT_TYPE], "text/vtt; charset=utf-8");
        let doc = subtitle_response(&HeaderMap::new(), Ok(vtt::EMPTY.to_owned()));
        assert_eq!(doc.headers()[CACHE_CONTROL], "private, max-age=3600");
    }

    #[test]
    fn single_ranges_are_understood_and_everything_else_is_ignored() {
        let r = |h: &str| parse_range(Some(h), 1000);
        assert_eq!(r("bytes=0-99"), Slice::Part(0, 99));
        assert_eq!(r("bytes=900-"), Slice::Part(900, 999));
        assert_eq!(r("bytes=-100"), Slice::Part(900, 999));
        assert_eq!(r("bytes=-5000"), Slice::Part(0, 999), "a suffix longer than the body is all of it");
        assert_eq!(r("bytes=990-5000"), Slice::Part(990, 999), "the end is clamped");
        assert_eq!(r("bytes=1000-"), Slice::Unsatisfiable);
        assert_eq!(r("bytes=5000-6000"), Slice::Unsatisfiable);
        assert_eq!(r("bytes=-0"), Slice::Unsatisfiable);
        for ignored in ["bytes=0-1,5-6", "bytes=9-3", "bytes=", "bytes=-", "bytes=a-b", "items=0-5", "", "bytes 0-5"] {
            assert_eq!(r(ignored), Slice::Whole, "{ignored:?}");
        }
        assert_eq!(parse_range(None, 10), Slice::Whole);
        assert_eq!(parse_range(Some("bytes=0-1"), 0), Slice::Unsatisfiable, "an empty body has no bytes");
    }
}
