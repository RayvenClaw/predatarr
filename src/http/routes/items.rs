//! `/items`: the findings browser, item detail, poster proxy and bulk actions.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::instances::{arr_error, client_for};
use super::valid_id;
use crate::arr::client::{ArrError, POSTER_CAP, Size};
use crate::arr::models::cover_api_path;
use crate::db::hunts;
use crate::db::items::{self as item_db, Cursor, HUNT_STATES, ItemFilter, ItemRow, STATUSES, Sort};
use crate::db::library as db;
use crate::db::media as media_db;
use crate::db::outcomes;
use crate::db::probes::{self, CheckRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::hunt::loops::{self, LoopImport, UpgradeLoop, Wanted};
use crate::hunt::preflight::{BLOCKED_REASONS, fix_text};
use crate::hunt::probe::{self, CheckError, CheckVerdict, Detail, RejectionCount, ReleaseBrief, TakeError};
use crate::hunt::{Control, Event, Resolved, Resolver, SeriesType};
use crate::lang::Lang;
use crate::media::images::image_type;
use crate::rules::{self, Facts, FileEvidence, Policy, Trace, kinds};
use crate::settings::InstanceSettings;

const DEFAULT_LIMIT: u32 = 100;
const MAX_LIMIT: u32 = 500;
const MAX_ACTION_ITEMS: usize = 1000;
const Q_MAX: usize = 200;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ItemQuery {
    pub instance: Option<i64>,
    /// Comma-separated: excluded, ignored, missing, violation, unknown, ok.
    pub status: Option<String>,
    /// Comma-separated violation kinds: missing, quality, audio, subtitle.
    pub kind: Option<String>,
    /// `movie` or `episode`.
    pub media: Option<String>,
    pub audio_has: Option<String>,
    pub audio_lacks: Option<String>,
    pub sub_has: Option<String>,
    pub sub_lacks: Option<String>,
    pub quality: Option<String>,
    pub target: Option<i64>,
    pub hunt_state: Option<String>,
    pub blocked: Option<bool>,
    /// Comma-separated reasons a finding is blocked for: upgrades_disabled, profile_ignores_language,
    /// cutoff_below_target, profile_language_rejects, no_dub, dub_refused_quality, dub_refused_score,
    /// dub_refused_upgrade.
    pub blocked_reason: Option<String>,
    /// Title search, at most 200 characters.
    pub q: Option<String>,
    /// Sonarr series id (with `instance`).
    pub series: Option<i64>,
    /// `true`: only items whose status unclear subtitle data alone decides.
    pub subs_unclear: Option<bool>,
    /// `title` (default), `-title`, `added`, `-added`, `last_searched`.
    pub sort: Option<String>,
    pub cursor: Option<String>,
    /// 1–500, default 100.
    pub limit: Option<u32>,
}

fn list_of(raw: &Option<String>, allowed: &[&'static str], what: &'static str) -> Result<Vec<&'static str>, ApiError> {
    let Some(raw) = raw.as_deref().filter(|s| !s.is_empty()) else { return Ok(vec![]) };
    raw.split(',')
        .take(16)
        .map(|s| allowed.iter().copied().find(|a| *a == s.trim()).ok_or(ApiError::invalid(what)))
        .collect()
}

fn lang_param(raw: &Option<String>) -> Result<Option<Lang>, ApiError> {
    match raw.as_deref().filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => Lang::parse(s).map(Some).ok_or(ApiError::invalid("Unknown language code.")),
    }
}

impl ItemQuery {
    fn filter(&self) -> Result<ItemFilter, ApiError> {
        let kinds = list_of(&self.kind, &["missing", "quality", "audio", "subtitle"], "Unknown violation kind.")?
            .into_iter()
            .filter_map(kinds::from_name)
            .fold(0, |acc, b| acc | b);
        let media = match self.media.as_deref() {
            None | Some("") => None,
            Some("movie") => Some("movie"),
            Some("episode") => Some("episode"),
            Some(_) => return Err(ApiError::invalid("media must be movie or episode.")),
        };
        let q = self.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
        if q.is_some_and(|q| q.chars().count() > Q_MAX) {
            return Err(ApiError::invalid("q must be at most 200 characters."));
        }
        let quality = self.quality.as_deref().filter(|s| !s.is_empty());
        if quality.is_some_and(|s| s.len() > 64) {
            return Err(ApiError::invalid("quality must be at most 64 characters."));
        }
        Ok(ItemFilter {
            instance: self.instance,
            statuses: list_of(&self.status, STATUSES, "Unknown status.")?,
            kinds,
            media,
            audio_has: lang_param(&self.audio_has)?,
            audio_lacks: lang_param(&self.audio_lacks)?,
            sub_has: lang_param(&self.sub_has)?,
            sub_lacks: lang_param(&self.sub_lacks)?,
            quality: quality.map(str::to_owned),
            target: self.target,
            hunt_states: list_of(&self.hunt_state, HUNT_STATES, "Unknown hunt state.")?,
            blocked: self.blocked,
            blocked_reasons: list_of(&self.blocked_reason, BLOCKED_REASONS, "Unknown blocked reason.")?,
            q: q.map(str::to_owned),
            series: self.series,
            subs_unclear: self.subs_unclear.unwrap_or(false),
        })
    }
}

