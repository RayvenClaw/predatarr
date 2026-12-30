//! `/discovery`: upcoming-anime discovery (docs/specs/anime-discovery.md §7.3).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::instances::arr_error;
use super::valid_id;
use crate::arr::{ArrClient, MainKind};
use crate::db::auth::audit;
use crate::db::discover::{self as db, ListFilter, ListRow};
use crate::db::library as lib_db;
use crate::discover::idlists::ListName;
use crate::discover::mapping::{Confidence, Evidence};
use crate::discover::model::{
    AiringStatus, CANDIDATE_ID_MAX, Candidate, Catalog, Format, PartialDate, Source, TagRank,
};
use crate::discover::net::{self, COVER_CAP, REQUEST_TIMEOUT, cover_allowed};
use crate::discover::plan::{Plan, State as DState};
use crate::discover::radarr::{self, MovieSuggestion};
use crate::discover::rules::{self, MAX_RULES, RuleDef};
use crate::discover::service::{LIST_STALE_AFTER, RunReport, TraceLine, mapping_from_row, parse_rules};
use crate::discover::settings::DiscoverySettings;
use crate::discover::sonarr::{self, Suggestion};
use crate::discover::{Control, window};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const MAX_ACTION_IDS: usize = 200;
const MAX_LIMIT: i64 = 500;
const Q_MAX: usize = 200;
const SAMPLES: usize = 50;

