//! More of the configuration export and restore (docs/specs/config-transfer.md): the settings that
//! live in their own tables rather than in an instance's or a target's JSON. Client keys for other
//! tools export their settings and names, never the key; a restore lists the ones that are missing
//! here so that the user creates them (and their keys) again.
//!
//! `tests/config_export.rs` fails when a settings column or table is added without a decision on
//! whether it belongs here.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::backup::ConfigBackup;
use super::transfer::NeededSecret;
use crate::arr::ArrKind;
use crate::db::auth::audit;
use crate::db::indexers::{self as idb, IndexerRow, LimitUnit};
use crate::db::library::{IGNORE_FOREVER, InstanceRow};
use crate::db::titles as tdb;
use crate::db::{clients as cdb, overrides, series_ignore};
use crate::http::{ApiError, AppState};
use crate::lang::Lang;

const MAX_CLIENTS: usize = cdb::MAX_CLIENTS as usize;
const MAX_DOWNLOAD_CLIENTS: usize = 5;
const MAX_IGNORES: usize = 20_000;
const MAX_ORIGINALS: usize = 50_000;

/// A key for another tool, without the key.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupClient {
    /// Restore matches an existing client by this name (case-insensitive).
    pub name: String,
    pub enabled: bool,
    /// Names of the indexers it may use; empty = every enabled one.
    pub indexers: Vec<String>,
    /// Category ids; empty = every category.
    pub categories: Vec<u32>,
    pub min_seeders: i64,
    pub requests_per_minute: i64,
    pub grabs_per_day: Option<i64>,
    /// Searches per UTC day; absent in backups made before it existed.
    #[serde(default)]
    pub queries_per_day: Option<i64>,
}

/// A download client without its address and key (docs/specs/nzb-library.md, "Sending a release on").
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupDownloadClient {
    /// Restore matches an existing client by this name and kind, and sets its category and switch.
    pub name: String,
    pub kind: String,
    pub category: Option<String>,
    pub enabled: bool,
}

/// The switches on the extra searches of language titles.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupYield {
    pub trim: bool,
    pub min_queries: i64,
    pub min_grabs: i64,
    pub window_days: i64,
    pub off_sources: Vec<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupCache {
    /// Minutes, or `null` for no maximum age.
    pub max_age_minutes: Option<i64>,
}

/// A series the user ignored as a whole.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupSeriesIgnore {
    pub series_arr_id: i64,
    /// Unix seconds; absent = for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// An original language the user set for a title.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupOriginal {
    /// `movie` or `series`.
    pub kind: String,
    pub arr_id: i64,
    pub lang: String,
}

/// A language the user set for a title's or season's untagged audio.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupAudio {
    /// `movie` or `series`.
    pub kind: String,
    pub arr_id: i64,
    /// Absent: the whole title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    pub lang: String,
}

/// What the restore of these settings did, or would do.
#[derive(Default)]
pub struct MoreReport {
    pub clients_restored: Vec<String>,
    /// Clients whose indexers are not all here: left as they are.
    pub clients_skipped: Vec<String>,
    pub download_clients_restored: Vec<String>,
    /// Not set up here: their address and key are not in the file.
    pub download_clients_skipped: Vec<String>,
    pub needed: Vec<NeededSecret>,
    pub series_ignores_restored: usize,
    pub series_ignores_skipped: usize,
    pub originals_restored: usize,
    pub originals_skipped: usize,
    pub audio_restored: usize,
    pub audio_skipped: usize,
    pub settings_restored: Vec<&'static str>,
}

struct InstanceExtra {
    name: String,
    kind: ArrKind,
    ignores: Vec<BackupSeriesIgnore>,
    originals: Vec<(String, i64, Lang)>,
    audio: Vec<(BackupAudio, Lang)>,
}

struct IndexerLimits {
    name: String,
    queries: Option<LimitUnit>,
    grabs: Option<LimitUnit>,
    use_reported: Option<bool>,
    /// The account end date as a day number, when the file holds one.
    account_ends_on: Option<i64>,
    identify_as_sonarr: Option<bool>,
    multi_languages: Option<Vec<crate::rules::LangRef>>,
}

/// The sections of a file taken out of it and checked, ready to apply.
pub struct More {
    clients: Vec<BackupClient>,
    download_clients: Vec<BackupDownloadClient>,
    title_yield: Option<BackupYield>,
    cache: Option<BackupCache>,
    instances: Vec<InstanceExtra>,
    limits: Vec<IndexerLimits>,
}

