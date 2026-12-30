//! The queue scan (docs/specs/queue-automation.md §5): read the *arr queue,
//! sort the entries, and for each stale or import-blocked download either
//! propose an action or, in auto mode, run it after checking it again.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::claims;
use super::classify::{self, ArrBlock, Class, Group, Seen};
use super::verify::{self, Decision, Subject, Verdict};
use crate::arr::models::{Command, ManualImportFile, QualityProfile, QueuePage, QueueRecord};
use crate::arr::{ArrClient, ArrError, ArrKind, RemoveOptions, retry};
use crate::db::library::{self as lib, InstanceRow};
use crate::db::queue::{self as qdb, ActionRow, NewAction, Numbering, SeenRow, state};
use crate::filter::{facts, language};
use crate::hunt::sync::{Meta, SyncError, parse_each};
use crate::hunt::{Deps, Event, Resolved, Resolver, SeriesType, cycle};
use crate::lang::Lang;
use crate::rules::FileEvidence;
use crate::settings::{InstanceSettings, QueueMode};
use crate::titles::index::{MediaKind, release_names, release_names_dated};

/// Queue entries read per scan, as many as the ten pages of 200 read before.
const MAX_ENTRIES: usize = 2000;
/// An `executing` action older than this belongs to a crashed run.
pub const STUCK_EXECUTING: i64 = 600;
/// Finished downloads judged per scan, those that have waited longest for it first.
const EVAL_PER_RUN: usize = 20;
/// Files of one download considered (a season pack holds a few dozen).
const MAX_FILES: usize = 200;
const COMMAND_POLL: Duration = Duration::from_secs(2);
/// How long a scan waits for an import it sent; one that takes longer is followed by later scans.
const COMMAND_WAIT: Duration = Duration::from_secs(60);
/// An import the *arr has not finished after this long is given up.
const IMPORT_GIVE_UP: i64 = 6 * 3600;
/// How long approved actions survive their downloads missing from the queue after a try in vain: an
/// *arr that restarted lists no downloads until it has asked its clients again.
const GONE_GRACE: i64 = 600;
const DAY: i64 = 86_400;

#[derive(Debug, Default)]
pub struct Report {
    pub proposed: usize,
    pub done: usize,
    pub failed: usize,
    /// The library changed (an import ran).
    pub items_changed: bool,
}

/// Reasons recorded on an action.
pub mod reason {
    pub const BETTER: &str = "better_download";
    pub const FAILED: &str = "failed";
    pub const STALLED: &str = "stalled";
    pub const UNIMPORTABLE: &str = "unimportable";
    /// The *arr says it is no upgrade, and predatarr finds it no better.
    pub const NOT_UPGRADE: &str = "not_upgrade";
    /// A download still in progress that would be no upgrade once finished.
    pub const PENDING_NOT_UPGRADE: &str = "pending_not_upgrade";
    /// No better for the target, but the *arr's own rules call it an upgrade and nothing wanted
    /// is lost; the *arr matched the release by id only, so it waits for a manual import.
    pub const ARR_UPGRADE: &str = "arr_upgrade";
    /// The *arr matched the file to the episode it grabbed, but the release's name numbers it
    /// otherwise, so it asks a person (spec §12). Never automatic.
    pub const EPISODE_MISMATCH: &str = "episode_mismatch";
    /// The same, by a numbering a person confirmed for the series before.
    pub const EPISODE_OFFSET: &str = "episode_offset";
    /// A person chose to import a download predatarr made no proposal for (spec §5.7).
    pub const MANUAL_IMPORT: &str = "manual_import";
    /// A person chose to remove a download predatarr made no proposal for.
    pub const MANUAL_REMOVE: &str = "manual_remove";
    /// A download that should be moving made no progress for `queue_no_progress_remove_after`.
    pub const NO_PROGRESS: &str = "no_progress";
    pub const ALL: &[&str] = &[
        BETTER,
        FAILED,
        STALLED,
        UNIMPORTABLE,
        NOT_UPGRADE,
        PENDING_NOT_UPGRADE,
        ARR_UPGRADE,
        EPISODE_MISMATCH,
        EPISODE_OFFSET,
        MANUAL_IMPORT,
        MANUAL_REMOVE,
        NO_PROGRESS,
    ];
}

pub fn action_for(reason: &str) -> &'static str {
    let import = matches!(
        reason,
        reason::BETTER
            | reason::ARR_UPGRADE
            | reason::EPISODE_MISMATCH
            | reason::EPISODE_OFFSET
            | reason::MANUAL_IMPORT
    );
    if import { "import" } else { "remove" }
}

struct Ctx {
    resolver: Resolver,
    profiles: Vec<QualityProfile>,
    /// Numberings a person confirmed (spec §12).
    numberings: HashSet<Numbering>,
}

async fn load_ctx(deps: &Deps, instance_id: i64) -> Result<Ctx, SyncError> {
    let resolver = Resolver::load(&deps.db, instance_id).await?;
    let meta = Meta::from_cache(lib::get_cache(&deps.db, instance_id).await?.as_ref());
    let numberings = qdb::numberings(&deps.db, instance_id).await?;
    Ok(Ctx { resolver, profiles: meta.profiles, numberings })
}

pub(crate) async fn fetch_queue(client: &ArrClient) -> Result<Vec<QueueRecord>, ArrError> {
    let unknown = match client.kind {
        ArrKind::Radarr | ArrKind::WhisparrV3 => "includeUnknownMovieItems",
        ArrKind::Sonarr | ArrKind::Whisparr => "includeUnknownSeriesItems",
        ArrKind::Lidarr => "includeUnknownArtistItems",
        ArrKind::Readarr | ArrKind::Chaptarr => "includeUnknownAuthorItems",
    };
    // One page holding the whole queue: one snapshot. Read 200 at a time, the queue changed between
    // the pages (downloads finish and start all the time) and entries moved across the boundary:
    // one came twice, which broke a scan on `queue_seen`'s key, or not at all, which expired its
    // proposal as "gone from the queue" and restarted its wait (Sonarr with a few hundred
    // downloads: the same removals were proposed, expired and proposed again for hours).
    let q: QueuePage = client
        .get_list(
            "/api/v3/queue",
            &[("page", "1".into()), ("pageSize", MAX_ENTRIES.to_string()), (unknown, "true".into())],
        )
        .await?;
    let mut skipped = 0;
    Ok(unique(parse_each(q.records, QueueRecord::valid, &mut skipped)))
}

/// The records, each id once: an entry listed twice must not break the scan on `queue_seen`'s key.
fn unique(records: impl IntoIterator<Item = QueueRecord>) -> Vec<QueueRecord> {
    let mut ids = HashSet::new();
    records.into_iter().filter(|r| ids.insert(r.id)).collect()
}

