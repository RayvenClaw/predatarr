//! Subtitle hunts through Bazarr: pick items, ask Bazarr for the missing
//! subtitle, follow it until Bazarr has it or gives up, then let the *arr see
//! the new file and re-evaluate (docs/specs/bazarr.md).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::client::{BazarrClient, BazarrError, MAX_IDS, Want};
use super::plan::{self, BzState, Decision};
use crate::arr::models::Command;
use crate::arr::{ArrClient, ArrKind, validate_base_url};
use crate::db::bazarr as bdb;
use crate::db::hunts::{self as hdb, BAZARR_COMMAND, BazarrItem, hunt_state};
use crate::db::library::InstanceRow;
use crate::db::outcomes;
use crate::hunt::policy::TargetPolicies;
use crate::hunt::sync::{self, SyncError};
use crate::hunt::{Deps, Event, Resolved, Resolver, SeriesType, cycle, evaluate};
use crate::lang::Lang;
use crate::rules::{WantedSub, kinds};
use crate::secrets::SecretString;
use crate::settings::InstanceSettings;

/// Seconds after sending before Bazarr is asked how it went.
const SETTLE_MIN: i64 = 20;
/// Seconds the *arr gets to rescan one movie.
const RESCAN_WAIT: Duration = Duration::from_secs(60);
const RESCAN_POLL: Duration = Duration::from_secs(1);

/// Why the last attempt on an item ended without a fix (stored in `item_hunt.note`).
pub mod note {
    pub const UNREACHABLE: &str = "bazarr_unreachable";
    pub const UNKNOWN_ITEM: &str = "bazarr_unknown_item";
    pub const PROFILE_MISMATCH: &str = "bazarr_profile_mismatch";
    pub const NO_SUBTITLE: &str = "bazarr_no_subtitle";
    pub const NOT_VISIBLE: &str = "bazarr_not_visible";
}

/// A Bazarr client for the instance's stored connection, if it has one.
pub async fn connect(deps: &Deps, instance_id: i64) -> Result<Option<BazarrClient>, SyncError> {
    let Some(row) = bdb::get(&deps.db, instance_id).await? else { return Ok(None) };
    let base = validate_base_url(&row.base_url, row.allow_http).map_err(|_| SyncError::BadUrl)?;
    let plain = deps.key.decrypt(&row.api_key_enc, &bdb::api_key_aad(instance_id)).map_err(|_| SyncError::Decrypt)?;
    let key = String::from_utf8(plain.to_vec()).map_err(|_| SyncError::Decrypt)?;
    Ok(Some(BazarrClient::new(&deps.http, base, SecretString::from(key))))
}

/// What Bazarr says about a batch of items.
struct Fetched {
    states: HashMap<i64, BzState>,
    profiles: HashMap<i64, HashSet<Lang>>,
}

/// Ask Bazarr about `items`, keyed by predatarr item id. Items it does not list are absent.
async fn fetch(client: &BazarrClient, kind: ArrKind, items: &[BazarrItem]) -> Result<Fetched, BazarrError> {
    let mut states = HashMap::new();
    for chunk in items.chunks(MAX_IDS) {
        let by_arr: HashMap<i64, i64> = chunk.iter().map(|i| (i.arr_id, i.id)).collect();
        let ids: Vec<i64> = chunk.iter().map(|i| i.arr_id).collect();
        match kind {
            ArrKind::Radarr => {
                for m in client.movies(&ids).await? {
                    if let Some(&id) = by_arr.get(&m.radarr_id) {
                        states.insert(id, BzState { missing: m.missing_subtitles, profile_id: m.profile_id });
                    }
                }
            }
            ArrKind::Sonarr => {
                for e in client.episodes(&ids).await? {
                    if let Some(&id) = by_arr.get(&e.episode_id) {
                        states.insert(id, BzState { missing: e.missing_subtitles, profile_id: e.profile_id });
                    }
                }
            }
        }
    }
    let profiles = client
        .profiles()
        .await?
        .into_iter()
        .map(|p| (p.profile_id, p.items.iter().filter_map(|i| Lang::parse(&i.language)).collect()))
        .collect();
    Ok(Fetched { states, profiles })
}