// ---- DTOs ------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct RuleOut {
    pub id: i64,
    /// Rules are checked in ascending position; the first match owns a show.
    pub position: i64,
    pub definition: RuleDef,
    pub updated_at: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleIn {
    /// 0 – 1000.
    #[serde(default)]
    pub position: i64,
    pub definition: RuleDef,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RulePreviewIn {
    pub definition: RuleDef,
}

#[derive(Serialize, ToSchema)]
pub struct DiscoveryCount {
    /// `match` or a miss code such as `popularity`.
    pub key: String,
    pub count: usize,
}

#[derive(Serialize, ToSchema)]
pub struct DiscoveryPreviewSample {
    pub anilist_id: i64,
    pub title: String,
    pub result: String,
}

#[derive(Serialize, ToSchema)]
pub struct RulePreview {
    pub candidates: usize,
    pub counts: Vec<DiscoveryCount>,
    pub samples: Vec<DiscoveryPreviewSample>,
    /// False if the destination's library hasn't been loaded yet (sequel checks assume "not in library").
    pub library_known: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Titles {
    pub romaji: Option<String>,
    pub english: Option<String>,
    pub native: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct MappingOut {
    pub tvdb_id: Option<i64>,
    pub season: Option<i64>,
    /// TMDB movie id (movies only).
    pub tmdb_id: Option<i64>,
    pub via: String,
    pub confidence: Confidence,
}

#[derive(Serialize, ToSchema)]
pub struct DecisionOut {
    pub state: DState,
    pub reason: Option<String>,
    pub rule_id: Option<i64>,
    pub instance_id: Option<i64>,
    pub plan: Option<Plan>,
    pub sonarr_series_id: Option<i64>,
    /// The Radarr movie an `add_movie` plan created.
    pub radarr_movie_id: Option<i64>,
    pub warnings: Vec<String>,
    pub updated_at: Option<i64>,
    /// The *arr could not take an approved title (`reason` says why): when it is tried again.
    pub retry_at: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct CandidateOut {
    pub anilist_id: i64,
    pub title: String,
    pub titles: Titles,
    pub source: Source,
    pub catalog: Catalog,
    pub format: Format,
    pub status: AiringStatus,
    pub start: PartialDate,
    pub episodes: Option<u32>,
    pub popularity: u32,
    pub country: Option<String>,
    pub language: Option<String>,
    pub origin: Option<String>,
    pub genres: Vec<String>,
    /// Non-adult tags only.
    pub tags: Vec<TagRank>,
    pub studios: Vec<String>,
    pub is_sequel: bool,
    /// AniList page.
    pub site_url: Option<String>,
    pub mal_id: Option<i64>,
    /// `GET …/cover` serves it.
    pub has_cover: bool,
    pub mapping: Option<MappingOut>,
    pub decision: Option<DecisionOut>,
}

#[derive(Serialize, ToSchema)]
pub struct CandidatePage {
    pub items: Vec<CandidateOut>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct CandidateDetail {
    #[serde(flatten)]
    pub candidate: CandidateOut,
    pub synonyms: Vec<String>,
    pub prequels: Vec<i64>,
    pub trace: Vec<TraceLine>,
    pub evidence: Evidence,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Comma-separated decision states.
    pub state: Option<String>,
    pub rule: Option<i64>,
    pub catalog: Option<Catalog>,
    pub format: Option<String>,
    pub mapped: Option<bool>,
    /// Title search, ≤ 200 characters.
    pub q: Option<String>,
    /// Inclusive start-date bounds as `YYYYMMDD` (unknown parts `00`).
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub cursor: Option<String>,
    /// 1 – 500 (default 100).
    pub limit: Option<i64>,
}

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryAction {
    /// Add (or monitor the season) in Sonarr; add the movie in Radarr.
    Approve,
    /// Never propose again (until reset).
    Reject,
    /// Forget the decision; it is recomputed.
    Reset,
    /// Set the TVDB series (and season) by hand, or for a movie the TMDB movie. One id only.
    Map,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryActions {
    pub action: DiscoveryAction,
    /// 1 – 200 candidate ids.
    pub ids: Vec<i64>,
    /// `map` only.
    pub tvdb_id: Option<i64>,
    /// `map` only: 0 – 1000, or null if unknown.
    pub tvdb_season: Option<i64>,
    /// `map` of a movie only: the TMDB movie id.
    pub tmdb_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct DiscoveryActionResult {
    pub affected: Vec<i64>,
    /// Ids whose current state doesn't allow the action.
    pub skipped: Vec<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct ListStatus {
    pub name: String,
    pub entries: i64,
    pub fetched_at: i64,
    pub changed_at: i64,
    /// Content unchanged for 30 days: upstream may have stopped updating.
    pub stale: bool,
    pub loaded: bool,
}

#[derive(Serialize, ToSchema)]
pub struct LastRun {
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub outcome: Option<String>,
    pub report: Option<RunReport>,
}

#[derive(Serialize, ToSchema)]
pub struct DiscoveryStatus {
    pub enabled: bool,
    pub running: bool,
    pub next_run_at: Option<i64>,
    pub last_run: Option<LastRun>,
    pub sources: crate::discover::service::SourcesHealth,
    pub lists: Vec<ListStatus>,
    pub writes_last_24h: i64,
    pub max_adds_per_day: u32,
    /// Decisions per state.
    pub counts: BTreeMap<String, i64>,
}

#[derive(Serialize, ToSchema)]
pub struct IdName {
    pub id: i64,
    pub name: String,
}

/// Root folders, quality profiles and tags of a Sonarr or Radarr instance.
#[derive(Serialize, ToSchema)]
pub struct SonarrOptions {
    pub root_folders: Vec<String>,
    pub quality_profiles: Vec<IdName>,
    pub tags: Vec<IdName>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SuggestQuery {
    pub instance_id: i64,
}

// ---- helpers ---------------------------------------------------------------

/// What a `map` action points a candidate at.
enum MapTo {
    Tvdb(i64),
    Tmdb(i64),
}

async fn audit_action(
    st: &AppState,
    p: &Principal,
    action: &str,
    target: Option<String>,
    detail: serde_json::Value,
) -> Result<(), ApiError> {
    audit(&st.db, crate::now(), &p.actor(), action, target.as_deref(), detail).await?;
    Ok(())
}

fn rule_out(row: db::RuleRow, definition: RuleDef) -> RuleOut {
    RuleOut { id: row.id, position: row.position, definition, updated_at: row.updated_at }
}

/// The client of a Sonarr or Radarr instance a rule or lookup names, with the instance's `updated_at`.
async fn arr_instance(st: &AppState, instance_id: i64, kind: MainKind) -> Result<(ArrClient, i64), ApiError> {
    let (missing, wrong) = match kind {
        MainKind::Sonarr => {
            ("The Sonarr instance does not exist.", "Show rules and TVDB lookups need a Sonarr instance.")
        }
        MainKind::Radarr => {
            ("The Radarr instance does not exist.", "Movie rules and TMDB lookups need a Radarr instance.")
        }
    };
    let inst = lib_db::get_instance(&st.db, valid_id(instance_id)?).await?.ok_or(ApiError::invalid(missing))?;
    if MainKind::parse(&inst.kind) != Some(kind) {
        return Err(ApiError::invalid(wrong));
    }
    Ok((crate::hunt::sync::client_for(st.hunt.deps(), &inst).map_err(ApiError::internal)?, inst.updated_at))
}

async fn arr_client(st: &AppState, instance_id: i64, kind: MainKind) -> Result<ArrClient, ApiError> {
    Ok(arr_instance(st, instance_id, kind).await?.0)
}

/// Shape checks, then the destination against the live instance.
async fn validate_rule(st: &AppState, req: &RuleIn) -> Result<(), ApiError> {
    req.definition.validate().map_err(ApiError::invalid)?;
    if !(0..=1000).contains(&req.position) {
        return Err(ApiError::invalid("position must be 0 – 1000."));
    }
    let dest = req.definition.dest();
    let (client, stamp) = arr_instance(st, dest.instance_id, dest.kind).await?;
    let opts = sonarr::options(&client).await.map_err(|e| arr_error(&e))?;
    // The rule editor's next look at this instance need not wait for it again.
    st.discover.note_options(dest.instance_id, stamp, &opts);
    let movie = dest.kind == MainKind::Radarr;
    sonarr::check_dest(&dest, &opts).map_err(|code| match (code, movie) {
        ("root_folder_missing", false) => ApiError::invalid("The root folder does not exist in this Sonarr instance."),
        ("root_folder_missing", true) => ApiError::invalid("The root folder does not exist in this Radarr instance."),
        (_, false) => ApiError::invalid("The quality profile does not exist in this Sonarr instance."),
        (_, true) => ApiError::invalid("The quality profile does not exist in this Radarr instance."),
    })
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "A discovery rule with this name exists.")
}

fn candidate_out(c: &Candidate, row: Option<&ListRow>) -> CandidateOut {
    let mapping = row.and_then(|r| {
        r.confidence.as_ref().map(|conf| MappingOut {
            tvdb_id: r.tvdb_id,
            season: r.tvdb_season,
            tmdb_id: r.tmdb_id,
            via: r.via.clone().unwrap_or_default(),
            confidence: Confidence::parse(conf),
        })
    });
    let decision = row.and_then(|r| {
        let state = DState::parse(r.state.as_deref()?)?;
        let plan: Option<Plan> = r.plan_json.as_deref().and_then(|p| serde_json::from_str(p).ok());
        // One column holds the *arr's id; the plan says which *arr it is.
        let movie = matches!(plan, Some(Plan::AddMovie { .. }));
        Some(DecisionOut {
            state,
            reason: r.reason.clone(),
            rule_id: r.rule_id,
            instance_id: r.instance_id,
            plan,
            sonarr_series_id: r.sonarr_series_id.filter(|_| !movie),
            radarr_movie_id: r.sonarr_series_id.filter(|_| movie),
            warnings: r.warnings_json.as_deref().and_then(|w| serde_json::from_str(w).ok()).unwrap_or_default(),
            updated_at: r.updated_at,
            retry_at: r.retry_at.filter(|_| r.reason.is_some()),
        })
    });
    CandidateOut {
        anilist_id: c.anilist_id,
        title: c.title(),
        titles: Titles {
            romaji: c.title_romaji.clone(),
            english: c.title_english.clone(),
            native: c.title_native.clone(),
        },
        source: c.source,
        catalog: c.catalog,
        format: c.format,
        status: c.status,
        start: c.start,
        episodes: c.episodes,
        popularity: c.popularity,
        country: c.country.clone(),
        language: c.language.clone(),
        origin: c.origin.clone(),
        genres: c.genres.clone(),
        tags: c.tags.iter().filter(|t| !t.adult).cloned().collect(),
        studios: c.studios.clone(),
        is_sequel: c.is_sequel(),
        site_url: c.site_url.clone(),
        mal_id: c.mal_id,
        has_cover: c.cover_url.as_deref().is_some_and(cover_allowed) || movie_cover_wanted(c),
        mapping,
        decision,
    }
}

fn parse_cursor(raw: &str) -> Option<(i64, i64)> {
    let (a, b) = raw.split_once('.')?;
    Some((a.parse().ok().filter(|k| (0..=21_001_232).contains(k))?, b.parse().ok().filter(|i| *i > 0)?))
}

async fn load_candidate(st: &AppState, id: i64) -> Result<Candidate, ApiError> {
    db::get_candidate(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

// ---- settings and status ---------------------------------------------------

#[utoipa::path(get, path = "/api/v1/discovery/settings", tag = "discovery", operation_id = "discovery_get_settings", responses((status = 200, body = DiscoverySettings)))]
pub async fn get_settings(State(st): State<AppState>, _: Principal) -> Result<Json<DiscoverySettings>, ApiError> {
    Ok(Json(st.discover.settings().await?))
}

#[utoipa::path(
    patch, path = "/api/v1/discovery/settings", tag = "discovery", operation_id = "discovery_patch_settings", request_body = Object,
    responses((status = 200, body = DiscoverySettings), (status = 400, body = ErrorBody)),
)]
pub async fn patch_settings(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(patch): ApiJson<serde_json::Value>,
) -> Result<Json<DiscoverySettings>, ApiError> {
    // Read, merge and write as one step: two PATCHes of different fields at once (the page saves
    // a number on blur and a checkbox on click) would otherwise both read the old settings, and
    // the later write would undo the earlier one.
    static PATCHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let held = PATCHING.lock().await;
    let next = st.discover.settings().await?.patched(&patch).map_err(ApiError::invalid)?;
    db::put_settings(&st.db, &serde_json::to_string(&next).map_err(ApiError::internal)?).await?;
    drop(held);
    let fields: Vec<&String> = patch.as_object().map(|o| o.keys().collect()).unwrap_or_default();
    audit_action(&st, &principal, "discovery_settings_changed", None, json!({ "fields": fields })).await?;
    st.discover.emit("settings", None);
    st.discover.trigger(Control::Wake);
    Ok(Json(next))
}

#[utoipa::path(get, path = "/api/v1/discovery/status", tag = "discovery", operation_id = "discovery_status", responses((status = 200, body = DiscoveryStatus)))]
pub async fn status(State(st): State<AppState>, _: Principal) -> Result<Json<DiscoveryStatus>, ApiError> {
    let s = st.discover.settings().await?;
    let now = crate::now();
    let last_run = db::last_run(&st.db).await?.map(|r| LastRun {
        started_at: r.started_at,
        finished_at: r.finished_at,
        outcome: r.outcome,
        report: serde_json::from_str(&r.report_json).ok(),
    });
    let loaded = st.discover.list_entries();
    let lists = db::id_lists(&st.db)
        .await?
        .into_iter()
        .map(|l| ListStatus {
            loaded: ListName::ALL.iter().any(|n| n.as_str() == l.name && loaded.contains_key(n)),
            stale: now - l.changed_at > LIST_STALE_AFTER,
            name: l.name,
            entries: l.entries,
            fetched_at: l.fetched_at,
            changed_at: l.changed_at,
        })
        .collect();
    Ok(Json(DiscoveryStatus {
        enabled: s.discovery_enabled,
        running: st.discover.is_running(),
        next_run_at: st.discover.next_run_at(&s).await?,
        last_run,
        sources: st.discover.health(),
        lists,
        writes_last_24h: db::writes_since(&st.db, now - 86_400).await?,
        max_adds_per_day: s.max_adds_per_day,
        counts: db::state_counts(&st.db).await?.into_iter().collect(),
    }))
}

#[utoipa::path(
    post, path = "/api/v1/discovery/run", tag = "discovery", operation_id = "discovery_run_now",
    responses((status = 202), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn run_now(State(st): State<AppState>, principal: Principal) -> Result<StatusCode, ApiError> {
    if st.discover.is_running() {
        return Err(ApiError::new(StatusCode::CONFLICT, "run_in_progress", "A discovery run is already in progress."));
    }
    audit_action(&st, &principal, "discovery_run_requested", None, json!({})).await?;
    st.discover.trigger(Control::Run);
    Ok(StatusCode::ACCEPTED)
}

// ---- rules -----------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/discovery/rules", tag = "discovery", operation_id = "discovery_list_rules", responses((status = 200, body = [RuleOut])))]
pub async fn list_rules(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<RuleOut>>, ApiError> {
    Ok(Json(parse_rules(db::list_rules(&st.db).await?).into_iter().map(|(r, d)| rule_out(r, d)).collect()))
}

#[utoipa::path(
    post, path = "/api/v1/discovery/rules", tag = "discovery", operation_id = "discovery_create_rule", request_body = RuleIn,
    responses((status = 201, body = RuleOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn create_rule(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(mut req): ApiJson<RuleIn>,
) -> Result<(StatusCode, Json<RuleOut>), ApiError> {
    req.definition.name = req.definition.name.trim().to_owned();
    let full = || ApiError::invalid("At most 32 discovery rules can exist.");
    // Checked again by the insert: validating asks Sonarr, and another save can land meanwhile.
    if db::count_rules(&st.db).await? >= MAX_RULES as i64 {
        return Err(full());
    }
    validate_rule(&st, &req).await?;
    let json = serde_json::to_string(&req.definition).map_err(ApiError::internal)?;
    let id =
        match db::insert_rule_below(&st.db, req.position, &req.definition.name, &json, crate::now(), MAX_RULES as i64)
            .await?
        {
            Ok(id) => id,
            Err(db::NotInserted::NameTaken) => return Err(name_taken()),
            Err(db::NotInserted::Full) => return Err(full()),
        };
    audit_action(
        &st,
        &principal,
        "discovery_rule_created",
        Some(format!("discovery_rule:{id}")),
        json!({ "name": req.definition.name, "action": req.definition.action }),
    )
    .await?;
    st.discover.trigger(Control::Reevaluate);
    let row = db::get_rule(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((StatusCode::CREATED, Json(rule_out(row, req.definition))))
}

#[utoipa::path(
    get, path = "/api/v1/discovery/rules/{id}", tag = "discovery", operation_id = "discovery_get_rule", params(("id" = i64, Path)),
    responses((status = 200, body = RuleOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_rule(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<RuleOut>, ApiError> {
    let row = db::get_rule(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let (row, def) = parse_rules(vec![row]).pop().ok_or(ApiError::INTERNAL)?;
    Ok(Json(rule_out(row, def)))
}

#[utoipa::path(
    put, path = "/api/v1/discovery/rules/{id}", tag = "discovery", operation_id = "discovery_update_rule", params(("id" = i64, Path)), request_body = RuleIn,
    responses((status = 200, body = RuleOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_rule(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(mut req): ApiJson<RuleIn>,
) -> Result<Json<RuleOut>, ApiError> {
    let id = valid_id(id)?;
    db::get_rule(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    req.definition.name = req.definition.name.trim().to_owned();
    validate_rule(&st, &req).await?;
    let json = serde_json::to_string(&req.definition).map_err(ApiError::internal)?;
    // Validation asks Sonarr and takes seconds: the rule may have been deleted meanwhile.
    match db::update_rule(&st.db, id, req.position, &req.definition.name, &json, crate::now()).await? {
        Ok(()) => {}
        Err(db::NotUpdated::NameTaken) => return Err(name_taken()),
        Err(db::NotUpdated::Gone) => return Err(ApiError::NOT_FOUND),
    }
    audit_action(
        &st,
        &principal,
        "discovery_rule_updated",
        Some(format!("discovery_rule:{id}")),
        json!({ "name": req.definition.name, "action": req.definition.action }),
    )
    .await?;
    st.discover.trigger(Control::Reevaluate);
    let row = db::get_rule(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok(Json(rule_out(row, req.definition)))
}

#[utoipa::path(
    delete, path = "/api/v1/discovery/rules/{id}", tag = "discovery", operation_id = "discovery_delete_rule", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_rule(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::delete_rule(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit_action(&st, &principal, "discovery_rule_deleted", Some(format!("discovery_rule:{id}")), json!({})).await?;
    st.discover.trigger(Control::Reevaluate);
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post, path = "/api/v1/discovery/rules/preview", tag = "discovery", operation_id = "discovery_preview_rule", request_body = RulePreviewIn,
    responses((status = 200, body = RulePreview), (status = 400, body = ErrorBody)),
)]
pub async fn preview_rule(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<RulePreviewIn>,
) -> Result<Json<RulePreview>, ApiError> {
    req.definition.validate().map_err(ApiError::invalid)?;
    let s = st.discover.settings().await?;
    let (from, _) = window::window(crate::date::Date::today(), s.seasons_ahead, s.lookback_days);
    let candidates = db::candidates_since(&st.db, from).await?;
    let mappings = db::mappings(&st.db).await?;
    let def = &req.definition;
    let lib = def.sonarr.as_ref().and_then(|d| st.discover.cached_library(d.instance_id));
    let movies = def.radarr.as_ref().and_then(|d| st.discover.cached_movie_library(d.instance_id));
    let shows = if def.is_movie() { st.discover.cached_libraries() } else { vec![] };
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut samples = Vec::new();
    for c in candidates.iter().filter(|c| c.catalog == def.catalog) {
        let m = mapping_from_row(mappings.get(&c.anilist_id));
        let in_library = if def.is_movie() {
            m.tmdb_id.zip(movies.as_ref()).is_some_and(|(t, l)| l.has(t))
                || m.franchise_tvdb().is_some_and(|t| shows.iter().any(|l| l.has(t)))
        } else {
            m.tvdb_id.zip(lib.as_ref()).is_some_and(|(t, l)| l.has(t))
        };
        let result = match rules::evaluate(&req.definition.matcher, c, in_library) {
            Ok(()) => "match".to_owned(),
            Err(miss) => miss.to_owned(),
        };
        *counts.entry(result.clone()).or_default() += 1;
        if samples.len() < SAMPLES && result == "match" {
            samples.push(DiscoveryPreviewSample { anilist_id: c.anilist_id, title: c.title(), result });
        }
    }
    Ok(Json(RulePreview {
        // The candidates of this catalog, which are the ones counted.
        candidates: counts.values().sum(),
        counts: counts.into_iter().map(|(key, count)| DiscoveryCount { key, count }).collect(),
        samples,
        library_known: if def.is_movie() { movies.is_some() } else { lib.is_some() },
    }))
}

#[utoipa::path(
    get, path = "/api/v1/discovery/sonarr/{id}/options", tag = "discovery", operation_id = "discovery_sonarr_options", params(("id" = i64, Path)),
    responses((status = 200, body = SonarrOptions), (status = 400, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn sonarr_options(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<SonarrOptions>, ApiError> {
    arr_options(&st, id, MainKind::Sonarr).await
}

async fn arr_options(st: &AppState, id: i64, kind: MainKind) -> Result<Json<SonarrOptions>, ApiError> {
    let (client, stamp) = arr_instance(st, id, kind).await?;
    let o = st.discover.editor_options(id, stamp, &client).await.map_err(|e| arr_error(&e))?;
    let named = |v: Vec<(i64, String)>| v.into_iter().map(|(id, name)| IdName { id, name }).collect();
    Ok(Json(SonarrOptions {
        root_folders: o.root_folders,
        quality_profiles: named(o.quality_profiles),
        tags: named(o.tags),
    }))
}

#[utoipa::path(
    get, path = "/api/v1/discovery/radarr/{id}/options", tag = "discovery", operation_id = "discovery_radarr_options", params(("id" = i64, Path)),
    responses((status = 200, body = SonarrOptions), (status = 400, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn radarr_options(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<SonarrOptions>, ApiError> {
    arr_options(&st, id, MainKind::Radarr).await
}

// ---- candidates ------------------------------------------------------------

#[utoipa::path(
    get, path = "/api/v1/discovery/candidates", tag = "discovery", operation_id = "discovery_list_candidates", params(ListQuery),
    responses((status = 200, body = CandidatePage), (status = 400, body = ErrorBody)),
)]
pub async fn list_candidates(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ListQuery>,
) -> Result<Json<CandidatePage>, ApiError> {
    let limit = q.limit.unwrap_or(100);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1 – 500."));
    }
    let mut states = Vec::new();
    for s in q.state.as_deref().unwrap_or("").split(',').filter(|s| !s.is_empty()) {
        states.push(DState::parse(s).ok_or(ApiError::invalid("Unknown state."))?.as_str().to_owned());
    }
    if states.len() > DState::ALL.len() {
        return Err(ApiError::invalid("Too many states."));
    }
    let format = match q.format.as_deref() {
        None | Some("") => None,
        Some(f) => Some(Format::parse(f).ok_or(ApiError::invalid("Unknown format."))?.as_str().to_owned()),
    };
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.chars().count() > Q_MAX || t.chars().any(char::is_control)) {
        return Err(ApiError::invalid("q must be at most 200 characters without control characters."));
    }
    let bound = |v: Option<i64>| match v {
        Some(k) if !(0..=21_001_232).contains(&k) => Err(ApiError::invalid("from/to must be YYYYMMDD.")),
        other => Ok(other),
    };
    let after = match q.cursor.as_deref() {
        None | Some("") => None,
        Some(c) => Some(parse_cursor(c).ok_or(ApiError::invalid("The cursor is not valid."))?),
    };
    let filter = ListFilter {
        id: None,
        states,
        rule_id: q.rule.map(valid_id).transpose()?,
        catalog: q.catalog.map(Catalog::as_str),
        format,
        mapped: q.mapped,
        q: text.map(str::to_owned),
        start_from: bound(q.from)?,
        start_to: bound(q.to)?,
        after,
        limit: limit + 1,
    };
    let mut rows = db::list(&st.db, &filter).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let next_cursor = more.then(|| rows.last().map(|r| format!("{}.{}", r.start_key, r.anilist_id))).flatten();
    let items = rows
        .iter()
        .filter_map(|r| match serde_json::from_str::<Candidate>(&r.payload_json) {
            Ok(c) => Some(candidate_out(&c, Some(r))),
            Err(e) => {
                tracing::error!(anilist_id = r.anilist_id, error = %e, "stored candidate is unreadable");
                None
            }
        })
        .collect();
    Ok(Json(CandidatePage { items, next_cursor }))
}

#[utoipa::path(
    get, path = "/api/v1/discovery/candidates/{id}", tag = "discovery", operation_id = "discovery_get_candidate", params(("id" = i64, Path, description = "AniList id")),
    responses((status = 200, body = CandidateDetail), (status = 404, body = ErrorBody)),
)]
pub async fn get_candidate(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<CandidateDetail>, ApiError> {
    let c = load_candidate(&st, id).await?;
    let filter = ListFilter { id: Some(c.anilist_id), limit: 1, ..Default::default() };
    let row = db::list(&st.db, &filter).await?.pop();
    let decision = db::get_decision(&st.db, c.anilist_id).await?;
    let trace = decision.as_ref().and_then(|d| serde_json::from_str(&d.trace_json).ok()).unwrap_or_default();
    let evidence = mapping_from_row(db::get_mapping(&st.db, c.anilist_id).await?.as_ref()).evidence;
    Ok(Json(CandidateDetail {
        candidate: candidate_out(&c, row.as_ref()),
        synonyms: c.synonyms.clone(),
        prequels: c.prequels.clone(),
        trace,
        evidence,
    }))
}

/// A film listed by TMDB id has no poster from its source (Wikidata's images are not posters): the
/// cover route asks Radarr for one on first use, so the list shows a cover slot and the route says
/// whether there is one.
fn movie_cover_wanted(c: &Candidate) -> bool {
    c.catalog == Catalog::Movies && c.listed_tmdb.is_some()
}

/// `image/{jpeg,png,webp}` by magic number.
pub(super) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[utoipa::path(
    get, path = "/api/v1/discovery/candidates/{id}/cover", tag = "discovery", operation_id = "discovery_candidate_cover", params(("id" = i64, Path, description = "AniList id")),
    responses((status = 200, content_type = "image/jpeg"), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn candidate_cover(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let c = load_candidate(&st, id).await?;
    // Only https URLs on the fixed image hosts are ever fetched.
    let mut url = c.cover_url.clone().filter(|u| cover_allowed(u));
    if url.is_none() && movie_cover_wanted(&c) {
        url = st.discover.movie_cover(&c).await;
    }
    let url = url.ok_or(ApiError::NOT_FOUND)?;
    let url = reqwest::Url::parse(&url).map_err(|_| ApiError::NOT_FOUND)?;
    let bad_gateway = || ApiError::new(StatusCode::BAD_GATEWAY, "source_unavailable", "The cover could not be loaded.");
    let resp = net::send(st.discover.http(), reqwest::Method::GET, url, None, None, COVER_CAP, REQUEST_TIMEOUT)
        .await
        .map_err(|e| {
        tracing::info!(error = %e, "cover fetch failed");
        bad_gateway()
    })?;
    let content_type = image_type(&resp.body).ok_or_else(bad_gateway)?;
    // Each answer costs a round trip to the image host, and a cover hardly ever changes: an expired
    // copy still shows at once while the browser renews it behind it.
    let cache = "private, max-age=86400, stale-while-revalidate=2592000";
    Ok(([(CONTENT_TYPE, content_type), (CACHE_CONTROL, cache)], resp.body).into_response())
}

#[utoipa::path(
    get, path = "/api/v1/discovery/candidates/{id}/tvdb-suggestions", tag = "discovery", operation_id = "discovery_tvdb_suggestions",
    params(("id" = i64, Path, description = "AniList id"), SuggestQuery),
    responses((status = 200, body = [Suggestion]), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn tvdb_suggestions(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<SuggestQuery>,
) -> Result<Json<Vec<Suggestion>>, ApiError> {
    let c = load_candidate(&st, id).await?;
    let client = arr_client(&st, q.instance_id, MainKind::Sonarr).await?;
    suggest_gate(&st)?;
    let lib = st.discover.cached_library(q.instance_id);
    let found = sonarr::suggestions(&client, &suggest_term(&c), lib.as_deref()).await.map_err(|e| arr_error(&e))?;
    Ok(Json(found))
}

fn suggest_gate(st: &AppState) -> Result<(), ApiError> {
    if st.discover.suggest_allowed() {
        return Ok(());
    }
    Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_requests", "Wait a second between lookups."))
}

fn suggest_term(c: &Candidate) -> String {
    c.title_english.clone().or(c.title_romaji.clone()).unwrap_or_else(|| c.title()).chars().take(200).collect()
}

#[utoipa::path(
    get, path = "/api/v1/discovery/candidates/{id}/tmdb-suggestions", tag = "discovery", operation_id = "discovery_tmdb_suggestions",
    params(("id" = i64, Path, description = "AniList id"), SuggestQuery),
    responses((status = 200, body = [MovieSuggestion]), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn tmdb_suggestions(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<SuggestQuery>,
) -> Result<Json<Vec<MovieSuggestion>>, ApiError> {
    let c = load_candidate(&st, id).await?;
    let client = arr_client(&st, q.instance_id, MainKind::Radarr).await?;
    suggest_gate(&st)?;
    let lib = st.discover.cached_movie_library(q.instance_id);
    let found = radarr::suggestions(&client, &suggest_term(&c), lib.as_deref()).await.map_err(|e| arr_error(&e))?;
    Ok(Json(found))
}

#[utoipa::path(
    post, path = "/api/v1/discovery/actions", tag = "discovery", operation_id = "discovery_actions", request_body = DiscoveryActions,
    responses((status = 200, body = DiscoveryActionResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn actions(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<DiscoveryActions>,
) -> Result<Json<DiscoveryActionResult>, ApiError> {
    if req.ids.is_empty()
        || req.ids.len() > MAX_ACTION_IDS
        || req.ids.iter().any(|&i| !(1..=CANDIDATE_ID_MAX).contains(&i))
    {
        return Err(ApiError::invalid("ids must hold 1–200 candidate ids."));
    }
    if req.action != DiscoveryAction::Map
        && (req.tvdb_id.is_some() || req.tvdb_season.is_some() || req.tmdb_id.is_some())
    {
        return Err(ApiError::invalid("tvdb_id, tvdb_season and tmdb_id are for `map` only."));
    }
    let mut ids = req.ids.clone();
    ids.sort_unstable();
    ids.dedup();
    let actor = principal.actor();
    let now = crate::now();
    let (affected, name, control) = match req.action {
        DiscoveryAction::Approve => {
            // Conflicts have no plan: they need `map` first.
            let decisions = db::decisions(&st.db).await?;
            let plannable: Vec<i64> = ids
                .iter()
                .copied()
                .filter(|id| decisions.get(id).is_some_and(|d| d.plan_json.is_some() || d.state == "failed"))
                .collect();
            let moved = db::transition(&st.db, &plannable, &["proposed", "failed"], "approved", &actor, now).await?;
            (moved, "discovery_approved", Control::Act)
        }
        DiscoveryAction::Reject => {
            let from = ["pending", "filtered_out", "unmapped", "expired", "skipped", "proposed", "approved", "failed"];
            (db::transition(&st.db, &ids, &from, "rejected", &actor, now).await?, "discovery_rejected", Control::Wake)
        }
        DiscoveryAction::Reset => {
            let from = [
                "filtered_out",
                "unmapped",
                "expired",
                "skipped",
                "proposed",
                "rejected",
                "failed",
                "added",
                "season_monitored",
            ];
            (db::transition(&st.db, &ids, &from, "pending", &actor, now).await?, "discovery_reset", Control::Reevaluate)
        }
        DiscoveryAction::Map => {
            let [id] = ids.as_slice() else { return Err(ApiError::invalid("map takes exactly one id.")) };
            let valid = |v: Option<i64>| v.filter(|t| (1..=i64::from(i32::MAX)).contains(t));
            // Shape first, then the candidate: a show maps to TVDB, a movie to TMDB.
            let target = match (req.tvdb_id, req.tmdb_id) {
                (Some(_), None) => {
                    let tvdb = valid(req.tvdb_id).ok_or(ApiError::invalid("tvdb_id must be a positive id."))?;
                    if req.tvdb_season.is_some_and(|s| !(0..=1000).contains(&s)) {
                        return Err(ApiError::invalid("tvdb_season must be 0 – 1000."));
                    }
                    MapTo::Tvdb(tvdb)
                }
                (None, Some(_)) if req.tvdb_season.is_none() => {
                    MapTo::Tmdb(valid(req.tmdb_id).ok_or(ApiError::invalid("tmdb_id must be a positive id."))?)
                }
                _ => {
                    return Err(ApiError::invalid(
                        "map takes tvdb_id (and tvdb_season) for a show, or tmdb_id for a movie.",
                    ));
                }
            };
            let c = load_candidate(&st, *id).await?;
            // Being added or already in Sonarr or Radarr: a new mapping would change nothing there
            // and the show is never planned again, so say so instead of storing it.
            let state = db::get_decision(&st.db, *id).await?.map(|d| d.state);
            if state.as_deref().is_some_and(|s| matches!(s, "adding" | "added" | "season_monitored")) {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "already_added",
                    "This title is already in Sonarr or Radarr. Reset it first to map it again.",
                ));
            }
            match (target, c.format == Format::Movie) {
                (MapTo::Tvdb(tvdb), false) => {
                    db::set_manual_mapping(&st.db, *id, tvdb, req.tvdb_season, &actor, now).await?
                }
                (MapTo::Tmdb(tmdb), true) => db::set_manual_movie_mapping(&st.db, *id, tmdb, &actor, now).await?,
                (MapTo::Tvdb(_), true) => return Err(ApiError::invalid("A movie maps to a TMDB movie: send tmdb_id.")),
                (MapTo::Tmdb(_), false) => return Err(ApiError::invalid("Only movies map to TMDB: send tvdb_id.")),
            }
            let from = ["pending", "filtered_out", "unmapped", "expired", "skipped", "proposed", "failed", "rejected"];
            db::transition(&st.db, &[*id], &from, "pending", &actor, now).await?;
            (vec![*id], "discovery_mapped", Control::Reevaluate)
        }
    };
    let skipped: Vec<i64> = ids.iter().copied().filter(|i| !affected.contains(i)).collect();
    if !affected.is_empty() {
        let detail =
            json!({ "ids": affected, "tvdb_id": req.tvdb_id, "tvdb_season": req.tvdb_season, "tmdb_id": req.tmdb_id });
        audit_action(&st, &principal, name, None, detail).await?;
        st.discover.emit("decisions", None);
        st.discover.trigger(control);
    }
    Ok(Json(DiscoveryActionResult { affected, skipped }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_and_images() {
        assert_eq!(parse_cursor("20270100.5"), Some((20270100, 5)));
        for bad in ["", "1", "x.1", "1.0", "-1.2", "99999999999.1"] {
            assert_eq!(parse_cursor(bad), None, "{bad}");
        }
        assert_eq!(image_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(image_type(b"<svg onload=alert(1)>"), None);
    }
}
