//! `/cast`: a stream for another device (docs/specs/streaming.md §27). A Chromecast, an Apple TV
//! or a player app such as VLC fetches the film itself and has no session cookie, so the page asks
//! for a link that carries its own credential: one stream, for twelve hours at most, and dead as
//! soon as the stream ends. The link is a capability, like a download token: it names no release,
//! never reaches the log, and is checked in constant time.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_EXPOSE_HEADERS, HOST,
};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::stream::{AudioQuery, not_ready, serve_media, served, session_of};
use crate::http::auth::{PeerIp, Principal, actor_stands};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody, arrived_in_clear};
use crate::secrets::is_lower_hex;

/// How long a link works, at most; the stream ending ends it sooner.
pub const TTL: i64 = 12 * 3600;
/// The longest `Host` taken for a link.
const MAX_HOST: usize = 255;
/// The throttle's name for failed link checks.
const THROTTLE: &str = "cast";

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CastIn {
    /// The audio track to cast, as in `master.m3u8?audio=`; absent = video only.
    pub audio: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub struct CastLink {
    /// The master playlist over https, on the address this page was opened at (or
    /// `PREDATARR_PUBLIC_ORIGIN`). A TV accepts it only if it trusts the certificate.
    pub url: String,
    /// The same over plain http, when Settings allow casting in the clear: what a TV on the local
    /// network can use when the certificate is predatarr's own.
    pub http_url: Option<String>,
    pub expires_at: i64,
}

fn tag(st: &AppState, sid: &str, owner: &str, exp: i64) -> String {
    st.key.tag("cast", format!("{sid}\n{owner}\n{exp}").as_bytes())
}

/// `host[:port]` the browser used, if it is a plain authority.
fn authority(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(HOST)?.to_str().ok()?;
    let a: axum::http::uri::Authority = host.parse().ok()?;
    (host.len() <= MAX_HOST && !a.as_str().contains('@')).then(|| a.as_str().to_owned())
}

/// A link for another device to play this stream.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/cast", tag = "streaming",
    params(("id" = String, Path)), request_body = CastIn,
    responses((status = 200, body = CastLink), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_cast(
    State(st): State<AppState>,
    p: Principal,
    headers: HeaderMap,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<CastIn>,
) -> Result<Json<CastLink>, ApiError> {
    let s = session_of(&st, &p, &id).await?;
    if body.audio.is_some_and(|a| a > 255) {
        return Err(ApiError::INVALID_REQUEST);
    }
    s.master_playlist(body.audio).ok_or_else(not_ready)?;
    let expires_at = crate::now().saturating_add(TTL);
    let base = st.cfg.base_path.trim_end_matches('/');
    let query = body.audio.map(|a| format!("?audio={a}")).unwrap_or_default();
    let path =
        format!("{base}/cast/{}/{expires_at}/{}/master.m3u8{query}", s.id, tag(&st, &s.id, &p.actor(), expires_at));
    let host = authority(&headers);
    let url = match (&st.cfg.public_origin, &host) {
        (Some(origin), _) => format!("{origin}{path}"),
        (None, Some(host)) => format!("https://{host}{path}"),
        (None, None) => {
            return Err(ApiError::invalid("The address this page was opened at cannot be used for a link."));
        }
    };
    let http_url = match crate::db::usenet::cast_http(&st.db).await? {
        true => host.map(|h| format!("http://{h}{path}")),
        false => None,
    };
    Ok(Json(CastLink { url, http_url, expires_at }))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/cast/{sid}/{exp}/{tag}/{*file}", get(serve).options(preflight))
}

fn cors(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    // The link is the credential and no cookie is ever sent: any page may read what it opens.
    h.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("Content-Length, Content-Range"));
    resp
}

/// A cast device asks before a `Range` request; the answer reveals nothing.
async fn preflight() -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    let h = resp.headers_mut();
    h.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, HEAD, OPTIONS"));
    h.insert(ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Range"));
    resp
}

type Found<'a> = (&'a Arc<crate::stream::session::Sessions<crate::usenet::dialer::TlsDialer>>, String);

/// The registry and the owner of the stream a link opens, if the link is genuine and still alive.
async fn check<'a>(st: &'a AppState, sid: &str, exp: &str, given: &str) -> Option<Found<'a>> {
    let now = crate::now();
    let exp: i64 = exp.parse().ok()?;
    let shape = !sid.is_empty()
        && sid.len() <= 128
        && sid.bytes().all(|b| b.is_ascii_alphanumeric())
        && is_lower_hex(given, 64)
        && exp >= now
        && exp <= now.saturating_add(TTL).saturating_add(60);
    if !shape {
        return None;
    }
    let sessions = st.streams.sessions();
    let owner = sessions.owner_of(sid)?;
    let want = tag(st, sid, &owner, exp);
    crate::hash::ct_eq(want.as_bytes(), given.as_bytes()).then_some((sessions, owner))
}

async fn serve(
    State(st): State<AppState>,
    PeerIp(ip): PeerIp,
    ext: Extensions,
    headers: HeaderMap,
    Path((sid, exp, given, file)): Path<(String, String, String, String)>,
    Query(q): Query<AudioQuery>,
) -> Result<Response, ApiError> {
    let now = crate::now();
    // In the clear only when Settings allow it; https always.
    if arrived_in_clear(&st, &ext) && !crate::db::usenet::cast_http(&st.db).await? {
        return Err(ApiError::NOT_FOUND);
    }
    if st.key_throttle.is_locked(THROTTLE, ip, now) {
        return Err(ApiError::TOO_MANY_ATTEMPTS);
    }
    let Some((sessions, owner)) = check(&st, &sid, &exp, &given).await else {
        st.key_throttle.record_failure(THROTTLE, ip, now);
        return Err(ApiError::NOT_FOUND);
    };
    // The maker may have been deleted, or their key have run out, since the link was made. The link is
    // genuine, so neither that nor a database that does not answer counts as a guess.
    if !actor_stands(&st, &owner).await? {
        return Err(ApiError::NOT_FOUND);
    }
    // The device's requests keep the stream alive like the page's.
    let s = sessions.get(&sid, &owner).ok_or(ApiError::NOT_FOUND)?;
    Ok(cors(served(&st, serve_media(&s, &headers, &file, &q).await?).await?))
}
