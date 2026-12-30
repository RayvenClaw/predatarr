//! `/targets` and `/languages`.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::items as item_db;
use crate::db::library::{self as db, TargetRow, Update};
use crate::db::waivers;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::lang::Lang;
use crate::rules::{self, Facts, FileEvidence, Policy, Status, TargetDef, kinds};
use crate::settings::InstanceSettings;

const SAMPLES: usize = 50;

#[derive(Serialize, ToSchema)]
pub struct TargetOut {
    pub id: i64,
    pub name: String,
    pub definition: TargetDef,
    pub updated_at: i64,
    /// Instances whose assignments use this target.
    pub used_by: Vec<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    pub definition: TargetDef,
    /// Limit the preview to one instance.
    pub instance_id: Option<i64>,
    /// The saved target being edited: the answer then says what the new definition changes for the
    /// items that use it (`change`).
    pub target_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct Count {
    pub key: String,
    pub count: usize,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewSample {
    pub item_id: i64,
    pub instance_id: i64,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// The name of the episode, album, book or scene.
    pub episode_title: Option<String>,
    pub status: Status,
    pub kinds: Vec<String>,
    pub audio: Vec<String>,
    pub subtitles: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewOut {
    pub total: usize,
    pub statuses: Vec<Count>,
    pub kinds: Vec<Count>,
    /// Items whose status unclear subtitle data alone decides (`undetermined_subtitles`).
    pub subs_unclear: usize,
    /// Up to 50 items, violations first.
    pub samples: Vec<PreviewSample>,
    /// What saving would change, against the definition stored now. `null` without `target_id`.
    pub change: Option<PreviewChange>,
}

/// The difference between a target's stored and its new definition, over the items that use it.
#[derive(Default, Serialize, ToSchema)]
pub struct PreviewChange {
    /// Items that use the target (of the instance previewed).
    pub items: usize,
    /// Need fixing with the new definition, and do not now.
    pub new_findings: usize,
    /// Need fixing now, and no longer would.
    pub cleared: usize,
    /// Need fixing both ways, but for another reason.
    pub changed: usize,
    /// Searches one round over the new findings costs, at most: a season counts once where the hunt
    /// would search it as a whole. What a profile blocks is not taken off.
    pub searches_added: usize,
    /// The same for the findings that go.
    pub searches_saved: usize,
    /// Up to 25 new findings, then up to 25 cleared ones.
    pub samples: Vec<PreviewFlip>,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewFlip {
    pub item_id: i64,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// The name of the episode, album, book or scene.
    pub episode_title: Option<String>,
    pub before: Status,
    pub after: Status,
    /// What needs fixing: with the new definition for a new finding, with the old for a cleared one.
    pub kinds: Vec<String>,
    pub audio: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct LanguageOut {
    pub code: String,
    pub name: String,
}

fn conflict_name() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "A target with this name exists.")
}

fn to_out(row: TargetRow, used_by: Vec<i64>) -> Result<TargetOut, ApiError> {
    let definition = serde_json::from_str(&row.definition_json).map_err(ApiError::internal)?;
    Ok(TargetOut { id: row.id, name: row.name, definition, updated_at: row.updated_at, used_by })
}

fn validated(mut def: TargetDef) -> Result<TargetDef, ApiError> {
    def.validate().map_err(ApiError::invalid)?;
    Ok(def)
}

async fn audit(st: &AppState, p: &Principal, action: &str, id: i64, detail: serde_json::Value) -> Result<(), ApiError> {
    let target = format!("target:{id}");
    crate::db::auth::audit(&st.db, crate::now(), &p.actor(), action, Some(&target), detail).await?;
    Ok(())
}

/// Re-evaluate every instance that uses the target; if it can use external
/// subtitles, also resync so they are fetched for its items.
async fn reevaluate(st: &AppState, target_id: i64, wants_external: bool) -> Result<(), ApiError> {
    let instances = db::target_users(&st.db, target_id).await?;
    if wants_external {
        for &instance in &instances {
            st.hunt.request_sync(instance);
        }
    }
    st.hunt.evaluate_soon(instances).await.map_err(ApiError::internal)
}

#[utoipa::path(get, path = "/api/v1/targets", tag = "targets", responses((status = 200, body = [TargetOut])))]
pub async fn list_targets(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<TargetOut>>, ApiError> {
    let mut out = Vec::new();
    for row in db::list_targets(&st.db).await? {
        let used = db::target_users(&st.db, row.id).await?;
        out.push(to_out(row, used)?);
    }
    Ok(Json(out))
}

#[utoipa::path(
    post, path = "/api/v1/targets", tag = "targets", request_body = TargetDef,
    responses((status = 201, body = TargetOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_target(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(mut def): ApiJson<TargetDef>,
) -> Result<(StatusCode, Json<TargetOut>), ApiError> {
    // A new target counts unclear subtitle data as missing unless it says otherwise; targets saved
    // before the setting existed keep `unknown` (SPEC §4.1).
    def.undetermined_subtitles.get_or_insert(rules::UndeterminedSubtitles::Fail);
    // And rejects camera, telesync, telecine, workprint and screener sources (SPEC §4.1).
    def.quality.reject_low_sources.get_or_insert(true);
    let def = validated(def)?;
    let json = serde_json::to_string(&def).map_err(ApiError::internal)?;
    let Some(id) = db::insert_target(&st.db, &def.name, &json, crate::now()).await? else {
        // A taken name says so first; otherwise the install is full.
        let taken = db::list_targets(&st.db).await?.iter().any(|t| t.name.eq_ignore_ascii_case(&def.name));
        if !taken && db::counts(&st.db).await?.1 >= db::MAX_TARGETS {
            return Err(ApiError::invalid("predatarr holds at most 200 targets: delete one first."));
        }
        return Err(conflict_name());
    };
    audit(&st, &principal, "target_created", id, json!({ "name": def.name })).await?;
    let row = db::get_target(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((StatusCode::CREATED, Json(to_out(row, vec![])?)))
}

#[utoipa::path(
    get, path = "/api/v1/targets/{id}", tag = "targets", params(("id" = i64, Path)),
    responses((status = 200, body = TargetOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_target(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<TargetOut>, ApiError> {
    let row = db::get_target(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let used = db::target_users(&st.db, row.id).await?;
    Ok(Json(to_out(row, used)?))
}

#[utoipa::path(
    put, path = "/api/v1/targets/{id}", tag = "targets", params(("id" = i64, Path)), request_body = TargetDef,
    responses((status = 200, body = TargetOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn update_target(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(def): ApiJson<TargetDef>,
) -> Result<Json<TargetOut>, ApiError> {
    let id = valid_id(id)?;
    let def = validated(def)?;
    let json = serde_json::to_string(&def).map_err(ApiError::internal)?;
    match db::update_target(&st.db, id, &def.name, &json, crate::now()).await? {
        Update::Done => {}
        Update::NotFound => return Err(ApiError::NOT_FOUND),
        Update::NameTaken => return Err(conflict_name()),
    }
    audit(&st, &principal, "target_updated", id, json!({ "name": def.name })).await?;
    reevaluate(&st, id, def.wants_external_subs()).await?;
    let row = db::get_target(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let used = db::target_users(&st.db, id).await?;
    Ok(Json(to_out(row, used)?))
}

#[utoipa::path(
    delete, path = "/api/v1/targets/{id}", tag = "targets", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn delete_target(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    if !db::target_users(&st.db, id).await?.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "target_in_use",
            "An instance still uses this target. Change its assignments first.",
        ));
    }
    let name = db::get_target(&st.db, id).await?.map(|t| t.name);
    if !db::delete_target(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    // The name, so the compliance trend can still say which rule went.
    audit(&st, &principal, "target_deleted", id, json!({ "name": name })).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn split_langs(column: &str) -> Vec<String> {
    column.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// Dry-run a target definition against the library. Writes nothing.
#[utoipa::path(
    post, path = "/api/v1/targets/preview", tag = "targets", request_body = PreviewRequest,
    responses((status = 200, body = PreviewOut), (status = 400, body = ErrorBody)),
)]
pub async fn preview_target(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<PreviewRequest>,
) -> Result<Json<PreviewOut>, ApiError> {
    let def = validated(req.definition)?;
    if let Some(id) = req.instance_id {
        db::get_instance(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    }
    let old = match req.target_id {
        Some(id) => {
            let row = db::get_target(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
            Some((id, serde_json::from_str::<TargetDef>(&row.definition_json).map_err(ApiError::internal)?))
        }
        None => None,
    };
    let mut policies: HashMap<i64, InstanceRules> = HashMap::new();
    for i in db::list_instances(&st.db).await? {
        let s = InstanceSettings::from_db(&i.settings_json);
        let meta = crate::hunt::sync::Meta::from_cache(db::get_cache(&st.db, i.id).await?.as_ref());
        policies.insert(
            i.id,
            InstanceRules {
                policy: Policy { monitored_only: s.monitored_only, skip_unreleased: s.skip_unreleased },
                cutoff_scores: crate::hunt::preflight::Preflight::new(&meta).cutoff_scores(),
                season_pack: s.season_pack_threshold,
                upgrade_cap: s.daily_upgrade_cap as usize,
                hunted: [&def.hunt, &old.as_ref().and_then(|(_, d)| d.hunt.clone())].map(|h| hunted(h.as_ref(), &s)),
            },
        );
    }
    let (def, old, policies) = (Arc::new(def), Arc::new(old), Arc::new(policies));
    let mut tally = Tally { change: old.is_some().then(Diff::default), ..Tally::default() };
    let mut rows = std::pin::pin!(item_db::preview_rows(&st.db, req.instance_id).chunks(PREVIEW_BATCH));
    while let Some(batch) = rows.next().await {
        let batch = batch.into_iter().collect::<Result<Vec<_>, _>>()?;
        let (def, old, policies) = (Arc::clone(&def), Arc::clone(&old), Arc::clone(&policies));
        tally = tokio::task::spawn_blocking(move || {
            tally.add(&def, old.as_ref().as_ref(), &batch, &policies);
            tally
        })
        .await?;
    }
    Ok(Json(tally.out(&policies)))
}

/// The kinds the hunt searches for on an instance under a target's hunt policy (SPEC §5.7).
fn hunted(h: Option<&rules::HuntOverrides>, s: &InstanceSettings) -> u8 {
    if !s.hunting_enabled {
        return 0;
    }
    let on = |set: Option<bool>, own: bool, kind: u8| if set.unwrap_or(own) { kind } else { 0 };
    let subs = h.and_then(|h| h.subtitle_fix).unwrap_or(s.subtitle_fix) == crate::settings::SubtitleFix::Search;
    on(h.and_then(|h| h.hunt_missing), s.hunt_missing, kinds::MISSING)
        | on(h.and_then(|h| h.hunt_quality), s.hunt_quality, kinds::QUALITY)
        | on(h.and_then(|h| h.hunt_audio), s.hunt_audio, kinds::AUDIO)
        | on(None, subs, kinds::SUBTITLE)
}

/// What a preview needs to know of an instance to judge its items.
struct InstanceRules {
    policy: Policy,
    /// Quality profile id to its cutoff format score (above 0 only).
    cutoff_scores: HashMap<i64, i64>,
    season_pack: f64,
    /// `daily_upgrade_cap`: a season with more findings than it is searched episode by episode.
    upgrade_cap: usize,
    /// Kinds the hunt searches for, with the new definition and with the stored one.
    hunted: [u8; 2],
}

/// (instance, series, season) and its findings: what one season search could cover.
type Seasons = HashMap<(i64, i64, i64), usize>;

/// What a changed definition does, while the library is read.
#[derive(Default)]
struct Diff {
    out: PreviewChange,
    cleared: Vec<PreviewFlip>,
    /// Aired, monitored episodes per season.
    sizes: Seasons,
    /// Searchable findings that come and go: per season, and movies.
    added: (Seasons, usize),
    saved: (Seasons, usize),
}

/// Flips shown per direction.
const FLIPS: usize = 25;

impl Diff {
    fn add(&mut self, row: &item_db::PreviewRow, before: &rules::Finding, after: &rules::Finding, hunted: [u8; 2]) {
        let open = |f: &rules::Finding| matches!(f.status, Status::Violation | Status::Missing);
        self.out.items += 1;
        let season = row.series_arr_id.zip(row.season).map(|(s, n)| (row.instance_id, s, n));
        if let Some(key) = season.filter(|_| after.status != Status::Excluded) {
            *self.sizes.entry(key).or_default() += 1;
        }
        let (list, lane, f, hunted) = match (open(before), open(after)) {
            (false, true) => {
                self.out.new_findings += 1;
                (&mut self.out.samples, &mut self.added, after, hunted[0])
            }
            (true, false) => {
                self.out.cleared += 1;
                (&mut self.cleared, &mut self.saved, before, hunted[1])
            }
            (true, true) => {
                self.out.changed += usize::from(before.kinds != after.kinds);
                return;
            }
            (false, false) => return,
        };
        if f.kinds & hunted != 0 {
            match season {
                Some(key) => *lane.0.entry(key).or_default() += 1,
                None => lane.1 += 1,
            }
        }
        if list.len() < FLIPS {
            list.push(PreviewFlip {
                item_id: row.id,
                title: row.title.clone(),
                season: row.season,
                episode: row.episode,
                episode_title: row.episode_title.clone(),
                before: before.status,
                after: after.status,
                kinds: kinds::names(f.kinds).into_iter().map(str::to_owned).collect(),
                audio: split_langs(&row.audio_langs),
            });
        }
    }

    fn out(mut self, rules: &HashMap<i64, InstanceRules>) -> PreviewChange {
        let units = |(seasons, movies): &(Seasons, usize), sizes: &Seasons| {
            let of = |(key, n): (&(i64, i64, i64), &usize)| {
                let share = *n as f64 / sizes.get(key).copied().unwrap_or(0).max(1) as f64;
                let pack = rules.get(&key.0).is_some_and(|r| share >= r.season_pack && *n <= r.upgrade_cap);
                if *n >= 2 && pack { 1 } else { *n }
            };
            movies + seasons.iter().map(of).sum::<usize>()
        };
        self.out.searches_added = units(&self.added, &self.sizes);
        self.out.searches_saved = units(&self.saved, &self.sizes);
        self.out.samples.append(&mut self.cleared);
        self.out
    }
}

/// Items judged at a time: a whole library at once held some 60 MB per edit of a target.
const PREVIEW_BATCH: usize = 2000;

/// What a preview has counted so far.
#[derive(Default)]
struct Tally {
    total: usize,
    subs_unclear: usize,
    statuses: HashMap<&'static str, usize>,
    kind_counts: HashMap<&'static str, usize>,
    // One bucket per status rank, each capped, so memory stays bounded.
    buckets: [Vec<PreviewSample>; 5],
    change: Option<Diff>,
}

impl Tally {
    fn add(
        &mut self,
        def: &TargetDef,
        old: Option<&(i64, TargetDef)>,
        rows: &[item_db::PreviewRow],
        policies: &HashMap<i64, InstanceRules>,
    ) {
        let Self { statuses, kind_counts, buckets, change, .. } = self;
        self.total += rows.len();
        for row in rows {
            let file: Option<FileEvidence> = row.file_json.as_deref().and_then(|j| serde_json::from_str(j).ok());
            let rules_of = policies.get(&row.instance_id);
            let policy = rules_of.map_or(Policy { monitored_only: true, skip_unreleased: true }, |r| r.policy);
            let cutoff_score = rules_of.zip(row.quality_profile_id).and_then(|(r, p)| r.cutoff_scores.get(&p).copied());
            let facts = Facts {
                monitored: row.monitored,
                available: row.available,
                original: row.original_lang.as_deref().and_then(Lang::parse),
                file: file.as_ref(),
                cutoff_score,
            };
            let mut f = rules::evaluate(Some(def), &facts, policy);
            // What a person waived counts here as in the evaluation, or the preview of an unchanged
            // target disagrees with Findings.
            let waived = waivers::in_force_of(
                row.waiver_kinds,
                row.waiver_file_key.as_deref(),
                row.waiver_file_kinds,
                file.as_ref(),
            );
            rules::waive(&mut f, waived);
            // Only the items this target judges now: nothing changes for the others.
            if let (Some(diff), Some((id, old))) = (change.as_mut(), old)
                && row.target_id == Some(*id)
            {
                let mut before = rules::evaluate(Some(old), &facts, policy);
                rules::waive(&mut before, waived);
                diff.add(row, &before, &f, rules_of.map_or([0; 2], |r| r.hunted));
            }
            self.subs_unclear += usize::from(f.trace.subtitles_unclear && f.status != Status::Ok);
            *statuses.entry(f.status.as_str()).or_default() += 1;
            if matches!(f.status, Status::Violation | Status::Missing) {
                for k in kinds::names(f.kinds) {
                    *kind_counts.entry(k).or_default() += 1;
                }
            }
            let rank = match f.status {
                Status::Violation => 0,
                Status::Unknown => 1,
                Status::Missing => 2,
                Status::Ok => 3,
                Status::Excluded => 4,
            };
            if buckets[rank].len() < SAMPLES {
                buckets[rank].push(PreviewSample {
                    item_id: row.id,
                    instance_id: row.instance_id,
                    title: row.title.clone(),
                    season: row.season,
                    episode: row.episode,
                    episode_title: row.episode_title.clone(),
                    status: f.status,
                    kinds: kinds::names(f.kinds).into_iter().map(str::to_owned).collect(),
                    audio: split_langs(&row.audio_langs),
                    subtitles: split_langs(&row.sub_langs),
                });
            }
        }
    }

    fn out(self, rules: &HashMap<i64, InstanceRules>) -> PreviewOut {
        let Self { total, subs_unclear, statuses, kind_counts, buckets, change } = self;
        let mut statuses: Vec<Count> = statuses.into_iter().map(|(k, v)| Count { key: k.into(), count: v }).collect();
        statuses.sort_by(|a, b| a.key.cmp(&b.key));
        let mut kinds_out: Vec<Count> =
            kind_counts.into_iter().map(|(k, v)| Count { key: k.into(), count: v }).collect();
        kinds_out.sort_by(|a, b| a.key.cmp(&b.key));
        PreviewOut {
            total,
            statuses,
            kinds: kinds_out,
            subs_unclear,
            samples: buckets.into_iter().flatten().take(SAMPLES).collect(),
            change: change.map(|c| c.out(rules)),
        }
    }
}

/// Every language predatarr knows, for the language picker.
#[utoipa::path(get, path = "/api/v1/languages", tag = "targets", responses((status = 200, body = [LanguageOut])))]
pub async fn languages(_: Principal) -> Json<Vec<LanguageOut>> {
    Json(Lang::all().into_iter().map(|l| LanguageOut { code: l.to_string(), name: l.name().to_owned() }).collect())
}