/// Bytes still to download over `records`, each download once, leaving out the downloads in
/// `left` (by group key). Sonarr lists a season pack as one record per episode, and every one of
/// them carries the whole download's size: summed per record, a 70 GB pack of 20 episodes read as
/// 1.4 TB. Records of one download should agree; the largest is taken in case one lags.
pub(crate) fn bytes_waiting(records: &[QueueRecord], left: &HashSet<String>) -> i64 {
    let mut per_download: HashMap<String, i64> = HashMap::new();
    for r in records {
        let key = r.group_key();
        if left.contains(&key) {
            continue;
        }
        if let Some(bytes) = r.bytes_left() {
            let b = per_download.entry(key).or_insert(0);
            *b = (*b).max(bytes);
        }
    }
    per_download.into_values().fold(0_i64, i64::saturating_add)
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

// ---------------------------------------------------------------------------
// Judging a finished download
// ---------------------------------------------------------------------------

/// Reasons the *arr gives for not importing that predatarr may second-guess:
/// the ones that say the file is no upgrade. Anything else (sample, unknown
/// series, file already there, no space…) is a real obstacle.
fn overridable(reason: &str) -> bool {
    let r = reason.to_lowercase();
    r.contains("upgrade") || r.contains("cutoff") || r.contains("custom format score")
}

/// Sonarr's "Episode 1x08 was unexpected considering the … folder name": it matched the file to an
/// episode, but the release's name gives another number, and it then waits for a person.
fn other_number(reason: &str) -> bool {
    let r = reason.to_lowercase();
    r.starts_with("episode") && r.contains("unexpected considering the")
}

#[derive(Debug, Clone)]
struct ItemRef {
    id: i64,
    arr_id: i64,
    title: String,
    season: Option<i64>,
    episode: Option<i64>,
}

/// How the release's name numbers the one episode of a file, beside the *arr's own number.
#[derive(Debug, Clone)]
struct Renumbered {
    /// `S01E21`, or `13` for an absolute number.
    name: String,
    /// The *arr's, `S01E08`.
    item: String,
    numbering: Numbering,
    /// A person confirmed this numbering for the series before.
    known: bool,
}

/// `None` unless both numbers are certain and one episode is meant.
fn renumbered(fe: &FileEval, title: &str, known: &HashSet<Numbering>) -> Option<Renumbered> {
    let [item] = fe.items.as_slice() else { return None };
    let named = facts::episodes(title)?;
    let [number] = named.numbers.as_slice() else { return None };
    let (season, episode) = (item.season?, item.episode?);
    let numbering = Numbering {
        series_arr_id: fe.series_arr_id?,
        name_season: named.named_season().map_or(-1, i64::from),
        season,
        shift: i64::from(*number).checked_sub(episode)?,
    };
    Some(Renumbered {
        name: named.season.map_or_else(|| number.to_string(), |s| format!("S{s:02}E{number:02}")),
        item: format!("S{season:02}E{episode:02}"),
        known: known.contains(&numbering),
        numbering,
    })
}

#[derive(Debug, Clone)]
struct FileEval {
    file: ManualImportFile,
    kind: &'static str,
    items: Vec<ItemRef>,
    series_arr_id: Option<i64>,
    verdict: Option<Verdict>,
    /// Why the file was not judged at all.
    skip: Option<&'static str>,
    /// With `skip` = `episode_mismatch`: the two numbers, when both are certain.
    renumbered: Option<Renumbered>,
    selected: bool,
}

impl FileEval {
    /// Held back by its number alone.
    fn number_only(&self) -> bool {
        self.skip == Some("episode_mismatch")
    }

    /// Held back by its number alone, and that numbering was confirmed before.
    fn number_known(&self) -> bool {
        self.number_only() && self.renumbered.as_ref().is_some_and(|r| r.known)
    }

    /// The *arr would import it itself but for the number: it names no other reason, and predatarr
    /// does not know the file to be worse. Or predatarr finds it better.
    fn number_worth_asking(&self) -> bool {
        self.verdict.as_ref().is_some_and(|v| match v.decision {
            Decision::Better => true,
            _ if self.file.rejections.iter().any(|r| overridable(&r.reason)) => false,
            Decision::Unverifiable => true,
            Decision::NotBetter => v.arr_upgrade,
        })
    }
}

#[derive(Debug, Default)]
struct ImportEval {
    files: Vec<FileEval>,
    /// Why nothing will be imported.
    note: Option<String>,
    /// Some file could not be judged either way.
    unverifiable: bool,
    /// The plan rests on a numbering nobody has confirmed: only a person may run it.
    ask_number: bool,
}

impl ImportEval {
    fn plan(&self) -> impl Iterator<Item = &FileEval> {
        self.files.iter().filter(|f| f.selected)
    }

    fn has_plan(&self) -> bool {
        self.files.iter().any(|f| f.selected)
    }

    /// Why the plan would be imported: some file is better for the target, or else every file
    /// is the *arr's own upgrade.
    fn import_reason(&self) -> &'static str {
        if self.ask_number {
            reason::EPISODE_MISMATCH
        } else if self.plan().any(|f| f.verdict.as_ref().is_some_and(|v| v.decision == Decision::Better)) {
            reason::BETTER
        } else if self.plan().any(FileEval::number_known) {
            reason::EPISODE_OFFSET
        } else {
            reason::ARR_UPGRADE
        }
    }

    /// The listing agrees with the *arr's "not an upgrade": there are files,
    /// none is better, and each is this download's, matched to what was
    /// grabbed, and held back only by upgrade-type rejections. A current file
    /// predatarr can't compare doesn't stop it: the *arr has compared.
    fn confirms_no_upgrade(&self) -> bool {
        !self.files.is_empty()
            && !self.has_plan()
            && self.files.iter().all(|f| {
                !matches!(
                    f.skip,
                    Some(
                        "rejected_by_arr" | "episode_mismatch" | "outside_download" | "other_download" | "not_matched"
                    )
                ) && !f.verdict.as_ref().is_some_and(|v| v.arr_upgrade)
            })
    }

    fn item_ids(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.plan().flat_map(|f| f.items.iter().map(|i| i.id)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    fn detail(&self) -> Vec<Value> {
        self.files
            .iter()
            .map(|f| {
                let q = f.file.quality_model().quality;
                json!({
                    "name": clip(basename(&f.file.path), 200),
                    "quality": q.name,
                    "languages": f.file.language_names(),
                    "size": f.file.size,
                    "custom_format_score": f.file.custom_format_score,
                    "items": f.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>(),
                    "rejections": f.file.rejections.iter().take(5).map(|r| clip(&r.reason, 200)).collect::<Vec<_>>(),
                    "verdict": f.verdict,
                    "skip": f.skip,
                    "numbering": f.renumbered.as_ref().map(|r| json!({
                        "name": r.name,
                        "item": r.item,
                        "known": r.known,
                        "series_arr_id": r.numbering.series_arr_id,
                        "name_season": r.numbering.name_season,
                        "season": r.numbering.season,
                        "shift": r.numbering.shift,
                    })),
                    "selected": f.selected,
                })
            })
            .collect()
    }
}

fn combine(verdicts: Vec<Verdict>) -> Verdict {
    let decision = if verdicts.iter().all(|v| v.decision == Decision::Better) {
        Decision::Better
    } else if verdicts.iter().any(|v| v.decision == Decision::NotBetter) {
        Decision::NotBetter
    } else {
        Decision::Unverifiable
    };
    // The episodes mostly share their reasons: each is named once, in the order they come.
    let each_once = |reasons: fn(&Verdict) -> &[String]| {
        let mut seen = HashSet::new();
        verdicts.iter().flat_map(reasons).filter(|r| seen.insert(*r)).cloned().collect()
    };
    Verdict {
        decision,
        improves: each_once(|v| &v.improves),
        blocks: each_once(|v| &v.blocks),
        inferred: verdicts.iter().any(|v| v.inferred),
        // Every entry the *arr would upgrade: one that it would not makes the download no upgrade.
        arr_upgrade: verdicts.iter().all(|v| v.arr_upgrade),
    }
}

/// Which library items a listed file belongs to, taken from what the grab
/// itself named: the file must match the queue entries, never just a parse.
fn identity(kind: ArrKind, f: &ManualImportFile, g: &Group) -> Option<(&'static str, Vec<i64>, Option<i64>)> {
    match kind {
        // A listed album or book is many files; the app sorts them in itself, and what it cannot is
        // left to a person there.
        ArrKind::Lidarr | ArrKind::Readarr | ArrKind::Chaptarr => None,
        ArrKind::Radarr | ArrKind::WhisparrV3 => {
            let id = f.movie.as_ref()?.id;
            (id > 0 && g.records.iter().any(|r| r.movie_id == Some(id))).then(|| ("movie", vec![id], None))
        }
        ArrKind::Sonarr | ArrKind::Whisparr => {
            let series = f.series.as_ref()?.id;
            let grabbed: HashSet<i64> = g.records.iter().filter_map(|r| r.episode_id).collect();
            let episodes: Vec<i64> = f.episodes.iter().map(|e| e.id).collect();
            let ok = series > 0
                && g.records.iter().any(|r| r.series_id == Some(series))
                && !episodes.is_empty()
                && episodes.iter().all(|e| grabbed.contains(e));
            ok.then_some(("episode", episodes, Some(series)))
        }
    }
}

fn inside_download(g: &Group, path: &str) -> bool {
    match g.records.iter().find_map(|r| r.output_path.as_deref().filter(|p| !p.is_empty())) {
        None => true,
        Some(out) => {
            let out = out.trim_end_matches(['/', '\\']);
            path.strip_prefix(out).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '\\']))
        }
    }
}

/// List the files of a finished download and judge each against its item.
async fn evaluate_import(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    ctx: &Ctx,
    g: &Group,
    now: i64,
) -> Result<ImportEval, SyncError> {
    let Some(download) = g.download_id() else {
        return Ok(ImportEval { note: Some("no_download_id".into()), ..ImportEval::default() });
    };
    let listing: Vec<Value> = client
        .get("/api/v3/manualimport", &[("downloadId", download.to_owned()), ("filterExistingFiles", "true".into())])
        .await?;
    let mut skipped = 0;
    let mut files = parse_each(listing, ManualImportFile::valid, &mut skipped);
    files.truncate(MAX_FILES);
    record_claims(deps, inst, client.kind, g, &files, now).await;
    let mut eval = ImportEval::default();
    if files.is_empty() {
        // An empty listing proves nothing by itself: a `matched_by_id` download predatarr has just
        // imported lists no files while it is still in the queue. Only the *arr's own word that
        // nothing in it can be imported makes the download unimportable.
        eval.unverifiable = !arr_finds_nothing_to_import(g);
        eval.note = Some("no_files".into());
        return Ok(eval);
    }
    for file in files {
        let mut fe = FileEval {
            file,
            kind: "movie",
            items: vec![],
            series_arr_id: None,
            verdict: None,
            skip: None,
            renumbered: None,
            selected: false,
        };
        fe.skip = judge(deps, inst, client.kind, ctx, g, &mut fe).await?;
        if fe.number_only() {
            fe.renumbered = renumbered(&fe, &g.title(), &ctx.numberings);
        }
        // A file the *arr refuses is judged all the same: one that would be better keeps the
        // download from being removed as unimportable, which needs proof that it is no better.
        eval.unverifiable |= fe.verdict.as_ref().is_some_and(|v| {
            v.decision == Decision::Unverifiable
                || v.arr_upgrade
                || (fe.skip.is_some() && v.decision == Decision::Better)
        });
        eval.files.push(fe);
    }
    let by_id = g.arr_block == Some(ArrBlock::MatchedById);
    if by_id {
        check_names(deps, inst, g, &mut eval).await?;
    }
    select(&mut eval, by_id);
    if !eval.has_plan() {
        select_renumbered(&mut eval);
    }
    if !eval.has_plan() {
        eval.note = eval
            .files
            .iter()
            .find_map(|f| f.verdict.as_ref().and_then(|v| v.blocks.first().cloned()))
            .or_else(|| eval.files.iter().find_map(|f| f.skip.map(str::to_owned)));
    }
    Ok(eval)
}

/// Keep what each listed file's name claimed against what the *arr read from it (spec §10). Only
/// evidence: a failure is logged and the scan goes on.
async fn record_claims(
    deps: &Deps,
    inst: &InstanceRow,
    kind: ArrKind,
    g: &Group,
    files: &[ManualImportFile],
    now: i64,
) {
    let block = g.arr_block.map(ArrBlock::as_str);
    for f in files {
        let Some(c) = claims::claim(kind, g, f, block) else { continue };
        if let Err(e) = qdb::upsert_claim(&deps.db, inst.id, &c, now).await {
            tracing::warn!(instance = inst.id, error = %e, "storing a quality claim failed");
            return;
        }
    }
}

