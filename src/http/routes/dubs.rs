//! `/library/{id}/dubs`: what predatarr knows about the languages a title can be had in, and what
//! a person says about it (docs/specs/dub-availability.md §6).

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::dubs as db;
use crate::db::library as lib;
use crate::dub::{DubState, Knowledge, MAX_SEASON, Rules, WHOLE_TITLE};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::{Resolved, Resolver, SeriesType};
use crate::lang::Lang;
use crate::settings::{DubMode, InstanceSettings};

/// One language in one scope.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DubLanguage {
    /// ISO 639-2/T.
    pub lang: String,
    pub name: String,
    pub state: DubState,
    /// A release in it, when one was seen for this scope.
    pub release: Option<String>,
    pub seen_at: Option<i64>,
}

/// One season, or the whole title (`season` -1: a movie, or what names no season).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DubScope {
    pub season: i64,
    /// Days with a search that worked.
    pub search_days: i64,
    pub last_search_at: Option<i64>,
    pub languages: Vec<DubLanguage>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DubReport {
    /// `off`, `log` or `on`: the instance's setting.
    pub mode: DubMode,
    /// Days of searches that make a language "none found".
    pub search_days: u32,
    /// Seconds a "none found" lasts after the last search that counted (0 = for ever).
    pub retry_after: u32,
    pub scopes: Vec<DubScope>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DubMark {
    /// A season, or `null` for the whole title.
    pub season: Option<i64>,
    /// Any form of a known language.
    pub lang: String,
    /// `true`: it exists. `false`: it does not. `null`: forget what was said.
    pub available: Option<bool>,
}

/// A library title, by what the evidence is filed under.
struct Title {
    instance_id: i64,
    kind: String,
    arr_id: i64,
}

/// The title and its `media_title` row.
async fn title_of(st: &AppState, id: i64) -> Result<(Title, i64), ApiError> {
    let row = crate::db::media::images_of(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let title = Title { instance_id: row.0, kind: row.1, arr_id: row.2 };
    let media = db::media_of(&st.db, title.instance_id, &title.kind, title.arr_id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((title, media))
}

/// The audio languages to show for a title: what its target asks for, and English for anything
/// not originally in it, the dub most titles get.
async fn wanted(st: &AppState, title: &Title) -> Result<Vec<Lang>, ApiError> {
    let resolver = Resolver::load(&st.db, title.instance_id).await?;
    let row = lib::title_tags(&st.db, title.instance_id, &title.kind, title.arr_id).await?;
    let Some((tags, series_type, original)) = row else { return Ok(Vec::new()) };
    let tags: Vec<i64> = serde_json::from_str(&tags).unwrap_or_default();
    let original = original.as_deref().and_then(Lang::parse);
    let mut langs = match resolver.resolve(&tags, SeriesType::of(series_type.as_deref())) {
        Resolved::Target(_, def) => def.preferred_audio_langs(original),
        _ => Vec::new(),
    };
    langs.extend(Lang::parse("eng").filter(|e| original.is_none_or(|o| o != *e)));
    Ok(langs)
}

async fn report(st: &AppState, title: &Title, media: i64) -> Result<DubReport, ApiError> {
    let inst = lib::get_instance(&st.db, title.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let rules = Rules::new(&settings, crate::now());
    let series = (title.kind == "series").then_some(title.arr_id);
    let knowledge = db::knowledge(&st.db, title.instance_id, Some(&[title.arr_id])).await?;
    let detail = db::detail(&st.db, media, title.instance_id, series).await?;
    let wanted = wanted(st, title).await?;
    let scopes = scopes(title.arr_id, &knowledge, &detail, &wanted, &rules);
    Ok(DubReport {
        mode: settings.dub_mode,
        search_days: settings.dub_search_days,
        retry_after: settings.dub_retry_after,
        scopes,
    })
}

fn scopes(title: i64, k: &Knowledge, d: &db::Detail, wanted: &[Lang], rules: &Rules) -> Vec<DubScope> {
    let mut seasons: BTreeSet<i64> = d.seasons.iter().copied().collect();
    // Always there: it is where a person marks the whole title.
    seasons.insert(WHOLE_TITLE);
    seasons.extend(d.seen.iter().map(|s| s.0));
    seasons.extend(d.searched.iter().map(|s| s.0));
    seasons
        .into_iter()
        .map(|season| {
            let mut langs: BTreeSet<Lang> = wanted.iter().copied().collect();
            langs.extend(d.seen.iter().filter(|s| s.0 == season).filter_map(|s| Lang::parse(&s.1)));
            langs.extend(k.disk.iter().filter(|&&(_, s, _)| s == season).map(|&(_, _, l)| l));
            langs.extend(k.marks.keys().filter(|&&(_, s, _)| s == season).map(|&(_, _, l)| l));
            let searched = d.searched.iter().find(|s| s.0 == season);
            DubScope {
                season,
                search_days: searched.map_or(0, |s| s.1),
                last_search_at: searched.map(|s| s.2),
                languages: langs
                    .into_iter()
                    .map(|l| {
                        let seen = d.seen.iter().find(|s| s.0 == season && s.1 == l.as_str());
                        DubLanguage {
                            lang: l.to_string(),
                            name: l.name().to_owned(),
                            state: k.state(title, season, l, rules),
                            release: seen.map(|s| s.3.clone()),
                            seen_at: seen.map(|s| s.2),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

#[utoipa::path(
    get, path = "/api/v1/library/{id}/dubs", tag = "library", params(("id" = i64, Path)),
    responses((status = 200, body = DubReport), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn get_dubs(
    State(st): State<AppState>,
    _principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<DubReport>, ApiError> {
    let (title, media) = title_of(&st, id).await?;
    Ok(Json(report(&st, &title, media).await?))
}

#[utoipa::path(
    put, path = "/api/v1/library/{id}/dubs", tag = "library", params(("id" = i64, Path)), request_body = DubMark,
    responses(
        (status = 200, body = DubReport), (status = 400, body = ErrorBody), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn put_dubs(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    crate::http::ApiJson(req): crate::http::ApiJson<DubMark>,
) -> Result<Json<DubReport>, ApiError> {
    let (title, media) = title_of(&st, id).await?;
    let lang = Lang::parse(&req.lang).ok_or_else(|| ApiError::invalid("That is not a known language."))?;
    let season = req.season.unwrap_or(WHOLE_TITLE);
    if !(0..=MAX_SEASON).contains(&season) && season != WHOLE_TITLE {
        return Err(ApiError::invalid("The season must be 0 – 10 000, or left out for the whole title."));
    }
    let now = crate::now();
    db::set_override(&st.db, media, season, lang, req.available, now).await?;
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "dub_override_set",
        None,
        json!({ "media": media, "season": season, "lang": lang, "available": req.available }),
    )
    .await?;
    let (movies, series) = match title.kind.as_str() {
        "movie" => (vec![title.arr_id], vec![]),
        _ => (vec![], vec![title.arr_id]),
    };
    let hunt = st.hunt.clone();
    let instance = title.instance_id;
    // A full sync holds the instance's lock for minutes: the mark stands, the items follow.
    tokio::spawn(async move {
        if let Err(e) = hunt.evaluate_titles(instance, &movies, &series).await {
            tracing::warn!(instance, error = %e, "re-evaluating after a dub mark failed");
        }
    });
    Ok(Json(report(&st, &title, media).await?))
}