#[derive(Serialize, ToSchema)]
pub struct ItemSummary {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// `movie` or `episode`.
    pub media: String,
    pub title: String,
    pub episode_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub series_arr_id: Option<i64>,
    pub year: Option<i64>,
    pub status: String,
    pub kinds: Vec<String>,
    pub inferred: bool,
    pub blocked_reason: Option<String>,
    pub audio: Vec<String>,
    pub subs_embedded: Vec<String>,
    pub subs_external: Vec<String>,
    pub quality: Option<String>,
    pub cf_score: Option<i64>,
    pub monitored: bool,
    pub hunt_state: String,
    pub attempts: i64,
    pub last_searched_at: Option<i64>,
    pub ignored_until: Option<i64>,
    pub has_poster: bool,
    /// Kinds a waiver took off the finding (SPEC §4.4): `quality`, `audio`, `subtitle`.
    pub waived: Vec<String>,
    /// The item's last release check, if any (SPEC §6.4).
    pub release_check: Option<RowCheck>,
}

#[derive(Serialize, ToSchema)]
pub struct RowCheck {
    pub verdict: String,
    pub checked_at: i64,
    /// About the item's current file and newer than the last change of the *arr's setup.
    pub current: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ItemPage {
    pub items: Vec<ItemSummary>,
    /// Pass as `cursor` for the next page; absent on the last page.
    pub next_cursor: Option<String>,
}

fn langs(tracks: impl Iterator<Item = Option<Lang>>) -> Vec<String> {
    let mut v: Vec<String> = tracks.flatten().map(|l| l.to_string()).collect();
    v.sort();
    v.dedup();
    v
}

/// `valid_for` is the instance's `release_check_valid_for`: an older check is not current, as the hunt and
/// the item's own release check see it.
fn summary(row: &ItemRow, file: Option<&FileEvidence>, valid_for: i64, now: i64) -> ItemSummary {
    ItemSummary {
        id: row.id,
        instance_id: row.instance_id,
        instance_name: row.instance_name.clone(),
        media: row.kind.clone(),
        title: row.title.clone(),
        episode_title: row.episode_title.clone(),
        season: row.season,
        episode: row.episode,
        series_arr_id: row.series_arr_id,
        year: row.year,
        status: row.status.clone(),
        kinds: kinds::names(row.kinds as u8).into_iter().map(str::to_owned).collect(),
        inferred: row.inferred,
        blocked_reason: row.blocked_reason.clone(),
        audio: file.map(|f| langs(f.audio.iter().flatten().map(|t| t.lang))).unwrap_or_default(),
        subs_embedded: file.map(|f| langs(f.embedded_subs.iter().flatten().map(|t| t.lang))).unwrap_or_default(),
        subs_external: file.map(|f| langs(f.external_subs.iter().flatten().map(|s| s.lang))).unwrap_or_default(),
        quality: row.quality_name.clone(),
        cf_score: file.map(|f| f.cf_score),
        monitored: row.monitored,
        hunt_state: row.hunt_state.clone().unwrap_or_else(|| "idle".into()),
        attempts: row.attempts.unwrap_or(0),
        last_searched_at: row.last_searched_at,
        ignored_until: row.ignored_until,
        has_poster: row.poster_path.is_some(),
        waived: kinds::names(row.waived as u8).into_iter().map(str::to_owned).collect(),
        release_check: row.check_verdict.clone().zip(row.check_at).map(|(verdict, checked_at)| RowCheck {
            verdict,
            checked_at,
            current: row.check_current && now - checked_at < valid_for,
        }),
    }
}

fn parse_file(row: &ItemRow) -> Option<FileEvidence> {
    row.file_json.as_deref().and_then(|j| serde_json::from_str(j).ok())
}

#[utoipa::path(
    get, path = "/api/v1/items", tag = "items", params(ItemQuery),
    responses((status = 200, body = ItemPage), (status = 400, body = ErrorBody)),
)]
pub async fn list_items(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ItemQuery>,
) -> Result<Json<ItemPage>, ApiError> {
    let filter = q.filter()?;
    let sort = match q.sort.as_deref() {
        None | Some("") => Sort::Title,
        Some(s) => Sort::parse(s).ok_or(ApiError::invalid("Unknown sort."))?,
    };
    let cursor = match q.cursor.as_deref() {
        None | Some("") => None,
        Some(c) => Some(Cursor::decode(c).ok_or(ApiError::invalid("The cursor is not valid."))?),
    };
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–500."));
    }
    let now = crate::now();
    let page = item_db::list(&st.db, &filter, sort, cursor.as_ref(), limit, now).await?;
    let valid_for: std::collections::HashMap<i64, i64> = db::list_instances(&st.db)
        .await?
        .into_iter()
        .map(|i| (i.id, i64::from(InstanceSettings::from_db(&i.settings_json).release_check_valid_for)))
        .collect();
    let items = page
        .rows
        .iter()
        .map(|r| summary(r, parse_file(r).as_ref(), valid_for.get(&r.instance_id).copied().unwrap_or(0), now))
        .collect();
    Ok(Json(ItemPage { items, next_cursor: page.next.map(|c| c.encode()) }))
}

#[derive(Serialize, ToSchema)]
pub struct Facets {
    pub total: i64,
    /// Counts per status (ignoring the `status` filter).
    pub status: BTreeMap<String, i64>,
    /// Actionable items per violation kind (ignoring the `kind` filter).
    pub kind: BTreeMap<String, i64>,
    /// Counts per instance id (ignoring the `instance` filter).
    pub instance: BTreeMap<String, i64>,
    pub blocked: i64,
    /// Blocked items per reason (ignoring the `blocked` and `blocked_reason` filters).
    pub blocked_reasons: BTreeMap<String, i64>,
    /// Items that pass every filter and whose status unclear subtitle data alone decides.
    pub subs_unclear: i64,
}

