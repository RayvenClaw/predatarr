//! What a person sets for an item or its whole title that the *arr does not hold (SPEC §4.4):
//! the original language of a movie or series, and what the hunt leaves alone for an item.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::items as item_db;
use crate::db::overrides::{self, title_kind};
use crate::db::waivers;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::lang::Lang;
use crate::rules::{WAIVABLE, kinds};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OriginalLanguageIn {
    /// A language code (`deu`, `ja`, `German`…), or `null` to go back to what the *arr reports.
    pub language: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct OriginalLanguageOut {
    /// The language set here, if any.
    pub language: Option<String>,
    /// The movie (`movie`) or the whole series (`series`) it applies to.
    pub scope: String,
}

/// Set or clear the original language of the item's movie or series. Stored here only, laid over
/// every sync; the *arr is never changed. The instance is evaluated again.
#[utoipa::path(
    put, path = "/api/v1/items/{id}/original-language", tag = "items", params(("id" = i64, Path)),
    request_body = OriginalLanguageIn,
    responses((status = 200, body = OriginalLanguageOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_original_language(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<OriginalLanguageIn>,
) -> Result<Json<OriginalLanguageOut>, ApiError> {
    let lang = parse_language(req.language.as_deref())?;
    let row = item_db::get(&st.db, valid_id(id)?, crate::now()).await?.ok_or(ApiError::NOT_FOUND)?;
    let kind = title_kind(&row.kind);
    let arr_id = if kind == "movie" { row.arr_id } else { row.series_arr_id.ok_or(ApiError::NOT_FOUND)? };
    set_original(&st, &principal, row.instance_id, kind, arr_id, lang, false).await
}

/// The same for a movie or series of the library browser.
#[utoipa::path(
    put, path = "/api/v1/library/{id}/original-language", tag = "library", params(("id" = i64, Path)),
    request_body = OriginalLanguageIn,
    responses((status = 200, body = OriginalLanguageOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_title_original_language(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<OriginalLanguageIn>,
) -> Result<Json<OriginalLanguageOut>, ApiError> {
    let lang = parse_language(req.language.as_deref())?;
    let full = crate::db::media::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let kind = title_kind(&full.row.kind);
    // The library holds the title, episodes or not.
    set_original(&st, &principal, full.row.instance_id, kind, full.row.arr_id, lang, true).await
}

fn parse_language(raw: Option<&str>) -> Result<Option<Lang>, ApiError> {
    match raw.map(str::trim) {
        None => Ok(None),
        Some(s) if s.len() <= 64 => Lang::parse(s).map(Some).ok_or(ApiError::invalid("Unknown language code.")),
        Some(_) => Err(ApiError::invalid("Unknown language code.")),
    }
}

async fn set_original(
    st: &AppState,
    principal: &Principal,
    instance_id: i64,
    kind: &'static str,
    arr_id: i64,
    lang: Option<Lang>,
    known: bool,
) -> Result<Json<OriginalLanguageOut>, ApiError> {
    let now = crate::now();
    if !overrides::set_original(&st.db, instance_id, kind, arr_id, lang, known, now).await? {
        return Err(ApiError::NOT_FOUND);
    }
    let language = lang.map(|l| l.to_string());
    let target = format!("{kind}:{instance_id}:{arr_id}");
    let detail = json!({ "language": language });
    crate::db::auth::audit(&st.db, now, &principal.actor(), "original_language_set", Some(&target), detail).await?;
    st.hunt.evaluate_soon(vec![instance_id]).await.map_err(ApiError::internal)?;
    Ok(Json(OriginalLanguageOut { language, scope: kind.into() }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioScopeName {
    /// The movie, or every season of the series.
    Title,
    /// The episode's season; it wins over the series.
    Season,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioLanguageIn {
    /// A language code (`deu`, `ja`, `German`…), or `null` to go back to what the files say.
    pub language: Option<String>,
    pub scope: AudioScopeName,
}

#[derive(Serialize, ToSchema)]
pub struct AudioLanguageOut {
    /// Files whose untagged audio got another language.
    pub files: usize,
}

/// What a person set for an item's untagged audio, as `GET /items/{id}` shows it.
#[derive(Serialize, ToSchema)]
pub struct AudioLanguageState {
    /// The file has audio that names no language, so setting one matters.
    pub untagged: bool,
    pub title: Option<String>,
    /// The episode's season's own, over the series'.
    pub season: Option<String>,
}

/// The movie or series an item belongs to, by the *arr's id.
fn title_of(row: &item_db::ItemRow) -> Option<(&'static str, i64)> {
    let kind = title_kind(&row.kind);
    Some((kind, if kind == "movie" { row.arr_id } else { row.series_arr_id? }))
}

pub async fn audio_language_state(
    st: &AppState,
    row: &item_db::ItemRow,
    file: Option<&crate::rules::FileEvidence>,
) -> Result<AudioLanguageState, ApiError> {
    let untagged = file.is_some_and(crate::rules::FileEvidence::untagged_audio);
    let Some((kind, arr_id)) = title_of(row) else {
        return Ok(AudioLanguageState { untagged, title: None, season: None });
    };
    let scope = |season| overrides::AudioScope { instance_id: row.instance_id, kind, arr_id, season };
    Ok(AudioLanguageState {
        untagged,
        title: overrides::declared_audio(&st.db, scope(None)).await?,
        season: match row.season.filter(|_| kind == "series") {
            Some(n) => overrides::declared_audio(&st.db, scope(Some(n))).await?,
            None => None,
        },
    })
}

/// Set or clear the language of audio that carries no language tag, for the item's movie or series or
/// for its season (SPEC §4.4.1). A tagged track keeps its tag. Stored here only, laid over every sync,
/// later files included; the *arr is never changed. The instance is evaluated again.
#[utoipa::path(
    put, path = "/api/v1/items/{id}/audio-language", tag = "items", params(("id" = i64, Path)),
    request_body = AudioLanguageIn,
    responses((status = 200, body = AudioLanguageOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_audio_language(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<AudioLanguageIn>,
) -> Result<Json<AudioLanguageOut>, ApiError> {
    let lang = parse_language(req.language.as_deref())?;
    let now = crate::now();
    let row = item_db::get(&st.db, valid_id(id)?, now).await?.ok_or(ApiError::NOT_FOUND)?;
    let (kind, arr_id) = title_of(&row).ok_or(ApiError::NOT_FOUND)?;
    let season = match (req.scope, kind, row.season) {
        (AudioScopeName::Title, ..) => None,
        (AudioScopeName::Season, "series", Some(n)) => Some(n),
        (AudioScopeName::Season, ..) => return Err(ApiError::invalid("Only an episode has a season.")),
    };
    let scope = overrides::AudioScope { instance_id: row.instance_id, kind, arr_id, season };
    let changed = overrides::declare_audio(&st.db, scope, lang, now).await?.ok_or(ApiError::NOT_FOUND)?;
    let at = season.map_or_else(String::new, |n| format!(":s{n}"));
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "audio_language_set",
        Some(&format!("{kind}:{}:{arr_id}{at}", row.instance_id)),
        json!({ "language": lang.map(|l| l.to_string()), "files": changed.len() }),
    )
    .await?;
    if !changed.is_empty() {
        match kind {
            "movie" => crate::filter::items_changed(row.instance_id, [arr_id], []),
            _ => crate::filter::items_changed(row.instance_id, [], [arr_id]),
        }
        st.hunt.evaluate_soon(vec![row.instance_id]).await.map_err(ApiError::internal)?;
    }
    Ok(Json(AudioLanguageOut { files: changed.len() }))
}

#[derive(Serialize, ToSchema)]
pub struct WaiverOut {
    /// Kinds the hunt leaves alone for good: `quality`, `audio`, `subtitle`.
    pub kinds: Vec<String>,
    /// Kinds waived while the current file stays; every kind when the file is accepted.
    pub file_kinds: Vec<String>,
    /// The current file is accepted as it is.
    pub accepted_file: bool,
    /// Who waived for the file: `user`, or `bazarr` (it confirmed subtitles the *arr data left
    /// unclear).
    pub file_source: Option<String>,
    pub note: Option<String>,
    pub updated_at: i64,
}

/// The item's waiver, if it has one, as `GET /items/{id}` shows it.
pub async fn waiver_out(st: &AppState, item_id: i64) -> Result<Option<WaiverOut>, ApiError> {
    let Some(w) = waivers::get(&st.db, item_id).await? else { return Ok(None) };
    let names = |bits: i64| kinds::names(bits as u8).into_iter().map(str::to_owned).collect();
    Ok(Some(WaiverOut {
        kinds: names(w.kinds),
        file_kinds: names(w.file_kinds),
        accepted_file: w.file_key.is_some() && w.file_kinds as u8 == WAIVABLE,
        file_source: w.file_source,
        note: w.note,
        updated_at: w.updated_at,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WaiverIn {
    /// Kinds the hunt leaves alone for good: `quality`, `audio`, `subtitle`.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Accept the current file as it is: it holds until the file changes. Left off, a Bazarr
    /// confirmation of the current file stays; `DELETE` removes it with the rest.
    #[serde(default)]
    pub accept_file: bool,
    /// At most 200 characters.
    pub note: Option<String>,
}

/// Set what the hunt leaves alone for an item (SPEC §4.4), replacing what was set, except that a
/// Bazarr confirmation of the current file stays unless the file is accepted. Nothing waived (and
/// no such confirmation) removes the waiver. The instance is evaluated again, as after a rule change.
#[utoipa::path(
    put, path = "/api/v1/items/{id}/waiver", tag = "items", params(("id" = i64, Path)), request_body = WaiverIn,
    responses((status = 200, body = WaiverState), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn put_waiver(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<WaiverIn>,
) -> Result<Json<WaiverState>, ApiError> {
    if req.kinds.len() > 3 {
        return Err(ApiError::invalid("kinds names quality, audio or subtitle."));
    }
    let mut bits = 0;
    for k in &req.kinds {
        match kinds::from_name(k) {
            Some(b) if b & WAIVABLE != 0 => bits |= b,
            _ => return Err(ApiError::invalid("kinds names quality, audio or subtitle.")),
        }
    }
    let note = req.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > 200 || n.chars().any(char::is_control)) {
        return Err(ApiError::invalid("note must be at most 200 characters without control characters."));
    }
    let now = crate::now();
    let row = item_db::get(&st.db, valid_id(id)?, now).await?.ok_or(ApiError::NOT_FOUND)?;
    let w = waivers::NewWaiver { kinds: bits, accept_file: req.accept_file, note };
    if !waivers::set(&st.db, row.id, &w, now).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "no_file", "The item has no file to accept."));
    }
    let detail = json!({ "kinds": kinds::names(bits), "accept_file": req.accept_file });
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "item_waiver_set",
        Some(&format!("item:{}", row.id)),
        detail,
    )
    .await?;
    st.hunt.evaluate_soon(vec![row.instance_id]).await.map_err(ApiError::internal)?;
    Ok(Json(WaiverState { waiver: waiver_out(&st, row.id).await? }))
}

/// Remove an item's waiver: it is judged and hunted as any other again.
#[utoipa::path(
    delete, path = "/api/v1/items/{id}/waiver", tag = "items", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_waiver(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let now = crate::now();
    let row = item_db::get(&st.db, valid_id(id)?, now).await?.ok_or(ApiError::NOT_FOUND)?;
    if !waivers::clear(&st.db, row.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "item_waiver_cleared",
        Some(&format!("item:{}", row.id)),
        json!({}),
    )
    .await?;
    st.hunt.evaluate_soon(vec![row.instance_id]).await.map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct WaiverState {
    /// `null` when nothing is waived any more.
    pub waiver: Option<WaiverOut>,
}

// --- ignoring a whole series (SPEC §4.5) --------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct SeriesIgnoreOut {
    pub instance_id: i64,
    pub instance_name: Option<String>,
    /// The Sonarr series id.
    pub series_arr_id: i64,
    pub title: Option<String>,
    /// Unix seconds the ignore ends; `null` for no end.
    pub until: Option<i64>,
    pub reason: Option<String>,
    pub created_at: i64,
    /// Episodes it covers now; later ones are added as the sync finds them.
    pub episodes: i64,
}

impl SeriesIgnoreOut {
    pub fn of(s: crate::db::series_ignore::SeriesIgnore, instance_name: Option<String>) -> Self {
        Self {
            instance_id: s.instance_id,
            instance_name,
            series_arr_id: s.series_arr_id,
            until: s.until_at(),
            title: s.title.clone(),
            reason: s.reason.clone(),
            created_at: s.created_at,
            episodes: s.episodes,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SeriesIgnoreIn {
    /// Unix seconds to ignore until; omit for "forever".
    pub until: Option<i64>,
    /// At most 200 characters.
    pub reason: Option<String>,
}

/// Every series ignored now, with when it ends.
#[utoipa::path(get, path = "/api/v1/series-ignores", tag = "items", responses((status = 200, body = [SeriesIgnoreOut])))]
pub async fn list_series_ignores(
    State(st): State<AppState>,
    _: Principal,
) -> Result<Json<Vec<SeriesIgnoreOut>>, ApiError> {
    let names: std::collections::HashMap<i64, String> =
        crate::db::library::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let rows = crate::db::series_ignore::list(&st.db, crate::now()).await?;
    Ok(Json(rows.into_iter().map(|s| SeriesIgnoreOut::of(s.clone(), names.get(&s.instance_id).cloned())).collect()))
}

/// Ignore a whole series: its episodes now and the ones added later, until a date or for good.
/// Undo with `DELETE`. An episode ignored on its own keeps that ignore while it lasts.
#[utoipa::path(
    put, path = "/api/v1/instances/{id}/series/{series}/ignore", tag = "items",
    params(("id" = i64, Path), ("series" = i64, Path)), request_body = SeriesIgnoreIn,
    responses((status = 200, body = SeriesIgnoreOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_series_ignore(
    State(st): State<AppState>,
    principal: Principal,
    Path((id, series)): Path<(i64, i64)>,
    ApiJson(req): ApiJson<SeriesIgnoreIn>,
) -> Result<Json<SeriesIgnoreOut>, ApiError> {
    let (id, series) = (valid_id(id)?, valid_id(series)?);
    let now = crate::now();
    if let Some(r) = &req.reason
        && (r.chars().count() > 200 || r.chars().any(char::is_control))
    {
        return Err(ApiError::invalid("reason must be at most 200 characters without control characters."));
    }
    let until = match req.until {
        Some(t) if t <= now => return Err(ApiError::invalid("until must be in the future.")),
        Some(t) => t.min(crate::db::library::IGNORE_FOREVER),
        None => crate::db::library::IGNORE_FOREVER,
    };
    let reason = req.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
    let inst = crate::db::library::get_instance(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    if crate::db::series_ignore::set(&st.db, id, series, until, reason, now).await? == 0
        && crate::db::series_ignore::get(&st.db, id, series, now).await?.is_none()
    {
        return Err(ApiError::NOT_FOUND);
    }
    let target = format!("series:{id}:{series}");
    crate::db::auth::audit(&st.db, now, &principal.actor(), "series_ignored", Some(&target), json!({ "until": until }))
        .await?;
    series_changed(&st, id);
    let out = crate::db::series_ignore::get(&st.db, id, series, now).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(Json(SeriesIgnoreOut::of(out, Some(inst.name))))
}

/// Undo a series' ignore.
#[utoipa::path(
    delete, path = "/api/v1/instances/{id}/series/{series}/ignore", tag = "items",
    params(("id" = i64, Path), ("series" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_series_ignore(
    State(st): State<AppState>,
    principal: Principal,
    Path((id, series)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    let (id, series) = (valid_id(id)?, valid_id(series)?);
    if !crate::db::series_ignore::clear(&st.db, id, series).await? {
        return Err(ApiError::NOT_FOUND);
    }
    let target = format!("series:{id}:{series}");
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), "series_unignored", Some(&target), json!({}))
        .await?;
    series_changed(&st, id);
    Ok(StatusCode::NO_CONTENT)
}

/// Statuses and counts changed: the worker looks at its ignore timer again, and every open GUI
/// refetches.
fn series_changed(st: &AppState, instance_id: i64) {
    st.hunt.send(instance_id, crate::hunt::Control::Ignores);
    let _ = st.hunt.events.send(crate::hunt::Event::ItemsUpdated { instance_id });
}