/// The *arr matched the download by id only (from its grab history), so before predatarr imports
/// a file on that match alone (one it calls better, or the *arr's own `arr_upgrade`) the file name
/// or the download's title must name the movie or series: one of its titles or aliases, after any
/// `[group]` tags, or for a movie anywhere when its year follows (`release_names_dated`). Otherwise the
/// file is skipped as `name_mismatch` and left to a person.
/// "Street.World.Moonverse.Returned.the.Anime" is no name of "Kingdom Street: Moonverse Returned",
/// nor "Fathom.2026.S01E0x" one of "Nadia's Fathoming with Deep Waters", whatever the id says.
async fn check_names(deps: &Deps, inst: &InstanceRow, g: &Group, eval: &mut ImportEval) -> Result<(), SyncError> {
    let download = g.title();
    let mut known: HashMap<(i64, bool), (Vec<String>, Option<i32>)> = HashMap::new();
    for fe in &mut eval.files {
        let importable =
            fe.skip.is_none() && fe.verdict.as_ref().is_some_and(|v| v.arr_upgrade || v.decision == Decision::Better);
        let target = match fe.kind {
            "movie" => fe.items.first().map(|i| (i.arr_id, true)),
            _ => fe.series_arr_id.map(|s| (s, false)),
        };
        let (true, Some(key)) = (importable, target) else { continue };
        let (names, year) = match known.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let kind = if key.1 { MediaKind::Movie } else { MediaKind::Series };
                let names = crate::db::titles::names_of(&deps.db, inst.id, kind, key.0).await?;
                // A movie's year pins its name wherever it stands; a series' year says less.
                let year = match kind {
                    MediaKind::Movie => crate::db::titles::year_of(&deps.db, inst.id, kind, key.0).await?,
                    MediaKind::Series => None,
                };
                e.insert((names, year.and_then(|y| i32::try_from(y).ok())))
            }
        };
        let file = basename(&fe.file.path);
        let named =
            |name: &str| release_names(name, names) || year.is_some_and(|y| release_names_dated(name, names, y));
        if !(named(file) || named(&download)) {
            fe.skip = Some("name_mismatch");
        }
    }
    Ok(())
}

/// Fill in `fe`'s items and verdict; returns why it can't be imported. A file the *arr rejects
/// for a reason predatarr does not second-guess (sample, unexpected episode…) is never imported,
/// but it is still judged where it can be.
async fn judge(
    deps: &Deps,
    inst: &InstanceRow,
    kind: ArrKind,
    ctx: &Ctx,
    g: &Group,
    fe: &mut FileEval,
) -> Result<Option<&'static str>, SyncError> {
    let (mut rejected, mut number_only) = (false, kind == ArrKind::Sonarr);
    for r in fe.file.rejections.iter().filter(|r| !overridable(&r.reason)) {
        rejected = true;
        number_only &= other_number(&r.reason);
    }
    let skip = judge_file(deps, inst, kind, ctx, g, fe).await?;
    Ok(match skip {
        // Everything else about the file is in order: a person can settle its number (spec §12).
        None if rejected && number_only => Some("episode_mismatch"),
        _ if rejected => Some("rejected_by_arr"),
        _ => skip,
    })
}

async fn judge_file(
    deps: &Deps,
    inst: &InstanceRow,
    kind: ArrKind,
    ctx: &Ctx,
    g: &Group,
    fe: &mut FileEval,
) -> Result<Option<&'static str>, SyncError> {
    if !inside_download(g, &fe.file.path) {
        return Ok(Some("outside_download"));
    }
    if fe.file.download_id.as_deref().is_some_and(|d| Some(d) != g.download_id()) {
        return Ok(Some("other_download"));
    }
    let Some((item_kind, arr_ids, series)) = identity(kind, &fe.file, g) else { return Ok(Some("not_matched")) };
    fe.kind = item_kind;
    fe.series_arr_id = series;
    let evidence = fe.file.evidence();
    let mut verdicts = Vec::new();
    for arr_id in arr_ids {
        let Some(item) = qdb::item_facts(&deps.db, inst.id, item_kind, arr_id).await? else {
            return Ok(Some("item_unknown"));
        };
        fe.items.push(ItemRef {
            id: item.id,
            arr_id,
            title: item_title(&item),
            season: item.season,
            episode: item.episode,
        });
        let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
        let series_type = SeriesType::of(item.series_type.as_deref());
        let Resolved::Target(_, target) = ctx.resolver.resolve(&tags, series_type) else {
            return Ok(Some("no_target"));
        };
        let current: Option<FileEvidence> = item.file_json.as_deref().and_then(|j| serde_json::from_str(j).ok());
        if item.file_json.is_some() && current.is_none() {
            return Ok(Some("item_unreadable"));
        }
        let profile = item.quality_profile_id.and_then(|id| ctx.profiles.iter().find(|p| p.id == id));
        let original = item.original_lang.as_deref().and_then(Lang::parse);
        verdicts.push(verify::verify(&Subject { target, original, profile }, current.as_ref(), &evidence));
    }
    fe.verdict = Some(combine(verdicts));
    Ok(None)
}

/// What `precheck` makes of a download still in progress.
enum Precheck {
    /// Every entry is verifiably no better than what its item has: the files to show, one line
    /// per entry in the shape of an import listing.
    Remove(Vec<Value>),
    /// An entry is better, or the *arr's own rules call it an upgrade.
    Keep,
    /// Not enough is known to judge; the download is left alone.
    Unknown,
}

/// Judge a download that is still in progress from what the *arr parsed out of its name.
async fn precheck(deps: &Deps, inst: &InstanceRow, ctx: &Ctx, kind: ArrKind, g: &Group) -> Result<Precheck, SyncError> {
    let mut lines = Vec::new();
    for rec in &g.records {
        let Some((item_kind, arr_id)) = rec.item(kind) else { return Ok(Precheck::Unknown) };
        let Some(mut evidence) = rec.evidence() else { return Ok(Precheck::Unknown) };
        let labelled = rec.title.as_deref().is_some_and(|t| names_languages(kind, t, evidence.release_langs.len()));
        if !labelled {
            evidence.release_langs.clear();
        }
        let Some(item) = qdb::item_facts(&deps.db, inst.id, item_kind, arr_id).await? else {
            return Ok(Precheck::Unknown);
        };
        let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
        let series_type = SeriesType::of(item.series_type.as_deref());
        let Resolved::Target(_, target) = ctx.resolver.resolve(&tags, series_type) else {
            return Ok(Precheck::Unknown);
        };
        // The item has a file to be compared with; one without is filled by any download.
        let Some(file_json) = item.file_json.as_deref() else { return Ok(Precheck::Keep) };
        let Ok(current) = serde_json::from_str::<FileEvidence>(file_json) else { return Ok(Precheck::Unknown) };
        let profile = item.quality_profile_id.and_then(|id| ctx.profiles.iter().find(|p| p.id == id));
        let original = item.original_lang.as_deref().and_then(Lang::parse);
        let verdict = verify::verify(&Subject { target, original, profile }, Some(&current), &evidence);
        // Better by the target, or by the *arr's own rules: leave the download be.
        if verdict.decision == Decision::Better || verdict.arr_upgrade {
            return Ok(Precheck::Keep);
        }
        if verdict.decision != Decision::NotBetter {
            return Ok(Precheck::Unknown);
        }
        // The *arr scored an unlabelled release by the language it stood in for it, so a lower
        // custom-format score is no proof either; once downloaded, its listing shows more.
        if !labelled && verdict.blocks.iter().any(|b| b == "lower_custom_format_score") {
            return Ok(Precheck::Unknown);
        }
        lines.push(json!({
            "name": clip(rec.title.as_deref().unwrap_or(""), 200),
            "quality": evidence.quality.name,
            "languages": evidence.release_langs.iter().map(|t| t.raw.clone()).collect::<Vec<_>>(),
            "size": evidence.size,
            "custom_format_score": rec.custom_format_score,
            "items": [item_title(&item)],
            "rejections": Vec::<String>::new(),
            "verdict": verdict,
            "skip": Value::Null,
            "selected": false,
        }));
    }
    Ok(if lines.is_empty() { Precheck::Unknown } else { Precheck::Remove(lines) })
}

/// Is `g` a download still on its way, which `precheck` may judge?
fn in_progress(g: &Group) -> bool {
    g.class == Class::Healthy && g.records.iter().all(|r| r.status != "completed")
}

fn item_title(i: &qdb::ItemFacts) -> String {
    match (i.season, i.episode) {
        (Some(s), Some(e)) => format!("{} S{s:02}E{e:02}", i.title),
        _ => i.title.clone(),
    }
}

/// Pick the files to import: verified better, best per item, no overlaps.
/// Choose the files to import: the better ones and, with `arr_upgrades` (the *arr matched the
/// download by id only, so it imports nothing by itself), the ones its own rules call an upgrade.
/// A better file wins over an upgrade of the same item.
fn select(eval: &mut ImportEval, arr_upgrades: bool) {
    let better = |f: &FileEval| f.verdict.as_ref().is_some_and(|v| v.decision == Decision::Better);
    let mut order: Vec<usize> = (0..eval.files.len())
        .filter(|&i| {
            let f = &eval.files[i];
            let upgrade = arr_upgrades && f.verdict.as_ref().is_some_and(|v| v.arr_upgrade);
            (f.skip.is_none() && (better(f) || upgrade)) || (f.number_known() && f.number_worth_asking())
        })
        .collect();
    let rank = |f: &FileEval| {
        (better(f), f.file.custom_format_score.unwrap_or(0), f.file.quality_model().quality.resolution, f.file.size)
    };
    order.sort_by_key(|&i| std::cmp::Reverse(rank(&eval.files[i])));
    pick(eval, order);
}