#[utoipa::path(
    get, path = "/api/v1/items/facets", tag = "items", params(ItemQuery),
    responses((status = 200, body = Facets), (status = 400, body = ErrorBody)),
)]
pub async fn item_facets(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ItemQuery>,
) -> Result<Json<Facets>, ApiError> {
    let filter = q.filter()?;
    let f = st.counts.facets(format!("{filter:?}"), item_db::facets(&st.db, &filter, crate::now())).await?;
    Ok(Json(Facets {
        total: f.total,
        status: f.status.iter().cloned().collect(),
        kind: f.kind.iter().cloned().collect(),
        instance: f.instance.iter().cloned().collect(),
        blocked: f.blocked,
        blocked_reasons: f.blocked_reasons.iter().cloned().collect(),
        subs_unclear: f.subs_unclear,
    }))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct QualityQuery {
    /// Only this instance's items.
    pub instance: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct QualityCount {
    /// As the *arr names it; what `quality` on `/items` matches.
    pub name: String,
    pub items: i64,
}

/// The quality names of the items' files, most common first, for the `quality` filter.
#[utoipa::path(
    get, path = "/api/v1/items/qualities", tag = "items", params(QualityQuery),
    responses((status = 200, body = Vec<QualityCount>), (status = 400, body = ErrorBody)),
)]
pub async fn item_qualities(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<QualityQuery>,
) -> Result<Json<Vec<QualityCount>>, ApiError> {
    if q.instance.is_some_and(|i| i < 1) {
        return Err(ApiError::invalid("instance must be a positive id."));
    }
    let rows = item_db::qualities(&st.db, q.instance).await?;
    Ok(Json(rows.into_iter().map(|(name, items)| QualityCount { name, items }).collect()))
}

