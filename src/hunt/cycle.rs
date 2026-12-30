//! The hunt cycle (SPEC §5.1–§5.4): incremental sync, tracking, selection
//! and crash-safe dispatch. Called by the instance worker.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use serde_json::{Value, json};

use super::chance::{Chance, Chances, Subject};
use super::probe::CheckVerdict;
use super::release;
use super::sync::{
    self, Meta, SyncError, fetch_series, finish, movie_extras, movie_record, parse_each, series_records,
};
use super::{Deps, Event, Resolver, SeriesType};
use crate::arr::models::{Command, HistoryRecord, Movie, QualityProfile, QueueStatus, Series};
use crate::arr::{ArrClient, ArrError, ArrKind};
use crate::db::hunts::{self as hdb, Candidate, hunt_state};
use crate::db::library::{self as db, InstanceRow};
use crate::db::outcomes;
use crate::db::probes;
use crate::notify;
use crate::rules::kinds;
use crate::settings::{InstanceSettings, Order, SubtitleFix};

/// History is re-read with this overlap so events written while the previous
/// read ran aren't missed; processing is idempotent.
const HISTORY_OVERLAP: i64 = 120;
/// SPEC §5.3: items lacking mediaInfo get one rescan per 7 days.
pub const RESCAN_INTERVAL: i64 = 7 * 86_400;
/// Rescans dispatched per cycle (each is a command of its own).
const RESCANS_PER_CYCLE: usize = 5;
/// A `dispatching` row younger than this may still be in flight in this process.
const DISPATCH_GRACE: i64 = 60;
/// Clock skew tolerated between predatarr and the *arr when attributing
/// history events to a hunt.
const CLOCK_SKEW: i64 = 120;

/// A command to send, with the items it covers.
#[derive(Debug, Clone, PartialEq)]
pub enum Spec {
    MoviesSearch(Vec<i64>),
    EpisodeSearch(Vec<i64>),
    SeasonSearch {
        series: i64,
        season: i64,
    },
    /// Lidarr: one search per album.
    AlbumSearch(Vec<i64>),
    /// Readarr and Chaptarr: one search per book.
    BookSearch(Vec<i64>),
    RescanMovie(i64),
    RescanSeries(i64),
}