impl More {
    /// Takes these sections out of `backup` and checks them against the ranges of the screens that
    /// set them.
    pub fn take(backup: &mut ConfigBackup) -> Result<More, ApiError> {
        let bad = |m: &'static str| Err(ApiError::invalid(m));
        let clients = std::mem::take(&mut backup.clients);
        if clients.len() > MAX_CLIENTS {
            return bad("The backup holds too many client keys.");
        }
        let mut names = std::collections::HashSet::new();
        for c in &clients {
            let ok = !c.name.is_empty()
                && c.name.chars().count() <= 64
                && !c.name.chars().any(char::is_control)
                && names.insert(c.name.to_lowercase())
                && c.indexers.len() <= 200
                && c.categories.len() <= 64
                && c.categories.iter().all(|c| (1..=999_999).contains(c))
                && (0..=1000).contains(&c.min_seeders)
                && (1..=600).contains(&c.requests_per_minute)
                && c.grabs_per_day.is_none_or(|g| (1..=1_000_000).contains(&g))
                && c.queries_per_day.is_none_or(|q| (1..=1_000_000).contains(&q));
            if !ok {
                return bad("A client key in the backup has a setting out of range.");
            }
        }
        let download_clients = std::mem::take(&mut backup.download_clients);
        let mut dl_names = std::collections::HashSet::new();
        for d in &download_clients {
            let ok = download_clients.len() <= MAX_DOWNLOAD_CLIENTS
                && !d.name.is_empty()
                && d.name.chars().count() <= 64
                && !d.name.chars().any(char::is_control)
                && dl_names.insert(d.name.to_lowercase())
                && crate::sendto::Kind::parse(&d.kind).is_some()
                && d.category.as_deref().is_none_or(crate::sendto::valid_category);
            if !ok {
                return bad("A download client in the backup has a setting out of range.");
            }
        }
        let title_yield = backup.title_yield.take();
        if let Some(y) = &title_yield {
            let sources_ok = y.off_sources.len() <= tdb::YIELD_SOURCES.len()
                && y.off_sources.iter().all(|s| tdb::YIELD_SOURCES.contains(&s.as_str()));
            if !(20..=100_000).contains(&y.min_queries)
                || !(1..=1000).contains(&y.min_grabs)
                || !(7..=90).contains(&y.window_days)
                || !sources_ok
            {
                return bad("The title search settings in the backup are out of range.");
            }
        }
        let cache = backup.cache.take();
        if cache
            .as_ref()
            .and_then(|c| c.max_age_minutes)
            .is_some_and(|m| !crate::http::routes::indexers::CACHE_MAX_AGE_MINUTES.contains(&m))
        {
            return bad("The cache setting in the backup is out of range.");
        }

        let (mut instances, mut ignores_total, mut originals_total) = (Vec::new(), 0, 0);
        for inst in &mut backup.instances {
            let ignores = std::mem::take(&mut inst.series_ignores);
            let originals = std::mem::take(&mut inst.original_languages);
            ignores_total += ignores.len();
            let audio_in = std::mem::take(&mut inst.audio_languages);
            originals_total += originals.len() + audio_in.len();
            if ignores_total > MAX_IGNORES || originals_total > MAX_ORIGINALS {
                return bad("The backup holds too many ignored series or original languages.");
            }
            if inst.kind != ArrKind::Sonarr && !ignores.is_empty() {
                return bad("Only a Sonarr instance has ignored series.");
            }
            for i in &ignores {
                if i.series_arr_id <= 0
                    || i.reason.as_ref().is_some_and(|r| r.chars().count() > 200 || r.chars().any(char::is_control))
                {
                    return bad("An ignored series in the backup is not valid.");
                }
            }
            let mut parsed = Vec::with_capacity(originals.len());
            for o in originals {
                let kind_ok = (o.kind == "movie" && inst.kind == ArrKind::Radarr)
                    || (o.kind == "series" && inst.kind == ArrKind::Sonarr);
                match Lang::parse(&o.lang) {
                    Some(l) if kind_ok && o.arr_id > 0 => parsed.push((o.kind, o.arr_id, l)),
                    _ => return bad("An original language in the backup is not valid."),
                }
            }
            let mut audio = Vec::with_capacity(audio_in.len());
            for a in audio_in {
                let kind_ok = (a.kind == "movie" && inst.kind == ArrKind::Radarr && a.season.is_none())
                    || (a.kind == "series" && inst.kind == ArrKind::Sonarr);
                match Lang::parse(&a.lang) {
                    Some(l) if kind_ok && a.arr_id > 0 && a.season.is_none_or(|n| (0..=10_000).contains(&n)) => {
                        audio.push((a, l));
                    }
                    _ => return bad("An audio language in the backup is not valid."),
                }
            }
            if !ignores.is_empty() || !parsed.is_empty() || !audio.is_empty() {
                instances.push(InstanceExtra {
                    name: inst.name.clone(),
                    kind: inst.kind,
                    ignores,
                    originals: parsed,
                    audio,
                });
            }
        }

        let mut limits = Vec::new();
        for ix in &backup.indexers {
            let unit = |s: &Option<String>| match s.as_deref().map(LimitUnit::parse) {
                None => Ok(None),
                Some(Some(u)) => Ok(Some(u)),
                Some(None) => Err(ApiError::invalid("An indexer limit unit in the backup is not valid.")),
            };
            let (queries, grabs) = (unit(&ix.queries_unit)?, unit(&ix.grabs_unit)?);
            let account_ends_on = match ix.account_ends_on.as_deref().map(crate::accounts::parse) {
                None => None,
                Some(Some(day)) => Some(day),
                Some(None) => return bad("An indexer's account end date in the backup is not valid."),
            };
            if ix.multi_languages.as_deref().is_some_and(|l| !crate::indexers::multi::valid(l)) {
                return bad("The languages an indexer's MULTi means in the backup are not valid.");
            }
            if queries.is_some()
                || grabs.is_some()
                || ix.use_reported_limits.is_some()
                || account_ends_on.is_some()
                || ix.identify_as_sonarr.is_some()
                || ix.multi_languages.is_some()
            {
                limits.push(IndexerLimits {
                    name: ix.name.clone(),
                    queries,
                    grabs,
                    use_reported: ix.use_reported_limits,
                    account_ends_on,
                    identify_as_sonarr: ix.identify_as_sonarr,
                    multi_languages: ix.multi_languages.clone(),
                });
            }
        }
        Ok(More { clients, download_clients, title_yield, cache, instances, limits })
    }