#[derive(Serialize, ToSchema)]
pub struct LanguageInfo {
    pub code: Option<String>,
    pub name: Option<String>,
    /// What the *arr reported.
    pub raw: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct TargetRef {
    pub id: i64,
    pub name: String,
}

/// How the searches of an item that just came out are timed.
#[derive(Serialize, ToSchema)]
pub struct ReleaseTimingOut {
    /// The air date, or the digital or physical release that passed last.
    pub released_at: i64,
    /// The first search goes out from here on.
    pub search_at: i64,
    /// Until then it is searched again every `retry_secs` while nothing is found.
    pub retry_until: i64,
    pub retry_secs: i64,
}

#[derive(Serialize, ToSchema)]
pub struct HuntInfo {
    pub state: String,
    pub attempts: i64,
    pub last_searched_at: Option<i64>,
    pub cooldown_until: Option<i64>,
    /// Searches in a row that brought nothing (no grab). Each makes the wait after the next one
    /// longer (SPEC §5.4); a grab, an import, a file or target change, a person's hunt or a new
    /// release of the title sets it back to 0.
    pub empty_searches: i64,
    /// Seconds the item will wait after its next search if that brings nothing too.
    pub next_wait_secs: i64,
    /// For a missing item that came out lately: when it is searched (SPEC §5.4.1). `null` once its
    /// usual waits apply, and while `release_timing` is off.
    pub release: Option<ReleaseTimingOut>,
    pub ignored_until: Option<i64>,
    pub ignore_reason: Option<String>,
    /// Why the last attempt ended without a fix, as a code (e.g. `bazarr_no_subtitle`).
    pub note: Option<String>,
    /// How likely a search is to fix this upgrade, from past searches (SPEC §5.2.1). `null` for a
    /// missing item, one with nothing to fix, while `hunt_by_chance` is off, and while too few
    /// searches are on record.
    pub chance: Option<ChanceOut>,
}

#[derive(Serialize, ToSchema)]
pub struct ChanceOut {
    /// Share of searches expected to fix it, 0 – 1.
    pub per_search: f64,
    /// The instance's average.
    pub average: f64,
    /// Less than half the average: such items share `long_shot_share` percent of a day's searches.
    pub long_shot: bool,
}

/// The result of a release check (SPEC §6.4).
#[derive(Serialize, ToSchema)]
pub struct ReleaseCheckOut {
    pub checked_at: i64,
    pub verdict: CheckVerdict,
    /// Whether the hunt still goes by it: recent enough, and the file has not changed since.
    pub current: bool,
    /// Releases the *arr found.
    pub total: i64,
    /// Of those, how many would fix the item.
    pub better: i64,
    /// Of those, how many the *arr would grab.
    pub grabbable: i64,
    /// Releases whose names do not say whether they fix it.
    pub unverifiable: i64,
    /// The best release that would fix the item.
    pub best: Option<ReleaseBrief>,
    /// Why the *arr rejects the releases that would fix it, most common first.
    pub rejections: Vec<RejectionCount>,
}

#[derive(Serialize, ToSchema)]
pub struct ReleaseCheckState {
    /// A check of this item is running; it can take a minute.
    pub running: bool,
    /// The check waits for others of its batch to finish.
    pub queued: bool,
    /// Error code of the last check, if it failed.
    pub error: Option<String>,
    /// Until when the best release of the last check can be taken; `None` when it cannot.
    pub takeable_until: Option<i64>,
    pub last: Option<ReleaseCheckOut>,
}

/// `changed_at`: when the *arr's setup last changed; a check made before it is out of date.
fn check_out(row: &CheckRow, valid_for: i64, file_id: i64, changed_at: i64, now: i64) -> Option<ReleaseCheckOut> {
    let detail: Detail = serde_json::from_str(&row.detail_json).unwrap_or_default();
    Some(ReleaseCheckOut {
        checked_at: row.checked_at,
        verdict: CheckVerdict::parse(&row.verdict)?,
        current: probes::current(row, valid_for, file_id, changed_at, now),
        total: row.total,
        better: row.better,
        grabbable: row.grabbable,
        unverifiable: row.unverifiable,
        best: detail.best,
        rejections: detail.rejections,
    })
}

#[derive(Serialize, ToSchema)]
pub struct ItemDetail {
    pub item: ItemSummary,
    pub file: Option<FileEvidence>,
    pub original_language: LanguageInfo,
    /// The original language set in predatarr for the movie or series, over what the *arr reports.
    pub original_override: Option<String>,
    /// The language set in predatarr for audio without a language tag (SPEC §4.4.1).
    pub audio_language: super::overrides::AudioLanguageState,
    /// What the hunt leaves alone for the item, if anything (SPEC §4.4).
    pub waiver: Option<super::overrides::WaiverOut>,
    /// An episode's series is ignored, future episodes included (SPEC §4.5).
    pub series_ignore: Option<super::overrides::SeriesIgnoreOut>,
    pub target: Option<TargetRef>,
    /// The evaluation, recomputed now.
    pub trace: Trace,
    pub warnings: Vec<String>,
    /// How to make a blocked finding fixable.
    pub fix: Option<String>,
    pub hunt: HuntInfo,
    /// "Is a fix out there?": the last release check and whether one is running.
    pub release_check: ReleaseCheckState,
    /// Imports of the hunt's grabs that did not fix the item, and whether they made an upgrade loop
    /// the hunt now leaves alone. `None` while there are none.
    pub upgrade_loop: Option<UpgradeLoop>,
    pub tags: Vec<String>,
    pub air_date: Option<i64>,
    pub added_at: Option<i64>,
}

#[utoipa::path(
    get, path = "/api/v1/items/{id}", tag = "items", params(("id" = i64, Path)),
    responses((status = 200, body = ItemDetail), (status = 404, body = ErrorBody)),
)]
pub async fn get_item(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ItemDetail>, ApiError> {
    let row = item_db::get(&st.db, valid_id(id)?, crate::now()).await?.ok_or(ApiError::NOT_FOUND)?;
    let file = parse_file(&row);
    let inst = db::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let policy = Policy { monitored_only: settings.monitored_only, skip_unreleased: settings.skip_unreleased };
    let resolver = Resolver::load(&st.db, row.instance_id).await?;
    let tag_ids: Vec<i64> = serde_json::from_str(&row.tags_json).unwrap_or_default();
    let original = row.original_lang.as_deref().and_then(Lang::parse);
    let meta = crate::hunt::sync::Meta::from_cache(db::get_cache(&st.db, row.instance_id).await?.as_ref());
    let cutoff_score = crate::hunt::preflight::Preflight::new(&meta).cutoff_score(row.quality_profile_id);
    let facts =
        Facts { monitored: row.monitored, available: row.available, original, file: file.as_ref(), cutoff_score };
    let mut wanted = Wanted::default();
    let (target, trace) = match resolver.resolve(&tag_ids, SeriesType::of(row.series_type.as_deref())) {
        Resolved::Target(id, def) => {
            wanted.audio = def.preferred_audio_langs(original);
            wanted.subtitles = def.subtitle_wants(original).into_iter().map(|w| w.lang).collect();
            (Some(TargetRef { id, name: def.name.clone() }), rules::evaluate(Some(def), &facts, policy).trace)
        }
        Resolved::Excluded => (None, rules::evaluate(None, &facts, policy).trace),
        Resolved::Unassigned => (None, rules::Finding::excluded("no_target").trace),
    };
    let upgrade_loop = upgrade_loop(&st, &row, &settings, &wanted).await?;
    let (title_kind, title_arr) = match row.kind.as_str() {
        "movie" => ("movie", row.arr_id),
        _ => ("series", row.series_arr_id.unwrap_or(0)),
    };
    let original_override = crate::db::overrides::original(&st.db, row.instance_id, title_kind, title_arr).await?;
    let tags = tag_ids
        .iter()
        .map(|id| meta.tags.iter().find(|t| t.id == *id).map_or_else(|| format!("#{id}"), |t| t.label.clone()))
        .collect();
    let warnings: Vec<String> =
        row.warnings_json.as_deref().and_then(|w| serde_json::from_str(w).ok()).unwrap_or_default();
    let empty_searches = crate::db::hunts::empty_searches(&st.db, row.id).await?;
    Ok(Json(ItemDetail {
        item: summary(&row, file.as_ref(), i64::from(settings.release_check_valid_for), crate::now()),
        original_language: LanguageInfo {
            code: original.map(|l| l.to_string()),
            name: original.map(|l| l.name().to_owned()),
            raw: row.original_lang_raw.clone(),
        },
        original_override,
        audio_language: super::overrides::audio_language_state(&st, &row, file.as_ref()).await?,
        waiver: super::overrides::waiver_out(&st, row.id).await?,
        series_ignore: match row.series_arr_id.filter(|_| row.kind == "episode") {
            Some(series) => crate::db::series_ignore::get(&st.db, row.instance_id, series, crate::now())
                .await?
                .map(|s| super::overrides::SeriesIgnoreOut::of(s, Some(row.instance_name.clone()))),
            None => None,
        },
        target,
        trace,
        warnings,
        fix: row.blocked_reason.as_deref().map(|r| fix_text(r).to_owned()),
        hunt: HuntInfo {
            state: row.hunt_state.clone().unwrap_or_else(|| "idle".into()),
            attempts: row.attempts.unwrap_or(0),
            last_searched_at: row.last_searched_at,
            cooldown_until: row.cooldown_until,
            empty_searches,
            next_wait_secs: settings.empty_search_wait(empty_searches),
            release: release_timing(&st, &row, &settings).await?,
            ignored_until: row.ignored_until,
            ignore_reason: row.ignore_reason.clone(),
            note: row.hunt_note.clone(),
            chance: chance(&st, &row, &settings).await?,
        },
        release_check: {
            let now = crate::now();
            let file_id = file.as_ref().map_or(0, |f| f.file_id);
            let valid_for = i64::from(settings.release_check_valid_for);
            let changed_at = db::get_config(&st.db, row.instance_id).await?.config_changed_at.unwrap_or(0);
            ReleaseCheckState {
                running: st.hunt.is_checking(row.instance_id, row.id),
                queued: st.hunt.is_check_queued(row.id),
                error: st.hunt.check_error(row.id).map(str::to_owned),
                takeable_until: st.hunt.offered_until(row.id, now).filter(|_| row.kinds != 0),
                last: probes::get(&st.db, row.id)
                    .await?
                    .and_then(|r| check_out(&r, valid_for, file_id, changed_at, now)),
            }
        },
        upgrade_loop,
        tags,
        air_date: row.air_date,
        added_at: row.added_at,
        file,
    }))
}

async fn chance(st: &AppState, row: &ItemRow, settings: &InstanceSettings) -> Result<Option<ChanceOut>, ApiError> {
    use crate::hunt::chance::{Chances, Subject, WINDOW};
    if !settings.hunt_by_chance || row.status != "violation" {
        return Ok(None);
    }
    let rows = crate::db::hunts::chance_rows(&st.db, row.instance_id, crate::now() - WINDOW).await?;
    let subject = Subject {
        item_id: row.id,
        series_arr_id: row.series_arr_id,
        season: row.season,
        target_id: row.target_id,
        original_lang: row.original_lang.as_deref(),
    };
    Ok(Chances::new(&rows).of(subject).map(|c| ChanceOut {
        per_search: c.per_search,
        average: c.average,
        long_shot: c.long_shot(),
    }))
}

/// How the searches of the item are timed by its release, while that differs from the usual waits.
async fn release_timing(
    st: &AppState,
    row: &ItemRow,
    settings: &InstanceSettings,
) -> Result<Option<ReleaseTimingOut>, sqlx::Error> {
    if row.kinds as u8 & rules::kinds::MISSING == 0 {
        return Ok(None);
    }
    let now = crate::now();
    let released = crate::db::releases::released_at(&st.db, row.id, now).await?;
    Ok(released.and_then(|at| crate::hunt::release::Timing::new(at, settings)).filter(|t| now <= t.retry_until).map(
        |t| ReleaseTimingOut {
            released_at: t.released_at,
            search_at: t.search_at,
            retry_until: t.retry_until,
            retry_secs: i64::from(settings.release_retry),
        },
    ))
}

/// The item's imports without a fix, explained; `None` while there are none.
async fn upgrade_loop(
    st: &AppState,
    row: &ItemRow,
    settings: &InstanceSettings,
    wanted: &Wanted,
) -> Result<Option<UpgradeLoop>, ApiError> {
    let imports = outcomes::loop_imports(&st.db, row.id).await?;
    if imports == 0 {
        return Ok(None);
    }
    let grabs = outcomes::loop_grabs(&st.db, row.id, loops::SHOWN).await?;
    let (summary, advice) = loops::explain(&grabs, imports, wanted);
    let looping = row.hunt_state.as_deref() == Some(hunts::state::LOOPING);
    let looped_at = row.looped_at.filter(|_| looping);
    let retry_after = i64::from(settings.loop_retry_after);
    let blocked = match crate::db::group_block::title_of_item(&st.db, row.id).await? {
        Some((instance, kind, arr_id)) => {
            crate::db::group_block::of_title(&st.db, instance, &kind, arr_id, crate::now())
                .await?
                .into_iter()
                .map(|b| loops::BlockedGroup { id: b.id, release_group: b.release_group, expires_at: b.expires_at })
                .collect()
        }
        None => Vec::new(),
    };
    Ok(Some(UpgradeLoop {
        imports,
        threshold: settings.loop_imports,
        looped_at,
        retry_at: looped_at.filter(|_| retry_after > 0).map(|at| at + retry_after),
        summary,
        advice,
        grabs: grabs.iter().map(LoopImport::from).collect(),
        blocked,
    }))
}

#[derive(Serialize, ToSchema)]
pub struct CheckStarted {
    pub item_id: i64,
}

/// Ask the *arr which releases it finds for the item and judge them against the
/// target; nothing is grabbed. Runs in the background: poll the item for the result.
#[utoipa::path(
    post, path = "/api/v1/items/{id}/release-check", tag = "items", params(("id" = i64, Path)),
    responses(
        (status = 202, body = CheckStarted), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn release_check(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<CheckStarted>), ApiError> {
    let now = crate::now();
    let row = item_db::get(&st.db, valid_id(id)?, now).await?.ok_or(ApiError::NOT_FOUND)?;
    let inst = db::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "The instance is paused."));
    }
    probe::precheck(st.hunt.deps(), &inst, &row, now).await.map_err(|e| match e {
        CheckError::NothingToFix => {
            ApiError::new(StatusCode::CONFLICT, "nothing_to_fix", "This item has nothing to fix.")
        }
        CheckError::NoTarget => ApiError::new(StatusCode::CONFLICT, "no_target", "This item has no target."),
        CheckError::CapReached => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "search_cap_reached",
            "The hourly or daily search cap is spent. A release check counts as a search.",
        ),
        other => ApiError::internal(other),
    })?;
    let Some(slot) = st.hunt.begin_check(inst.id, row.id) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "check_running",
            "A release check is already running for this instance.",
        ));
    };
    crate::db::auth::audit(&st.db, now, &principal.actor(), "release_check_started", None, json!({ "item": row.id }))
        .await?;
    let item_id = row.id;
    st.hunt.spawn_check(inst, row, slot);
    Ok((StatusCode::ACCEPTED, Json(CheckStarted { item_id })))
}