fn kind_of(inst: &InstanceRow) -> ArrKind {
    ArrKind::parse(&inst.kind).unwrap_or(ArrKind::Radarr)
}

/// A finding that only lacks subtitles (it may also lack quality, which the *arr handles).
pub fn subtitle_only(kinds_mask: i64) -> bool {
    kinds_mask as u8 & kinds::SUBTITLE != 0 && kinds_mask as u8 & (kinds::AUDIO | kinds::MISSING) == 0
}

fn asked_json(wants: &[Want]) -> Value {
    Value::Array(wants.iter().map(|w| json!({ "code2": w.code2, "forced": w.forced, "hi": w.hi })).collect())
}

fn asked_from(outcome: &str) -> HashMap<i64, Vec<Want>> {
    let v: Value = serde_json::from_str(outcome).unwrap_or(Value::Null);
    let Some(map) = v.pointer("/bazarr/asked").and_then(Value::as_object) else { return HashMap::new() };
    map.iter()
        .filter_map(|(id, list)| {
            let wants = list
                .as_array()?
                .iter()
                .filter_map(|w| {
                    Some(Want {
                        code2: w.get("code2")?.as_str()?.to_owned(),
                        forced: w.get("forced")?.as_bool()?,
                        hi: w.get("hi")?.as_bool()?,
                    })
                })
                .collect();
            Some((id.parse().ok()?, wants))
        })
        .collect()
}

/// Remember how the last request to Bazarr went.
async fn record(deps: &Deps, inst: &InstanceRow, result: Result<(), &BazarrError>) {
    let code = result.err().map(BazarrError::code);
    if let Err(e) = bdb::record(&deps.db, inst.id, code, None, crate::now()).await {
        tracing::warn!(instance = inst.id, error = %e, "recording the Bazarr result failed");
    }
}

