//! `/lookup`: find a movie or series by name through the metadata of the connected Radarr and
//! Sonarr, add it to one of them and start a search, without opening their own pages
//! (docs/specs/add-titles.md).
//!
//! Nothing here keeps state. A search asks every enabled instance of the kind, the add reuses the
//! discovery code's `add_body`/`add` (so a title added here and one added by a rule are made the
//! same way), and the posters are fetched by the cover route from two fixed image hosts.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

use super::discover::image_type;
use super::instances::arr_error;
use super::valid_id;
use crate::arr::{ArrClient, MainKind};
use crate::db::auth::audit;
use crate::db::library::{self as lib_db, InstanceRow};
use crate::db::media;
use crate::discover::net::{self, COVER_CAP, REQUEST_TIMEOUT};
use crate::discover::radarr::{self, AddOutcome as MovieOutcome, Lookup as MovieLookup};
use crate::discover::rules::{Monitor, RadarrDest, SonarrDest};
use crate::discover::sonarr::{self, ActError, AddOutcome as SeriesOutcome, Lookup as SeriesLookup};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const TERM_MAX: usize = 200;
/// Titles kept per instance, and in all: a lookup answers about twenty.
const PER_INSTANCE: usize = 20;
const TOTAL: usize = 40;
const TEXT_MAX: usize = 4096;
const OVERVIEW_MAX: usize = 1200;
const GENRES_MAX: usize = 8;
pub(super) const TAGS_MAX: usize = 5;
const PATH_MAX: usize = 1024;
/// Hosts the lookup answers name posters on: TMDB (Radarr) and TheTVDB (Sonarr).
const POSTER_HOSTS: &[&str] = &["image.tmdb.org", "artworks.thetvdb.com"];

// ---- DTOs ------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct LookupQuery {
    /// A name, or `tmdb:603`, `tvdb:81189`, `imdb:tt0133093`; 2–200 characters.
    pub term: String,
    /// `movie` (Radarr) or `series` (Sonarr); both when left out.
    pub kind: Option<String>,
}