#[derive(Serialize, ToSchema)]
pub struct ReleaseTaken {
    pub item_id: i64,
    pub hunt_id: i64,
}

/// Have the *arr grab the best release the item's last release check found: one that fixes the item
/// and that the *arr itself accepts. Works for half an hour after the check (`takeable_until`), and
/// costs no search.
#[utoipa::path(
    post, path = "/api/v1/items/{id}/release-check/take", tag = "items", params(("id" = i64, Path)),
    responses(
        (status = 200, body = ReleaseTaken), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody),
        (status = 502, body = ErrorBody),
    ),
)]
pub async fn take_release(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ReleaseTaken>, ApiError> {
    let now = crate::now();
    let row = item_db::get(&st.db, valid_id(id)?, now).await?.ok_or(ApiError::NOT_FOUND)?;
    let inst = db::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "The instance is paused."));
    }
    if row.kinds == 0 {
        return Err(ApiError::new(StatusCode::CONFLICT, "nothing_to_fix", "This item has nothing to fix."));
    }
    let taken = st.hunt.take_release(inst, row.id).await;
    let code = taken.as_ref().err().map(|e| match e {
        TakeError::Gone => "release_gone",
        TakeError::Busy => "already_downloading",
        TakeError::InstanceBusy => "instance_busy",
        TakeError::Refused => "release_refused",
        TakeError::Sync(e) => e.code(),
        TakeError::Db(_) => "internal",
    });
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "release_taken",
        None,
        json!({ "item": row.id, "ok": code.is_none(), "code": code }),
    )
    .await?;
    let conflict = |code, text| ApiError::new(StatusCode::CONFLICT, code, text);
    match taken {
        Ok(hunt_id) => Ok(Json(ReleaseTaken { item_id: row.id, hunt_id })),
        Err(TakeError::Gone) => {
            Err(conflict("release_gone", "This release is no longer on offer. Check again to look for it."))
        }
        Err(TakeError::Busy) => {
            Err(conflict("already_downloading", "This item is being searched, or a download for it is on its way."))
        }
        Err(TakeError::InstanceBusy) => {
            Err(conflict("instance_busy", "The instance is busy with a sync or scan. Try again in a moment."))
        }
        Err(TakeError::Refused) => Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "release_refused",
            "The *arr could not grab this release. Its log says whether the indexer or the download client refused.",
        )),
        Err(TakeError::Sync(e)) => Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            e.code(),
            "The instance gave no usable answer. It may still have taken the release: look at Downloads.",
        )),
        Err(TakeError::Db(e)) => Err(e.into()),
    }
}

