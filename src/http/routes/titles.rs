//! `/titles`: the library's titles in other languages, the user's own aliases and blocks, the sources' state
//! and the renaming report (docs/specs/language-titles.md §8).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::titles as db;
use crate::http::auth::Principal;
use crate::http::routes::targets::LanguageOut;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::settings::InstanceSettings;
use crate::titles::index::{Ctx, Verdict, Why};
use crate::titles::lang::{LANGUAGES, Langs};
use crate::titles::library::clean_title;
use crate::titles::normalize::{self, Scratch};

const MAX_RELEASE_TITLE: usize = 512;
const MAX_QUERY: usize = 100;

#[derive(Serialize, ToSchema)]
pub struct TitleItem {
    pub id: i64,
    pub instance_id: i64,
    /// `movie` or `series`.
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<i64>,
    /// How many alternative titles in the instance's languages are known (the original-language
    /// title is not counted): the ones its dialog lists.
    pub alias_count: i64,
    /// The best alternative title: the user's own, else an official one (German first).
    pub best_title: Option<String>,
    /// `resolved` (has an alternative title) or `gap`.
    pub status: &'static str,
}

impl From<db::MediaListRow> for TitleItem {
    fn from(r: db::MediaListRow) -> Self {
        Self {
            status: if r.alias_count > 0 { "resolved" } else { "gap" },
            id: r.id,
            instance_id: r.instance_id,
            kind: r.kind,
            title: r.title,
            year: r.year,
            tvdb_id: r.tvdb_id,
            tmdb_id: r.tmdb_id,
            imdb_id: r.imdb_id,
            alias_count: r.alias_count,
            best_title: r.best,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct TitleList {
    pub total: i64,
    pub items: Vec<TitleItem>,
}

#[derive(Deserialize, IntoParams)]
pub struct ListQuery {
    pub instance_id: Option<i64>,
    /// Matches the title or any alias.
    pub q: Option<String>,
    /// `resolved`, `gap` or `ambiguous` (shares a title with another item of its instance).
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[utoipa::path(
    get, path = "/api/v1/titles", tag = "titles", params(ListQuery),
    responses((status = 200, body = TitleList), (status = 400, body = ErrorBody)),
)]
pub async fn list_titles(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ListQuery>,
) -> Result<Json<TitleList>, ApiError> {
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.chars().count() > MAX_QUERY || t.chars().any(char::is_control)) {
        return Err(ApiError::invalid("The search text is too long."));
    }
    let shared;
    let status = match q.status.as_deref() {
        None => None,
        Some("resolved") => Some(db::TitleStatus::Resolved),
        Some("gap") => Some(db::TitleStatus::Gap),
        Some("ambiguous") => {
            shared = st.titles.snapshot().index.sharing_a_title();
            Some(db::TitleStatus::Ambiguous(&shared))
        }
        Some(_) => return Err(ApiError::invalid("The status must be resolved, gap or ambiguous.")),
    };
    let limit = q.limit.unwrap_or(50);
    let offset = q.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || !(0..=1_000_000).contains(&offset) {
        return Err(ApiError::invalid("The limit must be 1 – 200 and the offset 0 or more."));
    }
    let langs = instance_langs(&st).await?;
    let (rows, total) = match (&status, text) {
        // A write a user just made has to show, so a running pass gets no leeway here.
        (Some(status), None) => {
            db::page_by_status(&judged(&st, &langs, false).await?, q.instance_id, status, limit, offset)
        }
        (status, text) => db::list_media(&st.db, &langs, q.instance_id, text, status.as_ref(), limit, offset).await?,
    };
    Ok(Json(TitleList { total, items: rows.into_iter().map(Into::into).collect() }))
}

/// Every item with its alias counts, kept while the aliases and the languages stay the same.
async fn judged(
    st: &AppState,
    langs: &HashMap<i64, Langs>,
    passing: bool,
) -> Result<std::sync::Arc<Vec<db::MediaListRow>>, ApiError> {
    let mut asked: Vec<(i64, Langs)> = langs.iter().map(|(id, l)| (*id, *l)).collect();
    asked.sort_by_key(|(id, _)| *id);
    let key = (db::coverage_version(&st.db).await?, asked);
    Ok(st.counts.judged(key, passing, db::judged_media(&st.db, langs)).await?)
}

/// The languages each instance asks for, which decide what an item's counts include.
async fn instance_langs(st: &AppState) -> Result<HashMap<i64, Langs>, ApiError> {
    Ok(crate::db::library::list_instances(&st.db)
        .await?
        .into_iter()
        .map(|i| (i.id, Langs::from_settings(&InstanceSettings::from_db(&i.settings_json))))
        .collect())
}

#[derive(Serialize, ToSchema)]
pub struct AliasOut {
    pub id: i64,
    pub title: String,
    /// `arr`, `imdb`, `wikidata` or `manual`.
    pub source: String,
    /// `official`, `alternative` or `original`.
    pub role: String,
    pub region: Option<String>,
    /// A block the user set: this title is not used, whichever source has it.
    pub blocked: bool,
}

#[derive(Serialize, ToSchema)]
pub struct TitleDetail {
    #[serde(flatten)]
    pub item: TitleItem,
    pub aliases: Vec<AliasOut>,
}

async fn detail(st: &AppState, id: i64) -> Result<TitleDetail, ApiError> {
    let mut row = db::get_media(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let inst = crate::db::library::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let langs = Langs::from_settings(&InstanceSettings::from_db(&inst.settings_json));
    let aliases = db::aliases_of(&st.db, row.id, langs).await?;
    (row.alias_count, row.best) = db::summarize(&aliases);
    let aliases = aliases
        .into_iter()
        .map(|a| AliasOut {
            id: a.id,
            title: a.title,
            source: a.source,
            role: a.role,
            region: a.region,
            blocked: a.blocked,
        })
        .collect();
    Ok(TitleDetail { item: row.into(), aliases })
}

#[utoipa::path(
    get, path = "/api/v1/titles/{id}", tag = "titles", params(("id" = i64, Path)),
    responses((status = 200, body = TitleDetail), (status = 404, body = ErrorBody)),
)]
pub async fn get_title(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<TitleDetail>, ApiError> {
    Ok(Json(detail(&st, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AliasIn {
    pub title: String,
}

#[utoipa::path(
    post, path = "/api/v1/titles/{id}/aliases", tag = "titles", params(("id" = i64, Path)), request_body = AliasIn,
    responses((status = 200, body = TitleDetail), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn add_alias(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<AliasIn>,
) -> Result<Json<TitleDetail>, ApiError> {
    let id = valid_id(id)?;
    db::get_media(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let title = clean_title(&req.title).ok_or_else(|| ApiError::invalid("The title must be 1 – 200 characters."))?;
    if !normalize::normalize(&title).is_some_and(|n| normalize::usable(&n)) {
        return Err(ApiError::invalid("The title is too short or too generic to match releases safely."));
    }
    if db::add_manual_alias(&st.db, id, &title, crate::now()).await? == db::Added::TooMany {
        return Err(ApiError::invalid(
            "An item may have at most 64 aliases and blocks of its own, and all items 5000 together.",
        ));
    }
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), "title_alias_added", None, json!({ "media": id }))
        .await?;
    crate::titles::changed();
    Ok(Json(detail(&st, id).await?))
}

#[utoipa::path(
    delete, path = "/api/v1/titles/{id}/aliases/{alias_id}", tag = "titles",
    params(("id" = i64, Path), ("alias_id" = i64, Path)),
    responses((status = 200, body = TitleDetail), (status = 404, body = ErrorBody)),
)]
pub async fn remove_alias(
    State(st): State<AppState>,
    principal: Principal,
    Path((id, alias_id)): Path<(i64, i64)>,
) -> Result<Json<TitleDetail>, ApiError> {
    let (id, alias_id) = (valid_id(id)?, valid_id(alias_id)?);
    match db::remove_alias(&st.db, id, alias_id, crate::now()).await? {
        db::Removed::NotFound => return Err(ApiError::NOT_FOUND),
        db::Removed::TooMany => {
            return Err(ApiError::invalid(
                "An item may have at most 64 aliases and blocks of its own, and all items 5000 together.",
            ));
        }
        db::Removed::Deleted | db::Removed::Blocked => {}
    }
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "title_alias_removed",
        None,
        json!({ "media": id, "alias": alias_id }),
    )
    .await?;
    crate::titles::changed();
    Ok(Json(detail(&st, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MatchIn {
    pub instance_id: i64,
    pub release_title: String,
    /// Match as an id search for this item would (only it may be renamed to).
    pub media_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct MatchOut {
    /// `none`, `own` (already the title the *arr expects), `rename` or `skipped`.
    pub result: &'static str,
    pub media_id: Option<i64>,
    pub item_title: Option<String>,
    /// The key the release matched under.
    pub key: Option<String>,
    pub renamed: Option<String>,
    /// Why a match was refused: `ambiguous`, `other_item`, `year_mismatch`, `year_missing` or `season_title`.
    pub reason: Option<&'static str>,
    /// What the proxy would do with this instance's current setting.
    pub rewrite: crate::settings::TitleRewrite,
}

#[utoipa::path(
    post, path = "/api/v1/titles/match", tag = "titles", request_body = MatchIn,
    responses((status = 200, body = MatchOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn match_release(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<MatchIn>,
) -> Result<Json<MatchOut>, ApiError> {
    let name = req.release_title.trim();
    if name.is_empty() || name.chars().count() > MAX_RELEASE_TITLE || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("The release title must be 1 – 512 characters."));
    }
    let snap = st.titles.snapshot();
    let inst = snap.instances.get(&req.instance_id).ok_or_else(|| {
        ApiError::new(StatusCode::CONFLICT, "titles_disabled", "Language titles are off for this instance.")
    })?;
    let searched = match req.media_id {
        Some(m) => Some(
            snap.index
                .by_media_id(valid_id(m)?)
                .ok_or_else(|| ApiError::invalid("That item is not in this instance's title index."))?,
        ),
        None => None,
    };
    let mut sc = Scratch::default();
    let verdict = snap.index.find(req.instance_id, name, Ctx { searched }, &mut sc);
    let out = |result, item: Option<u32>, key: Option<String>, renamed, reason: Option<Why>| {
        let data = item.map(|i| snap.index.item(i));
        MatchOut {
            result,
            media_id: data.map(|d| d.media_id),
            item_title: data.map(|d| d.expected.clone()),
            key,
            renamed,
            reason: reason.map(Why::as_str),
            rewrite: inst.rewrite,
        }
    };
    Ok(Json(match verdict {
        Verdict::NoMatch => out("none", None, None, None, None),
        Verdict::Own { item } => out("own", Some(item), None, None, None),
        Verdict::Rename { item, orig_start, orig_end, key } => {
            let renamed = snap.index.renamed(name, item, orig_start, orig_end);
            out("rename", Some(item), Some(key), Some(renamed), None)
        }
        Verdict::Skip { item, why } => out("skipped", item, None, None, Some(why)),
    }))
}

#[derive(Serialize, ToSchema)]
pub struct SourceOut {
    /// `imdb` or `wikidata`.
    pub source: String,
    /// `never`, `ok` or `error`.
    pub status: String,
    pub last_pass_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    /// A stable code, never a URL or a response body.
    pub last_error: Option<String>,
    pub rows_kept: i64,
    pub running: bool,
}

#[derive(Serialize, ToSchema)]
pub struct SourcesOut {
    pub sources: Vec<SourceOut>,
    /// Items stored, and how many have an alternative title.
    pub items: i64,
    pub resolved: i64,
    /// Items in the live index (instances that switched titles on).
    pub indexed: i64,
}

/// The languages titles can be kept in (instance setting `titles_languages`), by name.
#[utoipa::path(get, path = "/api/v1/titles/languages", tag = "titles", responses((status = 200, body = [LanguageOut])))]
pub async fn title_languages(_: Principal) -> Json<Vec<LanguageOut>> {
    let mut out: Vec<LanguageOut> =
        LANGUAGES.iter().map(|l| LanguageOut { code: l.code.to_owned(), name: l.name.to_owned() }).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Json(out)
}

#[utoipa::path(get, path = "/api/v1/titles/sources", tag = "titles", responses((status = 200, body = SourcesOut)))]
pub async fn title_sources(State(st): State<AppState>, _: Principal) -> Result<Json<SourcesOut>, ApiError> {
    let mut sources = Vec::new();
    for name in ["imdb", "wikidata"] {
        let s = db::source_state(&st.db, name).await?;
        sources.push(SourceOut {
            running: st.titles.pass_running(name == "wikidata"),
            source: s.source,
            status: s.status,
            last_pass_at: s.last_pass_at,
            last_ok_at: s.last_ok_at,
            last_error: s.last_error,
            rows_kept: s.rows_kept,
        });
    }
    let passing = sources.iter().any(|s| s.running);
    let all = judged(&st, &instance_langs(&st).await?, passing).await?;
    let (items, resolved) = (all.len() as i64, all.iter().filter(|m| m.alias_count > 0).count() as i64);
    Ok(Json(SourcesOut { sources, items, resolved, indexed: st.titles.snapshot().index.len() as i64 }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RefreshIn {
    /// `imdb` or `wikidata`.
    pub source: String,
}

#[utoipa::path(
    post, path = "/api/v1/titles/refresh", tag = "titles", request_body = RefreshIn,
    responses((status = 202), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn refresh_titles(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<RefreshIn>,
) -> Result<StatusCode, ApiError> {
    if !["imdb", "wikidata"].contains(&req.source.as_str()) {
        return Err(ApiError::invalid("The source must be imdb or wikidata."));
    }
    let wikidata = req.source == "wikidata";
    if st.titles.pass_running(wikidata) {
        return Err(ApiError::new(StatusCode::CONFLICT, "running", "A pass is already running."));
    }
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "titles_refresh",
        None,
        json!({ "source": req.source }),
    )
    .await?;
    let titles = st.titles.clone();
    tokio::spawn(async move { if wikidata { titles.refresh_wikidata().await } else { titles.refresh_imdb().await } });
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize, IntoParams)]
pub struct StatsQuery {
    pub instance_id: Option<i64>,
    /// 1 – 365, default 30.
    pub days: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct StatDay {
    /// Days since 1970-01-01 (UTC).
    pub day: i64,
    pub instance_id: i64,
    /// Searches that also ran text searches.
    pub expanded: i64,
    pub extra_queries: i64,
    pub renamed: i64,
    /// Renames `log` mode only counted.
    pub would_rename: i64,
    /// Releases a title matched but two library items share it.
    pub ambiguous: i64,
}

#[utoipa::path(
    get, path = "/api/v1/titles/stats", tag = "titles", params(StatsQuery),
    responses((status = 200, body = Vec<StatDay>), (status = 400, body = ErrorBody)),
)]
pub async fn title_stats(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<StatsQuery>,
) -> Result<Json<Vec<StatDay>>, ApiError> {
    let days = q.days.unwrap_or(30);
    if !(1..=365).contains(&days) {
        return Err(ApiError::invalid("The days must be 1 – 365."));
    }
    st.flush_titles_for_read().await;
    let from = crate::db::indexers::day_of(crate::now()) - days + 1;
    let rows = db::stats(&st.db, from, q.instance_id).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| StatDay {
                day: r.day,
                instance_id: r.instance_id,
                expanded: r.expanded,
                extra_queries: r.extra_queries,
                renamed: r.renamed,
                would_rename: r.would_rename,
                ambiguous: r.ambiguous,
            })
            .collect(),
    ))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct RenameQuery {
    pub instance_id: Option<i64>,
    /// Only renames of this title (`media_id`).
    pub media_id: Option<i64>,
    /// `true`: only renames that were made; `false`: only the ones `log` mode would make.
    pub applied: Option<bool>,
    /// Only renames whose original or new name holds this text (1–200 characters).
    pub q: Option<String>,
    /// Only renames older than this id: pass the last row's `id`.
    pub before: Option<i64>,
    /// 1–500, default 200.
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct RenameOut {
    pub id: i64,
    pub at: i64,
    pub instance_id: i64,
    pub media_id: Option<i64>,
    /// False for `log` mode: nothing was changed.
    pub applied: bool,
    pub original: String,
    pub renamed: String,
}

#[utoipa::path(
    get, path = "/api/v1/titles/renames", tag = "titles", params(RenameQuery),
    responses((status = 200, body = Vec<RenameOut>), (status = 400, body = ErrorBody)),
)]
pub async fn title_renames(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<RenameQuery>,
) -> Result<Json<Vec<RenameOut>>, ApiError> {
    let limit = q.limit.unwrap_or(200);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–500."));
    }
    if [q.instance_id, q.media_id, q.before].into_iter().flatten().any(|id| id < 1) {
        return Err(ApiError::invalid("instance_id, media_id and before must be ids."));
    }
    let text = q.q.as_deref().map(str::trim);
    if text.is_some_and(|t| t.is_empty() || t.chars().count() > 200 || t.chars().any(char::is_control)) {
        return Err(ApiError::invalid("q must be 1–200 characters of text."));
    }
    st.flush_titles_for_read().await;
    let filter = db::RenameFilter {
        instance_id: q.instance_id,
        media_id: q.media_id,
        applied: q.applied,
        text,
        before: q.before,
    };
    let rows = db::rename_log(&st.db, &filter, limit).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| RenameOut {
                id: r.id,
                at: r.at,
                instance_id: r.instance_id,
                media_id: r.media_id,
                applied: r.applied,
                original: r.original,
                renamed: r.renamed,
            })
            .collect(),
    ))
}

// ---- what the extra searches bring (language-titles spec §7.3) -----------------------------------

#[derive(Deserialize, IntoParams)]
pub struct YieldQuery {
    pub instance_id: Option<i64>,
    /// 1 – 90, default 30.
    pub days: Option<i64>,
}

/// One link (instance and indexer) and the source of the title searched for.
#[derive(Serialize, ToSchema)]
pub struct TitleYieldRow {
    pub instance_id: i64,
    pub instance: String,
    pub indexer_id: i64,
    pub indexer: String,
    /// `library` (the *arr's own title), `arr`, `imdb`, `wikidata` or `manual`.
    pub source: String,
    /// Extra searches run.
    pub queries: i64,
    /// Releases they brought that the *arr's own search did not.
    pub fresh: i64,
    /// Of those, sent on after the release filter.
    pub sent: i64,
    /// Of those, grabbed by the *arr.
    pub grabs: i64,
    /// Stopped now: its source is switched off, or trimming found it never paid off here.
    pub stopped: bool,
}

/// The switches on the extra searches by what they bring.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TitleYieldSettings {
    /// Stop the extra searches of a source on a link where it never paid off. Off by default.
    pub trim: bool,
    /// Extra searches a source on a link must have run before it can be stopped (20 – 100000).
    pub min_queries: i64,
    /// Releases grabbed below which it counts as never paying off (1 – 1000).
    pub min_grabs: i64,
    /// Days the numbers cover (7 – 90).
    pub window_days: i64,
    /// Sources whose extra searches never run: any of `library`, `arr`, `imdb`, `wikidata`, `manual`.
    pub off_sources: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct TitleYield {
    /// The days the rows cover.
    pub days: i64,
    pub settings: TitleYieldSettings,
    pub rows: Vec<TitleYieldRow>,
}

fn yield_settings_out(s: db::YieldSettings) -> TitleYieldSettings {
    TitleYieldSettings {
        trim: s.trim,
        min_queries: s.min_queries,
        min_grabs: s.min_grabs,
        window_days: s.window_days,
        off_sources: s.off_sources,
    }
}

/// What the extra searches of language titles brought, per link and title source.
#[utoipa::path(
    get, path = "/api/v1/titles/yield", tag = "titles", params(YieldQuery),
    responses((status = 200, body = TitleYield), (status = 400, body = ErrorBody)),
)]
pub async fn title_yield(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<YieldQuery>,
) -> Result<Json<TitleYield>, ApiError> {
    let days = q.days.unwrap_or(30);
    if !(1..=90).contains(&days) {
        return Err(ApiError::invalid("The days must be 1 – 90."));
    }
    st.flush_titles_for_read().await;
    let from = crate::db::indexers::day_of(crate::now()) - days + 1;
    let rows = db::yield_rows(&st.db, from, q.instance_id).await?;
    let instances: HashMap<i64, String> =
        crate::db::library::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let indexers: HashMap<i64, String> =
        crate::db::indexers::list(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let (settings, trimmed) = st.titles.trimmed();
    let stopped = |instance: i64, indexer: i64, source: &str| {
        settings.off_sources.iter().any(|s| s == source)
            || (settings.trim && trimmed.iter().any(|(i, x, s)| (*i, *x, s.as_str()) == (instance, indexer, source)))
    };
    Ok(Json(TitleYield {
        days,
        rows: rows
            .into_iter()
            .map(|r| TitleYieldRow {
                instance: instances.get(&r.instance_id).cloned().unwrap_or_default(),
                indexer: indexers.get(&r.indexer_id).cloned().unwrap_or_default(),
                stopped: stopped(r.instance_id, r.indexer_id, &r.source),
                instance_id: r.instance_id,
                indexer_id: r.indexer_id,
                source: r.source,
                queries: r.queries,
                fresh: r.fresh,
                sent: r.sent,
                grabs: r.grabs,
            })
            .collect(),
        settings: yield_settings_out(settings),
    }))
}

/// Change the switches on the extra searches.
#[utoipa::path(
    put, path = "/api/v1/titles/yield/settings", tag = "titles", request_body = TitleYieldSettings,
    responses((status = 200, body = TitleYieldSettings), (status = 400, body = ErrorBody)),
)]
pub async fn put_title_yield_settings(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<TitleYieldSettings>,
) -> Result<Json<TitleYieldSettings>, ApiError> {
    if !(20..=100_000).contains(&req.min_queries) || !(1..=1000).contains(&req.min_grabs) {
        return Err(ApiError::invalid("Searches before stopping is 20 – 100000, releases grabbed 1 – 1000."));
    }
    if !(7..=90).contains(&req.window_days) {
        return Err(ApiError::invalid("The window is 7 – 90 days."));
    }
    if req.off_sources.len() > db::YIELD_SOURCES.len()
        || req.off_sources.iter().any(|s| !db::YIELD_SOURCES.contains(&s.as_str()))
    {
        return Err(ApiError::invalid("A source is library, arr, imdb, wikidata or manual."));
    }
    let mut off = req.off_sources.clone();
    off.sort();
    off.dedup();
    let settings = db::YieldSettings {
        trim: req.trim,
        min_queries: req.min_queries,
        min_grabs: req.min_grabs,
        window_days: req.window_days,
        off_sources: off,
    };
    db::set_yield_settings(&st.db, &settings).await?;
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "title_yield_settings",
        None,
        json!({ "trim": settings.trim, "off_sources": settings.off_sources }),
    )
    .await?;
    st.titles.refresh_trim().await?;
    Ok(Json(yield_settings_out(settings)))
}
