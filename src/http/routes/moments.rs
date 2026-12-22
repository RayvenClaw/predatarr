//! `/moments`: spots in a saved video a person marked, with a note (docs/specs/moments.md). A moment
//! belongs to the principal that saved it. Its note and the names around it are never logged.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::stream::{not_ready, resume_keys, session_of};
use super::valid_id;
use crate::db::moments::{self as db, Added, MomentRow, NewMoment};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const NOTE_MAX: usize = 200;
/// Thirty days: no film runs that long.
const MAX_MS: i64 = 2_592_000_000;

/// A moment in the video that plays.
#[derive(Serialize, ToSchema)]
pub struct Moment {
    pub id: i64,
    /// Milliseconds into the video.
    pub at_ms: i64,
    /// Empty when none was typed.
    pub note: String,
}

impl From<MomentRow> for Moment {
    fn from(m: MomentRow) -> Self {
        Self { id: m.id, at_ms: m.at_ms, note: m.note }
    }
}

/// A moment in the list of all of them.
#[derive(Serialize, ToSchema)]
pub struct ListedMoment {
    pub id: i64,
    pub at_ms: i64,
    pub note: String,
    /// When it was saved, Unix seconds.
    pub created_at: i64,
    pub library_id: i64,
    /// The library entry's name.
    pub name: String,
    /// Which video of the release, when it holds more than one.
    pub video: Option<String>,
    /// The poster's version, when the entry has one: pass it as `v` to the poster route.
    pub poster_version: Option<String>,
}

/// Where a moment is, for a player on its way there.
#[derive(Serialize, ToSchema)]
pub struct MomentPlace {
    pub library_id: i64,
    pub at_ms: i64,
    /// The `resume_key` of its video: the one to play in a release that holds several.
    pub resume_key: String,
    /// The release holds no other video.
    pub only_video: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MomentIn {
    /// Milliseconds into the video, within its length.
    pub at_ms: i64,
    /// At most 200 characters, no control characters; may be empty.
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MomentNote {
    /// At most 200 characters, no control characters; may be empty.
    pub note: String,
}

fn checked_note(note: &str) -> Result<&str, ApiError> {
    let note = note.trim();
    if note.chars().count() > NOTE_MAX || note.chars().any(char::is_control) {
        return Err(ApiError::invalid("The note must be at most 200 characters without line breaks."));
    }
    Ok(note)
}

/// Every moment the caller saved, newest first.
#[utoipa::path(get, path = "/api/v1/moments", tag = "streaming", responses((status = 200, body = [ListedMoment])))]
pub async fn list_moments(State(st): State<AppState>, p: Principal) -> Result<Json<Vec<ListedMoment>>, ApiError> {
    let rows = db::list(&st.db, &p.actor()).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| ListedMoment {
                id: r.moment.id,
                at_ms: r.moment.at_ms,
                note: r.moment.note,
                created_at: r.moment.created_at,
                library_id: r.moment.library_id,
                name: r.name,
                video: (!r.moment.only_video).then_some(r.moment.video),
                poster_version: r.poster_version,
            })
            .collect(),
    ))
}

/// Where one of the caller's moments is.
#[utoipa::path(
    get, path = "/api/v1/moments/{id}", tag = "streaming", params(("id" = i64, Path)),
    responses((status = 200, body = MomentPlace), (status = 404, body = ErrorBody)),
)]
pub async fn get_moment(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<MomentPlace>, ApiError> {
    let m = db::get(&st.db, &p.actor(), valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(Json(MomentPlace {
        library_id: m.library_id,
        at_ms: m.at_ms,
        resume_key: resume_keys(&st, &m.video).0,
        only_video: m.only_video,
    }))
}

/// Changes a moment's note.
#[utoipa::path(
    patch, path = "/api/v1/moments/{id}", tag = "streaming", params(("id" = i64, Path)), request_body = MomentNote,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn update_moment(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<MomentNote>,
) -> Result<StatusCode, ApiError> {
    if db::set_note(&st.db, &p.actor(), valid_id(id)?, checked_note(&body.note)?).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NOT_FOUND)
    }
}

#[utoipa::path(
    delete, path = "/api/v1/moments/{id}", tag = "streaming", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_moment(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if db::delete(&st.db, &p.actor(), valid_id(id)?).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NOT_FOUND)
    }
}

/// The library entry of the stream's release, if it is saved.
async fn entry_of(st: &AppState, s: &crate::stream::session::Session) -> Result<Option<i64>, ApiError> {
    let Some(source) = s.source() else { return Ok(None) };
    Ok(crate::db::nzb_library::saved_as(&st.db, &source.digest).await?.map(|(id, _)| id))
}

/// The caller's moments in the video that plays, in playing order. Empty for a release that is not
/// in the NZB library.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/moments", tag = "streaming", params(("id" = String, Path)),
    responses(
        (status = 200, body = [Moment]),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "No video is ready to play"),
    ),
)]
pub async fn stream_moments(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<Json<Vec<Moment>>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let ready = session.info().ready.ok_or_else(not_ready)?;
    let Some(entry) = entry_of(&st, &session).await? else { return Ok(Json(Vec::new())) };
    // By film or episode, as places are kept (streaming.md §43): an entry whose NZB was replaced by
    // another copy names its files differently.
    let key = resume_keys(&st, &ready.release_name).0;
    let rows = db::of_entry(&st.db, &p.actor(), entry).await?;
    Ok(Json(
        rows.into_iter().filter(|m| m.only_video || resume_keys(&st, &m.video).0 == key).map(Moment::from).collect(),
    ))
}

/// Saves a moment of the video that plays. Its release must be in the NZB library, so that there is
/// something to come back to.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/moments", tag = "streaming", params(("id" = String, Path)),
    request_body = MomentIn,
    responses(
        (status = 201, body = Moment),
        (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "No video is ready, its release is not saved, or the list is full"),
    ),
)]
pub async fn add_moment(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<MomentIn>,
) -> Result<(StatusCode, Json<Moment>), ApiError> {
    let note = checked_note(&body.note)?;
    if !(0..=MAX_MS).contains(&body.at_ms) {
        return Err(ApiError::INVALID_REQUEST);
    }
    let session = session_of(&st, &p, &id).await?;
    let ready = session.info().ready.ok_or_else(not_ready)?;
    // A second of grace: a browser rounds the length its own way.
    if u64::try_from(body.at_ms).unwrap_or(u64::MAX) > ready.duration_ms.saturating_add(1000) {
        return Err(ApiError::invalid("The moment lies past the end of the video."));
    }
    let not_saved = || ApiError::new(StatusCode::CONFLICT, "not_saved", "Save this release to the NZB library first.");
    let library_id = entry_of(&st, &session).await?.ok_or_else(not_saved)?;
    let videos = session.files().map_or(1, |f| f.entries.iter().filter(|e| e.kind == "video").count());
    let new = NewMoment { library_id, video: &ready.release_name, only_video: videos <= 1, at_ms: body.at_ms, note };
    match db::insert(&st.db, &p.actor(), &new, crate::now()).await? {
        Added::Done(id) => Ok((StatusCode::CREATED, Json(Moment { id, at_ms: body.at_ms, note: note.to_owned() }))),
        Added::Full => {
            Err(ApiError::new(StatusCode::CONFLICT, "moments_full", "You have 1000 moments: delete some first."))
        }
        Added::NoEntry => Err(not_saved()),
    }
}