/// Items a bulk release check takes at once. Each is an interactive search at the indexers, run one
/// after the other.
const MAX_BULK_CHECKS: usize = 20;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BulkChecks {
    /// 1–20 item ids.
    pub item_ids: Vec<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct BulkChecksResult {
    /// Checks started or waiting their turn; each costs one search unit.
    pub started: u64,
    /// Left out: a recent result for the current file already exists.
    pub fresh: u64,
    /// Left out: nothing to fix, no target, or its instance is paused.
    pub ineligible: u64,
    /// Left out: the instance is checking something else, or the search limits are used up.
    pub refused: u64,
}

/// Check up to 20 items for releases, one after the other, in the background. A check that is
/// recent for the item's current file is not repeated, and the batch stops short of the hourly and
/// daily search limits. Poll the items (or listen for `item.updated`) for the results.
#[utoipa::path(
    post, path = "/api/v1/items/release-checks", tag = "items", request_body = BulkChecks,
    responses((status = 202, body = BulkChecksResult), (status = 400, body = ErrorBody)),
)]
pub async fn release_checks(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<BulkChecks>,
) -> Result<(StatusCode, Json<BulkChecksResult>), ApiError> {
    if req.item_ids.is_empty() || req.item_ids.len() > MAX_BULK_CHECKS {
        return Err(ApiError::invalid("item_ids must hold 1–20 ids."));
    }
    if req.item_ids.iter().any(|&id| id <= 0) {
        return Err(ApiError::invalid("Item ids must be positive."));
    }
    let mut ids = req.item_ids.clone();
    ids.sort_unstable();
    ids.dedup();
    let now = crate::now();
    let deps = st.hunt.deps();
    let mut out = BulkChecksResult { started: 0, fresh: 0, ineligible: 0, refused: 0 };
    // Per instance, in the order asked for.
    let mut by_instance: BTreeMap<i64, Vec<ItemRow>> = BTreeMap::new();
    for id in &req.item_ids {
        if !ids.contains(id) {
            continue;
        }
        ids.retain(|i| i != id);
        let Some(row) = item_db::get(&st.db, *id, now).await? else {
            out.ineligible += 1;
            continue;
        };
        by_instance.entry(row.instance_id).or_default().push(row);
    }
    for (instance_id, rows) in by_instance {
        let Some(inst) = db::get_instance(&st.db, instance_id).await? else { continue };
        let settings = InstanceSettings::from_db(&inst.settings_json);
        let valid_for = i64::from(settings.release_check_valid_for);
        let changed_at = db::get_config(&st.db, inst.id).await?.config_changed_at.unwrap_or(0);
        if !inst.enabled || inst.paused_reason.is_some() {
            out.ineligible += rows.len() as u64;
            continue;
        }
        let mut room = probe::room(deps, &inst, now).await?;
        let mut batch = Vec::new();
        for row in rows {
            if probe::precheck(deps, &inst, &row, now).await.is_err_and(|e| !matches!(e, CheckError::CapReached)) {
                out.ineligible += 1;
                continue;
            }
            let file_id = row
                .file_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<FileEvidence>(j).ok())
                .map_or(0, |f| f.file_id);
            if let Some(last) = probes::get(&st.db, row.id).await?
                && probes::current(&last, valid_for, file_id, changed_at, now)
            {
                out.fresh += 1;
                continue;
            }
            if room <= 0 {
                out.refused += 1;
                continue;
            }
            room -= 1;
            batch.push(row);
        }
        let Some(first) = batch.first() else { continue };
        let Some(slot) = st.hunt.begin_check(inst.id, first.id) else {
            out.refused += batch.len() as u64;
            continue;
        };
        out.started += batch.len() as u64;
        st.hunt.spawn_checks(inst, batch, slot);
    }
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "release_checks_started",
        None,
        json!({ "items": req.item_ids.len(), "started": out.started }),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(out)))
}