/// Choose the files that only wait because the release's name numbers their episode otherwise, for a
/// person to confirm (spec §12).
fn select_renumbered(eval: &mut ImportEval) {
    let order: Vec<usize> = (0..eval.files.len())
        .filter(|&i| {
            let f = &eval.files[i];
            f.number_only() && f.number_worth_asking()
        })
        .collect();
    eval.ask_number = !order.is_empty();
    pick(eval, order);
}

/// Choose the files a person asked to import anyway (spec §5.7): each one this download's, matched
/// to what was grabbed, known in the library and not refused by the *arr for a real obstacle,
/// whatever predatarr's verdict; a name that doesn't match counts too, as the person has looked.
fn select_anyway(eval: &mut ImportEval) {
    eval.ask_number = false;
    for f in &mut eval.files {
        f.selected = false;
    }
    let mut order: Vec<usize> = (0..eval.files.len())
        .filter(|&i| {
            let f = &eval.files[i];
            matches!(f.skip, None | Some("name_mismatch" | "episode_mismatch"))
                && !f.items.is_empty()
                && f.verdict.is_some()
        })
        .collect();
    let rank = |f: &FileEval| {
        (f.file.custom_format_score.unwrap_or(0), f.file.quality_model().quality.resolution, f.file.size)
    };
    order.sort_by_key(|&i| std::cmp::Reverse(rank(&eval.files[i])));
    pick(eval, order);
}

/// Select the files in `order`, best first, skipping one whose items an earlier file has taken.
fn pick(eval: &mut ImportEval, order: Vec<usize>) {
    let mut taken: HashSet<i64> = HashSet::new();
    for i in order {
        let ids: Vec<i64> = eval.files[i].items.iter().map(|it| it.id).collect();
        if ids.iter().any(|id| taken.contains(id)) {
            continue;
        }
        taken.extend(ids);
        eval.files[i].selected = true;
    }
}

// ---------------------------------------------------------------------------
// The scan
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Evidence<'a> {
    status: &'a str,
    state: &'a str,
    messages: Vec<String>,
    client: Option<&'a str>,
    protocol: Option<&'a str>,
    arr_block: Option<&'static str>,
    size: i64,
    waited_secs: Option<i64>,
    entries: usize,
}

/// What the *arr says about the entries, at most six distinct lines. A status message's title
/// is the release or file its lines are about, already shown with the action; only a title
/// without lines is a message of its own. Blank lines are dropped.
fn evidence_messages(records: &[QueueRecord]) -> Vec<String> {
    let lines = records.iter().flat_map(|rec| {
        let status = rec.status_messages.iter().flat_map(|m| {
            let title = m.title.as_ref().filter(|_| m.messages.is_empty());
            m.messages.iter().chain(title)
        });
        rec.error_message.iter().chain(status)
    });
    let mut messages: Vec<String> = vec![];
    for line in lines.map(|l| clip(l.trim(), 300)).filter(|l| !l.is_empty()) {
        if messages.len() < 6 && !messages.contains(&line) {
            messages.push(line);
        }
    }
    messages
}

fn evidence(g: &Group, now: i64, seen: &HashMap<i64, Seen>) -> Value {
    let r = &g.records[0];
    let messages = evidence_messages(&g.records);
    let since = match g.class {
        Class::Stalled => g.records.iter().filter_map(|r| seen.get(&r.id)?.still_since()).max(),
        _ => g.blocked_since,
    };
    serde_json::to_value(Evidence {
        status: &r.status,
        state: r.state(),
        messages,
        client: r.download_client.as_deref(),
        protocol: r.protocol.as_deref(),
        arr_block: g.arr_block.map(ArrBlock::as_str),
        size: crate::media::sum_sizes(g.records.iter().map(|r| r.size as i64)),
        waited_secs: since.map(|s| (now - s).max(0)),
        entries: g.records.len(),
    })
    .unwrap_or(Value::Null)
}

pub async fn run(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    events: &broadcast::Sender<Event>,
    now: i64,
) -> Result<Report, SyncError> {
    pass(deps, inst, client, settings, events, now, true).await
}

/// Only run what is approved and due, and follow what was sent: no download is judged and nothing is
/// proposed, so an *arr that is busy is asked for little.
pub async fn resume(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    events: &broadcast::Sender<Event>,
    now: i64,
) -> Result<Report, SyncError> {
    pass(deps, inst, client, settings, events, now, false).await
}

async fn pass(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    events: &broadcast::Sender<Event>,
    now: i64,
    decide: bool,
) -> Result<Report, SyncError> {
    if settings.queue_mode == QueueMode::Off {
        return Ok(Report::default());
    }
    let ctx = load_ctx(deps, inst.id).await?;
    let records = fetch_queue(client).await?;
    // The instance's queue figure: otherwise only the max_queue gate wrote it, so with that gate
    // off it showed a count from days ago.
    crate::db::hunts::record_queue(&deps.db, inst.id, records.len() as i64, now).await?;
    crate::db::hunts::record_queue_bytes(&deps.db, inst.id, bytes_waiting(&records, &HashSet::new())).await?;
    let result = scan(&Env { deps, inst, client, settings, ctx: &ctx }, records, now, decide).await;
    // Every scan rewrites what the Downloads page shows and may expire actions, also one an
    // error cut short, so tell it each time.
    let _ = events.send(Event::QueueUpdated { instance_id: inst.id });
    result
}

