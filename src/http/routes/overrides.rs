//! What a person sets for an item or its whole title that the *arr does not hold (SPEC §4.4):
//! the original language of a movie or series.

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::items as item_db;
use crate::db::overrides::{self, title_kind};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::lang::Lang;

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
    set_original(&st, &principal, row.instance_id, kind, arr_id, lang).await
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
    set_original(&st, &principal, full.row.instance_id, kind, full.row.arr_id, lang).await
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
) -> Result<Json<OriginalLanguageOut>, ApiError> {
    let now = crate::now();
    if !overrides::set_original(&st.db, instance_id, kind, arr_id, lang, now).await? {
        return Err(ApiError::NOT_FOUND);
    }
    let language = lang.map(|l| l.to_string());
    let target = format!("{kind}:{instance_id}:{arr_id}");
    let detail = json!({ "language": language });
    crate::db::auth::audit(&st.db, now, &principal.actor(), "original_language_set", Some(&target), detail).await?;
    st.hunt.evaluate_soon(vec![instance_id]).await.map_err(ApiError::internal)?;
    Ok(Json(OriginalLanguageOut { language, scope: kind.into() }))
}