/// `/MediaCover/7/poster-250.jpg` for `/MediaCover/7/poster.jpg`: the copy Radarr and Sonarr resize
/// every poster to.
fn small_poster(path: &str) -> Option<String> {
    let (dir, file) = path.rsplit_once('/')?;
    let (stem, ext) = file.rsplit_once('.')?;
    (stem == "poster").then(|| format!("{dir}/poster-250.{ext}"))
}

/// The item's poster, fetched from the *arr.
#[utoipa::path(
    get, path = "/api/v1/items/{id}/poster", tag = "items", params(("id" = i64, Path)),
    responses((status = 200, content_type = "image/jpeg"), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn item_poster(State(st): State<AppState>, _: Principal, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let row = item_db::get(&st.db, valid_id(id)?, crate::now()).await?.ok_or(ApiError::NOT_FOUND)?;
    let path = row.poster_path.as_deref().and_then(cover_api_path).ok_or(ApiError::NOT_FOUND)?;
    let path = path.as_str();
    // The Library's cached cover, when its title is known: every episode of a series shares it, and
    // the *arr is not asked again. Anything else about it goes the live way below.
    let (kind, arr_id) =
        if row.kind == "movie" { ("movie", row.arr_id) } else { ("series", row.series_arr_id.unwrap_or(row.arr_id)) };
    if let Some(title) = media_db::title_id(&st.db, row.instance_id, kind, arr_id).await?
        && let Ok(image) = st.images.get(title, "poster").await
    {
        return Ok(([(CONTENT_TYPE, image.content_type), (CACHE_CONTROL, "private, max-age=86400")], image.bytes)
            .into_response());
    }
    let inst = db::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let client = client_for(&st, &inst)?;
    // The *arr keeps a 250 px wide copy beside each poster: a tenth of the original's bytes or less,
    // and enough for the drawer's 7rem at twice the pixel density. An *arr that has not made one
    // (yet) gets asked for the original; any other failure is the answer.
    let small = match small_poster(path) {
        Some(p) => client.get_bytes(&p, &[], Size::Normal, POSTER_CAP).await,
        None => Err(ArrError::Status(404)),
    };
    let bytes = match small {
        Err(ArrError::Status(404)) => client.get_bytes(path, &[], Size::Normal, POSTER_CAP).await,
        other => other,
    }
    .map_err(|e| {
        tracing::info!(error = %e, "poster fetch failed");
        arr_error(&e)
    })?;
    let Some(content_type) = image_type(&bytes) else {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "instance_invalid_response", "The poster is not an image."));
    };
    Ok(([(CONTENT_TYPE, content_type), (CACHE_CONTROL, "private, max-age=86400")], bytes).into_response())
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemAction {
    Ignore,
    Unignore,
    /// Search now, ahead of the cycle. Still obeys the search caps.
    Hunt,
    /// Clear attempts, cooldown and exhaustion.
    Reset,
    /// Ask the *arr to rescan the file (refreshes mediaInfo).
    Rescan,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemActions {
    pub action: ItemAction,
    /// 1–1000 item ids.
    pub item_ids: Vec<i64>,
    /// `ignore` only: Unix seconds to ignore until; omit for "forever".
    pub until: Option<i64>,
    /// `ignore` only: at most 200 characters.
    pub reason: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ActionResult {
    pub affected: u64,
}

#[utoipa::path(
    post, path = "/api/v1/items/actions", tag = "items", request_body = ItemActions,
    responses((status = 200, body = ActionResult), (status = 400, body = ErrorBody)),
)]
pub async fn item_actions(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<ItemActions>,
) -> Result<Json<ActionResult>, ApiError> {
    if req.item_ids.is_empty() || req.item_ids.len() > MAX_ACTION_ITEMS {
        return Err(ApiError::invalid("item_ids must hold 1–1000 ids."));
    }
    if req.item_ids.iter().any(|&id| id <= 0) {
        return Err(ApiError::invalid("Item ids must be positive."));
    }
    let mut ids = req.item_ids.clone();
    ids.sort_unstable();
    ids.dedup();
    if !matches!(req.action, ItemAction::Ignore) && (req.until.is_some() || req.reason.is_some()) {
        return Err(ApiError::invalid("until and reason only apply to ignore."));
    }
    let now = crate::now();
    // Ignoring one episode of a multi-episode file ignores the others too: they are one download.
    if matches!(req.action, ItemAction::Ignore | ItemAction::Unignore) {
        ids = hunts::with_file_mates(&st.db, &ids).await?;
    }
    let (affected, action) = match req.action {
        ItemAction::Ignore => {
            if let Some(r) = &req.reason
                && (r.chars().count() > 200 || r.chars().any(char::is_control))
            {
                return Err(ApiError::invalid("reason must be at most 200 characters without control characters."));
            }
            let until = match req.until {
                Some(t) if t <= now => return Err(ApiError::invalid("until must be in the future.")),
                Some(t) => t.min(db::IGNORE_FOREVER),
                None => db::IGNORE_FOREVER,
            };
            let reason = req.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
            (db::set_ignored(&st.db, &ids, Some(until), reason).await?, "items_ignored")
        }
        ItemAction::Unignore => (db::set_ignored(&st.db, &ids, None, None).await?, "items_unignored"),
        ItemAction::Reset => (hunts::reset_items(&st.db, &ids, now).await?, "items_reset"),
        ItemAction::Hunt => (hunts::queue_items(&st.db, &ids, now).await?, "items_hunt_requested"),
        ItemAction::Rescan => (hunts::request_rescan(&st.db, &ids, now).await?, "items_rescan_requested"),
    };
    let instances = item_db::instances_of(&st.db, &ids).await?;
    for &instance in &instances {
        match req.action {
            // Run a cycle now on every instance the items belong to.
            ItemAction::Hunt | ItemAction::Rescan => {
                st.hunt.start(instance);
                st.hunt.send(instance, Control::Cycle);
            }
            // The worker announces when an ignore runs out (`hunt::Supervisor::run`); it looks again,
            // and only at that: a planned search re-checks its items before it goes out.
            ItemAction::Ignore | ItemAction::Unignore => {
                st.hunt.send(instance, Control::Ignores);
            }
            ItemAction::Reset => {}
        }
        // Statuses and counts changed: every open GUI (other tabs, other users) refetches them, and
        // so does an API client that listens.
        if affected > 0 {
            let _ = st.hunt.events.send(Event::ItemsUpdated { instance_id: instance });
        }
    }
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        action,
        None,
        json!({ "items": ids.len(), "affected": affected }),
    )
    .await?;
    Ok(Json(ActionResult { affected }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupHunt {
    pub instance_id: i64,
    /// The series' id in the *arr.
    pub series_arr_id: i64,
    /// One season (0 is the specials); omit for every season of the series.
    pub season: Option<i64>,
    /// Count only, queue nothing.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct GroupHuntResult {
    /// Episodes that need a fix and are not ignored or being searched: the ones the hunt covers.
    pub items: u64,
    /// Season searches (for an artist or author: album or book searches) the hunt sends, which is also the search units it costs.
    pub searches: u64,
    /// Episodes queued (0 for a dry run).
    pub queued: u64,
}

/// Hunt a whole season, or every season, of a series with season searches: one search unit per
/// season, however many of its episodes need a fix. For an artist or author, every album or book
/// that needs a fix is searched, one search unit each; a movie has no group.
#[utoipa::path(
    post, path = "/api/v1/items/group-hunt", tag = "items", request_body = GroupHunt,
    responses((status = 200, body = GroupHuntResult), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn group_hunt(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<GroupHunt>,
) -> Result<Json<GroupHuntResult>, ApiError> {
    if req.series_arr_id <= 0 || req.season.is_some_and(|s| !(0..=10_000).contains(&s)) {
        return Err(ApiError::invalid("The series or season is out of range."));
    }
    let inst = db::get_instance(&st.db, valid_id(req.instance_id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let kind = crate::arr::ArrKind::parse(&inst.kind).ok_or(ApiError::INTERNAL)?;
    if kind.movies() || (kind.works() && req.season.is_some()) {
        return Err(ApiError::invalid("Only a Sonarr series or a Whisparr 2 site has seasons."));
    }
    let now = crate::now();
    let found = hunts::group_items(&st.db, inst.id, req.series_arr_id, req.season, now).await?;
    let ids: Vec<i64> = found.iter().map(|(id, _)| *id).collect();
    let seasons: std::collections::BTreeSet<i64> = found.iter().map(|(_, s)| *s).filter(|s| *s >= 0).collect();
    let items = ids.len() as u64;
    // An album or a book has a search of its own.
    let searches = if kind.works() { items } else { seasons.len() as u64 };
    if req.dry_run || ids.is_empty() {
        return Ok(Json(GroupHuntResult { items, searches, queued: 0 }));
    }
    let queued = hunts::queue_items_scoped(&st.db, &ids, now, (!kind.works()).then_some("season")).await?;
    crate::db::auth::audit(
        &st.db,
        now,
        &principal.actor(),
        "group_hunt_requested",
        None,
        json!({ "items": items, "searches": searches, "queued": queued }),
    )
    .await?;
    if queued > 0 {
        st.hunt.start(inst.id);
        st.hunt.send(inst.id, Control::Cycle);
        let _ = st.hunt.events.send(Event::ItemsUpdated { instance_id: inst.id });
    }
    Ok(Json(GroupHuntResult { items, searches, queued }))
}

#[derive(Serialize, ToSchema)]
pub struct InstanceStats {
    pub instance_id: i64,
    pub total: i64,
    pub statuses: BTreeMap<String, i64>,
    /// Actionable (violation or missing) items per kind.
    pub kinds: BTreeMap<String, i64>,
    pub blocked: i64,
}

#[utoipa::path(get, path = "/api/v1/stats", tag = "items", responses((status = 200, body = [InstanceStats])))]
pub async fn stats(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<InstanceStats>>, ApiError> {
    let mut by: BTreeMap<i64, InstanceStats> = BTreeMap::new();
    for inst in db::list_instances(&st.db).await? {
        by.insert(
            inst.id,
            InstanceStats {
                instance_id: inst.id,
                total: 0,
                statuses: BTreeMap::new(),
                kinds: BTreeMap::new(),
                blocked: 0,
            },
        );
    }
    // Only the counting is kept; the instances are read fresh, so one added or deleted shows at once.
    let rows = st.counts.stats(item_db::stats(&st.db, crate::now())).await?;
    for (instance_id, status, k, blocked, n) in rows.iter() {
        let (instance_id, k, blocked, n) = (*instance_id, *k, *blocked, *n);
        let Some(s) = by.get_mut(&instance_id) else { continue };
        s.total += n;
        *s.statuses.entry(status.clone()).or_default() += n;
        if status == "violation" || status == "missing" {
            for name in kinds::names(k as u8) {
                *s.kinds.entry(name.to_owned()).or_default() += n;
            }
            if blocked != 0 && status == "violation" {
                s.blocked += n;
            }
        }
    }
    Ok(Json(by.into_values().collect()))
}