    /// Applies (or, in a dry run, only counts) these sections. `existing` and `indexers_here` are
    /// read after anything the restore created.
    pub async fn apply(
        &self,
        st: &AppState,
        existing: &[InstanceRow],
        indexers_here: &[IndexerRow],
        dry_run: bool,
        actor: &str,
    ) -> Result<MoreReport, ApiError> {
        let mut out = MoreReport::default();
        let now = crate::now();
        let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());

        for l in &self.limits {
            if let Some(row) = indexers_here.iter().find(|r| same(&r.name, &l.name))
                && !dry_run
            {
                idb::set_limit_options(&st.db, row.id, l.queries, l.grabs, l.use_reported).await?;
                if l.account_ends_on.is_some() {
                    crate::accounts::set(&st.db, crate::accounts::Account::Indexer, row.id, l.account_ends_on).await?;
                }
                if let Some(on) = l.identify_as_sonarr {
                    idb::set_identify_as_sonarr(&st.db, row.id, on).await?;
                }
                if let Some(langs) = &l.multi_languages {
                    idb::set_multi_languages(&st.db, row.id, langs).await?;
                }
            }
        }

        let clients = cdb::list(&st.db).await?;
        let ids: HashMap<String, i64> = indexers_here.iter().map(|r| (r.name.trim().to_lowercase(), r.id)).collect();
        for c in &self.clients {
            let Some(row) = clients.iter().find(|r| same(&r.name, &c.name)) else {
                out.needed.push(NeededSecret { kind: "client_key", name: c.name.clone() });
                continue;
            };
            let mut wanted: Vec<i64> = Vec::new();
            for n in &c.indexers {
                match ids.get(&n.trim().to_lowercase()) {
                    Some(id) => wanted.push(*id),
                    None => break,
                }
            }
            // An unknown indexer is never dropped: an empty list would let the client use all.
            if wanted.len() != c.indexers.len() {
                out.clients_skipped.push(c.name.clone());
                continue;
            }
            wanted.sort_unstable();
            wanted.dedup();
            let mut categories = c.categories.clone();
            categories.sort_unstable();
            categories.dedup();
            out.clients_restored.push(row.name.clone());
            if !dry_run {
                let indexer_ids = serde_json::to_string(&wanted).map_err(ApiError::internal)?;
                let categories = serde_json::to_string(&categories).map_err(ApiError::internal)?;
                let s = cdb::ClientSettings {
                    name: &row.name,
                    enabled: c.enabled,
                    indexer_ids: &indexer_ids,
                    categories: &categories,
                    min_seeders: c.min_seeders,
                    requests_per_minute: c.requests_per_minute,
                    grabs_per_day: c.grabs_per_day,
                    queries_per_day: c.queries_per_day,
                };
                cdb::update(&st.db, row.id, &s).await?;
            }
        }

