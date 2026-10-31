//! `/nzb-library`: NZB files saved from a stream, to watch again without a search and without the
//! indexer (docs/specs/nzb-library.md). Every principal is an admin in v1, so a valid session or API
//! key is the whole authorisation, and the library is shared. The NZB and any key it needs stay sealed
//! in the database and leave only through the download.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use zeroize::Zeroizing;

use super::search::file_name;
use super::stream::{begin, info_of, not_ready, session_of};
use super::torznab::served;
use super::valid_id;
use crate::db::auth::audit;
use crate::db::nzb_library::{self as db, EntryRow, Inserted, NewEntry, SealedRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::stream::session::{StreamFailure, StreamInfo};
use crate::stream::source::{self, Fetched, NzbSource};
use crate::usenet::nzb::{self, Password};

/// Characters of a name, as the table's check counts them.
const NAME_MAX: usize = 255;
const UNNAMED: &str = "Unnamed release";

#[derive(Serialize, ToSchema)]
pub struct NzbEntry {
    pub id: i64,
    pub name: String,
    /// The indexer it came from, as it was named then.
    pub indexer: Option<String>,
    pub files: i64,
    /// What the release weighs on Usenet.
    pub posted_bytes: i64,
    /// What the NZB file itself weighs.
    pub nzb_bytes: i64,
    pub saved_at: i64,
    pub last_played_at: Option<i64>,
}

impl From<EntryRow> for NzbEntry {
    fn from(r: EntryRow) -> Self {
        NzbEntry {
            id: r.id,
            name: r.name,
            indexer: r.indexer,
            files: r.files,
            posted_bytes: r.posted_bytes,
            nzb_bytes: r.nzb_bytes,
            saved_at: r.created_at,
            last_played_at: r.last_played_at,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbRename {
    /// 1–255 characters after trimming, no control characters.
    pub name: String,
}

/// The name a release title gives an entry. A title comes from an indexer, so what would not pass as
/// a typed name is dropped rather than refused.
fn name_from_title(title: Option<&str>) -> String {
    let clean: String = title.unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let name: String = clean.trim().chars().take(NAME_MAX).collect();
    let name = name.trim_end();
    if name.is_empty() { UNNAMED.to_owned() } else { name.to_owned() }
}

fn checked_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("A name has 1 to 255 characters and no control characters."));
    }
    Ok(name)
}

/// A file name for the download. A key from the title goes in it the way downloaders read it,
/// `Name{{key}}.nzb`, unless it holds characters that have no safe place in the header.
fn download_name(name: &str, password: Option<&Password>) -> String {
    let plain = file_name(Some(name), "nzb");
    match password.map(Password::as_str) {
        Some(key) if key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) => {
            format!("{}{{{{{key}}}}}.nzb", plain.trim_end_matches(".nzb"))
        }
        _ => plain,
    }
}

fn unreadable(id: i64) -> ApiError {
    tracing::error!(entry = id, "an NZB Library entry cannot be opened");
    ApiError::INTERNAL
}

/// The NZB and the title's key of an entry. Inflating up to 32 MiB is left to the blocking pool.
async fn open(st: &AppState, id: i64, row: SealedRow) -> Option<(Zeroizing<Vec<u8>>, Option<Password>)> {
    let key = Arc::clone(&st.key);
    let digest = row.digest;
    let sealed_body = row.body_enc;
    let sealed_password = row.password_enc;
    tokio::task::spawn_blocking(move || {
        let body = source::open_body(&key, &digest, &sealed_body)?;
        let password = match &sealed_password {
            Some(p) => Some(source::open_password(&key, &digest, p)?),
            None => None,
        };
        Some((body, password))
    })
    .await
    .map_err(|_| tracing::error!(entry = id, "opening an NZB Library entry panicked"))
    .ok()?
}

/// Builds the session's NZB from the row. It runs inside the session, like a grab from the indexer.
async fn load(st: AppState, id: i64) -> Result<Fetched, StreamFailure> {
    let failure = |detail: &str| {
        StreamFailure::new("library_unreadable", "This entry of the NZB library cannot be read.").with_detail(detail)
    };
    let row = db::sealed(&st.db, id).await.map_err(|_| failure("the entry could not be read"))?;
    let row = row.ok_or_else(|| failure("the entry was deleted"))?;
    let (name, indexer) = (row.name.clone(), row.indexer.clone());
    let (bytes, password) = open(&st, id, row).await.ok_or_else(|| failure("the sealed NZB does not open"))?;
    let mut parsed = nzb::parse(&bytes).map_err(|e| failure(&e.to_string()))?;
    if let Some(p) = password.clone() {
        parsed.offer_password(p);
    }
    let source = NzbSource::new(bytes.to_vec(), &parsed, Some(name), password, indexer);
    Ok(Fetched { nzb: parsed, source: Some(Arc::new(source)) })
}