/// One instance's view of a title.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LookupInstance {
    pub instance_id: i64,
    pub name: String,
    /// The title's id in this instance when it is in its library already.
    pub arr_id: Option<i64>,
    /// The id of its page in predatarr's library, once the library has synced it.
    pub library_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LookupTitle {
    /// `movie` or `series`.
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    /// Minutes.
    pub runtime: Option<i64>,
    pub status: Option<String>,
    /// A film's studio or a series' network.
    pub studio: Option<String>,
    pub genres: Vec<String>,
    /// Regular seasons of a series.
    pub seasons: Option<i64>,
    /// 0–10.
    pub rating: Option<f64>,
    /// A poster address on a fixed image host; `GET /lookup/cover?u=` serves it.
    pub poster: Option<String>,
    /// Every enabled instance of this kind, with whether it has the title.
    pub instances: Vec<LookupInstance>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LookupProblem {
    pub instance_id: i64,
    pub name: String,
    pub code: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LookupOut {
    pub results: Vec<LookupTitle>,
    /// Instances that could not answer; the rest still did.
    pub problems: Vec<LookupProblem>,
    /// How many enabled instances were asked.
    pub asked: usize,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct CoverQuery {
    /// The poster address a lookup named.
    pub u: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddSeriesType {
    #[default]
    Standard,
    Anime,
    Daily,
}

impl AddSeriesType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Anime => "anime",
            Self::Daily => "daily",
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LookupAddIn {
    pub instance_id: i64,
    /// A film's TMDB id (Radarr instances).
    pub tmdb_id: Option<i64>,
    /// A series' TVDB id (Sonarr instances).
    pub tvdb_id: Option<i64>,
    /// A root folder of the instance, as `GET /discovery/{radarr|sonarr}/{id}/options` lists it.
    pub root_folder: String,
    pub quality_profile_id: i64,
    /// Tag labels (`a-z`, `0-9`, `-`; at most 5); missing ones are created.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Series: which episodes to monitor. Default `all`.
    pub monitor: Option<Monitor>,
    /// Series: `standard`, `anime` or `daily`.
    #[serde(default)]
    pub series_type: AddSeriesType,
    /// Series: one folder per season. Default on.
    pub season_folder: Option<bool>,
    /// Movies: `announced`, `inCinemas` or `released` (default).
    pub minimum_availability: Option<crate::discover::rules::MinimumAvailability>,
    /// Ask the instance to search for the title right after adding it.
    #[serde(default)]
    pub search_on_add: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LookupAddOut {
    pub arr_id: i64,
    /// False: the instance had the title already, and nothing was added.
    pub added: bool,
    /// The id of the title's page in predatarr's library, once synced (a moment after adding).
    pub library_id: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LookupSearchIn {
    pub instance_id: i64,
    /// The title's id in that instance (`LookupInstance::arr_id`).
    pub arr_id: i64,
}

// ---- reading a lookup answer -----------------------------------------------

pub(super) fn text(v: &Value, max: usize) -> Option<String> {
    let s = v.as_str()?.trim();
    (!s.is_empty()).then(|| s.chars().filter(|c| !c.is_control() || *c == '\n').take(max).collect())
}

fn number(v: &Value, lo: i64, hi: i64) -> Option<i64> {
    v.as_i64().filter(|n| (lo..=hi).contains(n))
}

pub(super) fn positive(v: &Value) -> Option<i64> {
    number(v, 1, i64::from(i32::MAX) * 4)
}

/// A poster on one of `POSTER_HOSTS`: https, no port, no credentials, no query, a plain image path.
fn poster_ok(raw: &str) -> Option<String> {
    // Parsing resolves `..`, so the address as written is looked at too.
    if raw.contains("..") || raw.contains('\\') {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    let name = url.path().rsplit('/').next().unwrap_or("");
    let plain = url.path().len() <= 200
        && url.path().bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
        && !url.path().contains("..")
        && [".jpg", ".jpeg", ".png", ".webp"].iter().any(|e| name.ends_with(e));
    let host = url.host_str()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && POSTER_HOSTS.contains(&host)
        && plain)
        .then(|| {
            // A film's poster is cut to the size the list needs.
            if host == "image.tmdb.org" { radarr::poster_url(raw) } else { Some(url.to_string()) }
        })
        .flatten()
}

fn poster_of(v: &Value) -> Option<String> {
    v["images"]
        .as_array()?
        .iter()
        .filter(|i| i["coverType"].as_str() == Some("poster"))
        .flat_map(|i| [i["remoteUrl"].as_str(), i["url"].as_str()])
        .flatten()
        .find_map(poster_ok)
}

fn rating_of(v: &Value) -> Option<f64> {
    let r = &v["ratings"];
    // Radarr: {"tmdb": {"value": 8.2}, …}; Sonarr: {"value": 8.2}.
    [&r["value"], &r["tmdb"]["value"], &r["imdb"]["value"]]
        .into_iter()
        .find_map(|x| x.as_f64().filter(|n| (0.1..=10.0).contains(n)))
        .map(|n| (n * 10.0).round() / 10.0)
}

fn genres_of(v: &Value) -> Vec<String> {
    v["genres"].as_array().into_iter().flatten().filter_map(|g| text(g, 40)).take(GENRES_MAX).collect()
}

/// A title as one instance's lookup describes it; `None` for a resource without an id and a name.
pub(super) fn shape(kind: MainKind, v: &Value) -> Option<(LookupTitle, Option<i64>)> {
    let title = text(&v["title"], TEXT_MAX)?;
    let tmdb_id = positive(&v["tmdbId"]);
    let tvdb_id = positive(&v["tvdbId"]);
    // The id a title is added by: a film's TMDB id, a series' TVDB id.
    match kind {
        MainKind::Radarr if tmdb_id.is_none() => return None,
        MainKind::Sonarr if tvdb_id.is_none() => return None,
        _ => {}
    }
    let imdb_id = text(&v["imdbId"], 16)
        .filter(|i| i.len() >= 9 && i.starts_with("tt") && i.bytes().skip(2).all(|b| b.is_ascii_digit()));
    let seasons = (kind == MainKind::Sonarr).then(|| {
        v["seasons"].as_array().map_or(0, |a| a.iter().filter(|s| s["seasonNumber"].as_i64() > Some(0)).count() as i64)
    });
    let out = LookupTitle {
        kind: if kind == MainKind::Radarr { "movie" } else { "series" }.to_owned(),
        title,
        year: number(&v["year"], 1850, 2200),
        overview: text(&v["overview"], OVERVIEW_MAX),
        tmdb_id,
        tvdb_id,
        imdb_id,
        runtime: number(&v["runtime"], 1, 100_000),
        status: text(&v["status"], 32),
        studio: text(if kind == MainKind::Radarr { &v["studio"] } else { &v["network"] }, 120),
        genres: genres_of(v),
        seasons,
        rating: rating_of(v),
        poster: poster_of(v),
        instances: Vec::new(),
    };
    Some((out, positive(&v["id"])))
}

/// What identifies a title across instances.
fn key_of(t: &LookupTitle) -> (bool, i64) {
    if t.kind == "movie" { (true, t.tmdb_id.unwrap_or(0)) } else { (false, t.tvdb_id.unwrap_or(0)) }
}

/// What one instance's lookup yielded: each title with its id in that instance, if it has it.
type Answer = Vec<(LookupTitle, Option<i64>)>;

/// Merge the answers of several instances: one entry per title, in the order first seen, naming
/// every instance's state. A title two instances know keeps the first one's text.
fn merge(per_instance: Vec<(&InstanceRow, Answer)>, asked: &[&InstanceRow]) -> Vec<LookupTitle> {
    let mut out: Vec<LookupTitle> = Vec::new();
    let mut at: HashMap<(bool, i64), usize> = HashMap::new();
    for (inst, found) in &per_instance {
        for (title, arr_id) in found {
            let idx = *at.entry(key_of(title)).or_insert_with(|| {
                out.push(LookupTitle { instances: Vec::new(), ..title.clone() });
                out.len() - 1
            });
            let has = |t: &LookupTitle| t.instances.iter().any(|i| i.instance_id == inst.id);
            if !has(&out[idx]) {
                out[idx].instances.push(LookupInstance {
                    instance_id: inst.id,
                    name: inst.name.clone(),
                    arr_id: *arr_id,
                    library_id: None,
                });
            }
            // The same title's poster, when the first instance had none.
            if out[idx].poster.is_none() {
                out[idx].poster = title.poster.clone();
            }
        }
    }
    // Instances that answered without the title do not have it; the ones that failed are left out.
    let answered: Vec<&InstanceRow> = per_instance.iter().map(|(i, _)| *i).collect();
    for t in &mut out {
        let want_kind = if t.kind == "movie" { "radarr" } else { "sonarr" };
        for inst in asked.iter().filter(|i| i.kind == want_kind && answered.iter().any(|a| a.id == i.id)) {
            if !t.instances.iter().any(|i| i.instance_id == inst.id) {
                t.instances.push(LookupInstance {
                    instance_id: inst.id,
                    name: inst.name.clone(),
                    arr_id: None,
                    library_id: None,
                });
            }
        }
        t.instances.sort_by_key(|i| i.instance_id);
    }
    out
}

fn term_of(raw: &str) -> Result<String, ApiError> {
    let term = raw.trim();
    let chars = term.chars().count();
    if !(2..=TERM_MAX).contains(&chars) || term.chars().any(char::is_control) {
        return Err(ApiError::invalid("Search for 2–200 characters."));
    }
    Ok(term.to_owned())
}

pub(super) async fn arr_rows(st: &AppState, kinds: &[MainKind]) -> Result<Vec<InstanceRow>, ApiError> {
    Ok(lib_db::list_instances(&st.db)
        .await?
        .into_iter()
        .filter(|i| i.enabled && MainKind::parse(&i.kind).is_some_and(|k| kinds.contains(&k)))
        .collect())
}

async fn ask(client: &ArrClient, kind: MainKind, term: &str) -> Result<Answer, crate::arr::ArrError> {
    let path = if kind == MainKind::Radarr { "/api/v3/movie/lookup" } else { "/api/v3/series/lookup" };
    let found: Vec<Value> = client.get(path, &[("term", term.to_owned())]).await?;
    Ok(found.iter().filter_map(|v| shape(kind, v)).take(PER_INSTANCE).collect())
}

// ---- routes ----------------------------------------------------------------

#[utoipa::path(
    get, path = "/api/v1/lookup", tag = "titles", operation_id = "lookup_titles", params(LookupQuery),
    responses((status = 200, body = LookupOut), (status = 400, body = ErrorBody), (status = 429, body = ErrorBody)),
)]
pub async fn lookup(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<LookupQuery>,
) -> Result<Json<LookupOut>, ApiError> {
    let term = term_of(&q.term)?;
    let kinds: &[MainKind] = match q.kind.as_deref() {
        None | Some("") => &[MainKind::Radarr, MainKind::Sonarr],
        Some("movie") => &[MainKind::Radarr],
        Some("series") => &[MainKind::Sonarr],
        Some(_) => return Err(ApiError::invalid("kind is movie or series.")),
    };
    let rows = arr_rows(&st, kinds).await?;
    if !rows.is_empty() && !st.discover.suggest_allowed() {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            "Wait a second between searches.",
        ));
    }
    let mut jobs = Vec::new();
    let mut problems = Vec::new();
    for inst in &rows {
        match crate::hunt::sync::client_for(st.hunt.deps(), inst) {
            Ok(client) => jobs.push((inst, client)),
            Err(_) => problems.push(LookupProblem {
                instance_id: inst.id,
                name: inst.name.clone(),
                code: "instance_unreachable".to_owned(),
            }),
        }
    }
    let answers = futures_util::future::join_all(jobs.iter().map(|(inst, client)| {
        let kind = MainKind::parse(&inst.kind).unwrap_or(MainKind::Radarr);
        let term = &term;
        async move { (*inst, ask(client, kind, term).await) }
    }))
    .await;
    let mut good = Vec::new();
    for (inst, answer) in answers {
        match answer {
            Ok(found) => good.push((inst, found)),
            Err(e) => {
                tracing::info!(instance = inst.id, error = %e, "title lookup failed");
                problems.push(LookupProblem {
                    instance_id: inst.id,
                    name: inst.name.clone(),
                    code: e.code().to_owned(),
                });
            }
        }
    }
    let asked: Vec<&InstanceRow> = rows.iter().collect();
    let mut results = merge(good, &asked);
    results.truncate(TOTAL);
    for t in &mut results {
        let kind = t.kind.clone();
        for i in &mut t.instances {
            if let Some(arr_id) = i.arr_id {
                i.library_id = media::title_id(&st.db, i.instance_id, &kind, arr_id).await?;
            }
        }
    }
    Ok(Json(LookupOut { results, problems, asked: rows.len() }))
}

#[utoipa::path(
    get, path = "/api/v1/lookup/cover", tag = "titles", operation_id = "lookup_cover", params(CoverQuery),
    responses((status = 200, content_type = "image/jpeg"), (status = 400, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn lookup_cover(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<CoverQuery>,
) -> Result<Response, ApiError> {
    if q.u.len() > 300 {
        return Err(ApiError::invalid("Not a poster address."));
    }
    // Only an address a lookup could have named is ever fetched.
    let url = poster_ok(&q.u).ok_or(ApiError::invalid("Not a poster address."))?;
    let url = reqwest::Url::parse(&url).map_err(|_| ApiError::invalid("Not a poster address."))?;
    let bad_gateway =
        || ApiError::new(StatusCode::BAD_GATEWAY, "source_unavailable", "The poster could not be loaded.");
    let resp =
        net::send(st.discover.http(), Method::GET, url, None, None, COVER_CAP, REQUEST_TIMEOUT).await.map_err(|e| {
            tracing::info!(error = %e, "poster fetch failed");
            bad_gateway()
        })?;
    let content_type = image_type(&resp.body).ok_or_else(bad_gateway)?;
    let cache = "private, max-age=86400, stale-while-revalidate=2592000";
    Ok(([(CONTENT_TYPE, content_type), (CACHE_CONTROL, cache)], resp.body).into_response())
}

pub(super) fn valid_tags(tags: &[String]) -> Result<(), ApiError> {
    let ok =
        |t: &String| !t.is_empty() && t.len() <= 32 && t.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
    if tags.len() > TAGS_MAX || !tags.iter().all(ok) {
        return Err(ApiError::invalid("Up to 5 tags of a–z, 0–9 and - (at most 32 characters)."));
    }
    let mut seen = tags.to_vec();
    seen.sort();
    seen.dedup();
    if seen.len() != tags.len() {
        return Err(ApiError::invalid("A tag is named twice."));
    }
    Ok(())
}

fn act_error(e: ActError) -> ApiError {
    match e {
        ActError::Arr(e) => arr_error(&e),
        ActError::Rejected(msg) | ActError::RadarrRejected(msg) => {
            tracing::info!(reason = %msg, "the instance refused to add a title");
            ApiError::new(StatusCode::BAD_GATEWAY, "arr_rejected", "The instance refused to add this title.")
        }
        ActError::Precondition("root_folder_missing") => {
            ApiError::invalid("The root folder does not exist in this instance.")
        }
        ActError::Precondition("quality_profile_missing") => {
            ApiError::invalid("The quality profile does not exist in this instance.")
        }
        ActError::Precondition(_) => {
            ApiError::new(StatusCode::NOT_FOUND, "title_not_found", "The instance's metadata does not know this title.")
        }
    }
}

async fn instance_of(st: &AppState, id: i64) -> Result<(InstanceRow, MainKind), ApiError> {
    let inst = lib_db::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let kind = MainKind::parse(&inst.kind).ok_or(ApiError::invalid("Titles are added to Radarr and Sonarr only."))?;
    Ok((inst, kind))
}

#[utoipa::path(
    post, path = "/api/v1/lookup/add", tag = "titles", operation_id = "lookup_add", request_body = LookupAddIn,
    responses((status = 200, body = LookupAddOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn lookup_add(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<LookupAddIn>,
) -> Result<Json<LookupAddOut>, ApiError> {
    let (inst, kind) = instance_of(&st, req.instance_id).await?;
    if !inst.enabled {
        return Err(ApiError::invalid("This instance is switched off."));
    }
    if req.root_folder.is_empty() || req.root_folder.len() > PATH_MAX || req.root_folder.chars().any(char::is_control) {
        return Err(ApiError::invalid("Choose a root folder."));
    }
    if req.quality_profile_id <= 0 {
        return Err(ApiError::invalid("Choose a quality profile."));
    }
    valid_tags(&req.tags)?;
    let client = crate::hunt::sync::client_for(st.hunt.deps(), &inst).map_err(ApiError::internal)?;
    let opts = sonarr::options(&client).await.map_err(|e| arr_error(&e))?;
    let (arr_id, id_text, added) = match kind {
        MainKind::Radarr => {
            let tmdb = req.tmdb_id.filter(|&t| t > 0).ok_or(ApiError::invalid("A film is added by its TMDB id."))?;
            let dest = RadarrDest {
                instance_id: inst.id,
                root_folder: req.root_folder.clone(),
                quality_profile_id: req.quality_profile_id,
                tags: req.tags.clone(),
                minimum_availability: req.minimum_availability.unwrap_or_default(),
                search_on_add: req.search_on_add,
            };
            match radarr::lookup(&client, tmdb).await.map_err(act_error)? {
                MovieLookup::Exists(id) => (id, format!("tmdb:{tmdb}"), false),
                MovieLookup::New(movie) => {
                    let body = radarr::add_body(&client, movie, &dest, &opts).await.map_err(act_error)?;
                    match radarr::add(&client, &body, tmdb).await.map_err(act_error)? {
                        MovieOutcome::Added(id) => (id, format!("tmdb:{tmdb}"), true),
                        MovieOutcome::Unknown(e) => return Err(arr_error(&e)),
                    }
                }
            }
        }
        MainKind::Sonarr => {
            let tvdb = req.tvdb_id.filter(|&t| t > 0).ok_or(ApiError::invalid("A series is added by its TVDB id."))?;
            let dest = SonarrDest {
                instance_id: inst.id,
                root_folder: req.root_folder.clone(),
                quality_profile_id: req.quality_profile_id,
                tags: req.tags.clone(),
                monitor: req.monitor.unwrap_or(Monitor::All),
                season_folder: req.season_folder.unwrap_or(true),
                search_on_add: req.search_on_add,
            };
            match sonarr::lookup(&client, tvdb).await.map_err(act_error)? {
                SeriesLookup::Exists(id) => (id, format!("tvdb:{tvdb}"), false),
                SeriesLookup::New(series) => {
                    let body = sonarr::add_body(&client, series, &dest, req.series_type.as_str(), &opts)
                        .await
                        .map_err(act_error)?;
                    match sonarr::add(&client, &body, tvdb).await.map_err(act_error)? {
                        SeriesOutcome::Added(id) => (id, format!("tvdb:{tvdb}"), true),
                        SeriesOutcome::Unknown(e) => return Err(arr_error(&e)),
                    }
                }
            }
        }
    };
    if added {
        audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "title.add",
            Some(&format!("instance:{}", inst.id)),
            json!({ "id": id_text, "search": req.search_on_add }),
        )
        .await?;
        // The library page follows within a moment.
        st.hunt.request_sync(inst.id);
    }
    let media_kind = if kind == MainKind::Radarr { "movie" } else { "series" };
    let library_id = media::title_id(&st.db, inst.id, media_kind, arr_id).await?;
    Ok(Json(LookupAddOut { arr_id, added, library_id }))
}

#[utoipa::path(
    post, path = "/api/v1/lookup/search", tag = "titles", operation_id = "lookup_search", request_body = LookupSearchIn,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn lookup_search(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<LookupSearchIn>,
) -> Result<StatusCode, ApiError> {
    let (inst, kind) = instance_of(&st, req.instance_id).await?;
    if !inst.enabled {
        return Err(ApiError::invalid("This instance is switched off."));
    }
    let arr_id = valid_id(req.arr_id)?;
    let (media_kind, command) = match kind {
        MainKind::Radarr => ("movie", json!({ "name": "MoviesSearch", "movieIds": [arr_id] })),
        MainKind::Sonarr => ("series", json!({ "name": "SeriesSearch", "seriesId": arr_id })),
    };
    // Only a title predatarr's library holds: the id is not a way to start a search for anything.
    if media::title_id(&st.db, inst.id, media_kind, arr_id).await?.is_none() {
        return Err(ApiError::NOT_FOUND);
    }
    let client = crate::hunt::sync::client_for(st.hunt.deps(), &inst).map_err(ApiError::internal)?;
    let (status, _) = client.write(Method::POST, "/api/v3/command", &command).await.map_err(|e| arr_error(&e))?;
    if !(200..300).contains(&status) {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "instance_error",
            "The instance refused to start the search.",
        ));
    }
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "title.search",
        Some(&format!("instance:{}", inst.id)),
        json!({ "arr_id": arr_id }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poster_is_only_an_image_on_a_known_host() {
        assert_eq!(
            poster_ok("https://image.tmdb.org/t/p/original/AbC_1-x.jpg").as_deref(),
            Some("https://image.tmdb.org/t/p/w342/AbC_1-x.jpg")
        );
        assert_eq!(
            poster_ok("https://artworks.thetvdb.com/banners/posters/81189-1.jpg").as_deref(),
            Some("https://artworks.thetvdb.com/banners/posters/81189-1.jpg")
        );
        for bad in [
            "http://artworks.thetvdb.com/banners/a.jpg",
            "https://artworks.thetvdb.com:8443/banners/a.jpg",
            "https://user@artworks.thetvdb.com/banners/a.jpg",
            "https://artworks.thetvdb.com.evil.example/banners/a.jpg",
            "https://artworks.thetvdb.com/banners/a.jpg?x=1",
            "https://artworks.thetvdb.com/banners/../a.jpg",
            "https://artworks.thetvdb.com/banners/a.svg",
            "https://169.254.169.254/banners/a.jpg",
            "https://image.tmdb.org/other/original/a.jpg",
            "/MediaCover/1/poster.jpg",
        ] {
            assert_eq!(poster_ok(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_series_is_read_with_bounded_fields() {
        let v = json!({
            "title": "Show", "year": 2020, "tvdbId": 81189, "tmdbId": 1396, "imdbId": "tt0903747",
            "overview": "x".repeat(5000), "network": "AMC", "runtime": 47, "status": "ended",
            "genres": ["Drama", "Crime"], "ratings": { "value": 9.04 },
            "seasons": [{ "seasonNumber": 0 }, { "seasonNumber": 1 }, { "seasonNumber": 2 }],
            "images": [{ "coverType": "banner", "remoteUrl": "https://artworks.thetvdb.com/banners/b.jpg" },
                       { "coverType": "poster", "remoteUrl": "https://artworks.thetvdb.com/banners/p.jpg" }],
            "id": 0
        });
        let (t, id) = shape(MainKind::Sonarr, &v).unwrap();
        assert_eq!(id, None);
        assert_eq!((t.kind.as_str(), t.tvdb_id, t.seasons, t.rating), ("series", Some(81189), Some(2), Some(9.0)));
        assert_eq!(t.overview.unwrap().chars().count(), OVERVIEW_MAX);
        assert_eq!(t.poster.as_deref(), Some("https://artworks.thetvdb.com/banners/p.jpg"));
        // A film has no id for Sonarr to add it by, and a series none for Radarr.
        assert!(shape(MainKind::Radarr, &v).is_some_and(|(t, _)| t.tmdb_id == Some(1396)));
        assert!(shape(MainKind::Radarr, &json!({ "title": "x", "tvdbId": 5 })).is_none());
        assert!(shape(MainKind::Sonarr, &json!({ "title": "x", "tmdbId": 5 })).is_none());
        assert!(shape(MainKind::Sonarr, &json!({ "tvdbId": 5 })).is_none());
    }

    #[test]
    fn tags_and_terms_are_checked() {
        assert!(valid_tags(&["a-1".into()]).is_ok());
        for bad in [vec!["A".to_owned()], vec!["a b".to_owned()], vec![String::new()], vec!["a".into(), "a".into()]] {
            assert!(valid_tags(&bad).is_err(), "{bad:?}");
        }
        assert!(valid_tags(&(0..6).map(|i| format!("t{i}")).collect::<Vec<_>>()).is_err());
        assert!(term_of(" ab ").is_ok());
        assert!(term_of("a").is_err());
        assert!(term_of("a\nb").is_err());
        assert!(term_of(&"x".repeat(201)).is_err());
    }
}