        let download_clients = crate::db::download_client::list(&st.db).await?;
        for d in &self.download_clients {
            match download_clients.iter().find(|r| same(&r.name, &d.name) && r.kind == d.kind) {
                Some(row) => {
                    out.download_clients_restored.push(row.name.clone());
                    if !dry_run {
                        // The address, login, key and proxy stay: a restore never sends a stored key somewhere new.
                        let keep = crate::db::download_client::NewClient {
                            name: &row.name,
                            kind: &row.kind,
                            base_url: &row.base_url,
                            allow_http: row.allow_http,
                            username: row.username.as_deref(),
                            category: d.category.as_deref(),
                            enabled: d.enabled,
                            proxy_id: row.proxy_id,
                        };
                        // The name is the row's own, so it cannot be taken.
                        let _ = crate::db::download_client::update(&st.db, row.id, &keep, None, now).await?;
                    }
                }
                None => out.download_clients_skipped.push(d.name.clone()),
            }
        }

        if let Some(y) = &self.title_yield {
            out.settings_restored.push("title_yield");
            if !dry_run {
                let mut off = y.off_sources.clone();
                off.sort();
                off.dedup();
                let s = tdb::YieldSettings {
                    trim: y.trim,
                    min_queries: y.min_queries,
                    min_grabs: y.min_grabs,
                    window_days: y.window_days,
                    off_sources: off,
                };
                tdb::set_yield_settings(&st.db, &s).await?;
                st.titles.refresh_trim().await?;
            }
        }
        if let Some(c) = &self.cache {
            out.settings_restored.push("cache");
            if !dry_run {
                let max_age = c.max_age_minutes.map(|m| m * 60);
                idb::set_cache_max_age(&st.db, max_age, now).await?;
                st.indexers.set_max_age(max_age);
            }
        }

        for extra in &self.instances {
            let Some(inst) =
                existing.iter().find(|r| same(&r.name, &extra.name) && ArrKind::parse(&r.kind) == Some(extra.kind))
            else {
                out.series_ignores_skipped += extra.ignores.len();
                out.originals_skipped += extra.originals.len();
                out.audio_skipped += extra.audio.len();
                continue;
            };
            for i in &extra.ignores {
                let until = match i.until {
                    Some(t) if t <= now => {
                        out.series_ignores_skipped += 1;
                        continue;
                    }
                    Some(t) => t.min(IGNORE_FOREVER),
                    None => IGNORE_FOREVER,
                };
                let reason = i.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
                if dry_run || series_ignore::set(&st.db, inst.id, i.series_arr_id, until, reason, now).await? > 0 {
                    out.series_ignores_restored += 1;
                } else {
                    // No episodes of it in the library here (yet).
                    out.series_ignores_skipped += 1;
                }
            }
            for (kind, arr_id, lang) in &extra.originals {
                if dry_run || overrides::set_original(&st.db, inst.id, kind, *arr_id, Some(*lang), false, now).await? {
                    out.originals_restored += 1;
                } else {
                    out.originals_skipped += 1;
                }
            }
            for (a, lang) in &extra.audio {
                let scope =
                    overrides::AudioScope { instance_id: inst.id, kind: &a.kind, arr_id: a.arr_id, season: a.season };
                if dry_run || overrides::declare_audio(&st.db, scope, Some(*lang), now).await?.is_some() {
                    out.audio_restored += 1;
                } else {
                    out.audio_skipped += 1;
                }
            }
        }
        if !dry_run && (out.series_ignores_restored > 0 || out.originals_restored > 0 || out.audio_restored > 0) {
            for extra in &self.instances {
                if let Some(inst) = existing.iter().find(|r| same(&r.name, &extra.name)) {
                    // The findings follow the new ignores and languages.
                    st.hunt.send(inst.id, crate::hunt::Control::Reload);
                }
            }
        }
        if !dry_run
            && (!out.clients_restored.is_empty()
                || !out.download_clients_restored.is_empty()
                || !out.settings_restored.is_empty()
                || out.series_ignores_restored > 0
                || out.originals_restored > 0
                || out.audio_restored > 0
                || !self.limits.is_empty())
        {
            audit(
                &st.db,
                now,
                actor,
                "config_restored_more",
                None,
                json!({
                    "clients": out.clients_restored.len(),
                    "download_clients": out.download_clients_restored.len(),
                    "indexer_limits": self.limits.len(),
                    "series_ignores": out.series_ignores_restored,
                    "original_languages": out.originals_restored,
                    "audio_languages": out.audio_restored,
                    "settings": out.settings_restored,
                }),
            )
            .await?;
        }
        Ok(out)
    }
}