#[utoipa::path(get, path = "/api/v1/nzb-library", tag = "nzb-library", responses((status = 200, body = [NzbEntry])))]
pub async fn list_saved_nzbs(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<NzbEntry>>, ApiError> {
    Ok(Json(db::list(&st.db).await?.into_iter().map(NzbEntry::from).collect()))
}

/// Saves the NZB of a running stream. Saving the same NZB again answers with its entry.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/save", tag = "nzb-library",
    params(("id" = String, Path)),
    responses(
        (status = 201, body = NzbEntry),
        (status = 200, body = NzbEntry, description = "This NZB was already saved"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "The NZB has not arrived yet, or the library is full"),
    ),
)]
pub async fn save_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let session = session_of(&st, &p, &id).await?;
    let src = session.source().ok_or_else(not_ready)?;
    if let Some(saved) = db::id_of(&st.db, &src.digest).await? {
        return existing(&st, saved).await;
    }
    let (key, sealing) = (Arc::clone(&st.key), Arc::clone(&src));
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
            audit(&st.db, now, &p.actor(), "nzb_library.save", Some(&entry.to_string()), json!({})).await?;
            let row = db::get(&st.db, entry).await?.ok_or(ApiError::NOT_FOUND)?;
            Ok((StatusCode::CREATED, Json(row.into())))
        }
        Inserted::Existing(entry) => existing(&st, entry).await,
        Inserted::Full => Err(ApiError::new(
            StatusCode::CONFLICT,
            "library_full",
            "The NZB library is full. Delete some entries first.",
        )),
    }
}

async fn existing(st: &AppState, id: i64) -> Result<(StatusCode, Json<NzbEntry>), ApiError> {
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((StatusCode::OK, Json(row.into())))
}

#[utoipa::path(
    patch, path = "/api/v1/nzb-library/{id}", tag = "nzb-library", request_body = NzbRename,
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbEntry), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn rename_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<NzbRename>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    if !db::rename(&st.db, id, checked_name(&req.name)?).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.rename", Some(&id.to_string()), json!({})).await?;
    Ok(Json(db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?.into()))
}

#[utoipa::path(
    delete, path = "/api/v1/nzb-library/{id}", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::delete(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.delete", Some(&id.to_string()), json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The NZB as the indexer delivered it.
#[utoipa::path(
    get, path = "/api/v1/nzb-library/{id}/download", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 200, content_type = "application/x-nzb"), (status = 404, body = ErrorBody)),
)]
pub async fn download_saved_nzb(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = valid_id(id)?;
    let row = db::sealed(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let name = row.name.clone();
    let (bytes, password) = open(&st, id, row).await.ok_or_else(|| unreadable(id))?;
    Ok(served(bytes.to_vec(), "application/x-nzb", &download_name(&name, password.as_ref())))
}

/// Starts a stream of an entry, or joins the one running. No search, no indexer, no grab.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/stream", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = StreamInfo),
        (status = 400, body = ErrorBody, description = "No usable Usenet provider is set up"),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn stream_saved_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<StreamInfo>, ApiError> {
    let id = valid_id(id)?;
    let digest = db::digest(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    // One stream per entry and user, as for a release from the search. No indexer is involved: 0.
    let key = format!("library:{}", crate::hex::encode(digest));
    let session = begin(&st, &p, 0, &key, load(st.clone(), id)).await?;
    db::mark_played(&st.db, id, crate::now()).await?;
    Ok(Json(info_of(&st, &session).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_name_whatever_the_indexer_sent() {
        assert_eq!(name_from_title(Some("  Some.Release-GRP ")), "Some.Release-GRP");
        assert_eq!(name_from_title(Some("a\u{7}b\nc")), "abc");
        assert_eq!(name_from_title(None), UNNAMED);
        assert_eq!(name_from_title(Some(" \u{1} ")), UNNAMED);
        assert_eq!(name_from_title(Some(&"ä".repeat(400))).chars().count(), NAME_MAX);
    }

    #[test]
    fn a_typed_name_is_trimmed_and_checked() {
        assert_eq!(checked_name("  Film  ").unwrap(), "Film");
        assert_eq!(checked_name(&"ä".repeat(255)).unwrap().chars().count(), 255);
        for bad in ["", "   ", "a\nb", "a\u{7f}b"] {
            assert!(checked_name(bad).is_err(), "{bad:?}");
        }
        assert!(checked_name(&"a".repeat(256)).is_err());
    }

    #[test]
    fn a_title_key_goes_in_the_file_name_only_when_it_is_safe_there() {
        let key = |s: &str| Password::new(s).unwrap();
        assert_eq!(download_name("Film (2020)", None), "Film_2020.nzb");
        assert_eq!(download_name("Film", Some(&key("ab.C-1_d"))), "Film{{ab.C-1_d}}.nzb");
        assert_eq!(download_name("Film", Some(&key("a\"b; c"))), "Film.nzb");
    }
}