/// Send this cycle's subtitle hunts to Bazarr. Called every tick: manual
/// requests go out at once, automatic ones only when a cycle is due and the
/// schedule window is open.
pub async fn dispatch(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    cycle_due: bool,
    now: i64,
    events: &broadcast::Sender<Event>,
) -> Result<(), SyncError> {
    if !settings.hunting_enabled {
        return Ok(());
    }
    // The instance, or any of its targets, may send subtitle findings to Bazarr (SPEC §5.7).
    let policies = TargetPolicies::load(&deps.db, inst.id).await?;
    if !policies.uses_bazarr(settings) {
        return Ok(());
    }
    let queued: Vec<_> = hdb::queued(&deps.db, inst.id, now)
        .await?
        .into_iter()
        .filter(|c| subtitle_only(c.kinds) && policies.via_bazarr(c.target_id, settings))
        .collect();
    let auto_ok = cycle_due && settings.hunting_allowed(now) && settings.bazarr_batch > 0;
    if queued.is_empty() && !auto_ok {
        return Ok(());
    }
    let Some(client) = connect(deps, inst.id).await? else { return Ok(()) };

    let used = hdb::bazarr_items_since(&deps.db, inst.id, now - 86_400).await?;
    let mut room = (i64::from(settings.bazarr_daily_cap) - used).max(0) as usize;
    if room == 0 {
        tracing::debug!(instance = inst.id, "the daily Bazarr limit is spent");
        return Ok(());
    }
    let manual: Vec<i64> = queued.iter().map(|c| c.item_id).take(room).collect();
    room -= manual.len();
    let mut auto: Vec<i64> = Vec::new();
    if auto_ok && room > 0 {
        let mut cands: Vec<_> = hdb::candidates_with(&deps.db, inst.id, now, true)
            .await?
            .into_iter()
            .filter(|c| {
                c.kinds as u8 & kinds::SUBTITLE != 0
                    && policies.via_bazarr(c.target_id, settings)
                    && !manual.contains(&c.item_id)
            })
            .collect();
        cycle::order(&mut cands, settings.order);
        auto = cands.into_iter().map(|c| c.item_id).take((settings.bazarr_batch as usize).min(room)).collect();
    }
    if manual.is_empty() && auto.is_empty() {
        return Ok(());
    }

    let all: Vec<i64> = manual.iter().chain(&auto).copied().collect();
    let items = hdb::bazarr_items(&deps.db, &all).await?;
    for item in &items {
        hdb::ensure_row(&deps.db, item.id, now).await?;
    }
    let kind = kind_of(inst);
    let fetched = match fetch(&client, kind, &items).await {
        Ok(f) => {
            record(deps, inst, Ok(())).await;
            f
        }
        Err(e) => {
            tracing::warn!(instance = inst.id, error = %e, code = e.code(), "asking Bazarr failed");
            record(deps, inst, Err(&e)).await;
            // A person's request is not retried every few seconds: it goes back, with the reason.
            hdb::drop_queued(&deps.db, &manual, now).await?;
            for id in &manual {
                hdb::set_note(&deps.db, *id, Some(note::UNREACHABLE), now).await?;
            }
            return Ok(());
        }
    };

    let resolver = Resolver::load(&deps.db, inst.id).await?;
    let cooldown = now + i64::from(settings.item_cooldown);
    let max_attempts = i64::from(settings.max_attempts);
    let mut searches: [Vec<(BazarrItem, Vec<Want>)>; 2] = [vec![], vec![]];
    let mut present: Vec<BazarrItem> = Vec::new();
    for item in items {
        let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
        let wants: Vec<WantedSub> = match resolver.resolve(&tags, SeriesType::of(item.series_type.as_deref())) {
            Resolved::Target(_, target) => target.subtitle_wants(item.original_lang.as_deref().and_then(Lang::parse)),
            _ => vec![],
        };
        let state = fetched.states.get(&item.id);
        let profile = state.and_then(|s| s.profile_id).and_then(|p| fetched.profiles.get(&p));
        match plan::decide(&wants, state, profile) {
            Decision::Search(asks) => searches[usize::from(!manual.contains(&item.id))].push((item, asks)),
            Decision::Present => present.push(item),
            Decision::ProfileMismatch => {
                hdb::end_attempt(&deps.db, item.id, true, false, cooldown, max_attempts, now).await?;
                hdb::set_note(&deps.db, item.id, Some(note::PROFILE_MISMATCH), now).await?;
            }
            Decision::NotInBazarr => {
                hdb::end_attempt(&deps.db, item.id, false, false, cooldown, max_attempts, now).await?;
                hdb::set_note(&deps.db, item.id, Some(note::UNKNOWN_ITEM), now).await?;
            }
        }
    }
    for (group, trigger) in searches.into_iter().zip(["manual", "auto"]) {
        if !group.is_empty() {
            send(deps, inst, &client, group, trigger, now, events).await?;
        }
    }
    if !present.is_empty() {
        // Bazarr lacks none of the wanted subtitles. Where only unclear subtitle data stood
        // between the item and its target, that settles it for the current file (SPEC §4.4).
        let ids: Vec<i64> = present.iter().map(|i| i.id).collect();
        let confirmed = crate::db::waivers::bazarr_confirms(&deps.db, &ids, now).await?;
        if !confirmed.is_empty() {
            tracing::info!(
                instance = inst.id,
                items = confirmed.len(),
                "Bazarr confirmed subtitles the *arr data left unclear"
            );
        }
        let done: HashMap<i64, bool> = present.iter().map(|i| (i.id, true)).collect();
        conclude(deps, inst, settings, &present, &done, now).await?;
        let _ = events.send(Event::ItemsUpdated { instance_id: inst.id });
    }
    Ok(())
}

