//! Subtitle files the viewer brings (docs/specs/streaming.md §38): converted on the server, shown by
//! the page as an extra text track, kept only for the page's life, or saved with the library entry
//! when the viewer asks. Nothing of the file's text or name reaches a log or the AI API.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::stream::{not_ready, session_of};
use crate::db::nzb_subtitle as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::remux::subfile::{self, Guess, SideCue, SubError};
use crate::stream::sidesubs::SideTrack;

/// The largest file taken, as bytes.
pub const MAX_UPLOAD: usize = 1 << 20;
/// The request carrying it as hex in JSON, with the name.
pub const BODY_MAX_BYTES: usize = MAX_UPLOAD * 2 + 4096;
/// Names longer than this are refused.
const MAX_NAME: usize = 255;
/// The path suffix of the upload, for the body limit.
pub const UPLOAD_SUFFIX: &str = "/subtitle-file";

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UploadIn {
    /// The file's name, for its format and language: up to 255 characters. It is not kept.
    pub name: String,
    /// The file in hex, 1 MiB at most: `.srt`, `.vtt`, `.ass` or `.ssa`.
    pub data: String,
    /// Keep it with the library entry that holds this stream's NZB (at most 8 per entry).
    #[serde(default)]
    pub save: bool,
}

#[derive(Serialize, ToSchema)]
pub struct SubCue {
    pub start_ms: u64,
    pub end_ms: u64,
    /// Cleaned cue text: only `<i>`, `<b>`, `<u>` and the entities `&amp; &lt; &gt;` are markup.
    pub text: String,
}

#[derive(Serialize, ToSchema)]
pub struct SubtitleFile {
    /// Set once it is saved with the library entry.
    pub id: Option<i64>,
    pub language: String,
    pub name: String,
    pub forced: bool,
    /// On the playlist's timeline, like the cues of the stream's own tracks.
    pub cues: Vec<SubCue>,
}

#[derive(Serialize, ToSchema)]
pub struct SavedSubtitles {
    pub subtitles: Vec<SubtitleFile>,
}

/// `/api/v1/stream/{id}/subtitle-file`
pub fn is_upload_path(path: &str) -> bool {
    path.strip_prefix("/api/v1/stream/").and_then(|r| r.strip_suffix(UPLOAD_SUFFIX)).is_some_and(|id| !id.contains('/'))
}

fn aad(entry: i64) -> Vec<u8> {
    db::aad(entry)
}

fn refuse(e: SubError) -> ApiError {
    match e {
        SubError::TooLarge => ApiError::PAYLOAD_TOO_LARGE,
        SubError::NoCues => ApiError::invalid("That file holds no subtitles this player can read."),
        SubError::Format => ApiError::invalid("Only .srt, .vtt, .ass and .ssa subtitle files are read."),
    }
}

fn shown(id: Option<i64>, g: &Guess, cues: &[SideCue], offset_ms: u64) -> SubtitleFile {
    let name = SideTrack::new(&g.language, g.forced, g.sdh, Vec::new()).name.replace(" (file)", " (added)");
    SubtitleFile {
        id,
        language: g.language.clone(),
        name,
        forced: g.forced,
        cues: cues
            .iter()
            .map(|c| SubCue {
                start_ms: c.start_ms.saturating_add(offset_ms),
                end_ms: c.end_ms.saturating_add(offset_ms),
                text: c.text.clone(),
            })
            .collect(),
    }
}

fn db_error(e: sqlx::Error) -> ApiError {
    tracing::error!(error = %e, "subtitle storage failed");
    ApiError::INTERNAL
}

/// Converts a subtitle file for the page and, when asked, keeps it with the library entry.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/subtitle-file", tag = "streaming",
    params(("id" = String, Path)),
    request_body = UploadIn,
    responses(
        (status = 200, body = SubtitleFile), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody), (status = 413, body = ErrorBody)
    ),
)]
pub async fn upload(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<UploadIn>,
) -> Result<Json<SubtitleFile>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let offset = session.shift_ms().ok_or_else(not_ready)?;
    if body.name.is_empty() || body.name.chars().count() > MAX_NAME || body.name.chars().any(char::is_control) {
        return Err(ApiError::invalid("That file name is not valid."));
    }
    if body.data.len() > MAX_UPLOAD * 2 {
        return Err(ApiError::PAYLOAD_TOO_LARGE);
    }
    let bytes = crate::hex::decode(&body.data).ok_or(ApiError::INVALID_REQUEST)?;
    let (cues, guess) = subfile::parse_upload(&body.name, &bytes).map_err(refuse)?;
    let mut saved = None;
    if body.save {
        let digest = session.source().map(|s| s.digest).ok_or_else(not_ready)?;
        let entry = crate::db::nzb_library::id_of(&st.db, &digest).await.map_err(db_error)?.ok_or(ApiError::new(
            StatusCode::CONFLICT,
            "not_saved",
            "Save the NZB to the library first.",
        ))?;
        let sealed = st.key.encrypt(&bytes, &aad(entry));
        let new = db::New {
            entry_id: entry,
            language: &guess.language,
            forced: guess.forced,
            sdh: guess.sdh,
            bytes: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            body_enc: &sealed,
        };
        saved = Some(db::add(&st.db, &new, crate::now()).await.map_err(db_error)?.ok_or(ApiError::new(
            StatusCode::CONFLICT,
            "subtitles_full",
            "This entry already keeps as many subtitle files as it can.",
        ))?);
    }
    Ok(Json(shown(saved, &guess, &cues, offset)))
}

/// The subtitle files saved with the library entry that holds this stream's NZB, converted.
#[utoipa::path(
    get, path = "/api/v1/stream/{id}/saved-subtitles", tag = "streaming",
    params(("id" = String, Path)),
    responses((status = 200, body = SavedSubtitles), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn saved(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<Json<SavedSubtitles>, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let offset = session.shift_ms().ok_or_else(not_ready)?;
    let Some(digest) = session.source().map(|s| s.digest) else {
        return Ok(Json(SavedSubtitles { subtitles: Vec::new() }));
    };
    let Some(entry) = crate::db::nzb_library::id_of(&st.db, &digest).await.map_err(db_error)? else {
        return Ok(Json(SavedSubtitles { subtitles: Vec::new() }));
    };
    let mut out = Vec::new();
    for row in db::list(&st.db, entry).await.map_err(db_error)? {
        // A file that does not open (another key) or no longer parses is skipped, not an error.
        let Ok(bytes) = st.key.decrypt(&row.body_enc, &aad(entry)) else { continue };
        let Ok(cues) = subfile::parse_any(&bytes) else { continue };
        let guess = Guess { language: row.language.clone(), forced: row.forced, sdh: row.sdh };
        out.push(shown(Some(row.id), &guess, &cues, offset));
    }
    Ok(Json(SavedSubtitles { subtitles: out }))
}

/// Removes one saved subtitle file from the entry that holds this stream's NZB.
#[utoipa::path(
    delete, path = "/api/v1/stream/{id}/saved-subtitles/{sid}", tag = "streaming",
    params(("id" = String, Path), ("sid" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn forget(
    State(st): State<AppState>,
    p: Principal,
    Path((id, sid)): Path<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let digest = session.source().map(|s| s.digest).ok_or(ApiError::NOT_FOUND)?;
    let entry = crate::db::nzb_library::id_of(&st.db, &digest).await.map_err(db_error)?.ok_or(ApiError::NOT_FOUND)?;
    if db::remove(&st.db, entry, sid).await.map_err(db_error)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NOT_FOUND)
    }
}