/// Classify the queue the *arr reported, propose actions (with `decide`) and run the approved ones.
async fn scan(env: &Env<'_>, records: Vec<QueueRecord>, now: i64, decide: bool) -> Result<Report, SyncError> {
    let Env { deps, inst, client, settings, ctx } = *env;
    let mut report = Report::default();
    let started = tokio::time::Instant::now();

    // What we saw last time, updated with what the *arr says now.
    let prev: HashMap<i64, SeenRow> =
        qdb::load_seen(&deps.db, inst.id).await?.into_iter().map(|r| (r.queue_id, r)).collect();
    let mut seen: HashMap<i64, Seen> = HashMap::new();
    for r in &records {
        let before = prev.get(&r.id).map(|p| Seen {
            first_seen_at: p.first_seen_at,
            last_progress_at: p.last_progress_at,
            sizeleft: p.sizeleft,
            blocked_since: p.blocked_since,
            active_since: p.active_since,
        });
        seen.insert(r.id, classify::next_seen(before.as_ref(), r, now));
    }
    let groups = classify::group(records, &seen, now, i64::from(settings.queue_stalled_after));

    reconcile(deps, inst, settings, &groups, now).await?;

    // Decide. A download with an approved action waits for that one: another proposal, or an
    // automatic removal, must not overtake an import that is being tried again.
    let under_way: HashSet<String> = qdb::open_actions(&deps.db, inst.id)
        .await?
        .into_iter()
        .filter(|a| a.state != state::PROPOSED)
        .map(|a| a.group_key)
        .collect();
    let mut daily_left =
        (i64::from(settings.queue_daily_actions) - qdb::auto_actions_since(&deps.db, inst.id, now - DAY).await?).max(0);
    let mut notes: HashMap<String, String> = HashMap::new();
    let before = |g: &Group| g.records.first().and_then(|r| prev.get(&r.id));
    let mut judged: HashMap<&str, i64> =
        groups.iter().filter_map(|g| Some((g.key.as_str(), before(g)?.judged_at?))).collect();
    let turn = judged_now(&groups, settings, &judged, now);
    for g in &groups {
        let offer = Offer { deps, inst, settings, g, now };
        // Told once, when a download that should be moving has stood still for the warning time.
        let after = i64::from(settings.queue_no_progress_after);
        if after > 0
            && let Some(idle) = g.idle_for(now)
            && idle >= after
            && g.records
                .first()
                .and_then(|r| prev.get(&r.id))
                .is_none_or(|p| p.last_seen_at - p.last_progress_at < after)
        {
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::QueueNoProgress).instance(inst.id));
        }
        if !decide || under_way.contains(&g.key) {
            if let Some(n) = before(g).and_then(|p| p.note.clone()) {
                notes.insert(g.key.clone(), n);
            }
            continue;
        }
        match g.class {
            Class::Healthy
                if settings.queue_remove_no_progress
                    && g.idle_for(now).is_some_and(|t| t >= i64::from(settings.queue_no_progress_remove_after)) =>
            {
                let mut detail = evidence(g, now, &seen);
                detail["waited_secs"] = json!(g.idle_for(now));
                report.proposed += offer.make(reason::NO_PROGRESS, &[], detail, &mut daily_left).await? as usize;
            }
            Class::Healthy if settings.queue_precheck_downloads && in_progress(g) => {
                match precheck(deps, inst, ctx, client.kind, g).await? {
                    Precheck::Remove(files) => {
                        let mut detail = evidence(g, now, &seen);
                        detail["files"] = Value::Array(files);
                        report.proposed +=
                            offer.make(reason::PENDING_NOT_UPGRADE, &[], detail, &mut daily_left).await? as usize;
                    }
                    // Judged by rules since changed, or about an item that changed: the open
                    // proposal no longer holds. A run checks again anyway; the page should not wait.
                    Precheck::Keep => offer.withdraw(reason::PENDING_NOT_UPGRADE).await?,
                    Precheck::Unknown => {}
                }
            }
            Class::Healthy => {}
            Class::Failed if settings.queue_remove_failed => {
                let detail = evidence(g, now, &seen);
                report.proposed += offer.make(reason::FAILED, &[], detail, &mut daily_left).await? as usize;
            }
            Class::Stalled if settings.queue_remove_stalled => {
                let detail = evidence(g, now, &seen);
                report.proposed += offer.make(reason::STALLED, &[], detail, &mut daily_left).await? as usize;
            }
            Class::ImportWait
                if settings.queue_import || settings.queue_remove_unimportable || settings.queue_remove_not_upgrade =>
            {
                // The *arr's "not an upgrade" is final: it will never import the download, so
                // there is nothing to give it time for.
                let arr_final = trust_not_upgrade(settings, g);
                if !waited_enough(settings, g, now) {
                    notes.insert(g.key.clone(), "waiting".into());
                    continue;
                }
                if !turn.contains(g.key.as_str()) {
                    // What the last look at it found still stands.
                    if let Some(n) = before(g).and_then(|p| p.note.clone()) {
                        notes.insert(g.key.clone(), n);
                    }
                    continue;
                }
                judged.insert(&g.key, now);
                let eval = match evaluate_import(deps, inst, client, ctx, g, now).await {
                    Ok(e) => e,
                    Err(SyncError::Arr(e @ ArrError::Auth(_))) => return Err(e.into()),
                    Err(e) => {
                        tracing::warn!(instance = inst.id, error = %e, "judging a finished download failed");
                        notes.insert(g.key.clone(), "listing_failed".into());
                        continue;
                    }
                };
                if let Some(n) = &eval.note {
                    notes.insert(g.key.clone(), n.clone());
                }
                let proposal = if eval.has_plan() && settings.queue_import {
                    Some(eval.import_reason())
                } else if g.arr_block == Some(ArrBlock::NotUpgrade)
                    && (arr_final || (eval.confirms_no_upgrade() && settings.queue_remove_not_upgrade))
                {
                    Some(reason::NOT_UPGRADE)
                } else if !eval.has_plan() && !eval.unverifiable && settings.queue_remove_unimportable {
                    Some(reason::UNIMPORTABLE)
                } else {
                    None
                };
                match proposal {
                    Some(r) if offer.dismissed(r).await? => {
                        notes.insert(g.key.clone(), "dismissed".into());
                    }
                    Some(r) => {
                        let items = if action_for(r) == "import" { eval.item_ids() } else { vec![] };
                        let mut detail = evidence(g, now, &seen);
                        detail["files"] = Value::Array(eval.detail());
                        if r == reason::EPISODE_OFFSET {
                            // Asked about before the numbering was confirmed on another episode.
                            offer.withdraw(reason::EPISODE_MISMATCH).await?;
                        }
                        report.proposed += offer.make(r, &items, detail, &mut daily_left).await? as usize;
                    }
                    None => {
                        if let Some(n) = holding_back(&eval) {
                            notes.insert(g.key.clone(), n.into());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Remember.
    let rows: Vec<SeenRow> = groups
        .iter()
        .flat_map(|g| {
            let title = g.title();
            let note = notes.get(&g.key).cloned();
            let arr_block = g.arr_block.map(|b| b.as_str().to_owned());
            let arr_message = Some(clip(&classify::arr_messages(&g.records).join("\n"), 600)).filter(|m| !m.is_empty());
            let judged_at = judged.get(g.key.as_str()).copied().filter(|_| g.class == Class::ImportWait);
            let seen = &seen;
            g.records.iter().map(move |r| {
                let s = &seen[&r.id];
                SeenRow {
                    queue_id: r.id,
                    group_key: g.key.clone(),
                    title: title.clone(),
                    status: clip(&r.status, 32),
                    first_seen_at: s.first_seen_at,
                    last_seen_at: now,
                    last_progress_at: s.last_progress_at,
                    sizeleft: s.sizeleft,
                    blocked_since: s.blocked_since,
                    active_since: s.active_since,
                    class: g.class.as_str().into(),
                    note: note.clone(),
                    arr_block: arr_block.clone(),
                    arr_message: arr_message.clone(),
                    judged_at,
                }
            })
        })
        .collect();
    qdb::replace_seen(&deps.db, inst.id, &rows).await?;
    let present: HashSet<String> = groups.iter().map(|g| g.key.clone()).collect();
    qdb::forget_left(&deps.db, inst.id, &present).await?;

    // Switching a kind to automatic (or room in the daily limit) covers its proposals made earlier
    // too: `Offer::make` only decides for rows it creates. What a person approved needs no room.
    let mut open = qdb::open_actions(&deps.db, inst.id).await?;
    if decide && settings.queue_auto_any() {
        let automatic = |a: &ActionRow| settings.queue_mode_for(&a.reason) == QueueMode::Auto;
        for a in
            open.iter_mut().filter(|a| a.state == state::PROPOSED && automatic(a) && !under_way.contains(&a.group_key))
        {
            if daily_left <= 0 {
                break;
            }
            if qdb::transition(&deps.db, a.id, &[state::PROPOSED], state::APPROVED, None, now).await? {
                a.state = state::APPROVED.into();
                daily_left -= 1;
            }
        }
    }

    run_due(env, &groups, open, &mut report, now, started).await?;

    tracing::info!(
        instance = inst.id,
        downloads = groups.len(),
        proposed = report.proposed,
        done = report.done,
        failed = report.failed,
        "queue scan finished"
    );
    Ok(report)
}

/// Follow what was sent before and run the approved actions that are due. The first sign that the
/// *arr is busy ends the round: the rest waits a little instead of being refused as well.
async fn run_due(
    env: &Env<'_>,
    groups: &[Group],
    mut open: Vec<ActionRow>,
    report: &mut Report,
    now: i64,
    started: tokio::time::Instant,
) -> Result<(), SyncError> {
    let Env { deps, inst, settings, .. } = *env;
    let db = &deps.db;
    // `now`, moved on by what this scan has taken: an import can take minutes.
    let clock = || now + started.elapsed().as_secs() as i64;
    let due = |a: &ActionRow| a.retry_at.is_none_or(|t| t <= now);
    open.retain(|a| a.state == state::APPROVED || (a.state == state::EXECUTING && a.sent_json.is_some()));
    // What was sent comes first: it may be done, and an import under way holds the others back.
    open.sort_by_key(|a| (a.sent_json.is_none(), a.id));
    // When the import the *arr is working on is looked at next. It runs one at a time.
    let mut importing: Option<i64> =
        open.iter().filter(|a| a.state == state::EXECUTING && !due(a)).filter_map(|a| a.retry_at).min();
    // Downloads with an action that was tried before: a second one for the same download waits.
    let mut unsettled: HashMap<&str, (i64, i64)> = open
        .iter()
        .filter(|a| a.attempts > 0 || a.sent_json.is_some())
        .map(|a| (a.group_key.as_str(), (a.id, a.retry_at.unwrap_or(now))))
        .collect();
    let mut busy = false;
    let mut ran = 0;
    for a in open.iter().filter(|a| due(a)) {
        let g = groups.iter().find(|g| g.key == a.group_key);
        let turn = retry::delay(0);
        if a.sent_json.is_none() {
            if g.is_none() {
                continue;
            }
            let other = unsettled.get(a.group_key.as_str()).filter(|(id, _)| *id != a.id).map(|(_, at)| *at);
            let held = other.or(importing.filter(|_| a.action == "import"));
            if busy || ran >= settings.queue_actions_per_scan || held.is_some() {
                let at = held.unwrap_or(0).max(clock() + turn);
                qdb::wait_until(db, a.id, at).await?;
                continue;
            }
            ran += 1;
        }
        let from = &[state::APPROVED, state::EXECUTING];
        if !qdb::transition(db, a.id, from, state::EXECUTING, None, crate::now()).await? {
            continue;
        }
        let result = match a.sent_json.as_deref().and_then(|s| serde_json::from_str::<Sent>(s).ok()) {
            Some(sent) => follow(env, g, a, sent, report, clock()).await,
            None => match g {
                Some(g) => execute(env, g, a, report, clock()).await,
                None => Ok(Outcome::Expired("gone_from_queue")),
            },
        };
        let at = crate::now();
        let code = match result {
            Ok(Outcome::Done) => {
                qdb::transition(db, a.id, &[state::EXECUTING], state::DONE, None, at).await?;
                unsettled.remove(a.group_key.as_str());
                report.done += 1;
                continue;
            }
            Ok(Outcome::Expired(why)) => {
                qdb::transition(db, a.id, &[state::EXECUTING], state::EXPIRED, Some(why), at).await?;
                unsettled.remove(a.group_key.as_str());
                continue;
            }
            Ok(Outcome::Failed(why)) => {
                qdb::transition(db, a.id, &[state::EXECUTING], state::FAILED, Some(why), at).await?;
                unsettled.remove(a.group_key.as_str());
                report.failed += 1;
                continue;
            }
            Ok(Outcome::Running { since }) => {
                let next = clock() + ((clock() - since) / 4).clamp(retry::delay(0), 600);
                qdb::put_off(db, a.id, None, next, at).await?;
                importing = Some(importing.map_or(next, |t| t.min(next)));
                unsettled.insert(&a.group_key, (a.id, next));
                continue;
            }
            Ok(Outcome::Again(code)) => code,
            Err(SyncError::Arr(e @ ArrError::Auth(_))) => {
                qdb::transition(db, a.id, &[state::EXECUTING], state::APPROVED, None, at).await?;
                return Err(e.into());
            }
            Err(e) => {
                tracing::warn!(instance = inst.id, action = a.id, error = %e, "queue action failed");
                let temporary = matches!(&e, SyncError::Arr(e) if e.temporary());
                busy |= temporary;
                if !temporary {
                    qdb::transition(db, a.id, &[state::EXECUTING], state::FAILED, Some(e.code()), at).await?;
                    report.failed += 1;
                    unsettled.remove(a.group_key.as_str());
                    continue;
                }
                e.code()
            }
        };
        let attempts = a.attempts + 1;
        if attempts >= retry::MAX_ATTEMPTS {
            qdb::transition(db, a.id, &[state::EXECUTING], state::FAILED, Some(code), at).await?;
            report.failed += 1;
            unsettled.remove(a.group_key.as_str());
        } else {
            let next = clock() + retry::delay(attempts);
            qdb::put_off(db, a.id, Some(code), next, at).await?;
            unsettled.insert(&a.group_key, (a.id, next));
            tracing::info!(instance = inst.id, action = a.id, attempts, code, "the *arr is busy; trying again later");
        }
    }
    Ok(())
}

/// Close actions that no longer describe the queue; free ones a crash left running.
async fn reconcile(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    groups: &[Group],
    now: i64,
) -> Result<(), SyncError> {
    let actions = qdb::open_actions(&deps.db, inst.id).await?;
    let trouble = actions.iter().filter(|a| a.attempts > 0).map(|a| a.updated_at).max();
    let grace = trouble.is_some_and(|t| now - t < GONE_GRACE);
    for a in actions {
        // Sent to the *arr: what became of it is looked up, whatever the queue says by now.
        if a.sent_json.is_some() {
            continue;
        }
        let open = &[state::PROPOSED, state::APPROVED, state::EXECUTING];
        match groups.iter().find(|g| g.key == a.group_key) {
            None if a.state == state::APPROVED && grace => {
                qdb::wait_until(&deps.db, a.id, a.retry_at.unwrap_or(0).max(now + retry::delay(0))).await?;
            }
            None => {
                qdb::transition(&deps.db, a.id, open, state::EXPIRED, Some("gone_from_queue"), now).await?;
            }
            Some(g) if !still_applies(&a.reason, g, settings, now) => {
                qdb::transition(&deps.db, a.id, open, state::EXPIRED, Some("no_longer_applies"), now).await?;
            }
            Some(_) if a.state == state::EXECUTING && now - a.updated_at > STUCK_EXECUTING => {
                qdb::transition(&deps.db, a.id, &[state::EXECUTING], state::APPROVED, None, now).await?;
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Why a judged download gets no proposal, when the verdict's own note would hide it: importing
/// is off, or the *arr would take a file predatarr doesn't call better, so it is neither
/// imported nor removed. `None` keeps the verdict's note (`no_improvement`, `not_matched`…).
fn holding_back(eval: &ImportEval) -> Option<&'static str> {
    if eval.has_plan() {
        // Only reached with importing off.
        Some("import_off")
    } else if eval.files.iter().any(|f| f.skip == Some("name_mismatch")) {
        Some("name_mismatch")
    } else if eval.files.iter().any(|f| f.verdict.as_ref().is_some_and(|v| v.arr_upgrade)) {
        Some("arr_would_upgrade")
    } else {
        None
    }
}

/// Does the *arr itself say the download holds nothing it could import ("No files found are
/// eligible for import in …")?
fn arr_finds_nothing_to_import(g: &Group) -> bool {
    classify::arr_messages(&g.records)
        .iter()
        .any(|m| m.to_lowercase().contains("no files found are eligible for import"))
}

/// Does the release name state its audio languages? Without a language word the *arr lists the
/// item's original language in their place (`AggregateLanguages`), and "MULTi" promises more
/// languages than it names unless the indexer's multi-language setting filled them in. Neither
/// says what the download really holds.
fn names_languages(kind: ArrKind, title: &str, listed: usize) -> bool {
    if language::has_multi(title) {
        return listed > 1;
    }
    // Music and books are not judged by their language.
    kind.works() || language::title_names_language(kind.reads_like(), title) == Some(true)
}

/// Is the *arr's "not an upgrade" for this download to be acted on as it stands?
fn trust_not_upgrade(s: &InstanceSettings, g: &Group) -> bool {
    s.queue_remove_not_upgrade && s.queue_not_upgrade_trust_arr && g.arr_block == Some(ArrBlock::NotUpgrade)
}

/// Does the download still fall under `reason`, and is that still switched on?
fn still_applies(reason: &str, g: &Group, s: &InstanceSettings, now: i64) -> bool {
    match reason {
        reason::FAILED => g.class == Class::Failed && s.queue_remove_failed,
        reason::STALLED => g.class == Class::Stalled && s.queue_remove_stalled,
        reason::BETTER | reason::EPISODE_MISMATCH | reason::EPISODE_OFFSET => {
            g.class == Class::ImportWait && s.queue_import
        }
        reason::ARR_UPGRADE => {
            g.class == Class::ImportWait && g.arr_block == Some(ArrBlock::MatchedById) && s.queue_import
        }
        reason::UNIMPORTABLE => g.class == Class::ImportWait && s.queue_remove_unimportable,
        reason::PENDING_NOT_UPGRADE => in_progress(g) && s.queue_precheck_downloads,
        reason::NO_PROGRESS => {
            s.queue_remove_no_progress
                && g.idle_for(now).is_some_and(|t| t >= i64::from(s.queue_no_progress_remove_after))
        }
        // A person's own decision holds as long as the download is there to act on.
        reason::MANUAL_IMPORT => g.class == Class::ImportWait,
        reason::MANUAL_REMOVE => true,
        reason::NOT_UPGRADE => {
            g.class == Class::ImportWait && g.arr_block == Some(ArrBlock::NotUpgrade) && s.queue_remove_not_upgrade
        }
        _ => false,
    }
}

/// Has the *arr had its time to import the finished download by itself?
fn waited_enough(s: &InstanceSettings, g: &Group, now: i64) -> bool {
    trust_not_upgrade(s, g) || g.blocked_since.is_some_and(|b| now - b >= i64::from(s.queue_blocked_after))
}

/// The finished downloads this scan judges, by group key: at most `EVAL_PER_RUN`, never judged ones
/// first, then those whose last time (`judged`) is longest ago. In the queue's order alone, twenty
/// downloads that stay in it (waiting for a person, dismissed) kept every later one from its turn.
fn judged_now(groups: &[Group], s: &InstanceSettings, judged: &HashMap<&str, i64>, now: i64) -> HashSet<String> {
    let mut due: Vec<&str> = groups
        .iter()
        .filter(|g| g.class == Class::ImportWait && waited_enough(s, g, now))
        .map(|g| g.key.as_str())
        .collect();
    due.sort_by_key(|k| judged.get(k).copied());
    due.into_iter().take(EVAL_PER_RUN).map(str::to_owned).collect()
}

struct Offer<'a> {
    deps: &'a Deps,
    inst: &'a InstanceRow,
    settings: &'a InstanceSettings,
    g: &'a Group,
    now: i64,
}

impl Offer<'_> {
    /// Expire this download's open proposal for `reason`: it no longer holds.
    async fn withdraw(&self, reason: &str) -> Result<(), SyncError> {
        qdb::withdraw(&self.deps.db, self.inst.id, &self.g.key, reason, "no_longer_applies", self.now).await?;
        Ok(())
    }

    /// Did a person dismiss this kind of action for this download before?
    async fn dismissed(&self, reason: &str) -> Result<bool, SyncError> {
        Ok(qdb::dismissed(&self.deps.db, self.inst.id, &self.g.key, action_for(reason)).await?)
    }

    /// Record a proposal (or, in auto mode within the daily limit, an
    /// approved action). Returns whether a new row was created.
    async fn make(&self, reason: &str, items: &[i64], detail: Value, daily_left: &mut i64) -> Result<bool, SyncError> {
        let action = action_for(reason);
        if self.dismissed(reason).await? {
            return Ok(false);
        }
        let auto = self.settings.queue_mode_for(reason) == QueueMode::Auto && *daily_left > 0;
        let new = NewAction {
            instance_id: self.inst.id,
            group_key: &self.g.key,
            queue_ids: &self.g.queue_ids(),
            title: &self.g.title(),
            action,
            reason,
            item_ids: items,
            detail: &detail,
            state: if auto { state::APPROVED } else { state::PROPOSED },
            trigger: "auto",
        };
        let created = qdb::insert_action(&self.deps.db, &new, self.now).await?.is_some();
        if created && auto {
            *daily_left -= 1;
        }
        if created {
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::QueueAction).instance(self.inst.id));
        }
        Ok(created)
    }
}

// ---------------------------------------------------------------------------
// Running an action
// ---------------------------------------------------------------------------

enum Outcome {
    Done,
    /// It no longer holds; nothing was done.
    Expired(&'static str),
    /// The *arr has the import and is not done with it.
    Running {
        since: i64,
    },
    /// Given up, with the code why.
    Failed(&'static str),
    /// The *arr took it but did not carry it out: send it again later. With the code why.
    Again(&'static str),
}

/// What was sent to the *arr for an action, kept until its outcome is known: an answer that did not
/// come in time says nothing about whether the *arr took it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Sent {
    Import(Box<SentImport>),
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SentImport {
    /// The *arr's command id; `None` while no answer named it.
    command: Option<i64>,
    download: String,
    at: i64,
    /// `movie` or `episode`.
    kind: String,
    movies: HashSet<i64>,
    series: HashSet<i64>,
    /// The file id each movie or episode had before, by its *arr id.
    before: Vec<(i64, Option<i64>)>,
    items: Vec<i64>,
}

async fn note_sent(deps: &Deps, action: &ActionRow, sent: &Sent) -> Result<(), SyncError> {
    let json = serde_json::to_string(sent).unwrap_or_default();
    Ok(qdb::set_sent(&deps.db, action.id, Some(&json)).await?)
}

/// What an action needs to run: the instance, a client for it, and the library context.
#[derive(Clone, Copy)]
struct Env<'a> {
    deps: &'a Deps,
    inst: &'a InstanceRow,
    client: &'a ArrClient,
    settings: &'a InstanceSettings,
    ctx: &'a Ctx,
}

async fn execute(
    env: &Env<'_>,
    g: &Group,
    action: &ActionRow,
    report: &mut Report,
    now: i64,
) -> Result<Outcome, SyncError> {
    let Env { deps, inst, client, settings, ctx } = *env;
    if !still_applies(&action.reason, g, settings, now) {
        return Ok(Outcome::Expired("no_longer_applies"));
    }
    match action.reason.as_str() {
        reason::BETTER | reason::ARR_UPGRADE | reason::EPISODE_MISMATCH | reason::EPISODE_OFFSET => {
            import(env, g, action, report, false, now).await
        }
        reason::MANUAL_IMPORT => import(env, g, action, report, true, now).await,
        reason::UNIMPORTABLE => {
            // Look once more: a download that has become importable stays.
            let eval = evaluate_import(deps, inst, client, ctx, g, crate::now()).await?;
            if eval.has_plan() || eval.unverifiable {
                return Ok(Outcome::Expired("no_longer_unimportable"));
            }
            remove(env, g, action, false).await
        }
        reason::NOT_UPGRADE => {
            let eval = evaluate_import(deps, inst, client, ctx, g, crate::now()).await?;
            if trust_not_upgrade(settings, g) {
                // Only a file predatarr would import after all, against the *arr's word, stays.
                if eval.has_plan() && settings.queue_import {
                    return Ok(Outcome::Expired("no_longer_applies"));
                }
                return remove(env, g, action, true).await;
            }
            if !eval.confirms_no_upgrade() {
                return Ok(Outcome::Expired("no_longer_applies"));
            }
            remove(env, g, action, false).await
        }
        reason::PENDING_NOT_UPGRADE => {
            // Look once more: a download that has turned out better (or whose item changed) stays.
            if !matches!(precheck(deps, inst, ctx, client.kind, g).await?, Precheck::Remove(_)) {
                return Ok(Outcome::Expired("no_longer_applies"));
            }
            // The point is that the release is not fetched again: it is always blocklisted.
            remove(env, g, action, true).await
        }
        _ => remove(env, g, action, false).await,
    }
}

/// Remove the download from the *arr; `blocklist` forces the release onto the blocklist whatever
/// the setting says.
async fn remove(env: &Env<'_>, g: &Group, action: &ActionRow, blocklist: bool) -> Result<Outcome, SyncError> {
    let Env { deps, client, settings, .. } = *env;
    let opts = RemoveOptions {
        remove_from_client: settings.queue_remove_from_client,
        blocklist: blocklist || settings.queue_blocklist,
        // predatarr's own hunts, with their caps, look for a replacement.
        skip_redownload: true,
    };
    for (n, rec) in g.records.iter().enumerate() {
        match client.remove_queue_item(rec.id, opts).await {
            Ok(_) => {}
            // The first removal drops the whole download; later entries may already be gone.
            Err(e) if n > 0 && !matches!(e, ArrError::Auth(_)) => {
                tracing::debug!(queue_id = rec.id, error = %e, "removing a further entry of the download failed");
            }
            Err(e) => {
                // It may have been removed all the same: gone from the queue then means done.
                if matches!(e, ArrError::Timeout | ArrError::Status(502..=504)) {
                    note_sent(deps, action, &Sent::Remove).await?;
                }
                return Err(e.into());
            }
        }
    }
    Ok(Outcome::Done)
}

fn import_body(kind: ArrKind, plan: &[&FileEval], download: &str) -> Value {
    let files: Vec<Value> = plan
        .iter()
        .map(|f| {
            let mut v = json!({
                "path": f.file.path,
                "quality": f.file.quality,
                "languages": f.file.languages,
                "downloadId": download,
            });
            let obj = v.as_object_mut().expect("object");
            if let Some(g) = &f.file.release_group {
                obj.insert("releaseGroup".into(), json!(g));
            }
            if let Some(flags) = &f.file.indexer_flags {
                obj.insert("indexerFlags".into(), flags.clone());
            }
            if kind.movies() {
                obj.insert("movieId".into(), json!(f.items[0].arr_id));
            } else {
                obj.insert("seriesId".into(), json!(f.series_arr_id));
                obj.insert("episodeIds".into(), json!(f.items.iter().map(|i| i.arr_id).collect::<Vec<_>>()));
                if let Some(t) = &f.file.release_type {
                    obj.insert("releaseType".into(), t.clone());
                }
            }
            v
        })
        .collect();
    json!({ "name": "ManualImport", "files": files, "importMode": "auto" })
}

/// Wait for a command: its final status, or `None` when the *arr has forgotten it.
async fn wait_for(client: &ArrClient, id: i64) -> Result<Option<String>, ArrError> {
    let deadline = tokio::time::Instant::now() + COMMAND_WAIT;
    loop {
        match client.get::<Command>(&format!("/api/v3/command/{id}"), &[]).await {
            Ok(c) if c.finished() => return Ok(Some(c.status)),
            Ok(_) => {}
            Err(ArrError::Status(404)) => return Ok(None),
            Err(e) => return Err(e),
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(ArrError::Timeout);
        }
        tokio::time::sleep(COMMAND_POLL).await;
    }
}

/// The movies and series (their *arr ids) the import of `eval` touches.
fn touched(kind: ArrKind, eval: &ImportEval) -> (HashSet<i64>, HashSet<i64>) {
    let mut movies = HashSet::new();
    let mut series = HashSet::new();
    for f in eval.plan() {
        if kind.movies() {
            movies.extend(f.items.iter().map(|i| i.arr_id));
        } else {
            series.extend(f.series_arr_id);
        }
    }
    (movies, series)
}

/// Re-read these movies and series so a verdict rests on the files as they are now.
async fn refresh(env: &Env<'_>, movies: &HashSet<i64>, series: &HashSet<i64>) -> Result<(), SyncError> {
    let Env { deps, inst, client, settings, .. } = *env;
    cycle::refetch(deps, inst, client, settings, movies, series, crate::now()).await?;
    cycle::reevaluate(deps, inst, movies, series).await?;
    Ok(())
}

/// The id of the file a movie or episode has in the stored library.
async fn file_id(env: &Env<'_>, kind: &str, arr_id: i64) -> Result<Option<i64>, SyncError> {
    let facts = qdb::item_facts(&env.deps.db, env.inst.id, kind, arr_id).await?;
    Ok(facts.and_then(|i| i.file_json).and_then(|j| serde_json::from_str::<FileEvidence>(&j).ok()).map(|e| e.file_id))
}

/// The import command the *arr holds for `sent`, when no answer named it.
async fn find_command(client: &ArrClient, sent: &SentImport) -> Result<Option<i64>, ArrError> {
    let commands: Vec<Command> = client.get("/api/v3/command", &[]).await?;
    let ours = |c: &Command| {
        let files = c.body["files"].as_array();
        c.name == "ManualImport"
            && files.is_some_and(|f| f.iter().any(|f| f["downloadId"].as_str() == Some(sent.download.as_str())))
            && cycle::parse_time(c.queued.as_deref()).is_none_or(|q| q >= sent.at - 120)
    };
    Ok(commands.iter().filter(|c| ours(c)).map(|c| c.id).max())
}

/// Look up what became of something sent to the *arr earlier.
async fn follow(
    env: &Env<'_>,
    g: Option<&Group>,
    action: &ActionRow,
    sent: Sent,
    report: &mut Report,
    now: i64,
) -> Result<Outcome, SyncError> {
    let mut sent = match sent {
        Sent::Import(sent) => sent,
        // Gone from the queue, so the removal went through; still there, it is sent once more.
        Sent::Remove => {
            let Some(g) = g else { return Ok(Outcome::Done) };
            qdb::set_sent(&env.deps.db, action.id, None).await?;
            return execute(env, g, action, report, now).await;
        }
    };
    if sent.command.is_none() {
        sent.command = find_command(env.client, &sent).await?;
        // Never taken, and the files are as they were: only now is it sent again.
        if sent.command.is_none() && !imported(env, &sent, report).await? {
            qdb::set_sent(&env.deps.db, action.id, None).await?;
            return match g {
                Some(g) => execute(env, g, action, report, now).await,
                // An *arr that has just restarted lists no downloads yet.
                None => Ok(Outcome::Again("instance_error")),
            };
        }
    }
    let status = match sent.command {
        Some(id) => match env.client.get::<Command>(&format!("/api/v3/command/{id}"), &[]).await {
            Ok(c) if c.finished() => Some(c.status),
            Ok(_) if now - sent.at > IMPORT_GIVE_UP => return Ok(Outcome::Failed("import_too_slow")),
            Ok(_) => {
                let since = sent.at;
                note_sent(env.deps, action, &Sent::Import(sent)).await?;
                return Ok(Outcome::Running { since });
            }
            Err(ArrError::Status(404)) => None,
            Err(e) => return Err(e.into()),
        },
        None => None,
    };
    let detail = serde_json::from_str(&action.detail_json).unwrap_or(Value::Null);
    conclude(env, action, &sent, status.as_deref(), detail, report).await
}

/// Read the touched files again: did every movie or episode of the import get another one?
async fn imported(env: &Env<'_>, sent: &SentImport, report: &mut Report) -> Result<bool, SyncError> {
    refresh(env, &sent.movies, &sent.series).await?;
    report.items_changed = true;
    for (arr_id, before) in &sent.before {
        let file = file_id(env, &sent.kind, *arr_id).await?;
        if file.is_none() || file == *before {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The *arr is done with an import, or knows nothing of it (`status` `None`: it forgets finished
/// commands, and all of them when it restarts). The files say whether it happened.
async fn conclude(
    env: &Env<'_>,
    action: &ActionRow,
    sent: &SentImport,
    status: Option<&str>,
    mut detail: Value,
    report: &mut Report,
) -> Result<Outcome, SyncError> {
    let Env { deps, client, .. } = *env;
    if !imported(env, sent, report).await? {
        qdb::set_sent(&deps.db, action.id, None).await?;
        let why = match status {
            Some("completed") => "the file was not imported".to_owned(),
            Some(other) => format!("import command {other}"),
            None => "the import command is gone".to_owned(),
        };
        let e = ArrError::Invalid(client.kind.app_name(), why);
        if status == Some("completed") {
            return Err(e.into());
        }
        tracing::warn!(instance = env.inst.id, action = action.id, error = %e, "an import was not carried out");
        return Ok(Outcome::Again(e.code()));
    }
    crate::db::outcomes::label_fix(&deps.db, &sent.items, "queue", crate::now()).await?;
    // What the import did for the targets, judged on the files as the *arr now reports them. An
    // import that left an item violating counts towards its upgrade loop through the hunt's own
    // history read when the hunt grabbed the download (SPEC §5.4); one whose file cannot be judged
    // yet is no fix and no failure.
    let statuses = crate::db::hunts::statuses(&deps.db, &sent.items).await?;
    detail["import_result"] = import_result(statuses.iter().map(|(_, s)| s.as_str()));
    qdb::set_detail(&deps.db, action.id, &detail, &sent.items).await?;
    Ok(Outcome::Done)
}

/// Run an import. `anyway`: a person asked for it, so the files are chosen by `select_anyway`.
async fn import(
    env: &Env<'_>,
    g: &Group,
    action: &ActionRow,
    report: &mut Report,
    anyway: bool,
    now: i64,
) -> Result<Outcome, SyncError> {
    let Env { deps, inst, client, ctx, .. } = *env;
    let Some(download) = g.download_id().map(str::to_owned) else { return Ok(Outcome::Expired("no_download_id")) };
    // Judge on the stored library, refresh what the plan touches, then judge again:
    // the import only runs if the download is still better against the files as they are now.
    let judge = || async {
        let mut eval = evaluate_import(deps, inst, client, ctx, g, crate::now()).await?;
        if anyway {
            select_anyway(&mut eval);
        } else if eval.ask_number && action.reason != reason::EPISODE_MISMATCH {
            // Approved for another reason: nobody has confirmed the number.
            for f in &mut eval.files {
                f.selected = false;
            }
        }
        Ok::<_, SyncError>(eval)
    };
    let gone = if anyway { "nothing_to_import" } else { "no_longer_better" };
    let first = judge().await?;
    if !first.has_plan() {
        return Ok(Outcome::Expired(gone));
    }
    let (movies, series) = touched(client.kind, &first);
    refresh(env, &movies, &series).await?;
    let eval = judge().await?;
    if !eval.has_plan() {
        return Ok(Outcome::Expired(gone));
    }
    let plan: Vec<&FileEval> = eval.plan().collect();
    let mut before = Vec::new();
    for f in &plan {
        for it in &f.items {
            before.push((it.arr_id, file_id(env, f.kind, it.arr_id).await?));
        }
    }
    let (movies, series) = touched(client.kind, &eval);
    let mut detail: Value = serde_json::from_str(&action.detail_json).unwrap_or(Value::Null);
    detail["files"] = Value::Array(eval.detail());
    qdb::set_detail(&deps.db, action.id, &detail, &eval.item_ids()).await?;

    let body = import_body(client.kind, &plan, &download);
    // Recorded before the POST: after a crash or a lost answer the *arr is asked, not sent it again.
    let mut sent = Box::new(SentImport {
        command: None,
        download,
        at: now,
        kind: plan[0].kind.to_owned(),
        movies,
        series,
        before,
        items: eval.item_ids(),
    });
    note_sent(deps, action, &Sent::Import(sent.clone())).await?;
    let cmd: Command = match client.post("/api/v3/command", &body).await {
        Ok(cmd) => cmd,
        Err(e) => {
            if !e.unanswered() {
                qdb::set_sent(&deps.db, action.id, None).await?;
            }
            return Err(e.into());
        }
    };
    sent.command = Some(cmd.id);
    note_sent(deps, action, &Sent::Import(sent.clone())).await?;
    match wait_for(client, cmd.id).await {
        Ok(status) => conclude(env, action, &sent, status.as_deref(), detail, report).await,
        // Busy with it, or too busy to say: the *arr has the command, so later scans follow it.
        Err(e) if e.temporary() => Ok(Outcome::Running { since: now }),
        Err(e) => Err(e.into()),
    }
}

/// Counts of the imported items by what their findings say now: `fixed` (ok), `not_fixed`
/// (violation or missing) and `unverified` (unknown: the file cannot be judged, e.g. no mediaInfo).
fn import_result<'a>(statuses: impl Iterator<Item = &'a str>) -> Value {
    let (mut fixed, mut not_fixed, mut unverified) = (0, 0, 0);
    for s in statuses {
        match s {
            "ok" => fixed += 1,
            "violation" | "missing" => not_fixed += 1,
            "unknown" => unverified += 1,
            // Excluded or ignored now: nothing to judge.
            _ => {}
        }
    }
    serde_json::json!({ "fixed": fixed, "not_fixed": not_fixed, "unverified": unverified })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arr::models::StatusMessage;

    fn waiting(id: i64, download: Option<&str>, size: f64, sizeleft: f64) -> QueueRecord {
        QueueRecord { id, download_id: download.map(Into::into), size, sizeleft, ..QueueRecord::default() }
    }

    #[test]
    fn a_file_of_several_episodes_names_each_reason_once() {
        let v = |improves: &[&str], blocks: &[&str]| Verdict {
            decision: Decision::Better,
            improves: improves.iter().map(|s| (*s).to_owned()).collect(),
            blocks: blocks.iter().map(|s| (*s).to_owned()).collect(),
            inferred: false,
            arr_upgrade: true,
        };
        let one = v(&["audio_language", "quality"], &["loses_language", "lower_quality"]);
        let all = combine(vec![one.clone(), one, v(&["quality", "subtitles"], &[])]);
        assert_eq!(all.improves, ["audio_language", "quality", "subtitles"]);
        assert_eq!(all.blocks, ["loses_language", "lower_quality"]);
    }

    #[test]
    fn a_season_pack_listed_per_episode_counts_its_bytes_once() {
        const GB: f64 = 1e9;
        // Sonarr: one record per episode of a 70 GB pack, each with the whole download's sizes.
        let mut records: Vec<_> = (1..=20).map(|id| waiting(id, Some("PACK"), 70.0 * GB, 40.0 * GB)).collect();
        records.push(waiting(21, Some("MOVIE"), 8.0 * GB, 3.0 * GB));
        // Records without a download id are each their own download.
        records.push(waiting(22, None, 2.0 * GB, 1.0 * GB));
        records.push(waiting(23, Some(""), 2.0 * GB, 1.0 * GB));
        // A record that lags behind its siblings does not lower the pack's figure.
        records.push(waiting(24, Some("PACK"), 70.0 * GB, 39.0 * GB));
        assert_eq!(bytes_waiting(&records, &HashSet::new()), (45.0 * GB) as i64);
        // A pack left alone drops out whole.
        let left = HashSet::from(["d:PACK".to_owned()]);
        assert_eq!(bytes_waiting(&records, &left), (5.0 * GB) as i64);
    }

    #[test]
    fn the_arrs_messages_leave_out_blank_lines_and_the_titles_they_are_filed_under() {
        let cf = "Not a Custom Format upgrade for existing episode file(s). New: [] (0) do not improve on Existing: [English] (100)";
        let warning = "Found matching series via grab history, but release was matched to series by ID.";
        // Sonarr's answer for a blocked episode.
        let rec = QueueRecord {
            error_message: Some(String::new()),
            status_messages: vec![
                StatusMessage { title: Some("Show.S01E01.German.1080p.WEB-GROUP".into()), messages: vec![cf.into()] },
                StatusMessage { title: Some(format!(" {warning} ")), messages: vec![] },
                StatusMessage { title: Some(" ".into()), messages: vec!["  ".into()] },
            ],
            ..QueueRecord::default()
        };
        assert_eq!(evidence_messages(&[rec.clone(), rec]), [cf, warning]);
    }

    #[test]
    fn an_import_result_tells_fixed_from_unjudged() {
        let got = import_result(["ok", "violation", "unknown", "missing", "ok", "excluded"].into_iter());
        assert_eq!(got, serde_json::json!({ "fixed": 2, "not_fixed": 2, "unverified": 1 }));
    }

    #[test]
    fn an_entry_listed_twice_is_kept_once() {
        let rec = |id: i64, title: &str| QueueRecord { id, title: Some(title.into()), ..QueueRecord::default() };
        let out = unique([rec(1, "a"), rec(2, "b"), rec(2, "b again"), rec(3, "c")]);
        let got: Vec<_> = out.iter().map(|r| (r.id, r.title.as_deref().unwrap_or(""))).collect();
        assert_eq!(got, [(1, "a"), (2, "b"), (3, "c")]);
    }
}