/// Ask Bazarr for each item's subtitles and record the hunt.
async fn send(
    deps: &Deps,
    inst: &InstanceRow,
    client: &BazarrClient,
    group: Vec<(BazarrItem, Vec<Want>)>,
    trigger: &'static str,
    now: i64,
    events: &broadcast::Sender<Event>,
) -> Result<(), SyncError> {
    let item_ids: Vec<i64> = group.iter().map(|(i, _)| i.id).collect();
    let hunt = hdb::begin_hunt(
        &deps.db,
        &hdb::NewHunt {
            instance_id: inst.id,
            command: BAZARR_COMMAND,
            trigger,
            item_ids: &item_ids,
            series_arr_id: None,
            season: None,
            search_units: 0,
            upgrade_items: 0,
            long_shots: 0,
        },
        now,
    )
    .await?;
    let mut sent: Vec<i64> = Vec::new();
    let mut asked = serde_json::Map::new();
    let mut failure: Option<BazarrError> = None;
    'items: for (item, wants) in &group {
        for w in wants {
            let r = if item.kind == "movie" {
                client.download_movie(item.arr_id, w).await
            } else {
                client.download_episode(item.series_arr_id.unwrap_or(0), item.arr_id, w).await
            };
            if let Err(e) = r {
                failure = Some(e);
                break 'items;
            }
        }
        sent.push(item.id);
        asked.insert(item.id.to_string(), asked_json(wants));
    }
    let now = crate::now();
    match &failure {
        Some(e) => {
            tracing::warn!(instance = inst.id, hunt, error = %e, code = e.code(), "Bazarr refused a subtitle request");
            record(deps, inst, Err(e)).await;
        }
        None => record(deps, inst, Ok(())).await,
    }
    if sent.is_empty() {
        let code = failure.as_ref().map_or("bazarr_error", BazarrError::code);
        hdb::mark_dispatch_failed(&deps.db, hunt, now, code).await?;
    } else {
        if sent.len() < item_ids.len() {
            hdb::trim_hunt(&deps.db, hunt, &sent, now).await?;
        }
        hdb::set_outcome(&deps.db, hunt, &json!({ "bazarr": { "asked": asked } })).await?;
        hdb::mark_dispatched_local(&deps.db, hunt, now).await?;
        tracing::info!(instance = inst.id, hunt, items = sent.len(), "asked Bazarr for subtitles");
    }
    let _ = events.send(Event::HuntUpdated { instance_id: inst.id, hunt_id: hunt });
    Ok(())
}

/// Follow a hunt that is with Bazarr. Returns true once it is concluded.
pub async fn settle(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    h: &hdb::HuntRow,
    now: i64,
) -> Result<bool, SyncError> {
    let age = now - h.dispatched_at.unwrap_or(h.created_at);
    if age < SETTLE_MIN {
        return Ok(false);
    }
    let ids = h.item_ids();
    let items = hdb::bazarr_items(&deps.db, &ids).await?;
    let asked = asked_from(&h.outcome_json);
    let mut done: HashMap<i64, bool> = HashMap::new();
    let mut idle = None;
    if let Some(client) = connect(deps, inst.id).await? {
        match fetch(&client, kind_of(inst), &items).await {
            Ok(f) => {
                record(deps, inst, Ok(())).await;
                for it in &items {
                    let wants = asked.get(&it.id).map(Vec::as_slice).unwrap_or_default();
                    done.insert(it.id, plan::fulfilled(wants, f.states.get(&it.id)));
                }
                idle = client.idle().await.ok().flatten();
            }
            Err(e) => {
                tracing::warn!(instance = inst.id, hunt = h.id, error = %e, "following Bazarr failed");
                record(deps, inst, Err(&e)).await;
            }
        }
    }
    let all_done = !items.is_empty() && items.iter().all(|i| done.get(&i.id) == Some(&true));
    let timed_out = age >= i64::from(settings.bazarr_wait);
    // Bazarr has nothing pending or running: whatever it was going to fetch, it has.
    let queue_empty = idle == Some(true);
    if !(all_done || timed_out || queue_empty) {
        return Ok(false);
    }
    let (fixed, still) = conclude(deps, inst, settings, &items, &done, now).await?;
    let outcome = json!({
        "items": ids.len(),
        "still_violating": still,
        "bazarr": { "asked": asked.iter().map(|(k, v)| (k.to_string(), asked_json(v))).collect::<serde_json::Map<_, _>>(),
                    "downloaded": done.values().filter(|d| **d).count(), "fixed": fixed,
                    "gave_up": !all_done },
    });
    hdb::set_outcome(&deps.db, h.id, &outcome).await?;
    hdb::finish_hunt(&deps.db, h.id, hunt_state::COMPLETED, now).await?;
    Ok(true)
}