/// Client keys without their keys, by indexer name.
pub async fn export_clients(st: &AppState) -> Result<Vec<BackupClient>, ApiError> {
    let names: HashMap<i64, String> = idb::list(&st.db).await?.into_iter().map(|r| (r.id, r.name)).collect();
    Ok(cdb::list(&st.db)
        .await?
        .into_iter()
        .map(|r| {
            let usable = r.usable();
            let ids = r.allowed_indexers().unwrap_or_default();
            let indexers: Vec<String> = ids.iter().filter_map(|i| names.get(i).cloned()).collect();
            // Ids of deleted indexers can't be named: a client that named only those exports switched
            // off, as an empty list would mean every indexer. So does one whose lists can't be read.
            let enabled = usable && (ids.is_empty() || !indexers.is_empty());
            BackupClient {
                categories: r.allowed_categories().unwrap_or_default(),
                name: r.name,
                enabled,
                indexers,
                min_seeders: r.min_seeders,
                requests_per_minute: r.requests_per_minute,
                grabs_per_day: r.grabs_per_day,
                queries_per_day: r.queries_per_day,
            }
        })
        .collect())
}

pub async fn export_yield(st: &AppState) -> Result<BackupYield, ApiError> {
    let s = tdb::yield_settings(&st.db).await?;
    Ok(BackupYield {
        trim: s.trim,
        min_queries: s.min_queries,
        min_grabs: s.min_grabs,
        window_days: s.window_days,
        off_sources: s.off_sources,
    })
}

pub async fn export_cache(st: &AppState) -> Result<BackupCache, ApiError> {
    Ok(BackupCache { max_age_minutes: idb::cache_max_age(&st.db).await?.map(|s| s / 60) })
}

/// What a person set per title, by instance id.
#[derive(Default)]
pub struct InstanceExtras {
    pub ignores: HashMap<i64, Vec<BackupSeriesIgnore>>,
    pub originals: HashMap<i64, Vec<BackupOriginal>>,
    pub audio: HashMap<i64, Vec<BackupAudio>>,
}

pub async fn export_instance_extras(st: &AppState) -> Result<InstanceExtras, ApiError> {
    let mut ignores: HashMap<i64, Vec<BackupSeriesIgnore>> = HashMap::new();
    for s in series_ignore::list(&st.db, crate::now()).await?.into_iter().take(MAX_IGNORES) {
        ignores.entry(s.instance_id).or_default().push(BackupSeriesIgnore {
            series_arr_id: s.series_arr_id,
            until: s.until_at(),
            reason: s.reason.clone(),
        });
    }
    let mut originals: HashMap<i64, Vec<BackupOriginal>> = HashMap::new();
    for (instance_id, kind, arr_id, lang) in overrides::list_originals(&st.db).await?.into_iter().take(MAX_ORIGINALS) {
        originals.entry(instance_id).or_default().push(BackupOriginal { kind, arr_id, lang });
    }
    let mut audio: HashMap<i64, Vec<BackupAudio>> = HashMap::new();
    for (instance_id, kind, arr_id, season, lang) in
        overrides::list_declared(&st.db).await?.into_iter().take(MAX_ORIGINALS)
    {
        let season = (season != overrides::WHOLE_TITLE).then_some(season);
        audio.entry(instance_id).or_default().push(BackupAudio { kind, arr_id, season, lang });
    }
    Ok(InstanceExtras { ignores, originals, audio })
}

/// Download clients without their addresses and keys.
pub async fn export_download_clients(st: &AppState) -> Result<Vec<BackupDownloadClient>, ApiError> {
    Ok(crate::db::download_client::list(&st.db)
        .await?
        .into_iter()
        .map(|r| BackupDownloadClient { name: r.name, kind: r.kind, category: r.category, enabled: r.enabled })
        .collect())
}