impl Spec {
    pub fn name(&self) -> &'static str {
        match self {
            Self::MoviesSearch(_) => "MoviesSearch",
            Self::EpisodeSearch(_) => "EpisodeSearch",
            Self::SeasonSearch { .. } => "SeasonSearch",
            Self::AlbumSearch(_) => "AlbumSearch",
            Self::BookSearch(_) => "BookSearch",
            Self::RescanMovie(_) => "RescanMovie",
            Self::RescanSeries(_) => "RescanSeries",
        }
    }

    pub fn body(&self) -> Value {
        match self {
            Self::MoviesSearch(ids) => json!({ "name": "MoviesSearch", "movieIds": ids }),
            Self::EpisodeSearch(ids) => json!({ "name": "EpisodeSearch", "episodeIds": ids }),
            Self::SeasonSearch { series, season } => {
                json!({ "name": "SeasonSearch", "seriesId": series, "seasonNumber": season })
            }
            Self::AlbumSearch(ids) => json!({ "name": "AlbumSearch", "albumIds": ids }),
            Self::BookSearch(ids) => json!({ "name": "BookSearch", "bookIds": ids }),
            Self::RescanMovie(id) => json!({ "name": "RescanMovie", "movieId": id }),
            Self::RescanSeries(id) => json!({ "name": "RescanSeries", "seriesId": id }),
        }
    }

    /// SPEC §2 "search unit".
    pub fn units(&self) -> i64 {
        match self {
            Self::MoviesSearch(ids) | Self::EpisodeSearch(ids) | Self::AlbumSearch(ids) | Self::BookSearch(ids) => {
                ids.len() as i64
            }
            Self::SeasonSearch { .. } => 1,
            Self::RescanMovie(_) | Self::RescanSeries(_) => 0,
        }
    }

    fn is_search(&self) -> bool {
        self.units() > 0 || matches!(self, Self::SeasonSearch { .. })
    }

    fn series_season(&self) -> (Option<i64>, Option<i64>) {
        match self {
            Self::SeasonSearch { series, season } => (Some(*series), Some(*season)),
            Self::RescanSeries(series) => (Some(*series), None),
            _ => (None, None),
        }
    }

    /// Does a command the *arr reports correspond to this spec?
    pub fn matches(&self, cmd: &Command) -> bool {
        if cmd.name != self.name() {
            return false;
        }
        let ids = |key: &str| -> Vec<i64> {
            let mut v: Vec<i64> = cmd
                .body
                .get(key)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            v.sort_unstable();
            v
        };
        let num = |key: &str| cmd.body.get(key).and_then(Value::as_i64);
        let same = |key: &str, want: &[i64]| {
            let mut want = want.to_vec();
            want.sort_unstable();
            ids(key) == want
        };
        match self {
            Self::MoviesSearch(want) => same("movieIds", want),
            Self::AlbumSearch(want) => same("albumIds", want),
            Self::BookSearch(want) => same("bookIds", want),
            // The hunt's items may be more than the command's episodes: some ride along on a
            // search made for another episode of their file.
            Self::EpisodeSearch(want) => {
                let sent = ids("episodeIds");
                !sent.is_empty() && sent.iter().all(|id| want.contains(id))
            }
            Self::SeasonSearch { series, season } => {
                num("seriesId") == Some(*series) && num("seasonNumber") == Some(*season)
            }
            Self::RescanMovie(id) => num("movieId") == Some(*id),
            Self::RescanSeries(id) => num("seriesId") == Some(*id),
        }
    }

    /// The search for single items of this app.
    fn singles(kind: ArrKind, ids: Vec<i64>) -> Self {
        match kind {
            ArrKind::Radarr | ArrKind::WhisparrV3 => Self::MoviesSearch(ids),
            ArrKind::Sonarr | ArrKind::Whisparr => Self::EpisodeSearch(ids),
            ArrKind::Lidarr => Self::AlbumSearch(ids),
            ArrKind::Readarr | ArrKind::Chaptarr => Self::BookSearch(ids),
        }
    }

    /// Rebuild the spec of a stored hunt (crash recovery).
    fn from_hunt(h: &hdb::HuntRow, arr_ids: &[i64]) -> Option<Self> {
        Some(match h.command.as_str() {
            "MoviesSearch" => Self::MoviesSearch(arr_ids.to_vec()),
            "EpisodeSearch" => Self::EpisodeSearch(arr_ids.to_vec()),
            "AlbumSearch" => Self::AlbumSearch(arr_ids.to_vec()),
            "BookSearch" => Self::BookSearch(arr_ids.to_vec()),
            "SeasonSearch" => Self::SeasonSearch { series: h.series_arr_id?, season: h.season? },
            "RescanMovie" => Self::RescanMovie(*arr_ids.first()?),
            "RescanSeries" => Self::RescanSeries(h.series_arr_id?),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Planned {
    pub spec: Spec,
    pub items: Vec<i64>,
    pub trigger: &'static str,
    /// The automatically picked upgrade items among `items` (History's upgrade items).
    pub upgrades: Vec<i64>,
    /// The long shots among `items`, one per search unit spent on them (SPEC §5.2.1).
    pub long_shots: Vec<i64>,
}

fn arr_time(ts: i64) -> String {
    crate::date::format_rfc3339(ts).unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}

pub(crate) fn parse_time(s: Option<&str>) -> Option<i64> {
    crate::date::parse_rfc3339(s?)
}

/// What a tracking pass changed (for logs and events).
#[derive(Debug, Default)]
pub struct TrackReport {
    pub finished_hunts: Vec<i64>,
    pub grabbed: usize,
    pub imported: usize,
    pub resolved: usize,
    /// Imports whose file could not be judged (no fix counted, no attempt used).
    pub unverified: usize,
    pub failed: usize,
    /// Items taken out of the hunt as upgrade loops.
    pub looped: usize,
    pub refetched: usize,
    pub items_changed: bool,
}

/// Recover crashed dispatches, follow outstanding commands, read history,
/// refetch changed items, and move tracked items through §5.4.
///
/// `refetched` holds the ids of history events whose file change was already
/// refetched. Every read overlaps the last by `HISTORY_OVERLAP`, and a busy
/// worker ticks every few seconds, so without it each event refetched and
/// re-evaluated the whole instance a few dozen times.
pub async fn track(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    refetched: &mut HashSet<i64>,
    now: i64,
) -> Result<TrackReport, SyncError> {
    let mut report = TrackReport::default();
    let cooldown = i64::from(settings.item_cooldown);
    let max_attempts = i64::from(settings.max_attempts);

    // 1. Outstanding hunts. A finished rescan changed nothing predatarr has read yet: its movie or
    //    series is refetched below, like one a history event touched.
    let mut rescanned_movies: HashSet<i64> = HashSet::new();
    let mut rescanned_series: HashSet<i64> = HashSet::new();
    for h in hdb::open_hunts(&deps.db, inst.id).await? {
        if h.command == hdb::BAZARR_COMMAND && h.state == hunt_state::DISPATCHED {
            // With Bazarr, not the *arr: there is no command to poll.
            if crate::bazarr::engine::settle(deps, inst, settings, &h, now).await? {
                report.finished_hunts.push(h.id);
                report.items_changed = true;
            }
            continue;
        }
        if h.state == hunt_state::DISPATCHING {
            if now - h.created_at < DISPATCH_GRACE {
                continue;
            }
            recover(deps, client, &h, now, cooldown).await?;
            continue;
        }
        let Some(cmd_id) = h.arr_command_id else { continue };
        match client.get::<Command>(&format!("/api/v3/command/{cmd_id}"), &[]).await {
            Ok(cmd) if cmd.finished() => {
                let state = match cmd.status.as_str() {
                    "completed" => hunt_state::COMPLETED,
                    "failed" => hunt_state::FAILED,
                    _ => hunt_state::ABORTED,
                };
                hdb::finish_hunt(&deps.db, h.id, state, now).await?;
                report.finished_hunts.push(h.id);
                if state == hunt_state::COMPLETED {
                    rescanned(deps, &h, &mut rescanned_movies, &mut rescanned_series).await?;
                }
            }
            Ok(_) => {}
            // The *arr keeps commands in memory; after its restart the id is gone.
            Err(ArrError::Status(404)) => {
                hdb::finish_hunt(&deps.db, h.id, hunt_state::COMPLETED, now).await?;
                report.finished_hunts.push(h.id);
                rescanned(deps, &h, &mut rescanned_movies, &mut rescanned_series).await?;
            }
            Err(e) => return Err(e.into()),
        }
    }

    // 2. History since the checkpoint.
    let cp = hdb::hunt_checkpoint(&deps.db, inst.id).await?;
    let read_at = now;
    let Some(since) = cp.history_since else {
        hdb::set_history_since(&deps.db, inst.id, read_at - HISTORY_OVERLAP).await?;
        return Ok(report);
    };
    let raw: Vec<Value> = client.get_list("/api/v3/history/since", &[("date", arr_time(since))]).await?;
    let mut skipped = 0;
    let mut events: Vec<HistoryRecord> = parse_each(raw, HistoryRecord::valid, &mut skipped);
    // Oldest first, so a grab is seen before the import of its download whatever order the *arr
    // lists them in.
    events.sort_by_key(|e| parse_time(e.date.as_deref()));

    let keys: Vec<(String, i64)> = events
        .iter()
        .filter_map(|ev| match (ev.movie_id, ev.episode_id) {
            (Some(m), _) if m > 0 => Some(("movie".to_owned(), m)),
            (_, Some(e)) if e > 0 => Some(("episode".to_owned(), e)),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // Only the events' own items, not the whole library: this runs every few seconds.
    let by_arr = hdb::item_ids_for(&deps.db, inst.id, &keys).await?;
    let tracked: HashMap<i64, hdb::Tracked> =
        hdb::tracked(&deps.db, inst.id).await?.into_iter().map(|t| (t.item_id, t)).collect();

    // The download each pending grab started; kept up to date as grabs are read below.
    let mut downloads = outcomes::pending_downloads(&deps.db, inst.id).await?;
    let mut touched_hunts: HashSet<i64> = HashSet::new();
    let mut touched_movies: HashSet<i64> = rescanned_movies;
    let mut touched_series: HashSet<i64> = rescanned_series;
    let mut touching: HashSet<i64> = HashSet::new();
    let mut imported: HashSet<i64> = HashSet::new();
    let mut failed: HashSet<i64> = HashSet::new();
    let mut changed_items: Vec<i64> = Vec::new();
    for ev in &events {
        let key = match (ev.movie_id, ev.episode_id) {
            (Some(m), _) if m > 0 => ("movie".to_owned(), m),
            (_, Some(e)) if e > 0 => ("episode".to_owned(), e),
            _ => continue,
        };
        if ev.touches_file() {
            touching.extend(ev.id);
        }
        // An event without an id is refetched every time it is read.
        if ev.touches_file() && ev.id.is_none_or(|id| !refetched.contains(&id)) {
            match (client.kind.movies(), ev.movie_id, ev.series_id) {
                (true, Some(m), _) => {
                    touched_movies.insert(m);
                }
                (false, _, Some(s)) if s > 0 => {
                    touched_series.insert(s);
                }
                _ => {}
            }
        }
        let Some(&item_id) = by_arr.get(&key) else { continue };
        // A grab, an import or a deleted file, whoever caused it: the item is not where its empty
        // searches left it (SPEC §5.4).
        if ev.is_grab() || ev.is_import() || ev.event_type.ends_with("FileDeleted") {
            changed_items.push(item_id);
        }
        let Some(t) = tracked.get(&item_id) else { continue };
        let at = parse_time(ev.date.as_deref()).unwrap_or(now);
        // Only events after this hunt's dispatch belong to it (SPEC §5.4).
        if t.dispatched_at.is_none_or(|d| at + CLOCK_SKEW < d) {
            continue;
        }
        // An import or failure that names a different download than the one this hunt started
        // is somebody else's (a manual import, an earlier grab): it settles nothing here.
        let ours = |downloads: &HashMap<i64, Option<String>>| match (ev.download(), downloads.get(&item_id)) {
            (Some(d), Some(Some(started))) => d == started,
            _ => true,
        };
        if ev.is_grab() {
            // Newer than the failure read before it: the *arr has already replaced that download, and
            // the item follows the new one.
            failed.remove(&item_id);
            let indexer = ev.indexer().unwrap_or_else(|| "unknown".into());
            let (release, group) = (ev.release(), ev.release_group());
            let grab = outcomes::GrabEvent {
                hunt_id: t.hunt_id,
                indexer: &indexer,
                download_id: ev.download(),
                release: release.as_deref(),
                release_group: group.as_deref(),
                at,
            };
            if t.state != "grabbed" {
                hdb::set_grabbed(&deps.db, item_id, at, now).await?;
                outcomes::record_grab(&deps.db, inst.id, item_id, &grab).await?;
                downloads.insert(item_id, ev.download().map(str::to_owned));
                report.grabbed += 1;
            } else if ev.download().is_some() && !ours(&downloads) && t.grabbed_at.is_none_or(|g| at > g) {
                // The *arr grabbed another release for the item (the first one failed, or a
                // better one turned up): it is the download to follow now.
                hdb::set_grabbed(&deps.db, item_id, at, now).await?;
                outcomes::record_grab(&deps.db, inst.id, item_id, &grab).await?;
                downloads.insert(item_id, ev.download().map(str::to_owned));
            }
        } else if ev.is_import() && ours(&downloads) {
            imported.insert(item_id);
        } else if ev.is_failure() && ours(&downloads) {
            failed.insert(item_id);
        }
    }
    hdb::reset_empty_searches(&deps.db, &changed_items).await?;
    for item in &failed {
        if !imported.contains(item) {
            hdb::end_attempt(&deps.db, *item, true, false, now + cooldown, max_attempts, now).await?;
            touched_hunts.extend(outcomes::finish_grab(&deps.db, *item, "failed", now).await?);
            report.failed += 1;
        }
    }

    // 3. Refetch what changed, then re-evaluate.
    if !touched_movies.is_empty() || !touched_series.is_empty() {
        report.refetched = refetch(deps, inst, client, settings, &touched_movies, &touched_series, now).await?;
        reevaluate(deps, inst, &touched_movies, &touched_series).await?;
        report.items_changed = true;
    }
    // Only ids still within the read window can come back.
    *refetched = touching;

    // 4. Imports: resolved if the new file meets the target, else a failed attempt, and after
    //    `loop_imports` of those an upgrade loop the hunt leaves alone for `loop_retry_after`.
    //    A file that cannot be judged (`unknown`, e.g. no mediaInfo yet) is neither: its grab is
    //    `unverified` until a later evaluation can tell (below), and the item cools down without
    //    an attempt counted.
    let imported: Vec<i64> = imported.into_iter().collect();
    // The file of these items just changed: media servers look at the title again, so what they show
    // (audio tracks, subtitles) is the new file's. A worker does the asking; the cycle does not wait.
    if !imported.is_empty() {
        match crate::db::mediaserver::titles_of(&deps.db, &imported).await {
            Ok(titles) => crate::mediaserver::refresh(titles),
            Err(e) => tracing::warn!(error = %e, "could not read the titles to refresh on media servers"),
        }
    }
    for (item, status) in hdb::statuses(&deps.db, &imported).await? {
        match status.as_str() {
            "violation" | "missing" => {
                touched_hunts.extend(outcomes::finish_no_fix(&deps.db, item, now).await?);
                not_fixed(deps, inst, settings, item, now, &mut report).await?;
            }
            "ok" => {
                hdb::set_resolved(&deps.db, item, now).await?;
                touched_hunts.extend(outcomes::finish_grab(&deps.db, item, "fixed", now).await?);
                outcomes::label_fix(&deps.db, &[item], "hunt", now).await?;
                notify::raise(notify::Event::new(notify::Kind::ItemsFixed).instance(inst.id));
                report.resolved += 1;
            }
            _ => {
                touched_hunts.extend(outcomes::finish_grab(&deps.db, item, outcomes::UNVERIFIED, now).await?);
                hdb::end_attempt(&deps.db, item, false, false, now + cooldown, max_attempts, now).await?;
                // Without mediaInfo the automatic rescan (§5.3) is due at once, not in a week.
                hdb::rescan_due(&deps.db, item).await?;
                report.unverified += 1;
            }
        }
        report.imported += 1;
    }
    // Earlier imports nobody could judge, that a later read of the library now can.
    for (item, status, hunt_state) in outcomes::judged_unverified(&deps.db, inst.id).await? {
        if status == "ok" {
            touched_hunts.extend(outcomes::settle_unverified_fix(&deps.db, item).await?);
            if hunt_state == hdb::state::COOLDOWN {
                hdb::set_resolved(&deps.db, item, now).await?;
            }
            notify::raise(notify::Event::new(notify::Kind::ItemsFixed).instance(inst.id));
            report.resolved += 1;
        } else {
            touched_hunts.extend(outcomes::settle_unverified_no_fix(&deps.db, item, now).await?);
            // Only while the item still waits where the import left it: a newer search or a
            // person's request is not undone by an old import.
            if hunt_state == hdb::state::COOLDOWN {
                not_fixed(deps, inst, settings, item, now, &mut report).await?;
            }
        }
    }

    // 5. Searched without a grab → cooldown, longer after each such search in a row (SPEC §5.4). A
    //    search the *arr did not finish says nothing about the item: the base wait, not counted.
    //    Grabbed without an import in time → stalled.
    let import_timeout = i64::from(settings.import_timeout);
    let mut live_queue: Option<HashSet<String>> = None;
    // Read only when a search has ended: this runs every few seconds.
    let mut timings: Option<HashMap<i64, release::Timing>> = None;
    for t in hdb::tracked(&deps.db, inst.id).await? {
        let hunt = match t.hunt_id {
            Some(h) => hdb::get_hunt(&deps.db, h).await?.map(|h| h.state),
            None => None,
        };
        let hunt = hunt.as_deref();
        // Missing and just out: searched again soon, and not counted (SPEC §5.4.1).
        if t.state == "searched" && t.missing && hunt != Some(hunt_state::DISPATCHED) {
            let known = match &mut timings {
                Some(known) => known,
                none => none.insert(release::timings(deps, inst.id, settings, now).await?),
            };
            if let Some(at) = known.get(&t.item_id).and_then(|r| r.next(now, settings)) {
                let until = at.min(now + cooldown);
                hdb::end_attempt(&deps.db, t.item_id, false, false, until, max_attempts, now).await?;
                continue;
            }
        }
        if t.state == "searched" && matches!(hunt, Some(hunt_state::FAILED | hunt_state::ABORTED)) {
            hdb::end_attempt(&deps.db, t.item_id, false, false, now + cooldown, max_attempts, now).await?;
        } else if t.state == "searched" && hunt != Some(hunt_state::DISPATCHED) {
            let wait = settings.empty_search_wait(t.empty_searches);
            hdb::end_attempt(&deps.db, t.item_id, false, false, now + wait, max_attempts, now).await?;
            hdb::count_empty_search(&deps.db, t.item_id).await?;
        } else if t.state == "grabbed" && t.grabbed_at.is_some_and(|g| now - g > import_timeout) {
            // A big download can outlast the timeout: while the *arr still has it in its queue it
            // is on its way, not stalled. Whether it ever gets imported, the queue engine's job
            // to clear it out decides.
            let started = downloads.get(&t.item_id).cloned().flatten();
            if let Some(d) = started.as_deref()
                && in_queue(client, &mut live_queue, d).await
            {
                continue;
            }
            hdb::end_attempt(&deps.db, t.item_id, true, true, now + cooldown, max_attempts, now).await?;
            touched_hunts.extend(outcomes::finish_grab(&deps.db, t.item_id, "stalled", now).await?);
            report.failed += 1;
        }
    }
    hdb::revive_exhausted(&deps.db, inst.id, i64::from(settings.exhausted_retry_after), now).await?;
    hdb::revive_looping(&deps.db, inst.id, i64::from(settings.loop_retry_after), now).await?;
    hdb::set_history_since(&deps.db, inst.id, read_at - HISTORY_OVERLAP).await?;

    // Record per-hunt outcomes for the Activity page: when a hunt's command finishes, and again
    // whenever one of its downloads ends, since a download can finish long after the search.
    for h in report.finished_hunts.iter().chain(touched_hunts.iter()).collect::<BTreeSet<_>>() {
        write_outcome(deps, *h).await?;
    }
    Ok(report)
}

/// The movie or series a finished `RescanMovie` / `RescanSeries` hunt looked at, to read it back.
async fn rescanned(
    deps: &Deps,
    h: &hdb::HuntRow,
    movies: &mut HashSet<i64>,
    series: &mut HashSet<i64>,
) -> Result<(), sqlx::Error> {
    match h.command.as_str() {
        "RescanMovie" => {
            let arr = hdb::arr_ids_of(&deps.db, &h.item_ids()).await?;
            movies.extend(arr.values().copied());
        }
        "RescanSeries" => series.extend(h.series_arr_id),
        _ => {}
    }
    Ok(())
}

/// Tell a hunt's outcome from where its items stand now: how many it covered, how many still
/// violate their target, and how many releases it grabbed and got imported. Not for a hunt whose
/// command is still running or for one made through Bazarr.
async fn write_outcome(deps: &Deps, hunt_id: i64) -> Result<(), sqlx::Error> {
    let Some(row) = hdb::get_hunt(&deps.db, hunt_id).await?.filter(|r| r.command != hdb::BAZARR_COMMAND) else {
        return Ok(());
    };
    if matches!(row.state.as_str(), hunt_state::DISPATCHING | hunt_state::DISPATCHED) {
        return Ok(());
    }
    let items = row.item_ids();
    let st = hdb::statuses(&deps.db, &items).await?;
    let (grabbed, imported) = outcomes::hunt_grabs(&deps.db, hunt_id).await?;
    let still = st.iter().filter(|(_, s)| s == "violation" || s == "missing").count();
    let outcome = json!({ "items": items.len(), "still_violating": still, "grabbed": grabbed, "imported": imported });
    hdb::set_outcome(&deps.db, hunt_id, &outcome).await
}

/// Is the download `id` in the *arr's queue? The queue is read once per pass; when it cannot be
/// read, nothing is known, so the download counts as gone rather than keeping an item waiting.
async fn in_queue(client: &ArrClient, cache: &mut Option<HashSet<String>>, id: &str) -> bool {
    if cache.is_none() {
        let ids = match crate::queue::engine::fetch_queue(client).await {
            Ok(records) => records.into_iter().filter_map(|r| r.download_id).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "reading the queue to see whether a grab is still downloading failed");
                HashSet::new()
            }
        };
        *cache = Some(ids);
    }
    cache.as_ref().is_some_and(|q| q.contains(id))
}

/// A `dispatching` hunt left by a crash: find the command the *arr got, or
/// give up on it without resending (SPEC §5.3).
async fn recover(deps: &Deps, client: &ArrClient, h: &hdb::HuntRow, now: i64, cooldown: i64) -> Result<(), SyncError> {
    let items = h.item_ids();
    let arr = hdb::arr_ids_of(&deps.db, &items).await?;
    let arr_ids: Vec<i64> = items.iter().filter_map(|i| arr.get(i).copied()).collect();
    let spec = Spec::from_hunt(h, &arr_ids);
    let commands: Vec<Command> = client.get("/api/v3/command", &[]).await.unwrap_or_default();
    let found = spec.as_ref().and_then(|spec| {
        commands.iter().find(|c| {
            spec.matches(c) && parse_time(c.queued.as_deref()).is_none_or(|q| q >= h.created_at - DISPATCH_GRACE)
        })
    });
    match found {
        Some(cmd) => {
            tracing::info!(hunt = h.id, command = cmd.id, "recovered a dispatch interrupted by a restart");
            hdb::mark_dispatched(&deps.db, h.id, cmd.id, now).await?;
        }
        None => {
            tracing::warn!(hunt = h.id, "a dispatch was interrupted and no matching command exists; not resending");
            hdb::mark_dispatch_unknown(&deps.db, h.id, now, now + cooldown).await?;
        }
    }
    Ok(())
}

/// Store a title read on its own for the library browser; a failure only leaves its page older.
async fn shelve_title(
    deps: &Deps,
    instance_id: i64,
    title: &crate::media::TitleRecord,
    files: &[crate::media::FileRecord],
    now: i64,
) {
    if let Err(e) = crate::db::media::put_title(&deps.db, instance_id, title, files, now).await {
        tracing::warn!(instance = instance_id, error = %e, "storing a library browser title failed");
    }
}

async fn forget_title(deps: &Deps, instance_id: i64, kind: &str, arr_id: i64) {
    if let Err(e) = crate::db::media::delete_title(&deps.db, instance_id, kind, arr_id).await {
        tracing::warn!(instance = instance_id, error = %e, "removing a library browser title failed");
    }
}

/// Refetch single movies / whole series (SPEC §3 "single item refresh").
pub(crate) async fn refetch(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    movies: &HashSet<i64>,
    series: &HashSet<i64>,
    now: i64,
) -> Result<usize, SyncError> {
    refetch_with(deps, inst, client, settings, movies, series, now, false).await
}

/// Judge the items of these movies and series again, after a refetch of just those.
pub(crate) async fn reevaluate(
    deps: &Deps,
    inst: &InstanceRow,
    movies: &HashSet<i64>,
    series: &HashSet<i64>,
) -> Result<(), SyncError> {
    let movies: Vec<i64> = movies.iter().copied().collect();
    let series: Vec<i64> = series.iter().copied().collect();
    let changed = hdb::item_ids_of_arr(&deps.db, inst.id, &movies, &series).await?;
    super::evaluate::items(deps, inst.id, &changed)
        .await
        .map_err(|e| SyncError::Db(sqlx::Error::Protocol(e.to_string())))?;
    Ok(())
}

/// Like `refetch`, but a movie's external subtitles are read again even if they were
/// fetched recently: for when a subtitle was just added next to the file.
pub(crate) async fn refetch_fresh(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    movies: &HashSet<i64>,
    series: &HashSet<i64>,
    now: i64,
) -> Result<usize, SyncError> {
    refetch_with(deps, inst, client, settings, movies, series, now, true).await
}

#[allow(clippy::too_many_arguments)]
async fn refetch_with(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    movies: &HashSet<i64>,
    series: &HashSet<i64>,
    now: i64,
    fresh_extras: bool,
) -> Result<usize, SyncError> {
    let resolver = Resolver::load(&deps.db, inst.id).await?;
    let mut n = 0;
    let mut skipped = 0;
    if !movies.is_empty() {
        let ids: Vec<i64> = movies.iter().copied().collect();
        let prev = sync::previous_files(db::existing_movie_files(&deps.db, inst.id, &ids).await?);
        let mut records = Vec::new();
        for &id in movies {
            let m: Movie = match client.get(&format!("/api/v3/movie/{id}"), &[]).await {
                Ok(m) => m,
                Err(ArrError::Status(404)) => {
                    db::delete_movie(&deps.db, inst.id, id).await?;
                    forget_title(deps, inst.id, "movie", id).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if !m.valid() {
                continue;
            }
            let mut one = [m];
            sync::movie_file_scores(client, &mut one).await?;
            let [m] = one;
            let (title, file) = crate::media::movie(&m);
            shelve_title(deps, inst.id, &title, file.as_slice(), now).await;
            let known = prev.get(&id);
            let (rec, mut file, fetch) = movie_record(m, known.filter(|_| !fresh_extras), &resolver, now);
            if let (Some(stem), Some(f)) = (fetch, file.as_mut()) {
                match movie_extras(client, id, f.file_id, stem.as_deref(), &mut skipped).await {
                    Ok(subs) => {
                        f.external_subs = Some(subs);
                        f.external_fetched_at = Some(now);
                    }
                    Err(e) => {
                        tracing::warn!(instance = inst.id, error = %e, "fetching external subtitles failed");
                        sync::keep_extras(f, known);
                    }
                }
            }
            records.push(finish(rec, file));
        }
        n += records.len();
        db::upsert_items(&deps.db, inst.id, &records, now).await?;
        crate::filter::items_changed(inst.id, movies.iter().copied(), []);
    }
    for &sid in series {
        let one = format!("{}/{sid}", sync::titles_path(client.kind));
        let s: Option<Series> = match client.get::<Value>(&one, &[]).await {
            Ok(raw) => sync::parse_title(client.kind, raw),
            Err(ArrError::Status(404)) => {
                db::delete_series_except(&deps.db, inst.id, sid, &[]).await?;
                forget_title(deps, inst.id, "series", sid).await;
                crate::filter::items_changed(inst.id, [], [sid]);
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let Some(s) = s else { continue };
        let want = sync::wants_extras(&resolver, &s.tags, SeriesType::of(s.info.series_type.as_deref()));
        let (_, res) = fetch_series(&deps.db, inst.id, client, s, want).await;
        let (s, episodes, files, extras) = res?;
        let (title, shelved) = crate::media::series(&s, &episodes, &files, now);
        shelve_title(deps, inst.id, &title, &shelved, now).await;
        let records = series_records(client.kind, &s, episodes, &files, &extras, now);
        let keep: Vec<i64> = records.iter().map(|r| r.arr_id).collect();
        n += records.len();
        db::upsert_items(&deps.db, inst.id, &records, now).await?;
        crate::filter::items_changed(inst.id, [], [sid]);
        db::delete_series_except(&deps.db, inst.id, sid, &keep).await?;
    }
    let _ = settings;
    Ok(n)
}

/// The violation kinds the cycle searches for on this instance.
pub fn hunted_kinds(s: &InstanceSettings) -> u8 {
    let on = |enabled: bool, kind: u8| if enabled { kind } else { 0 };
    on(s.hunt_missing, kinds::MISSING)
        | on(s.hunt_quality, kinds::QUALITY)
        | on(s.hunt_audio, kinds::AUDIO)
        | on(s.subtitle_fix == SubtitleFix::Search, kinds::SUBTITLE)
}

fn shuffle<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        let r = u64::from_le_bytes(crate::secrets::random_bytes::<8>());
        v.swap(i, (r % (i as u64 + 1)) as usize);
    }
}

pub fn order(cands: &mut [Candidate], order: Order) {
    match order {
        Order::LeastRecentlySearched => {
            cands.sort_by_key(|c| (c.last_searched_at.unwrap_or(i64::MIN), c.item_id));
        }
        Order::Newest => cands.sort_by_key(|c| (std::cmp::Reverse(c.added_at.unwrap_or(0)), c.item_id)),
        Order::Oldest => cands.sort_by_key(|c| (c.added_at.unwrap_or(i64::MAX), c.item_id)),
        Order::Random => shuffle(cands),
    }
}

/// Resolutions a profile cutoff can name, lowest first.
const LADDER: [u32; 5] = [480, 576, 720, 1080, 2160];

fn rung(resolution: u32) -> Option<usize> {
    LADDER.iter().rposition(|&r| resolution >= r)
}

/// How much an upgrade would improve an item, compared field by field:
/// resolution steps up to the profile's cutoff, then custom-format score
/// still to gain, then how many problems (quality, audio, subtitle) it has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gain {
    pub resolution_steps: u32,
    pub format_score: i64,
    pub problems: u32,
}

pub fn gain(c: &Candidate, profiles: &HashMap<i64, QualityProfile>) -> Gain {
    let profile = c.quality_profile_id.and_then(|id| profiles.get(&id));
    let resolution = c.file_resolution.and_then(|r| u32::try_from(r).ok());
    let resolution_steps = match (resolution, profile.and_then(QualityProfile::cutoff_resolution)) {
        // An unknown resolution (0) can't claim a gain.
        (Some(have), Some(cutoff)) => match (rung(have), rung(cutoff)) {
            (Some(have), Some(want)) if want > have => (want - have) as u32,
            _ => 0,
        },
        _ => 0,
    };
    let format_score = match (c.file_score, profile) {
        (Some(score), Some(p)) => (p.cutoff_format_score - score).max(0),
        _ => 0,
    };
    let problems = (c.kinds as u8 & !kinds::MISSING).count_ones();
    Gain { resolution_steps, format_score, problems }
}

/// How much of an episode's series already meets its target, in tenths (0 – 10, rounded down):
/// 9 for a series of which 90 % or more is done. Movies, and episodes of a series nothing is
/// known of, are 0.
pub fn series_done(c: &Candidate, progress: &HashMap<i64, (i64, i64)>) -> u8 {
    match c.series_arr_id.and_then(|s| progress.get(&s)) {
        Some(&(ok, judged)) if judged > 0 => (ok.clamp(0, judged) * 10 / judged) as u8,
        _ => 0,
    }
}

/// One unit of selection: a single item, or a whole season (Sonarr). Nearly all are single items, so
/// the room a season wastes is little, and boxing each item would cost more.
#[allow(clippy::large_enum_variant)]
enum Pick {
    One(Candidate),
    Season { series: i64, season: i64, items: Vec<i64>, upgrade: bool },
}

impl Pick {
    /// The item that stands for the pick's one search unit.
    fn lead(&self) -> Option<i64> {
        match self {
            Self::One(c) => Some(c.item_id),
            Self::Season { items, .. } => items.first().copied(),
        }
    }
}

/// Upgrade picks in the order the cycle takes them, with long shots held to their share: `room`
/// of them at most, and `share` percent of the batch kept for them so they are never crowded out.
/// `picks` come best first; the long ones among them longest waiting first.
fn share_out(picks: Vec<Pick>, long: &HashSet<i64>, batch: u32, share: u32, room: i64) -> Vec<Pick> {
    let (mut far, mut likely): (Vec<Pick>, Vec<Pick>) =
        picks.into_iter().partition(|p| p.lead().is_some_and(|i| long.contains(&i)));
    far.truncate(usize::try_from(room).unwrap_or(usize::MAX));
    let kept = if share == 0 { 0 } else { (batch * share / 100).max(1) as usize }.min(far.len());
    let first = (batch as usize).saturating_sub(kept).min(likely.len());
    let rest = likely.split_off(first);
    likely.into_iter().chain(far).chain(rest).collect()
}

/// Missing picks with those just out ahead, as a search is worth most to them now, but in no more
/// than half of the batch while others wait: they come back every few hours.
fn just_out_first(picks: Vec<Pick>, just_out: &HashSet<i64>, batch: u32) -> Vec<Pick> {
    let (mut new, others): (Vec<Pick>, Vec<Pick>) = picks.into_iter().partition(|p| match p {
        Pick::One(c) => just_out.contains(&c.item_id),
        Pick::Season { items, .. } => items.iter().any(|i| just_out.contains(i)),
    });
    let rest = new.split_off(((batch / 2).max(1) as usize).min(new.len()));
    new.into_iter().chain(others).chain(rest).collect()
}

/// Group episodes into season packs where enough of a season needs the same fix (SPEC §5.2). A
/// season with more than `most` of them stays single episodes: as one search it would never fit the
/// limit `most` stands for, and wait forever.
fn season_packs(cands: Vec<Candidate>, sizes: &HashMap<(i64, i64), i64>, threshold: f64, most: i64) -> Vec<Pick> {
    let missing = cands.first().is_some_and(|c| c.kinds as u8 & kinds::MISSING != 0);
    let mut groups: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, c) in cands.iter().enumerate() {
        if let (Some(s), Some(season)) = (c.series_arr_id, c.season) {
            groups.entry((s, season)).or_default().push(i);
        }
    }
    let mut packed: HashMap<usize, (i64, i64)> = HashMap::new();
    for ((series, season), idx) in &groups {
        let size = sizes.get(&(*series, *season)).copied().unwrap_or(0);
        let enough = idx.len() >= 2 && size > 0 && idx.len() as f64 / size as f64 >= threshold;
        if enough && idx.len() as i64 <= most {
            for &i in idx {
                packed.insert(i, (*series, *season));
            }
        }
    }
    let mut out = Vec::new();
    let mut emitted: HashSet<(i64, i64)> = HashSet::new();
    let mut members: HashMap<(i64, i64), Vec<i64>> = HashMap::new();
    for (i, c) in cands.iter().enumerate() {
        if let Some(key) = packed.get(&i) {
            members.entry(*key).or_default().push(c.item_id);
        }
    }
    for (i, c) in cands.into_iter().enumerate() {
        match packed.get(&i) {
            Some(&key) => {
                if emitted.insert(key) {
                    out.push(Pick::Season {
                        series: key.0,
                        season: key.1,
                        items: members.remove(&key).unwrap_or_default(),
                        upgrade: !missing,
                    });
                }
            }
            None => out.push(Pick::One(c)),
        }
    }
    out
}

/// Its episodes come in seasons that one search can ask for.
pub fn has_seasons(kind: ArrKind) -> bool {
    matches!(kind, ArrKind::Sonarr | ArrKind::Whisparr)
}

/// A person's requests as picks: items asked for as a season (Findings group hunt, Sonarr) become
/// one `SeasonSearch` per season, however many of its episodes were asked for; the rest are singles.
fn queued_picks(kind: ArrKind, queued: Vec<Candidate>) -> Vec<Pick> {
    let mut seasons: BTreeMap<(i64, i64), Vec<i64>> = BTreeMap::new();
    let mut picks = Vec::new();
    for c in queued {
        match (has_seasons(kind), c.queued_scope.as_deref(), c.series_arr_id, c.season) {
            (true, Some("season"), Some(series), Some(season)) => {
                seasons.entry((series, season)).or_default().push(c.item_id);
            }
            _ => picks.push(Pick::One(c)),
        }
    }
    picks.extend(seasons.into_iter().map(|((series, season), items)| Pick::Season {
        series,
        season,
        items,
        upgrade: false,
    }));
    picks
}

/// Turn picks into commands: one MoviesSearch/EpisodeSearch for singles plus
/// one SeasonSearch per pack.
fn commands(kind: ArrKind, picks: Vec<Pick>, trigger: &'static str, long: &HashSet<i64>) -> Vec<Planned> {
    let far = |items: &[i64]| items.iter().copied().filter(|i| long.contains(i)).collect::<Vec<_>>();
    // Only the cycle's own picks count as upgrade items.
    let counts = trigger == "auto";
    let mut singles_items = Vec::new();
    let mut singles_arr = Vec::new();
    let mut singles_upgrades = Vec::new();
    let mut out = Vec::new();
    // The episodes of one multi-episode file are one search: the *arr looks for the release that
    // covers them, whichever of them it is asked about.
    let mut files: HashSet<(i64, i64)> = HashSet::new();
    let mut riders = Vec::new();
    for p in picks {
        match p {
            Pick::One(c) => {
                if !has_seasons(kind) || shared_file(&c).is_none_or(|f| files.insert(f)) {
                    singles_items.push(c.item_id);
                    singles_arr.push(c.arr_id);
                } else {
                    riders.push(c.item_id);
                }
                if counts && c.kinds as u8 & kinds::MISSING == 0 {
                    singles_upgrades.push(c.item_id);
                }
            }
            Pick::Season { series, season, items, upgrade } => {
                let upgrades = if counts && upgrade { items.clone() } else { vec![] };
                let long_shots = far(items.get(..1).unwrap_or_default());
                out.push(Planned { spec: Spec::SeasonSearch { series, season }, items, trigger, upgrades, long_shots });
            }
        }
    }
    // Items after the first `singles_arr.len()` ride along on a search made for another episode of
    // their file: `keep_only` and `trim` rely on that order.
    let long_shots = far(&singles_items);
    singles_items.extend(riders);
    if !singles_items.is_empty() {
        let spec = Spec::singles(kind, singles_arr);
        out.insert(0, Planned { spec, items: singles_items, trigger, upgrades: singles_upgrades, long_shots });
    }
    out
}

fn pick_items(p: &Pick) -> i64 {
    match p {
        Pick::One(_) => 1,
        Pick::Season { items, .. } => items.len() as i64,
    }
}

/// The file a candidate episode shares with others, if it has one (a multi-episode file: one
/// episode file lists several episodes). Movies and episodes without a file have none.
fn shared_file(c: &Candidate) -> Option<(i64, i64)> {
    Some((c.series_arr_id?, c.file_id.filter(|&f| f > 0)?))
}

fn pick_units(p: &Pick) -> u32 {
    match p {
        Pick::One(_) | Pick::Season { .. } => 1,
    }
}

fn subject(c: &Candidate) -> Subject<'_> {
    Subject {
        item_id: c.item_id,
        series_arr_id: c.series_arr_id,
        season: c.season,
        target_id: c.target_id,
        original_lang: c.original_lang.as_deref(),
    }
}

/// Plan this cycle's commands: manual requests, rescans, then automatic
/// candidates within the batch sizes.
pub async fn plan(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    now: i64,
) -> Result<Vec<Planned>, sqlx::Error> {
    let kind = ArrKind::parse(&inst.kind).unwrap_or(ArrKind::Radarr);
    let mut out = Vec::new();
    if !settings.hunting_enabled {
        return Ok(out);
    }

    // Manual hunts come first and ignore batch sizes (caps still apply at dispatch).
    // Subtitle-only items go to Bazarr instead when the instance uses it.
    let policies = super::policy::TargetPolicies::load(&deps.db, inst.id).await?;
    let queued: Vec<Candidate> = hdb::queued(&deps.db, inst.id, now)
        .await?
        .into_iter()
        .filter(|c| !(policies.via_bazarr(c.target_id, settings) && crate::bazarr::engine::subtitle_only(c.kinds)))
        .collect();
    if !queued.is_empty() {
        out.extend(commands(kind, queued_picks(kind, queued), "manual", &HashSet::new()));
    }

    // Outside the schedule window only what a person asked for goes out (SPEC §5.6).
    let open = settings.hunting_allowed(now);

    // Rescans for items without mediaInfo. While the *arr does not analyse video files a rescan
    // brings none, so only the ones a person asked for go out (SPEC §6.2, `media_info_off`).
    let analysis_off = db::get_cache(&deps.db, inst.id)
        .await?
        .and_then(|c| serde_json::from_str::<crate::arr::models::MediaManagement>(&c.media_mgmt_json).ok())
        .is_some_and(|m| super::preflight::media_info_off(Some(&m)));
    // Sonarr rescans a series whole, so one command answers for every episode of it that waits for
    // one: sent per episode, a season asked for was scanned once a cycle for each of its episodes.
    let mut rescans: Vec<Planned> = Vec::new();
    let mut of_series: HashMap<i64, usize> = HashMap::new();
    for r in hdb::rescan_candidates(&deps.db, inst.id, now, RESCAN_INTERVAL).await? {
        if (!open || analysis_off) && !r.requested {
            continue;
        }
        if kind.works() {
            continue;
        }
        let series = r.series_arr_id.filter(|_| has_seasons(kind));
        if let Some(&at) = series.and_then(|s| of_series.get(&s)) {
            rescans[at].items.push(r.item_id);
            continue;
        }
        if rescans.len() >= RESCANS_PER_CYCLE {
            continue;
        }
        let spec = match (kind.movies(), series) {
            (true, _) => Spec::RescanMovie(r.arr_id),
            (false, Some(s)) => {
                of_series.insert(s, rescans.len());
                Spec::RescanSeries(s)
            }
            (false, None) => continue,
        };
        // What a person asked for comes first in the list, so it also names the series' command.
        let trigger = if r.requested { "manual" } else { "auto" };
        rescans.push(Planned { spec, items: vec![r.item_id], trigger, upgrades: vec![], long_shots: vec![] });
    }
    out.extend(rescans);

    if !open {
        return Ok(out);
    }

    // Automatic candidates, after what came out lately got its time (SPEC §5.4.1).
    let fresh = release::apply(deps, inst, settings, &policies, now).await?;
    let mut cands: Vec<Candidate> = hdb::candidates(&deps.db, inst.id, now)
        .await?
        .into_iter()
        .filter(|c| policies.kind_enabled(c, settings))
        .collect();
    // A fresh release check (SPEC §6.4) steers the cycle: skip items where the *arr would find
    // nothing it could use, and put items with a release it would grab first.
    let mut checks: HashMap<i64, CheckVerdict> = if settings.use_release_checks {
        probes::fresh(&deps.db, inst.id, now - i64::from(settings.release_check_valid_for))
            .await?
            .into_iter()
            .filter_map(|(id, v)| Some((id, CheckVerdict::parse(&v)?)))
            .collect()
    } else {
        HashMap::new()
    };
    // A "nothing there" from before the release, or while releases are still turning up, holds nothing back.
    checks.retain(|id, v| !(v.futile() && fresh.unchecked.contains(id)));
    // The check asked the *arr about one episode, and a single-episode search does not find season
    // packs. A Sonarr episode with a futile verdict therefore stays in the running for a season
    // search (it counts toward the pack and rides along), and is only left out as a single.
    let futile = |c: &Candidate| checks.get(&c.item_id).is_some_and(|v| v.futile());
    if !has_seasons(kind) {
        cands.retain(|c| !futile(c));
    }
    order(&mut cands, settings.order);
    let fixable = |c: &Candidate| checks.get(&c.item_id) == Some(&CheckVerdict::Fixable);
    cands.sort_by_key(|c| !fixable(c));
    let (missing, mut upgrade): (Vec<Candidate>, Vec<Candidate>) =
        cands.into_iter().partition(|c| c.kinds as u8 & kinds::MISSING != 0);
    // Upgrades of a series that mostly meets its target first (Sonarr), then the biggest
    // improvement; `order` breaks ties (the sort is stable).
    let meta = Meta::from_cache(db::get_cache(&deps.db, inst.id).await?.as_ref());
    let profiles: HashMap<i64, QualityProfile> = meta.profiles.into_iter().map(|p| (p.id, p)).collect();
    let progress: HashMap<i64, (i64, i64)> =
        if !kind.movies() && settings.series_stragglers_first && !upgrade.is_empty() {
            hdb::series_progress(&deps.db, inst.id).await?.into_iter().map(|(s, ok, n)| (s, (ok, n))).collect()
        } else {
            HashMap::new()
        };
    // By how likely a search is to fix them (SPEC §5.2.1), in coarse steps. Long shots keep the
    // plain order among themselves, so each gets its turn.
    let chances = if settings.hunt_by_chance && !upgrade.is_empty() {
        Chances::new(&hdb::chance_rows(&deps.db, inst.id, now - super::chance::WINDOW).await?)
    } else {
        Chances::default()
    };
    let chance: HashMap<i64, Chance> =
        upgrade.iter().filter(|c| !fixable(c)).filter_map(|c| Some((c.item_id, chances.of(subject(c))?))).collect();
    let long: HashSet<i64> = chance.iter().filter(|(_, c)| c.long_shot()).map(|(id, _)| *id).collect();
    upgrade.sort_by_cached_key(|c| {
        let step = chance.get(&c.item_id).map_or(0, |c| c.step());
        let merit = (!long.contains(&c.item_id)).then(|| (step, series_done(c, &progress), gain(c, &profiles)));
        (!fixable(c), std::cmp::Reverse(merit))
    });
    let (units, spent) = hdb::long_shots_since(&deps.db, inst.id, now - 86_400).await?;
    let long_room = super::chance::long_shot_room(settings.long_shot_share, units, spent);
    // Only real upgrades use up the day's limit, plus what a running search may still grab.
    let upgrades_today = outcomes::upgrades_since(&deps.db, inst.id, now - 86_400).await?;
    let cap = i64::from(settings.daily_upgrade_cap);
    let upgrade_room = (cap - upgrades_today.reserved()).max(0);
    let sizes: HashMap<(i64, i64), i64> =
        hdb::season_sizes(&deps.db, inst.id).await?.into_iter().map(|(s, n, c)| ((s, n), c)).collect();
    let mut picks = Vec::new();
    let groups =
        [(missing, settings.batch_missing, i64::MAX, i64::MAX), (upgrade, settings.batch_upgrade, cap, upgrade_room)];
    for (group, batch, most, item_room) in groups {
        let upgrades = group.first().is_some_and(|c| c.kinds as u8 & kinds::MISSING == 0);
        let mut grouped = if has_seasons(kind) {
            season_packs(group, &sizes, settings.season_pack_threshold, most)
        } else {
            group.into_iter().map(Pick::One).collect()
        };
        // What a futile release check leaves out takes no place a long shot could have.
        grouped.retain(|p| !matches!(p, Pick::One(c) if futile(c)));
        if upgrades && !long.is_empty() {
            grouped = share_out(grouped, &long, batch, settings.long_shot_share, long_room);
        }
        if !upgrades {
            grouped = just_out_first(grouped, &fresh.first, batch);
        }
        let (mut used, mut items) = (0, 0);
        let mut files: HashSet<(i64, i64)> = HashSet::new();
        for p in grouped {
            // Another episode of a file already picked rides along on that search for free.
            let rides =
                has_seasons(kind) && matches!(&p, Pick::One(c) if shared_file(c).is_some_and(|f| files.contains(&f)));
            if used >= batch && !rides {
                continue;
            }
            // A season pack may not fit what is left of today's upgrades; smaller picks still can.
            let n = pick_items(&p);
            if items + n > item_room {
                continue;
            }
            items += n;
            if !rides {
                used += pick_units(&p);
            }
            if has_seasons(kind)
                && let Pick::One(c) = &p
                && let Some(f) = shared_file(c)
            {
                files.insert(f);
            }
            picks.push(p);
        }
    }
    out.extend(commands(kind, picks, "auto", &long));
    Ok(out)
}

/// What in the *arr's queue is on its way: a failed or ignored entry is not.
pub fn downloading(records: &[crate::arr::models::QueueRecord], kind: ArrKind) -> Vec<(&'static str, i64)> {
    records
        .iter()
        .filter(|r| {
            r.status != "failed"
                && !matches!(r.tracked_download_state.as_deref(), Some("failed" | "failedPending" | "ignored"))
        })
        .filter_map(|r| r.item(kind))
        .collect()
}

/// Read the *arr's queue and remember which movies / episodes it is downloading, so the plan that
/// follows leaves them out (SPEC §5.2). A failed read keeps the last one, which stops counting
/// after `DOWNLOADING_FRESH`.
pub async fn read_downloading(deps: &Deps, inst: &InstanceRow, client: &ArrClient, now: i64) {
    match crate::queue::engine::fetch_queue(client).await {
        Ok(records) => {
            if let Err(e) = hdb::replace_downloading(&deps.db, inst.id, &downloading(&records, client.kind), now).await
            {
                tracing::warn!(instance = inst.id, error = %e, "storing what the *arr is downloading failed");
            }
        }
        Err(e) => tracing::warn!(instance = inst.id, code = e.code(), "reading the queue before a cycle failed"),
    }
}

/// Why nothing was dispatched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Outstanding,
    /// The schedule window forbids automatic commands right now.
    Window,
    Queue(i64),
    /// The queue still has `max_queue_gb` or more to download (bytes left).
    QueueBytes(i64),
    Caps,
    /// No indexer linked to the instance can search now (day's limit spent, backing off, or refused).
    Indexers,
    /// The *arr's health list says it cannot search automatically (docs/specs/arr-health.md §4).
    ArrHealth,
    /// The *arr's health list says no download client works, so a grab would have nowhere to go.
    DownloadClient,
}

/// Does the stored health list of the instance hold automatic searches back, and why?
pub async fn health_holds(
    deps: &Deps,
    instance_id: i64,
    settings: &InstanceSettings,
) -> Result<Option<crate::arrcfg::health::GateReason>, SyncError> {
    let row = crate::db::arrcfg::health(&deps.db, instance_id).await?;
    let items: Vec<crate::arrcfg::health::HealthItem> =
        row.and_then(|r| serde_json::from_str(&r.items_json).ok()).unwrap_or_default();
    Ok(crate::arrcfg::health::gate(&items, settings))
}

/// With `max_queue_gb` set: the bytes the queue still has to download when that is at or over the
/// limit (downloads a person left alone do not count), else `None`.
async fn queue_bytes_held(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
) -> Result<Option<i64>, SyncError> {
    if settings.max_queue_gb == 0 {
        return Ok(None);
    }
    let records = crate::queue::engine::fetch_queue(client).await?;
    let left = crate::db::queue::left(&deps.db, inst.id).await?;
    // The figure the instance page shows is the whole queue's; the gate leaves out what was left alone.
    hdb::record_queue_bytes(&deps.db, inst.id, crate::queue::engine::bytes_waiting(&records, &HashSet::new())).await?;
    let counted = crate::queue::engine::bytes_waiting(&records, &left);
    Ok((counted >= i64::from(settings.max_queue_gb) << 30).then_some(counted))
}

/// Dispatch the next planned command, if the gates allow (SPEC §5.3).
/// Returns the hunt id, or the gate that held it back.
pub async fn dispatch_next(
    deps: &Deps,
    inst: &InstanceRow,
    client: &ArrClient,
    settings: &InstanceSettings,
    queue: &mut VecDeque<Planned>,
    now: i64,
    events: &tokio::sync::broadcast::Sender<Event>,
) -> Result<Option<Result<i64, Gate>>, SyncError> {
    if queue.is_empty() {
        return Ok(None);
    }
    // At most one outstanding predatarr command per instance.
    // (A hunt with Bazarr is not a command to the *arr and does not hold the next one back.)
    if hdb::open_hunts(&deps.db, inst.id).await?.iter().any(|h| h.command != hdb::BAZARR_COMMAND) {
        return Ok(Some(Err(Gate::Outstanding)));
    }
    // The plan may be several ticks old: a person may have ignored items or taken a request back since.
    loop {
        let Some(p) = queue.front_mut() else { return Ok(None) };
        if recheck(&deps.db, p, now).await? {
            break;
        }
        queue.pop_front();
    }
    let Some(next) = queue.front() else { return Ok(None) };
    // The window may have closed since the cycle planned; manual requests still go.
    if next.trigger == "auto" && !settings.hunting_allowed(now) {
        queue.retain(|p| p.trigger == "manual");
        return Ok(Some(Err(Gate::Window)));
    }
    let mut planned = next.clone();
    if planned.spec.is_search() && planned.trigger == "auto" {
        // A search would reach no indexer, and the *arr would take it for "nothing found".
        if crate::db::indexers::all_linked_unavailable(&deps.db, inst.id, now).await? {
            queue.retain(|p| !p.spec.is_search() || p.trigger == "manual");
            return Ok(Some(Err(Gate::Indexers)));
        }
        // The *arr itself says no indexer can search: the search would be "nothing found", and the
        // item would be charged an attempt for it.
        if let Some(reason) = health_holds(deps, inst.id, settings).await? {
            queue.retain(|p| !p.spec.is_search() || p.trigger == "manual");
            return Ok(Some(Err(match reason {
                crate::arrcfg::health::GateReason::Indexers | crate::arrcfg::health::GateReason::Import => {
                    Gate::ArrHealth
                }
                crate::arrcfg::health::GateReason::DownloadClient
                | crate::arrcfg::health::GateReason::ClientPaused
                | crate::arrcfg::health::GateReason::ClientDiskFull => Gate::DownloadClient,
            })));
        }
        // The linked download client is paused or out of space (queue-automation §5.10).
        if let Some(reason) = crate::arrcfg::health::client_holds(inst.id, settings, now) {
            queue.retain(|p| !p.spec.is_search() || p.trigger == "manual");
            tracing::debug!(instance = inst.id, reason = reason.as_str(), "the download client holds searches back");
            return Ok(Some(Err(Gate::DownloadClient)));
        }
    }
    if planned.spec.is_search() {
        if settings.max_queue > 0 {
            let status: QueueStatus = client.get("/api/v3/queue/status", &[]).await?;
            hdb::record_queue(&deps.db, inst.id, status.total_count, now).await?;
            // Downloads a person left alone (queue-automation spec §5.7) do not hold the hunt back.
            let counted = (status.total_count - crate::db::queue::left_entries(&deps.db, inst.id).await?).max(0);
            if counted >= i64::from(settings.max_queue) {
                // Skip the rest of this cycle's searches; manual requests stay queued.
                queue.retain(|p| !p.spec.is_search());
                return Ok(Some(Err(Gate::Queue(counted))));
            }
        }
        if let Some(bytes) = Box::pin(queue_bytes_held(deps, inst, client, settings)).await? {
            queue.retain(|p| !p.spec.is_search());
            return Ok(Some(Err(Gate::QueueBytes(bytes))));
        }
        let hour = hdb::units_since(&deps.db, inst.id, now - 3600).await?;
        let day = hdb::units_since(&deps.db, inst.id, now - 86_400).await?;
        let left = (i64::from(settings.hourly_search_cap) - hour).min(i64::from(settings.daily_search_cap) - day);
        if left <= 0 || planned.spec.units() > left && !trim(&mut planned, left) {
            queue.retain(|p| !p.spec.is_search());
            return Ok(Some(Err(Gate::Caps)));
        }
    }
    queue.pop_front();

    let (series, season) = planned.spec.series_season();
    let new = hdb::NewHunt {
        instance_id: inst.id,
        command: planned.spec.name(),
        trigger: planned.trigger,
        item_ids: &planned.items,
        series_arr_id: series,
        season,
        search_units: planned.spec.units(),
        upgrade_items: planned.upgrades.len() as i64,
        long_shots: planned.long_shots.len() as i64,
    };
    let hunt = hdb::begin_hunt(&deps.db, &new, now).await?;
    if planned.spec.is_search() {
        // The indexer cache must not answer the *arr's search with yesterday's results.
        let (movies, series) = match &planned.spec {
            Spec::MoviesSearch(ids) => (ids.clone(), Vec::new()),
            Spec::SeasonSearch { series, .. } => (Vec::new(), vec![*series]),
            _ => (Vec::new(), series_of_items(&deps.db, &planned.items).await),
        };
        crate::indexers::purge::purge_for_search(&deps.db, client, inst.id, &movies, &series).await;
    }
    // Step 2: POST /command, never retried.
    match client.post::<Command, _>("/api/v3/command", &planned.spec.body()).await {
        Ok(cmd) => {
            hdb::mark_dispatched(&deps.db, hunt, cmd.id, crate::now()).await?;
            tracing::info!(
                instance = inst.id,
                hunt,
                command = planned.spec.name(),
                units = planned.spec.units(),
                items = planned.items.len(),
                "dispatched"
            );
        }
        Err(e) => {
            hdb::mark_dispatch_failed(&deps.db, hunt, crate::now(), e.code()).await?;
            tracing::warn!(instance = inst.id, hunt, error = %e, "dispatch refused");
            let _ = events.send(Event::HuntUpdated { instance_id: inst.id, hunt_id: hunt });
            if matches!(e, ArrError::Auth(_)) {
                return Err(e.into());
            }
            return Ok(Some(Ok(hunt)));
        }
    }
    let _ = events.send(Event::HuntUpdated { instance_id: inst.id, hunt_id: hunt });
    Ok(Some(Ok(hunt)))
}

/// Drop the items of a planned search that are ignored now or, for a manual
/// request, no longer waiting. False when none is left.
async fn recheck(db: &sqlx::SqlitePool, p: &mut Planned, now: i64) -> Result<bool, sqlx::Error> {
    if !p.spec.is_search() {
        return Ok(true);
    }
    let wanted: HashMap<i64, i64> =
        hdb::still_wanted(db, &p.items, p.trigger == "manual", now).await?.into_iter().collect();
    Ok(keep_only(p, &wanted))
}

/// Narrow a planned search to `wanted` (item id → *arr id). A season pack that
/// lost an episode becomes a search for the episodes left. False when none is left.
fn keep_only(p: &mut Planned, wanted: &HashMap<i64, i64>) -> bool {
    if p.items.iter().all(|i| wanted.contains_key(i)) {
        return true;
    }
    // Episodes riding along on another's search (they come after the searched ones) go when the
    // plan changes: the next cycle plans them again.
    if let Spec::EpisodeSearch(ids) = &p.spec {
        p.items.truncate(ids.len());
    }
    p.items.retain(|i| wanted.contains_key(i));
    p.upgrades.retain(|i| wanted.contains_key(i));
    p.long_shots.retain(|i| wanted.contains_key(i));
    let ids = p.items.iter().map(|i| wanted[i]).collect();
    p.spec = match p.spec {
        Spec::MoviesSearch(_) => Spec::MoviesSearch(ids),
        Spec::AlbumSearch(_) => Spec::AlbumSearch(ids),
        Spec::BookSearch(_) => Spec::BookSearch(ids),
        _ => Spec::EpisodeSearch(ids),
    };
    !p.items.is_empty()
}

/// The *arr series ids of episode items.
async fn series_of_items(db: &sqlx::SqlitePool, item_ids: &[i64]) -> Vec<i64> {
    let mut series = Vec::new();
    for id in item_ids.iter().take(50) {
        if let Ok(Some(s)) = sqlx::query_scalar::<_, Option<i64>>("SELECT series_arr_id FROM item WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await
            .map(Option::flatten)
        {
            series.push(s);
        }
    }
    series.sort_unstable();
    series.dedup();
    series
}

/// Shrink a multi-item search to `left` units. False if it can't be split.
fn trim(p: &mut Planned, left: i64) -> bool {
    let left = left as usize;
    match &mut p.spec {
        Spec::MoviesSearch(ids) | Spec::EpisodeSearch(ids) | Spec::AlbumSearch(ids) | Spec::BookSearch(ids)
            if left > 0 =>
        {
            ids.truncate(left);
            p.items.truncate(left);
            let kept = &p.items;
            p.upgrades.retain(|u| kept.contains(u));
            p.long_shots.retain(|u| kept.contains(u));
            true
        }
        _ => false,
    }
}

/// An import left the item violating: a failed attempt, and after `loop_imports` of those an
/// upgrade loop the hunt leaves alone for `loop_retry_after`.
async fn not_fixed(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    item: i64,
    now: i64,
    report: &mut TrackReport,
) -> Result<(), sqlx::Error> {
    let cooldown = i64::from(settings.item_cooldown);
    hdb::end_attempt(&deps.db, item, true, false, now + cooldown, i64::from(settings.max_attempts), now).await?;
    report.failed += 1;
    let loop_imports = i64::from(settings.loop_imports);
    if loop_imports > 0 {
        let n = outcomes::loop_imports(&deps.db, item).await?;
        if n >= loop_imports {
            hdb::set_looping(&deps.db, item, now).await?;
            if settings.loop_block_group {
                block_group(deps, item, n, i64::from(settings.loop_block_days), now).await?;
            }
            tracing::info!(
                instance = inst.id,
                item,
                imports = n,
                "imported again without a fix: an upgrade loop, no longer hunted"
            );
            report.looped += 1;
        }
    }
    Ok(())
}

/// Leave the release group behind an upgrade loop out for the title (indexer-proxy spec §5.10).
async fn block_group(deps: &Deps, item: i64, imports: i64, days: i64, now: i64) -> Result<(), sqlx::Error> {
    let grabs = outcomes::loop_grabs(&deps.db, item, super::loops::SHOWN).await?;
    let Some((group, _)) = super::loops::blocked_group(&grabs) else { return Ok(()) };
    let Some((instance, kind, arr_id)) = crate::db::group_block::title_of_item(&deps.db, item).await? else {
        return Ok(());
    };
    crate::db::group_block::put(
        &deps.db,
        (instance, &kind, arr_id, &group),
        item,
        imports,
        now,
        now.saturating_add(days.saturating_mul(86_400)),
    )
    .await?;
    tracing::info!(instance, item, "a release group is left out for the title after an upgrade loop");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(
        id: i64,
        series: Option<i64>,
        season: Option<i64>,
        kinds: i64,
        searched: Option<i64>,
        added: Option<i64>,
    ) -> Candidate {
        Candidate {
            item_id: id,
            kind: if series.is_some() { "episode".into() } else { "movie".into() },
            arr_id: id * 10,
            series_arr_id: series,
            season,
            kinds,
            added_at: added,
            last_searched_at: searched,
            hunt_state: "idle".into(),
            quality_profile_id: None,
            file_id: None,
            file_resolution: None,
            file_score: None,
            target_id: None,
            queued_scope: None,
            original_lang: None,
        }
    }

    #[test]
    fn spec_bodies_units_and_matching() {
        let s = Spec::MoviesSearch(vec![3, 1]);
        assert_eq!(s.body(), json!({ "name": "MoviesSearch", "movieIds": [3, 1] }));
        assert_eq!(s.units(), 2);
        let cmd =
            |name: &str, body: Value| Command { id: 1, name: name.into(), status: "queued".into(), queued: None, body };
        assert!(s.matches(&cmd("MoviesSearch", json!({ "movieIds": [1, 3] }))));
        assert!(!s.matches(&cmd("MoviesSearch", json!({ "movieIds": [1] }))));
        assert!(!s.matches(&cmd("EpisodeSearch", json!({ "episodeIds": [1, 3] }))));
        let season = Spec::SeasonSearch { series: 5, season: 2 };
        assert_eq!(season.units(), 1);
        assert!(season.matches(&cmd("SeasonSearch", json!({ "seriesId": 5, "seasonNumber": 2 }))));
        assert_eq!(Spec::RescanMovie(9).units(), 0);
        assert!(!Spec::RescanMovie(9).is_search());
    }

    #[test]
    fn ordering() {
        let mut c = vec![
            cand(1, None, None, 4, Some(50), Some(1)),
            cand(2, None, None, 4, None, Some(3)),
            cand(3, None, None, 4, Some(10), Some(2)),
        ];
        order(&mut c, Order::LeastRecentlySearched);
        assert_eq!(c.iter().map(|c| c.item_id).collect::<Vec<_>>(), [2, 3, 1]);
        order(&mut c, Order::Newest);
        assert_eq!(c.iter().map(|c| c.item_id).collect::<Vec<_>>(), [2, 3, 1]);
        order(&mut c, Order::Oldest);
        assert_eq!(c.iter().map(|c| c.item_id).collect::<Vec<_>>(), [1, 3, 2]);
        order(&mut c, Order::Random);
        assert_eq!(c.len(), 3);
    }

    #[test]
    fn season_packs_need_the_threshold() {
        let sizes = HashMap::from([((7, 1), 4), ((7, 2), 10)]);
        let cands = vec![
            cand(1, Some(7), Some(1), 4, None, None),
            cand(2, Some(7), Some(1), 4, None, None),
            cand(3, Some(7), Some(2), 4, None, None),
            cand(4, Some(7), Some(2), 4, None, None),
        ];
        // Season 1: 2 of 4 = 0.5 ≥ 0.5 → pack. Season 2: 2 of 10 → singles.
        let picks = season_packs(cands.clone(), &sizes, 0.5, 2);
        let planned = commands(ArrKind::Sonarr, picks, "auto", &HashSet::from([1]));
        assert_eq!(planned[1].long_shots, [1], "a season search is one unit");
        assert_eq!(planned.len(), 2);
        assert_eq!(planned[0].spec, Spec::EpisodeSearch(vec![30, 40]));
        assert_eq!(planned[1].spec, Spec::SeasonSearch { series: 7, season: 1 });
        assert_eq!(planned[1].items, [1, 2]);
        // Two in one search are more than a limit of one can ever take: single episodes.
        let planned = commands(ArrKind::Sonarr, season_packs(cands, &sizes, 0.5, 1), "auto", &HashSet::new());
        assert_eq!(planned.iter().map(|p| &p.spec).collect::<Vec<_>>(), [&Spec::EpisodeSearch(vec![10, 20, 30, 40])]);
    }

    #[test]
    fn kind_toggles() {
        let mut s = InstanceSettings::default();
        assert!((hunted_kinds(&s) & (kinds::AUDIO) != 0));
        assert!(!(hunted_kinds(&s) & (kinds::SUBTITLE) != 0), "subtitles are report-only by default");
        s.subtitle_fix = SubtitleFix::Search;
        assert!((hunted_kinds(&s) & (kinds::SUBTITLE) != 0));
        s.hunt_audio = false;
        assert!(!(hunted_kinds(&s) & (kinds::AUDIO) != 0));
        assert!((hunted_kinds(&s) & (kinds::AUDIO | kinds::QUALITY) != 0));
    }

    #[test]
    fn upgrades_rank_by_gain() {
        let profile: QualityProfile = serde_json::from_value(json!({
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 7, "cutoffFormatScore": 100,
            "items": [{"quality": {"id": 7, "name": "Bluray-1080p", "resolution": 1080}, "items": [], "allowed": true}]
        }))
        .unwrap();
        let profiles = HashMap::from([(1, profile)]);
        let with_file = |id: i64, res: i64, cf: i64, k: u8| Candidate {
            quality_profile_id: Some(1),
            file_id: Some(id),
            file_resolution: Some(res),
            file_score: Some(cf),
            ..cand(id, None, None, i64::from(k), None, None)
        };
        let mut c = [
            with_file(1, 1080, 0, kinds::AUDIO),  // no resolution gain, CF gap 100
            with_file(2, 480, 90, kinds::AUDIO),  // 480p -> 1080p: 3 steps
            with_file(3, 720, 100, kinds::AUDIO), // 720p -> 1080p: 1 step
            with_file(4, 1080, 0, kinds::AUDIO | kinds::QUALITY), // same as 1, but two problems
            with_file(5, 0, 0, kinds::AUDIO),     // unknown resolution claims nothing
        ];
        c.sort_by_cached_key(|c| std::cmp::Reverse(gain(c, &profiles)));
        assert_eq!(c.iter().map(|c| c.item_id).collect::<Vec<_>>(), [2, 3, 4, 1, 5]);
        assert_eq!(gain(&c[0], &profiles), Gain { resolution_steps: 3, format_score: 10, problems: 1 });
        // No profile or file: no gain claimed.
        assert_eq!(
            gain(&cand(9, None, None, 4, None, None), &profiles),
            Gain { resolution_steps: 0, format_score: 0, problems: 1 }
        );
    }

    #[test]
    fn series_progress_in_tenths() {
        let progress = HashMap::from([(1, (8, 10)), (2, (0, 4)), (3, (9, 10)), (4, (0, 0)), (5, (12, 10))]);
        let ep = |series: i64| cand(series, Some(series), Some(1), i64::from(kinds::AUDIO), None, None);
        assert_eq!(series_done(&ep(1), &progress), 8);
        assert_eq!(series_done(&ep(2), &progress), 0);
        assert_eq!(series_done(&ep(3), &progress), 9);
        // Nothing judged, an unknown series, a movie: no claim; counts never exceed the whole.
        assert_eq!(series_done(&ep(4), &progress), 0);
        assert_eq!(series_done(&ep(9), &progress), 0);
        assert_eq!(series_done(&cand(7, None, None, 4, None, None), &progress), 0);
        assert_eq!(series_done(&ep(5), &progress), 10);
        // 2 of 3 is 6.67 tenths: rounded down, so a series reaches a tenth only once it is there.
        assert_eq!(series_done(&ep(6), &HashMap::from([(6, (2, 3))])), 6);
    }

    #[test]
    fn long_shots_keep_a_place_and_stay_within_their_room() {
        let picks = |ids: std::ops::Range<i64>| -> Vec<Pick> {
            ids.map(|i| Pick::One(cand(i, None, None, 4, None, None))).collect()
        };
        let long: HashSet<i64> = (6..12).collect();
        let order = |batch, share, room| -> Vec<i64> {
            share_out(picks(0..12), &long, batch, share, room).iter().filter_map(Pick::lead).collect()
        };
        assert_eq!(order(5, 20, 2), [0, 1, 2, 3, 6, 7, 4, 5], "one of five, though likelier ones wait");
        assert_eq!(order(5, 20, 0), [0, 1, 2, 3, 4, 5], "their day's share is spent");
        assert_eq!(order(5, 0, 0), [0, 1, 2, 3, 4, 5]);
        assert_eq!(order(10, 20, 3), [0, 1, 2, 3, 4, 5, 6, 7, 8], "a free batch does not raise the share");
    }

    #[test]
    fn trimming_to_the_cap() {
        let mut p = Planned {
            spec: Spec::MoviesSearch(vec![1, 2, 3]),
            items: vec![10, 20, 30],
            trigger: "auto",
            upgrades: vec![10, 30],
            long_shots: vec![],
        };
        assert!(trim(&mut p, 2));
        assert_eq!((p.spec.units(), p.items.len()), (2, 2));
        assert_eq!(p.upgrades, [10], "trimmed upgrades no longer count");
        let mut s = Planned {
            spec: Spec::SeasonSearch { series: 1, season: 1 },
            items: vec![1],
            trigger: "auto",
            upgrades: vec![],
            long_shots: vec![],
        };
        assert!(!trim(&mut s, 0));
    }

    #[test]
    fn a_planned_search_keeps_only_the_items_still_wanted() {
        let mut p = Planned {
            spec: Spec::MoviesSearch(vec![1, 2, 3]),
            items: vec![10, 20, 30],
            trigger: "auto",
            upgrades: vec![10, 20],
            long_shots: vec![],
        };
        assert!(keep_only(&mut p, &HashMap::from([(10, 1), (20, 2), (30, 3)])));
        assert_eq!(p.spec, Spec::MoviesSearch(vec![1, 2, 3]), "nothing dropped, nothing changed");
        assert!(keep_only(&mut p, &HashMap::from([(10, 1), (30, 3)])));
        assert_eq!(
            (p.spec.clone(), p.items.clone(), p.upgrades.clone()),
            (Spec::MoviesSearch(vec![1, 3]), vec![10, 30], vec![10])
        );
        assert!(!keep_only(&mut p, &HashMap::new()), "nothing left to search");

        // A season pack that lost an episode becomes an EpisodeSearch for the episodes left.
        let mut s = Planned {
            spec: Spec::SeasonSearch { series: 7, season: 1 },
            items: vec![1, 2, 3],
            trigger: "manual",
            upgrades: vec![],
            long_shots: vec![],
        };
        assert!(keep_only(&mut s, &HashMap::from([(1, 11), (3, 33)])));
        assert_eq!((s.spec, s.items), (Spec::EpisodeSearch(vec![11, 33]), vec![1, 3]));
    }
}
