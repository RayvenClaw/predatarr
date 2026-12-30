//! `/instances/{id}/release-filter`: what the release filter did for an instance, what it could
//! not judge, what it judges with, and why it judges one release as it does
//! (docs/specs/release-filter.md §8).

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::arr::MainKind;
use crate::db::indexers as idx_db;
use crate::db::library as lib_db;
use crate::filter::diag;
use crate::filter::judge::{self, Doubt, FileFacts, Placement, Verdict};
use crate::filter::service::{Feed, Removal};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::indexers::params::Query as TorznabQuery;
use crate::rules::Tri;
use crate::settings::{FilterMode, InstanceSettings};
use crate::titles::Titles;
use crate::titles::index::{Ctx as TitleCtx, Verdict as TitleVerdict};
use crate::titles::normalize::Scratch;

#[derive(Deserialize, IntoParams)]
pub struct ReportQuery {
    /// Days of counters, 1 – 90 (default 30).
    pub days: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct FilterDay {
    /// UTC day number (Unix seconds / 86 400).
    pub day: i64,
    pub judged: i64,
    /// Removed, or in `log` mode would have been.
    pub removed: i64,
    /// Kept because something could not be judged for sure.
    pub kept_unknown: i64,
    /// Kept by the RSS guards (never empty, oldest release stays).
    pub kept_guard: i64,
    pub quality_not_allowed: i64,
    pub below_min_format_score: i64,
    pub not_an_upgrade: i64,
    pub size_limit: i64,
    pub release_profile: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Unsupported {
    pub implementation: String,
    pub count: usize,
}

/// What the filter works with for this instance.
#[derive(Serialize, ToSchema)]
pub struct FilterEngine {
    pub profiles: usize,
    /// Profiles used by an item: they judge RSS and searches for unknown items.
    pub profiles_in_use: usize,
    pub formats: usize,
    /// Specifications always judged "unknown", by implementation.
    pub unsupported: Vec<Unsupported>,
    /// Formats with a pattern that did not compile.
    pub broken: Vec<String>,
    /// Patterns switched off after running into the backtracking limit.
    pub runaway_patterns: u64,
}

#[derive(Serialize, ToSchema)]
pub struct FilterReport {
    pub instance_id: i64,
    /// The server's current UTC day number; `days` covers the days up to it.
    pub today: i64,
    pub mode: FilterMode,
    pub upgrades: bool,
    /// Oldest first.
    pub days: Vec<FilterDay>,
    /// The last removals (at most 200), newest first; kept in memory only.
    pub recent: Vec<Removal>,
    /// `None` while the filter is off or not built yet.
    pub engine: Option<FilterEngine>,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/release-filter", tag = "instances",
    params(("id" = i64, Path), ReportQuery),
    responses((status = 200, body = FilterReport), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn filter_report(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<FilterReport>, ApiError> {
    let days = q.days.unwrap_or(30);
    if !(1..=90).contains(&days) {
        return Err(ApiError::invalid("The days must be 1 – 90."));
    }
    let inst = lib_db::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let today = crate::now().div_euclid(86_400);
    let from = today - days + 1;
    let rows = st.filter.days(inst.id, from).await?;
    let engine = st.filter.instance(inst.id).map(|f| FilterEngine {
        profiles: f.profiles.len(),
        profiles_in_use: f.in_use.len(),
        formats: f.formats.len(),
        unsupported: f
            .formats
            .unsupported
            .iter()
            .map(|(implementation, count)| Unsupported { implementation: implementation.clone(), count: *count })
            .collect(),
        broken: f.formats.broken.clone(),
        runaway_patterns: f.formats.blown(),
    });
    Ok(Json(FilterReport {
        instance_id: inst.id,
        today,
        mode: settings.filter_mode,
        upgrades: settings.filter_upgrades,
        days: rows
            .into_iter()
            .map(|(day, c)| FilterDay {
                day,
                judged: c.judged,
                removed: c.removed,
                kept_unknown: c.kept_unknown,
                kept_guard: c.kept_guard,
                quality_not_allowed: c.by_rule[0],
                below_min_format_score: c.by_rule[1],
                not_an_upgrade: c.by_rule[2],
                size_limit: c.by_rule[3],
                release_profile: c.by_rule[4],
            })
            .collect(),
        recent: if settings.filter_mode == FilterMode::Off { Vec::new() } else { st.filter.recent(inst.id) },
        engine,
    }))
}

/// What the filter judges with (the *arr's profiles and custom formats as predatarr read them at
/// the last sync), so a judgement can be checked by hand.
#[derive(Serialize, ToSchema)]
pub struct FilterRules {
    pub instance_id: i64,
    /// Profiles used by an item: they judge RSS and searches for unknown items.
    pub in_use: Vec<i64>,
    /// The *arr's quality profiles.
    #[schema(value_type = Vec<Object>)]
    pub profiles: Vec<serde_json::Value>,
    /// The *arr's custom formats with their specifications.
    #[schema(value_type = Vec<Object>)]
    pub formats: Vec<serde_json::Value>,
    /// Its sizes per quality in MB per minute, its largest size in MB (0: any) and its enabled release
    /// profiles; `null` for what could not be read.
    #[schema(value_type = Object)]
    pub limits: serde_json::Value,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/release-filter/rules", tag = "instances",
    params(("id" = i64, Path)),
    responses((status = 200, body = FilterRules), (status = 404, body = ErrorBody)),
)]
pub async fn filter_rules(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<FilterRules>, ApiError> {
    let id = valid_id(id)?;
    let f = st.filter.instance(id).ok_or(ApiError::NOT_FOUND)?;
    let mut profiles: Vec<_> = f.profiles.values().collect();
    profiles.sort_by_key(|p| p.id);
    Ok(Json(FilterRules {
        instance_id: id,
        in_use: f.in_use.clone(),
        profiles: profiles.into_iter().map(|p| serde_json::to_value(p).unwrap_or_default()).collect(),
        formats: f.custom_formats.iter().map(|c| serde_json::to_value(c).unwrap_or_default()).collect(),
        limits: serde_json::to_value(&*f.raw_limits).unwrap_or_default(),
    }))
}

#[derive(Deserialize, IntoParams)]
pub struct ExplainQuery {
    /// The release title as the *arr would receive it (after a rename), at most 512 bytes.
    pub title: String,
    /// Size in bytes (0 or absent: unknown).
    pub size: Option<u64>,
    /// The predatarr indexer it came from, for its protocol and multi-language setting.
    pub indexer: Option<i64>,
    /// The Torznab query the *arr sent (as the request log shows it, e.g.
    /// `t=tvsearch&tvdbid=1&season=1&ep=2`); absent: an RSS poll.
    pub query: Option<String>,
}

/// A custom format's answer for the release, with its score in one profile.
#[derive(Serialize, ToSchema)]
pub struct FormatAnswer {
    pub id: i64,
    pub name: String,
    pub score: i64,
    pub matched: Tri,
    /// When unknown: each condition that answered unknown, `Implementation 'name': why`.
    pub unknown: Vec<String>,
}

/// One judging profile's answer.
#[derive(Serialize, ToSchema)]
pub struct ProfileAnswer {
    pub id: i64,
    pub name: String,
    pub quality: Placement,
    pub upgrade_allowed: bool,
    pub min_format_score: i64,
    pub cutoff_format_score: i64,
    pub min_upgrade_format_score: i64,
    /// The custom-format score lies in `[score_low, score_high]`.
    pub score_low: i64,
    pub score_high: i64,
    /// The formats this profile scores (non-zero), with their answer.
    pub formats: Vec<FormatAnswer>,
    /// The rule that rejects the release for sure, if one does.
    pub rule: Option<String>,
    /// Kept, and some rule could not be decided.
    pub unsure: bool,
    /// What could not be decided: `quality_unparsed`, `quality_not_listed`, `score`,
    /// `size_runtime`, `size_quality_not_listed`, `release_profile_indexer`, `release_profile_word`,
    /// `upgrade_release_quality`, `upgrade_file_quality`, `upgrade_revision`, `upgrade_score`.
    pub doubts: Vec<String>,
}

/// The sizes the *arr takes for the release's quality and length.
#[derive(Serialize, ToSchema)]
pub struct SizeAnswer {
    /// The minutes counted. They differ when it is not sure which episodes the release is for.
    pub minutes_low: u32,
    pub minutes_high: u32,
    /// Bytes; a smaller release is surely refused.
    pub min: Option<u64>,
    /// Bytes; a larger release is surely refused.
    pub max: Option<u64>,
}

/// A release profile that is for the release's item and indexer.
#[derive(Serialize, ToSchema)]
pub struct ReleaseProfileAnswer {
    pub id: i64,
    pub name: String,
    /// The words of which the title must hold one.
    pub required: Vec<String>,
    /// Whether it does; `null` when none is required.
    pub has_required: Option<Tri>,
    /// The ignored words the title holds.
    pub ignored: Vec<String>,
    /// `pass`: it refuses the release for sure.
    pub refuses: Tri,
}

/// How the filter judges one release, and why (spec §8).
#[derive(Serialize, ToSchema)]
pub struct Explanation {
    pub instance_id: i64,
    /// `remove`, `keep` or `keep_unsure`.
    pub verdict: String,
    /// An RSS release judged by the library item it names, which the instance only records
    /// (`filter_rss_items` is `log`): nothing is removed for it.
    pub recorded: bool,
    pub rule: Option<String>,
    pub profile_id: Option<i64>,
    /// The parsed quality, `None` when predatarr is not sure of it.
    pub quality: Option<String>,
    /// Why the quality is unknown (the parser's reason, e.g. `no_source_no_resolution`,
    /// `versions_differ`).
    pub quality_unparsed: Option<String>,
    pub revised: bool,
    pub group: Option<String>,
    /// The languages the *arr will decide on, `None` when not sure.
    pub languages: Option<Vec<String>>,
    /// Why the languages are unknown, when a format needs them (e.g. `no_item`).
    pub languages_unknown: Option<String>,
    pub original_language: Option<String>,
    /// Sonarr: 1 single episode, 2 multi-episode, 3 season pack, 0 unknown.
    pub release_type: Option<i64>,
    pub edition: Option<String>,
    pub year: Option<i32>,
    /// The library item it was judged against (its title), if any.
    pub item: Option<String>,
    /// The item's file, when the upgrade rule applied.
    pub file: Option<FileFacts>,
    /// `None` when the quality has no size limit, or no library item says how long it is.
    pub size_limit: Option<SizeAnswer>,
    /// The largest release the *arr takes at all, in bytes.
    pub size_maximum: Option<u64>,
    pub release_profiles: Vec<ReleaseProfileAnswer>,
    pub profiles: Vec<ProfileAnswer>,
}

/// Longest Torznab query accepted for an explanation.
const MAX_EXPLAIN_QUERY: usize = 2048;

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/release-filter/explain", tag = "instances",
    params(("id" = i64, Path), ExplainQuery),
    responses((status = 200, body = Explanation), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn filter_explain(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ExplainQuery>,
) -> Result<Json<Explanation>, ApiError> {
    let id = valid_id(id)?;
    if q.title.trim().is_empty() || q.title.len() > 512 {
        return Err(ApiError::invalid("The title must be 1 – 512 bytes."));
    }
    let raw = q.query.as_deref().unwrap_or("");
    if raw.len() > MAX_EXPLAIN_QUERY {
        return Err(ApiError::invalid("The query is too long."));
    }
    let f = st.filter.instance(id).ok_or(ApiError::NOT_FOUND)?;
    let (indexer_id, torrent) = match q.indexer {
        Some(ix) => {
            let row = idx_db::get(&st.db, valid_id(ix)?).await?.ok_or(ApiError::NOT_FOUND)?;
            (row.id, row.protocol == "torrent")
        }
        None => (0, true),
    };
    let rss = if f.kind == MainKind::Radarr { "t=movie" } else { "t=tvsearch" };
    let raw = if raw.trim().is_empty() { rss } else { raw };
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes()).into_owned().collect();
    let query =
        TorznabQuery::parse(&pairs).map_err(|_| ApiError::invalid("The query is not a valid Torznab search."))?;
    // An RSS or text-search release names its item by the *arr's own title, as in the proxy.
    let titles = st.titles.snapshot();
    let local = titles.instances.contains_key(&id) && Titles::applies(&query);
    let searched =
        (local && Titles::expands(&query)).then(|| titles.resolve(id, &query, &mut Scratch::default())).flatten();
    let mut sc = Scratch::default();
    let mut media_of = |title: &str| {
        if !local {
            return None;
        }
        match titles.index.find(id, title, TitleCtx { searched }, &mut sc) {
            TitleVerdict::Own { item } => Some(titles.index.item(item).media_id),
            _ => None,
        }
    };
    let text_item = titles.text_item(id, &query, &mut Scratch::default());
    let mut sure = Scratch::default();
    let mut sure_item = |title: &str| titles.release_item(id, title, &mut sure);
    let feed = Feed { torrent, media_of: &mut media_of, text_item, sure_item: &mut sure_item };
    let e = f.explain(&query, indexer_id, &q.title, q.size.unwrap_or(0), feed);
    let name_of = |fid: i64| f.custom_formats.iter().find(|c| c.id == fid).map(|c| c.name.clone()).unwrap_or_default();
    let profiles = e
        .profiles
        .iter()
        .map(|(p, (low, high), answer)| ProfileAnswer {
            id: p.id,
            name: p.name.clone(),
            quality: judge::placement(f.kind, p, &e.parsed),
            upgrade_allowed: p.upgrade_allowed,
            min_format_score: p.min_format_score,
            cutoff_format_score: p.cutoff_format_score,
            min_upgrade_format_score: p.min_upgrade_format_score,
            score_low: *low,
            score_high: *high,
            formats: p
                .format_items
                .iter()
                .filter(|i| i.score != 0)
                .map(|i| FormatAnswer {
                    id: i.format,
                    name: name_of(i.format),
                    score: i.score,
                    matched: e.matches.iter().find(|(fid, _)| *fid == i.format).map_or(Tri::Unknown, |(_, t)| *t),
                    unknown: e
                        .doubts
                        .iter()
                        .find(|(fid, _)| *fid == i.format)
                        .map(|(_, specs)| specs.iter().map(|s| format!("{}: {}", s.spec, s.why)).collect())
                        .unwrap_or_default(),
                })
                .collect(),
            rule: answer.as_ref().ok().map(|r| r.as_str().to_owned()),
            unsure: answer.as_ref().is_err_and(Doubt::unsure),
            doubts: answer.as_ref().err().map(|d| diag::routes(d).map(str::to_owned).collect()).unwrap_or_default(),
        })
        .collect();
    let (verdict, rule, profile_id) = match e.verdict {
        Verdict::Remove { rule, profile } => ("remove", Some(rule.as_str().to_owned()), Some(profile)),
        Verdict::Keep { unsure: true } => ("keep_unsure", None, None),
        Verdict::Keep { unsure: false } => ("keep", None, None),
    };
    let lang = |l: &str| l.to_owned();
    Ok(Json(Explanation {
        instance_id: id,
        verdict: verdict.to_owned(),
        recorded: e.recorded,
        rule,
        profile_id,
        quality: e.parsed.quality.map(|q| q.name(f.kind).to_owned()),
        quality_unparsed: e.parsed.unparsed.map(|u| u.as_str().to_owned()),
        revised: e.parsed.revised,
        group: e.parsed.group.clone().filter(|g| !g.is_empty()),
        languages: e.facts.languages.as_ref().map(|l| l.iter().map(|x| lang(x)).collect()),
        languages_unknown: e.facts.languages_unknown.map(|l| l.as_str().to_owned()),
        original_language: e.facts.original.map(lang),
        release_type: e.facts.release_type,
        edition: e.facts.edition.clone(),
        year: e.facts.year,
        item: e.item.map(|m| m.title.clone()),
        file: e.file.cloned(),
        size_limit: e.sizes.ok().flatten().map(|r| SizeAnswer {
            minutes_low: r.minutes.0,
            minutes_high: r.minutes.1,
            min: r.min,
            max: r.max,
        }),
        size_maximum: f.limits.maximum(),
        release_profiles: e
            .words
            .iter()
            .map(|w| ReleaseProfileAnswer {
                id: w.profile.id,
                name: w.profile.name.clone(),
                required: w.profile.required.clone(),
                has_required: w.required,
                ignored: w.ignored.iter().map(|t| (*t).to_owned()).collect(),
                refuses: w.refuses,
            })
            .collect(),
        profiles,
    }))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct DiagnosticsQuery {
    /// Include the examples of every key starting with this (e.g. `format:12`, `quality:`,
    /// `route:score`), at most 100 bytes.
    pub samples: Option<String>,
    /// How many of the last unsure releases to include, 0 – 50 (default 10).
    pub recent: Option<usize>,
}

/// Why the release filter kept releases it was not sure about (spec §7.1): since the server started,
/// in memory. The Release filter page and the AI API read it.
#[utoipa::path(
    get, path = "/api/v1/instances/{id}/release-filter/diagnostics", tag = "instances",
    params(("id" = i64, Path), DiagnosticsQuery),
    responses((status = 200, body = diag::Report), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn filter_diagnostics(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<DiagnosticsQuery>,
) -> Result<Json<diag::Report>, ApiError> {
    let id = valid_id(id)?;
    let recent = q.recent.unwrap_or(10);
    if recent > diag::RECENT_KEEP {
        return Err(ApiError::invalid("The recent count must be 0 – 50."));
    }
    let samples = q.samples.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if samples.is_some_and(|s| s.len() > 100) {
        return Err(ApiError::invalid("The samples prefix is too long."));
    }
    st.filter.diagnostics(id, samples, recent).map(Json).ok_or(ApiError::NOT_FOUND)
}