/// Make the *arr look at the folder, re-read the items, re-evaluate them, and
/// resolve or count a failed attempt for each. An item absent from `downloaded` is one Bazarr did not
/// answer for: that says nothing about its subtitles, so no attempt is counted. Returns (fixed, still
/// violating).
async fn conclude(
    deps: &Deps,
    inst: &InstanceRow,
    settings: &InstanceSettings,
    items: &[BazarrItem],
    downloaded: &HashMap<i64, bool>,
    now: i64,
) -> Result<(usize, usize), SyncError> {
    let client = sync::client_for(deps, inst)?;
    let mut movies = HashSet::new();
    let mut series = HashSet::new();
    for it in items {
        match client.kind {
            ArrKind::Radarr => {
                movies.insert(it.arr_id);
                if downloaded.get(&it.id) == Some(&true) {
                    // Radarr lists only subtitles it imported; a rescan makes it find the new file.
                    if let Err(e) = rescan_movie(&client, it.arr_id).await {
                        tracing::warn!(instance = inst.id, movie = it.arr_id, error = %e, "rescan after Bazarr failed");
                    }
                }
            }
            ArrKind::Sonarr => series.extend(it.series_arr_id),
        }
    }
    cycle::refetch_fresh(deps, inst, &client, settings, &movies, &series, now).await?;
    evaluate::instance(deps, inst.id).await.map_err(|e| SyncError::Db(sqlx::Error::Protocol(e.to_string())))?;

    let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let cooldown = now + i64::from(settings.item_cooldown);
    let max_attempts = i64::from(settings.max_attempts);
    let (mut fixed, mut still) = (0, 0);
    let mut resolved: Vec<i64> = Vec::new();
    for (item, status) in hdb::statuses(&deps.db, &ids).await? {
        if status == "ok" {
            hdb::set_resolved(&deps.db, item, now).await?;
            resolved.push(item);
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::ItemsFixed).instance(inst.id));
            fixed += 1;
        } else {
            let (counts, why) = match downloaded.get(&item) {
                Some(true) => (true, note::NOT_VISIBLE),
                Some(false) => (true, note::NO_SUBTITLE),
                None => (false, note::UNREACHABLE),
            };
            hdb::end_attempt(&deps.db, item, counts, false, cooldown, max_attempts, now).await?;
            hdb::set_note(&deps.db, item, Some(why), now).await?;
            still += 1;
        }
    }
    outcomes::label_fix(&deps.db, &resolved, "subtitle", now).await?;
    Ok((fixed, still))
}

/// Post `RescanMovie` and wait for it, briefly.
async fn rescan_movie(client: &ArrClient, movie_id: i64) -> Result<(), SyncError> {
    let cmd: Command = client.post("/api/v3/command", &json!({ "name": "RescanMovie", "movieId": movie_id })).await?;
    let deadline = tokio::time::Instant::now() + RESCAN_WAIT;
    while tokio::time::Instant::now() < deadline {
        match client.get::<Command>(&format!("/api/v3/command/{}", cmd.id), &[]).await {
            Ok(c) if c.finished() => return Ok(()),
            Ok(_) => {}
            // The *arr forgets finished commands.
            Err(crate::arr::ArrError::Status(404)) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        tokio::time::sleep(RESCAN_POLL).await;
    }
    Ok(())
}
