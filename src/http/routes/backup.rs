//! `/backup`: a secret-free configuration export, a restore for it, a database
//! snapshot download, and the snapshots written on a schedule.
//!
//! The configuration export holds targets, per-instance settings and tag
//! assignments, the indexers and their links and sync settings (no keys, no outbound
//! proxies), and the discovery settings and rules. It never holds an API key,
//! password hash or session, so it is safe to keep in a repository. Restore
//! applies it to instances that already exist (matched by name): predatarr can't
//! recreate an instance without its API key. The snapshot (downloaded, or written on a
//! schedule into `<data dir>/backups`, `crate::backup`) is the whole SQLite
//! database minus sessions, predatarr API keys and the indexer cache; the *arr API
//! keys in it stay encrypted under the secret key file, which must be backed up
//! separately.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::AsyncReadExt;
use tracing::Instrument;
use utoipa::{IntoParams, ToSchema};

use crate::arr::ArrKind;
use crate::backup::{self, Schedule, Stored};
use crate::db::auth::audit;
use crate::db::discover as disc_db;
use crate::db::indexers as idb;
use crate::db::library::{self as db, AssignmentRow};
use crate::db::titles as tdb;
use crate::discover::rules::RuleDef;
use crate::discover::settings::DiscoverySettings;
use crate::http::auth::Principal;
use crate::http::routes::indexers::CACHE_MAX_AGE_MINUTES;
use crate::http::routes::indexers::{Protocol, SyncLevel};
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::hunt::SeriesType;
use crate::indexers::service::PREFETCH_MINUTES;
use crate::indexers::sync::Level;
use crate::rules::TargetDef;
use crate::secrets::random_token;
use crate::settings::{InstanceSettings, SubtitleFix};
use crate::titles::library::clean_title;
use crate::titles::normalize;

use super::transfer::{self, BackupChannel, BackupProvider, BackupStreamSettings, Extra, NeededSecret, RestoreSecrets};
use super::transfer_settings::{
    self, BackupCache, BackupClient, BackupOriginal, BackupSeriesIgnore, BackupYield, More,
};

fn default_true() -> bool {
    true
}

const FORMAT: &str = "predatarr-config";
const VERSION: u32 = 1;
// The caps an install itself keeps to, so that every export of it restores.
const MAX_TARGETS: usize = db::MAX_TARGETS as usize;
const MAX_INSTANCES: usize = db::MAX_INSTANCES as usize;
const MAX_OVERRIDES: usize = 100;
const MAX_INDEXERS: usize = idb::MAX_INDEXERS as usize;
const MAX_TITLE_ALIASES: usize = tdb::MAX_MANUAL_TOTAL as usize;
const TMP_DIR: &str = ".backup-tmp";
const CHUNK: usize = 64 * 1024;

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupTarget {
    pub definition: TargetDef,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupOverride {
    pub tag_id: i64,
    /// Only series of this type (Sonarr); absent for every type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_type: Option<SeriesType>,
    /// Target name; `null` excludes items with this tag.
    pub target: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupTypeDefault {
    pub series_type: SeriesType,
    /// Target name; `null` excludes series of this type.
    pub target: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupInstance {
    /// Restore matches an existing instance by this name (case-insensitive).
    pub name: String,
    pub kind: ArrKind,
    /// Informational. Restore never changes the URL or the API key.
    pub base_url: String,
    pub settings: InstanceSettings,
    /// Target name for items no override matches; `null` excludes them.
    pub default_target: Option<String>,
    /// Targets for one series type, after the overrides and before the default (Sonarr).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_defaults: Vec<BackupTypeDefault>,
    pub overrides: Vec<BackupOverride>,
    /// Index sync settings. A restore never changes an instance's level: it never starts writing
    /// to an instance on its own, and a sync that is on here keeps running with its own address.
    /// The drift check and purge setting come back, and the address too where the sync is off.
    #[serde(default)]
    pub indexer_sync: Option<BackupSync>,
    /// Series the user ignored as a whole (Sonarr).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series_ignores: Vec<BackupSeriesIgnore>,
    /// Original languages the user set per title.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub original_languages: Vec<BackupOriginal>,
    /// Languages the user set for untagged audio, per title or season.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_languages: Vec<super::transfer_settings::BackupAudio>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupSync {
    pub level: SyncLevel,
    pub proxy_url: Option<String>,
    pub drift_check_hours: i64,
    pub purge_before_hunt: bool,
}

/// One instance's use of an indexer.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupLink {
    /// Matched by name and kind.
    pub instance: String,
    pub instance_kind: ArrKind,
    pub enabled: bool,
    pub categories: Vec<u32>,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    pub min_seeders: i64,
    pub priority: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Older backups have no such field: on, as every link was then.
    #[serde(default = "default_true")]
    pub titles_expand: bool,
}

/// A title alias or block the user set, with the library item it belongs to.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupTitleAlias {
    /// Matched by name and kind.
    pub instance: String,
    pub instance_kind: ArrKind,
    /// `movie` or `series`.
    pub media_kind: String,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<i64>,
    /// The item's title in the *arr, used when no id matches.
    pub item_title: String,
    pub alias: String,
    /// A block: this title is not used for the item, whatever source has it.
    pub blocked: bool,
}

/// An indexer without its API key and outbound proxy.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupIndexer {
    /// Restore matches an existing indexer by this name (case-insensitive).
    pub name: String,
    pub protocol: Protocol,
    /// Informational. Restore never changes the URL or the API key.
    pub base_url: String,
    pub api_path: String,
    pub allow_http: bool,
    pub enabled: bool,
    pub priority: i64,
    pub timeout_s: i64,
    pub queries_per_day: Option<i64>,
    pub grabs_per_day: Option<i64>,
    pub min_interval_ms: i64,
    pub max_concurrent: i64,
    /// Minutes between RSS prefetches; absent (in older backups too) = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_prefetch_minutes: Option<i64>,
    /// Longest age of a served cached answer, minutes; absent (in older backups too) = the usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_max_age_minutes: Option<i64>,
    /// Searched by title because it ignores ids; absent (in older backups too) = no.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignores_ids: bool,
    /// What the daily query and grab limits count over: `day`, `rolling` or `hour`. Absent (older
    /// backups) keeps what is set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queries_unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grabs_unit: Option<String>,
    /// Whether the limits the indexer reports in its caps apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_reported_limits: Option<bool>,
    /// The last day the paid account works (`YYYY-MM-DD`). Absent keeps the date set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_ends_on: Option<String>,
    /// What MULTi in a release name means there. Absent (older backups) keeps what is set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub multi_languages: Option<Vec<crate::rules::LangRef>>,
    pub links: Vec<BackupLink>,
    /// A setting of 6.0.0 to 6.7.0 that is gone: read, so that their backups still restore, and dropped.
    #[serde(default, rename = "identify_as_sonarr", skip_serializing)]
    #[schema(ignore)]
    pub retired_as_sonarr: serde::de::IgnoredAny,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupRule {
    pub position: i64,
    pub definition: RuleDef,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigBackup {
    /// Always `predatarr-config`.
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub targets: Vec<BackupTarget>,
    pub instances: Vec<BackupInstance>,
    #[serde(default)]
    pub indexers: Vec<BackupIndexer>,
    /// The user's own title aliases and blocks (never the ones a source found).
    #[serde(default)]
    pub title_aliases: Vec<BackupTitleAlias>,
    /// The discovery settings object, if any were saved.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub discovery_settings: Option<serde_json::Value>,
    /// Exported for reference; restore leaves rules alone because they point at Sonarr instance ids.
    #[serde(default)]
    pub discovery_rules: Vec<BackupRule>,
    /// Usenet providers without their passwords and CAs (docs/specs/config-transfer.md).
    #[serde(default)]
    pub usenet_providers: Vec<BackupProvider>,
    /// Notification channels without their addresses, tokens, passwords and recipients.
    #[serde(default)]
    pub notify_channels: Vec<BackupChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<crate::retention::Retention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_schedule: Option<Schedule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_settings: Option<BackupStreamSettings>,
    /// Keys for other tools (docs/specs/indexer-proxy.md §5.11) without the keys: a restore
    /// updates the ones that exist here and lists the others as needing a new key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<BackupClient>,
    /// Download clients (SABnzbd, NZBGet) without their addresses and keys: a restore sets the category
    /// and switch of the ones that exist here and lists the others as skipped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub download_clients: Vec<super::transfer_settings::BackupDownloadClient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_yield: Option<BackupYield>,
    /// The indexer cache's maximum age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<BackupCache>,
    /// Whether the daily check for new versions is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_check: Option<bool>,
    /// Restore only, never exported: the API keys and passwords to create what is missing here.
    #[serde(default, skip_serializing)]
    pub secrets: Option<RestoreSecrets>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct RestoreQuery {
    /// Validate and report without changing anything.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct RestoreReport {
    pub dry_run: bool,
    pub targets_created: Vec<String>,
    pub targets_updated: Vec<String>,
    pub instances_restored: Vec<String>,
    /// Backed-up instances that don't exist here; add them (with their API key) and restore again.
    pub instances_skipped: Vec<String>,
    pub discovery_settings_restored: bool,
    /// Instances whose backup chose Bazarr for subtitles but that have no Bazarr connection here;
    /// they were restored with subtitle_fix = report. Connect Bazarr, then set it again.
    pub bazarr_not_connected: Vec<String>,
    /// Rules in the file that were not applied.
    pub discovery_rules_ignored: usize,
    /// Indexers whose settings and links were restored.
    pub indexers_restored: Vec<String>,
    /// Backed-up indexers that don't exist here; add them (with their API key) and restore again.
    pub indexers_skipped: Vec<String>,
    /// Links to instances that don't exist here.
    pub links_skipped: usize,
    /// Instances whose backup had index sync switched on while it is off here; it stays off until
    /// you switch it on. An instance whose sync is on here keeps its level and address.
    pub indexer_sync_left_off: Vec<String>,
    /// Title aliases and blocks put back.
    pub title_aliases_restored: usize,
    /// Those whose item is not in the library here (sync the instance, then restore again).
    pub title_aliases_skipped: usize,
    /// Instances created with the API key given in `secrets`.
    pub instances_created: Vec<String>,
    /// Indexers created with the API key given in `secrets` (without a proxy: choose one after).
    pub indexers_created: Vec<String>,
    /// Usenet providers given their saved settings; their server, user name and password stay.
    pub usenet_providers_restored: Vec<String>,
    /// Usenet providers created with the password given in `secrets`.
    pub usenet_providers_created: Vec<String>,
    /// Notification channels given their saved events and switch.
    pub notify_channels_restored: Vec<String>,
    /// Channels not set up here: their address is a secret the file does not hold. Add them in
    /// Settings.
    pub notify_channels_skipped: Vec<String>,
    /// Which of `retention`, `snapshot_schedule`, `stream_settings` and `update_check` were replaced.
    pub settings_restored: Vec<String>,
    /// Client keys whose settings were restored.
    pub clients_restored: Vec<String>,
    /// Client keys left as they are because an indexer they name is not here.
    pub clients_skipped: Vec<String>,
    /// Download clients given their saved category and switch.
    pub download_clients_restored: Vec<String>,
    /// Download clients not set up here: their address and key are not in the file.
    pub download_clients_skipped: Vec<String>,
    /// Ignored series put back; those without episodes in the library here are counted as skipped.
    pub series_ignores_restored: usize,
    pub series_ignores_skipped: usize,
    pub original_languages_restored: usize,
    pub original_languages_skipped: usize,
    pub audio_languages_restored: usize,
    pub audio_languages_skipped: usize,
    /// What the file has and this predatarr lacks: give its key or password in `secrets` and it is
    /// created.
    pub secrets_needed: Vec<NeededSecret>,
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// The secret-free configuration of this predatarr.
#[utoipa::path(get, path = "/api/v1/backup/config", tag = "backup", responses((status = 200, body = ConfigBackup)))]
pub async fn export_config(State(st): State<AppState>, _: Principal) -> Result<Json<ConfigBackup>, ApiError> {
    let targets = db::list_targets(&st.db).await?;
    let names: HashMap<i64, String> = targets.iter().map(|t| (t.id, t.name.clone())).collect();
    let targets = targets
        .iter()
        .map(|t| {
            let definition = serde_json::from_str(&t.definition_json).map_err(ApiError::internal)?;
            Ok(BackupTarget { definition })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;

    let mut extras = transfer_settings::export_instance_extras(&st).await?;
    let mut instances = Vec::new();
    for row in db::list_instances(&st.db).await? {
        let rows = db::assignments(&st.db, row.id).await?;
        let name_of = |id: Option<i64>| id.and_then(|id| names.get(&id).cloned());
        instances.push(BackupInstance {
            kind: ArrKind::parse(&row.kind).ok_or(ApiError::INTERNAL)?,
            settings: InstanceSettings::from_db(&row.settings_json),
            default_target: rows
                .iter()
                .find(|r| r.arr_tag_id.is_none() && r.series_type.is_none())
                .and_then(|r| name_of(r.target_id)),
            type_defaults: rows
                .iter()
                .filter(|r| r.arr_tag_id.is_none())
                .filter_map(|r| {
                    let series_type = SeriesType::of(r.series_type.as_deref())?;
                    Some(BackupTypeDefault { series_type, target: name_of(r.target_id) })
                })
                .collect(),
            overrides: rows
                .iter()
                .filter_map(|r| {
                    r.arr_tag_id.map(|tag_id| BackupOverride {
                        tag_id,
                        series_type: SeriesType::of(r.series_type.as_deref()),
                        target: name_of(r.target_id),
                    })
                })
                .collect(),
            indexer_sync: idb::get_sync(&st.db, row.id).await?.map(|r| BackupSync {
                level: Level::parse(&r.level).into(),
                proxy_url: r.proxy_url,
                drift_check_hours: r.drift_check_hours,
                purge_before_hunt: r.purge_before_hunt,
            }),
            series_ignores: extras.ignores.remove(&row.id).unwrap_or_default(),
            original_languages: extras.originals.remove(&row.id).unwrap_or_default(),
            audio_languages: extras.audio.remove(&row.id).unwrap_or_default(),
            name: row.name,
            base_url: row.base_url,
        });
    }
    let instance_names: HashMap<i64, (String, ArrKind)> = db::list_instances(&st.db)
        .await?
        .into_iter()
        .filter_map(|r| Some((r.id, (r.name, ArrKind::parse(&r.kind)?))))
        .collect();
    let mut indexers = Vec::new();
    for ix in idb::list(&st.db).await? {
        let links = idb::links_for_indexer(&st.db, ix.id)
            .await?
            .into_iter()
            .filter_map(|l| {
                let (name, kind) = instance_names.get(&l.instance_id)?.clone();
                Some(BackupLink {
                    instance: name,
                    instance_kind: kind,
                    enabled: l.enabled,
                    categories: serde_json::from_str(&l.categories_json).unwrap_or_default(),
                    enable_rss: l.enable_rss,
                    enable_auto: l.enable_auto,
                    enable_interactive: l.enable_interactive,
                    min_seeders: l.min_seeders,
                    priority: l.priority,
                    tags: serde_json::from_str(&l.tags_json).unwrap_or_default(),
                    titles_expand: l.titles_expand,
                })
            })
            .collect();
        indexers.push(BackupIndexer {
            protocol: if ix.protocol == "torrent" { Protocol::Torrent } else { Protocol::Usenet },
            name: ix.name,
            base_url: ix.base_url,
            api_path: ix.api_path,
            allow_http: ix.allow_http,
            enabled: ix.enabled,
            priority: ix.priority,
            timeout_s: ix.timeout_s,
            queries_per_day: ix.queries_per_day,
            grabs_per_day: ix.grabs_per_day,
            min_interval_ms: ix.min_interval_ms,
            max_concurrent: ix.max_concurrent,
            rss_prefetch_minutes: ix.rss_prefetch_minutes,
            cache_max_age_minutes: ix.cache_max_age_minutes,
            ignores_ids: ix.ignores_ids,
            queries_unit: Some(ix.queries_unit),
            grabs_unit: Some(ix.grabs_unit),
            use_reported_limits: Some(ix.use_reported_limits),
            account_ends_on: ix.account_ends_on.and_then(crate::accounts::format),
            multi_languages: Some(crate::indexers::multi::parse(&ix.multi_languages_json)),
            links,
            retired_as_sonarr: serde::de::IgnoredAny,
        });
    }

    let mut title_aliases = Vec::new();
    // All of them: creating more than a restore takes is refused, so nothing is cut here.
    for m in tdb::export_manual(&st.db).await? {
        let Some((name, kind)) = instance_names.get(&m.instance_id).cloned() else { continue };
        title_aliases.push(BackupTitleAlias {
            instance: name,
            instance_kind: kind,
            media_kind: m.kind,
            tvdb_id: m.tvdb_id,
            tmdb_id: m.tmdb_id,
            imdb_id: m.imdb_id,
            item_title: m.item_title,
            alias: m.alias,
            blocked: m.blocked,
        });
    }

    let discovery_settings = match disc_db::get_settings(&st.db).await? {
        Some(raw) => Some(serde_json::from_str(&raw).map_err(ApiError::internal)?),
        None => None,
    };
    let discovery_rules = disc_db::list_rules(&st.db)
        .await?
        .into_iter()
        .filter_map(|r| {
            let definition = serde_json::from_str(&r.definition_json).ok()?;
            Some(BackupRule { position: r.position, definition })
        })
        .collect();

    Ok(Json(ConfigBackup {
        format: FORMAT.into(),
        version: VERSION,
        exported_at: crate::now(),
        targets,
        instances,
        indexers,
        title_aliases,
        discovery_settings,
        discovery_rules,
        usenet_providers: transfer::export_providers(&st).await?,
        notify_channels: transfer::export_channels(&st).await?,
        retention: Some(crate::retention::Retention::load(&st.db).await?),
        snapshot_schedule: Some(backup::State::load(&st.db).await?.schedule),
        stream_settings: Some(stream_settings(&st).await?),
        clients: transfer_settings::export_clients(&st).await?,
        download_clients: transfer_settings::export_download_clients(&st).await?,
        title_yield: Some(transfer_settings::export_yield(&st).await?),
        cache: Some(transfer_settings::export_cache(&st).await?),
        update_check: Some(crate::updates::State::load(&st.db).await?.enabled),
        secrets: None,
    }))
}

async fn stream_settings(st: &AppState) -> Result<BackupStreamSettings, ApiError> {
    let l = crate::db::usenet::stream_limits(&st.db).await?;
    Ok(BackupStreamSettings {
        convert_video: crate::db::usenet::convert_video(&st.db).await?,
        grab_check: Some(crate::db::usenet::grab_check(&st.db).await?),
        cast_http: Some(crate::db::usenet::cast_http(&st.db).await?),
        stream_per_user: Some(l.per_user),
        stream_total: Some(l.total),
        stream_idle_s: Some(l.idle_s),
        stream_detach_s: Some(l.detach_s),
        download_limit_mbps: Some(l.download_mbps),
        serve_limit_mbps: Some(l.serve_mbps),
        library_check_days: Some(l.library_check_days),
    })
}

/// A fully validated restore, ready to apply.
struct Plan {
    targets: Vec<(String, String)>,
    instances: Vec<PlannedInstance>,
    skipped: Vec<String>,
    bazarr_missing: Vec<String>,
    indexers: Vec<PlannedIndexer>,
    indexers_skipped: Vec<String>,
    links_skipped: usize,
    sync_left_off: Vec<String>,
    /// (instance id, entry) for instances that exist here.
    title_aliases: Vec<(i64, BackupTitleAlias)>,
    title_aliases_no_instance: usize,
}

struct PlannedIndexer {
    id: i64,
    name: String,
    backup: BackupIndexer,
    /// (instance id, link)
    links: Vec<(i64, BackupLink)>,
}

struct PlannedInstance {
    id: i64,
    name: String,
    settings_json: String,
    default_target: Option<String>,
    type_defaults: Vec<(SeriesType, Option<String>)>,
    overrides: Vec<(i64, Option<SeriesType>, Option<String>)>,
    sync: Option<BackupSync>,
}

/// `syncing`: the instances whose index sync is on here.
fn plan(
    backup: ConfigBackup,
    existing: &[db::InstanceRow],
    with_bazarr: &HashSet<i64>,
    syncing: &HashSet<i64>,
    indexers_here: &[idb::IndexerRow],
) -> Result<Plan, ApiError> {
    if backup.format != FORMAT || backup.version != VERSION {
        return Err(ApiError::invalid("This is not a predatarr configuration backup this version can read."));
    }
    if backup.targets.len() > MAX_TARGETS
        || backup.instances.len() > MAX_INSTANCES
        || backup.indexers.len() > MAX_INDEXERS
    {
        return Err(ApiError::invalid("The backup holds too many targets or instances."));
    }

    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for t in backup.targets {
        let mut def = t.definition;
        def.validate().map_err(ApiError::invalid)?;
        if !name_ok(&def.name) || !seen.insert(def.name.to_lowercase()) {
            return Err(ApiError::invalid("Target names must be unique, 1–64 characters, without control characters."));
        }
        let json = serde_json::to_string(&def).map_err(ApiError::internal)?;
        targets.push((def.name, json));
    }

    let mut instances = Vec::new();
    let mut skipped = Vec::new();
    let mut bazarr_missing = Vec::new();
    let mut used = HashSet::new();
    let mut sync_left_off = Vec::new();
    for mut inst in backup.instances {
        inst.settings.validate().map_err(ApiError::invalid)?;
        if inst.overrides.len() > MAX_OVERRIDES {
            return Err(ApiError::invalid("At most 100 tag overrides are allowed."));
        }
        let mut tags = HashSet::new();
        for o in &inst.overrides {
            if o.tag_id <= 0 || !tags.insert((o.tag_id, o.series_type)) {
                return Err(ApiError::invalid("Tag ids must be positive and listed once per series type."));
            }
        }
        let typed = inst.overrides.iter().any(|o| o.series_type.is_some()) || !inst.type_defaults.is_empty();
        if typed && inst.kind != ArrKind::Sonarr {
            return Err(ApiError::invalid("Only a Sonarr instance has series types."));
        }
        let mut types = HashSet::new();
        if !inst.type_defaults.iter().all(|d| types.insert(d.series_type)) {
            return Err(ApiError::invalid("A series type is listed once among the type defaults."));
        }
        let referenced = inst
            .overrides
            .iter()
            .filter_map(|o| o.target.as_deref())
            .chain(inst.type_defaults.iter().filter_map(|d| d.target.as_deref()))
            .chain(inst.default_target.as_deref());
        for name in referenced {
            if !seen.contains(&name.to_lowercase()) {
                return Err(ApiError::invalid("A referenced target is not part of the backup."));
            }
        }
        let wanted = inst.name.trim().to_lowercase();
        // Same name, same kind: a Radarr backup never lands on a Sonarr instance.
        let Some(row) =
            existing.iter().find(|r| r.name.to_lowercase() == wanted && ArrKind::parse(&r.kind) == Some(inst.kind))
        else {
            skipped.push(inst.name);
            continue;
        };
        if !used.insert(row.id) {
            return Err(ApiError::invalid("An instance is listed twice."));
        }
        // A restore never starts or stops writing into the *arr (arr-settings.md §2).
        let local = InstanceSettings::from_db(&row.settings_json);
        inst.settings.formats_mode = local.formats_mode;
        inst.settings.delay_mode = local.delay_mode;
        inst.settings.keep_queue_modes(&local);
        // Nor does it let a release be pushed to the *arr (docs/specs/nzb-library.md, "Sending a release on").
        inst.settings.allow_release_push = local.allow_release_push;
        // A restore never creates a connection, and Bazarr needs one.
        if inst.settings.subtitle_fix == SubtitleFix::Bazarr && !with_bazarr.contains(&row.id) {
            inst.settings.subtitle_fix = SubtitleFix::Report;
            bazarr_missing.push(row.name.clone());
        }
        if let Some(sync) = &inst.indexer_sync {
            if !(1..=168).contains(&sync.drift_check_hours) {
                return Err(ApiError::invalid("The index sync drift check interval is 1–168 hours."));
            }
            if let Some(u) = &sync.proxy_url
                && crate::indexers::syncer::valid_proxy_url(u).is_none()
            {
                return Err(ApiError::invalid("An index sync address in the backup is not a valid URL."));
            }
            // A restore never switches index sync on or off: one that is on here keeps its level and
            // its address, and apply() writes only the drift check and purge setting.
            if sync.level != SyncLevel::Off && !syncing.contains(&row.id) {
                sync_left_off.push(row.name.clone());
            }
        }
        instances.push(PlannedInstance {
            id: row.id,
            name: row.name.clone(),
            settings_json: serde_json::to_string(&inst.settings).map_err(ApiError::internal)?,
            default_target: inst.default_target,
            type_defaults: inst.type_defaults.into_iter().map(|d| (d.series_type, d.target)).collect(),
            overrides: inst.overrides.into_iter().map(|o| (o.tag_id, o.series_type, o.target)).collect(),
            sync: inst.indexer_sync,
        });
    }
    let (indexers, indexers_skipped, links_skipped) = plan_indexers(backup.indexers, existing, indexers_here)?;
    let (title_aliases, title_aliases_no_instance) = plan_title_aliases(backup.title_aliases, existing)?;
    Ok(Plan {
        targets,
        instances,
        skipped,
        bazarr_missing,
        indexers,
        indexers_skipped,
        links_skipped,
        sync_left_off,
        title_aliases,
        title_aliases_no_instance,
    })
}

/// Validate the backed-up aliases and attach each to the instance it names (the others are counted).
fn plan_title_aliases(
    list: Vec<BackupTitleAlias>,
    existing: &[db::InstanceRow],
) -> Result<(Vec<(i64, BackupTitleAlias)>, usize), ApiError> {
    if list.len() > MAX_TITLE_ALIASES {
        return Err(ApiError::invalid("The backup holds too many title aliases."));
    }
    let (mut planned, mut no_instance) = (Vec::new(), 0);
    for mut a in list {
        let alias =
            clean_title(&a.alias).ok_or_else(|| ApiError::invalid("A title alias in the backup is not valid."))?;
        let usable = normalize::normalize(&alias).is_some_and(|n| normalize::usable(&n));
        if (!usable && !a.blocked) || !["movie", "series"].contains(&a.media_kind.as_str()) {
            return Err(ApiError::invalid("A title alias in the backup is not valid."));
        }
        a.alias = alias;
        let wanted = a.instance.trim().to_lowercase();
        match existing
            .iter()
            .find(|r| r.name.to_lowercase() == wanted && ArrKind::parse(&r.kind) == Some(a.instance_kind))
        {
            Some(row) => planned.push((row.id, a)),
            None => no_instance += 1,
        }
    }
    Ok((planned, no_instance))
}

fn plan_indexers(
    backed_up: Vec<BackupIndexer>,
    instances: &[db::InstanceRow],
    here: &[idb::IndexerRow],
) -> Result<(Vec<PlannedIndexer>, Vec<String>, usize), ApiError> {
    let bad = |m: &'static str| Err(ApiError::invalid(m));
    let (mut planned, mut skipped, mut links_skipped) = (Vec::new(), Vec::new(), 0);
    let mut seen = HashSet::new();
    for ix in backed_up {
        if !name_ok(&ix.name) || !seen.insert(ix.name.to_lowercase()) {
            return bad("Indexer names must be unique, 1–64 characters, without control characters.");
        }
        if !(1..=50).contains(&ix.priority)
            || !(5..=25).contains(&ix.timeout_s)
            || !(0..=60_000).contains(&ix.min_interval_ms)
            || !(1..=10).contains(&ix.max_concurrent)
            || [ix.queries_per_day, ix.grabs_per_day].into_iter().flatten().any(|n| !(1..=1_000_000).contains(&n))
            || ix.rss_prefetch_minutes.is_some_and(|m| !PREFETCH_MINUTES.contains(&m))
            || ix.cache_max_age_minutes.is_some_and(|m| !CACHE_MAX_AGE_MINUTES.contains(&m))
        {
            return bad("An indexer in the backup has a setting out of range.");
        }
        if ix.links.len() > MAX_INSTANCES {
            return bad("An indexer lists too many links.");
        }
        let Some(row) = here.iter().find(|r| r.name.to_lowercase() == ix.name.to_lowercase()) else {
            skipped.push(ix.name);
            continue;
        };
        let mut links = Vec::new();
        let mut used = HashSet::new();
        for l in ix.links.iter() {
            if l.categories.len() > 64
                || l.categories.iter().any(|c| *c == 0 || *c > 999_999)
                || !(0..=1000).contains(&l.min_seeders)
                || l.priority.is_some_and(|p| !(1..=50).contains(&p))
                || l.tags.len() > 10
                || l.tags.iter().any(|t| {
                    t.is_empty()
                        || t.len() > 32
                        || !t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
            {
                return bad("A link in the backup has a setting out of range.");
            }
            let wanted = l.instance.trim().to_lowercase();
            match instances
                .iter()
                .find(|r| r.name.to_lowercase() == wanted && ArrKind::parse(&r.kind) == Some(l.instance_kind))
            {
                Some(inst) if used.insert(inst.id) => links.push((inst.id, l.clone_link())),
                Some(_) => return bad("An indexer lists the same instance twice."),
                None => links_skipped += 1,
            }
        }
        planned.push(PlannedIndexer { id: row.id, name: row.name.clone(), backup: ix, links });
    }
    Ok((planned, skipped, links_skipped))
}

impl BackupLink {
    fn clone_link(&self) -> Self {
        Self {
            instance: self.instance.clone(),
            instance_kind: self.instance_kind,
            enabled: self.enabled,
            categories: self.categories.clone(),
            enable_rss: self.enable_rss,
            enable_auto: self.enable_auto,
            enable_interactive: self.enable_interactive,
            min_seeders: self.min_seeders,
            priority: self.priority,
            tags: self.tags.clone(),
            titles_expand: self.titles_expand,
        }
    }
}

/// Apply a configuration backup to this predatarr. Targets are matched by name and
/// replaced; instances are matched by name and kind and get the backed-up settings
/// and assignments. Nothing is deleted, and no API key or URL in use changes: an index
/// sync keeps its level, and only one that is off takes the saved address.
#[utoipa::path(
    post, path = "/api/v1/backup/config", tag = "backup", params(RestoreQuery), request_body = ConfigBackup,
    responses((status = 200, body = RestoreReport), (status = 400, body = ErrorBody)),
)]
pub async fn restore_config(
    State(st): State<AppState>,
    principal: Principal,
    Query(q): Query<RestoreQuery>,
    ApiJson(mut backup): ApiJson<ConfigBackup>,
) -> Result<Json<RestoreReport>, ApiError> {
    let secrets = backup.secrets.take().unwrap_or_default();
    transfer::check_secrets(&secrets)?;
    let mut extra = Extra {
        providers: std::mem::take(&mut backup.usenet_providers),
        channels: std::mem::take(&mut backup.notify_channels),
        retention: backup.retention.take(),
        schedule: backup.snapshot_schedule.take(),
        stream: backup.stream_settings.take(),
        update_check: backup.update_check.take(),
    };
    extra.validate()?;
    if let Some(s) = &extra.stream {
        // The per-user and total pair against what is set here, now, as the apply will: checked
        // only after the transactional part, a dry run passed and the real restore stopped half
        // way with targets and instances already written.
        s.limits(crate::db::usenet::stream_limits(&st.db).await?)?;
    }
    let more_settings = More::take(&mut backup)?;
    let settings = match &backup.discovery_settings {
        Some(patch) => Some(
            st.discover
                .settings()
                .await?
                .patched(&DiscoverySettings::without_retired(patch))
                .map_err(ApiError::invalid)?,
        ),
        None => None,
    };
    let rules_ignored = backup.discovery_rules.len();
    let existing = db::list_instances(&st.db).await?;
    let with_bazarr: HashSet<i64> = crate::db::bazarr::instance_ids(&st.db).await?.into_iter().collect();
    let syncing: HashSet<i64> = idb::list_sync(&st.db)
        .await?
        .into_iter()
        .filter(|r| Level::parse(&r.level) != Level::Off)
        .map(|r| r.instance_id)
        .collect();
    let indexers_here = idb::list(&st.db).await?;
    let actor = principal.actor();
    // Everything is checked before anything is created: a copy goes through the whole plan first.
    let copy: ConfigBackup = serde_json::from_value(serde_json::to_value(&backup).map_err(ApiError::internal)?)
        .map_err(ApiError::internal)?;
    plan(copy, &existing, &with_bazarr, &syncing, &indexers_here)?;
    // What the restore would leave here, within the caps the install keeps: refused before
    // anything is written, not half way by an insert.
    let would = transfer::create_missing(
        &st,
        &backup.instances,
        &backup.indexers,
        &existing,
        &indexers_here,
        &secrets,
        true,
        &actor,
    )
    .await?;
    let targets_here = db::list_targets(&st.db).await?;
    let new_targets = backup
        .targets
        .iter()
        .filter(|t| !targets_here.iter().any(|h| h.name.eq_ignore_ascii_case(t.definition.name.trim())))
        .count();
    if targets_here.len() + new_targets > MAX_TARGETS
        || existing.len() + would.instance_names.len() > MAX_INSTANCES
        || indexers_here.len() + would.indexer_names.len() > MAX_INDEXERS
    {
        return Err(ApiError::invalid(
            "With this backup predatarr would hold more than 200 targets, 50 instances or 200 indexers.",
        ));
    }
    let created = transfer::create_missing(
        &st,
        &backup.instances,
        &backup.indexers,
        &existing,
        &indexers_here,
        &secrets,
        q.dry_run,
        &actor,
    )
    .await?;
    // Instances made here are started however the rest ends (an error, the time limit, a client
    // that goes away): committed, they must not sit unsynced until a restart.
    let _start = StartCreated { st: st.clone(), ids: created.instances.iter().map(|(id, _)| *id).collect() };
    let (existing, indexers_here) = if created.instances.is_empty() && created.indexer_names.is_empty() || q.dry_run {
        (existing, indexers_here)
    } else {
        (db::list_instances(&st.db).await?, idb::list(&st.db).await?)
    };
    let plan = plan(backup, &existing, &with_bazarr, &syncing, &indexers_here)?;

    let current: HashMap<String, i64> =
        db::list_targets(&st.db).await?.into_iter().map(|t| (t.name.to_lowercase(), t.id)).collect();
    let mut report = RestoreReport {
        dry_run: q.dry_run,
        targets_created: vec![],
        targets_updated: vec![],
        instances_restored: plan.instances.iter().map(|i| i.name.clone()).collect(),
        instances_skipped: plan.skipped.clone(),
        discovery_settings_restored: settings.is_some(),
        bazarr_not_connected: plan.bazarr_missing.clone(),
        discovery_rules_ignored: rules_ignored,
        indexers_restored: plan.indexers.iter().map(|i| i.name.clone()).collect(),
        indexers_skipped: plan.indexers_skipped.clone(),
        links_skipped: plan.links_skipped,
        indexer_sync_left_off: plan.sync_left_off.clone(),
        title_aliases_restored: 0,
        title_aliases_skipped: plan.title_aliases_no_instance,
        instances_created: created.instance_names.clone(),
        indexers_created: created.indexer_names.clone(),
        usenet_providers_restored: vec![],
        usenet_providers_created: vec![],
        notify_channels_restored: vec![],
        notify_channels_skipped: vec![],
        settings_restored: vec![],
        secrets_needed: created.needed.clone(),
        clients_restored: vec![],
        clients_skipped: vec![],
        download_clients_restored: vec![],
        download_clients_skipped: vec![],
        series_ignores_restored: 0,
        series_ignores_skipped: 0,
        original_languages_restored: 0,
        original_languages_skipped: 0,
        audio_languages_restored: 0,
        audio_languages_skipped: 0,
    };
    if q.dry_run {
        // What a key creates is listed as created, not as left out.
        let made = |n: &String| {
            created.instance_names.iter().chain(&created.indexer_names).any(|c| c.eq_ignore_ascii_case(n.trim()))
        };
        report.instances_skipped.retain(|n| !made(n));
        report.indexers_skipped.retain(|n| !made(n));
    }
    for (name, _) in &plan.targets {
        if current.contains_key(&name.to_lowercase()) {
            report.targets_updated.push(name.clone());
        } else {
            report.targets_created.push(name.clone());
        }
    }
    let report = if q.dry_run {
        report
    } else {
        // On its own task: the time limit, or a client that goes away, drops the handler where it
        // stands, and a restore must still end with the reloads that follow its commit.
        let task = apply(st.clone(), plan, settings, actor.clone(), report).in_current_span();
        tokio::spawn(task).await??
    };
    let more = transfer::apply_extra(&st, &extra, &secrets, q.dry_run, &actor).await?;
    let mut report = report;
    report.usenet_providers_restored = more.providers_restored;
    report.usenet_providers_created = more.providers_created;
    report.notify_channels_restored = more.channels_restored;
    report.notify_channels_skipped = more.channels_skipped;
    report.settings_restored = more.settings_restored.into_iter().map(str::to_owned).collect();
    report.secrets_needed.extend(more.needed);
    let rest = more_settings.apply(&st, &existing, &indexers_here, q.dry_run, &actor).await?;
    report.clients_restored = rest.clients_restored;
    report.clients_skipped = rest.clients_skipped;
    report.download_clients_restored = rest.download_clients_restored;
    report.download_clients_skipped = rest.download_clients_skipped;
    report.secrets_needed.extend(rest.needed);
    report.series_ignores_restored = rest.series_ignores_restored;
    report.series_ignores_skipped = rest.series_ignores_skipped;
    report.original_languages_restored = rest.originals_restored;
    report.original_languages_skipped = rest.originals_skipped;
    report.audio_languages_restored = rest.audio_restored;
    report.audio_languages_skipped = rest.audio_skipped;
    report.settings_restored.extend(rest.settings_restored.into_iter().map(str::to_owned));
    // `_start` starts the created instances here, once they hold their restored settings.
    Ok(Json(report))
}

/// Starts the instances a restore created when it goes out of scope.
struct StartCreated {
    st: AppState,
    ids: Vec<i64>,
}

impl Drop for StartCreated {
    fn drop(&mut self) {
        for id in &self.ids {
            self.st.hunt.start(*id);
            crate::filter::instance_changed(*id);
        }
        if !self.ids.is_empty() {
            crate::titles::changed();
        }
    }
}

/// Write a validated restore in one transaction, so that a failure part way changes nothing, then
/// reload what depends on it.
async fn apply(
    st: AppState,
    plan: Plan,
    settings: Option<DiscoverySettings>,
    actor: String,
    mut report: RestoreReport,
) -> Result<RestoreReport, ApiError> {
    let now = crate::now();
    let mut tx = crate::db::begin_write(&st.db).await?;
    // Read again under the write lock: the targets may have changed since the report was drawn up.
    let mut ids: HashMap<String, i64> =
        db::list_targets(&mut *tx).await?.into_iter().map(|t| (t.name.to_lowercase(), t.id)).collect();
    (report.targets_created, report.targets_updated, report.indexer_sync_left_off) = (vec![], vec![], vec![]);
    for (name, json) in &plan.targets {
        match ids.get(&name.to_lowercase()) {
            Some(&id) => {
                if !matches!(db::update_target_in(&mut tx, id, name, json, now).await?, db::Update::Done) {
                    return Err(ApiError::internal("a restored target's name is taken"));
                }
                report.targets_updated.push(name.clone());
            }
            None => {
                let id = db::insert_target(&mut *tx, name, json, now).await?.ok_or(ApiError::INTERNAL)?;
                ids.insert(name.to_lowercase(), id);
                report.targets_created.push(name.clone());
            }
        }
    }
    let id_of = |name: &Option<String>| name.as_ref().and_then(|n| ids.get(&n.to_lowercase()).copied());
    for inst in &plan.instances {
        let mut row = db::get_instance(&mut *tx, inst.id).await?.ok_or(ApiError::NOT_FOUND)?;
        row.settings_json = inst.settings_json.clone();
        db::update_instance(&mut *tx, &row, now).await?;
        let mut rows: Vec<AssignmentRow> = inst
            .overrides
            .iter()
            .map(|(tag, series_type, target)| AssignmentRow {
                arr_tag_id: Some(*tag),
                series_type: series_type.map(|t| t.as_str().to_owned()),
                target_id: id_of(target),
            })
            .collect();
        rows.extend(inst.type_defaults.iter().map(|(series_type, target)| AssignmentRow {
            arr_tag_id: None,
            series_type: Some(series_type.as_str().to_owned()),
            target_id: id_of(target),
        }));
        rows.push(AssignmentRow { arr_tag_id: None, series_type: None, target_id: id_of(&inst.default_target) });
        db::set_assignments_in(&mut tx, inst.id, &rows).await?;
        if let Some(sync) = &inst.sync {
            // The level never changes: a restore never starts writing to an instance by itself, and
            // a sync that is on here keeps running with its own address, as a restore changes no URL
            // (the next sync would take the backup's to the *arr). Read again under the write lock,
            // as the report must say what was done.
            let running = idb::get_sync(&mut *tx, inst.id).await?.filter(|r| Level::parse(&r.level) != Level::Off);
            let (level, proxy_url) = match running {
                Some(r) => (Level::parse(&r.level), r.proxy_url),
                None => {
                    if sync.level != SyncLevel::Off {
                        report.indexer_sync_left_off.push(inst.name.clone());
                    }
                    (Level::Off, sync.proxy_url.clone())
                }
            };
            idb::put_sync(
                &mut *tx,
                inst.id,
                level.as_str(),
                proxy_url.as_deref(),
                sync.drift_check_hours,
                sync.purge_before_hunt,
                now,
            )
            .await?;
        }
    }
    for ix in &plan.indexers {
        let row = idb::get(&mut *tx, ix.id).await?.ok_or(ApiError::NOT_FOUND)?;
        let b = &ix.backup;
        // Connection details (URL, API path, protocol, key, proxy) are never restored.
        let new = idb::NewIndexer {
            name: &row.name,
            protocol: &row.protocol,
            base_url: &row.base_url,
            api_path: &row.api_path,
            allow_http: row.allow_http,
            enabled: b.enabled,
            priority: b.priority,
            timeout_s: b.timeout_s,
            queries_per_day: b.queries_per_day,
            grabs_per_day: b.grabs_per_day,
            min_interval_ms: b.min_interval_ms,
            max_concurrent: b.max_concurrent,
            rss_prefetch_minutes: b.rss_prefetch_minutes,
            cache_max_age_minutes: b.cache_max_age_minutes,
            ignores_ids: b.ignores_ids,
        };
        idb::update_in(&mut tx, row.id, &new, None, false, now).await?;
        for (instance_id, l) in &ix.links {
            let mut cats = l.categories.clone();
            cats.sort_unstable();
            cats.dedup();
            let mut tags = l.tags.clone();
            tags.sort();
            tags.dedup();
            let (categories_json, tags_json) = (
                serde_json::to_string(&cats).map_err(ApiError::internal)?,
                serde_json::to_string(&tags).map_err(ApiError::internal)?,
            );
            let settings = idb::LinkSettings {
                enabled: l.enabled,
                categories_json: &categories_json,
                enable_rss: l.enable_rss,
                enable_auto: l.enable_auto,
                enable_interactive: l.enable_interactive,
                min_seeders: l.min_seeders,
                priority: l.priority,
                tags_json: &tags_json,
                titles_expand: l.titles_expand,
            };
            idb::put_link(&mut *tx, row.id, *instance_id, &settings, now).await?;
        }
    }
    // Each library is read once, not once per alias.
    let mut libraries: HashMap<(i64, &str), tdb::MediaMatcher> = HashMap::new();
    for (instance_id, a) in &plan.title_aliases {
        let library = match libraries.entry((*instance_id, a.media_kind.as_str())) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(tdb::MediaMatcher::load(&mut *tx, *instance_id, &a.media_kind).await?),
        };
        match library.find((a.tvdb_id, a.tmdb_id, a.imdb_id), &a.item_title) {
            Some(media) if tdb::put_manual(&mut tx, media, &a.alias, a.blocked, now).await? => {
                report.title_aliases_restored += 1;
            }
            _ => report.title_aliases_skipped += 1,
        }
    }
    if let Some(next) = &settings {
        disc_db::put_settings(&mut *tx, &serde_json::to_string(next).map_err(ApiError::internal)?).await?;
    }
    audit(
        &mut *tx,
        now,
        &actor,
        "config_restored",
        None,
        json!({
            "targets": plan.targets.len(),
            "instances": report.instances_restored.len(),
            "indexers": report.indexers_restored.len(),
            "discovery_settings": report.discovery_settings_restored,
        }),
    )
    .await?;
    // Changed targets alter the findings of every instance that uses them, not only restored ones.
    let mut affected: HashSet<i64> = plan.instances.iter().map(|i| i.id).collect();
    for (name, _) in &plan.targets {
        if let Some(&id) = ids.get(&name.to_lowercase()) {
            affected.extend(db::target_users(&mut *tx, id).await?);
        }
    }
    tx.commit().await?;

    crate::titles::changed();
    crate::filter::changed();
    if settings.is_some() {
        st.discover.emit("settings", None);
        st.discover.trigger(crate::discover::Control::Wake);
    }
    // As after any other change: a sync that is on takes the restored indexers and links to its
    // instance a few seconds later; one that is off writes nothing.
    st.indexers.request_sync();
    for inst in &plan.instances {
        st.hunt.send(inst.id, crate::hunt::Control::Reload);
    }
    // Evaluating waits for each instance's lock, which a sync holds for as long as it runs: the
    // answer does not wait for it. The new findings reach every open GUI as item.updated.
    let hunt = st.hunt.clone();
    let evaluate = async move {
        for id in affected {
            if let Err(e) = hunt.evaluate(id).await {
                tracing::error!(instance = id, error = %e, "evaluating after a restore failed");
            }
        }
    };
    tokio::spawn(evaluate.in_current_span());
    Ok(report)
}

/// Download a consistent snapshot of the SQLite database. It excludes sessions,
/// predatarr API keys and the indexer cache; the *arr API keys in it are encrypted
/// under the secret key file, so a restore needs that file too.
#[utoipa::path(
    get, path = "/api/v1/backup/database", tag = "backup",
    responses((status = 200, content_type = "application/octet-stream", description = "A SQLite database file")),
)]
pub async fn download_database(State(st): State<AppState>, principal: Principal) -> Result<Response, ApiError> {
    principal.deny_read_only()?;
    let one_at_a_time = backup::SNAPSHOT.lock().await;
    let dir = st.cfg.data_dir.join(TMP_DIR);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(ApiError::internal)?;
    // `mode` above only applies to a directory it creates.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(ApiError::internal)?;
    // Leftovers from a crash between creating a snapshot and unlinking it.
    for entry in std::fs::read_dir(&dir).map_err(ApiError::internal)?.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
    let path = dir.join(format!("{}.db", random_token()));
    // Owner-only from the start: `VACUUM INTO` would create it with the umask's mode.
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(ApiError::internal)?;
    // On a task of its own: a request that times out mid-way would otherwise leave the copy on
    // disk before its sessions and keys were deleted. The task finishes and unlinks it either way.
    let db = st.db.clone();
    let file = tokio::spawn(async move {
        // The task, not the request, holds the lock: the next download's sweep of leftovers must
        // not delete this copy while it is still being made.
        let _held = one_at_a_time;
        let result = backup::snapshot_to(&db, &path).await.map_err(ApiError::from);
        let file = match result {
            Ok(()) => tokio::fs::File::open(&path).await.map_err(ApiError::internal),
            Err(e) => Err(e),
        };
        // Unlinked once open: the stream keeps the data, nothing is left on disk afterwards.
        let _ = tokio::fs::remove_file(&path).await;
        file
    })
    .in_current_span()
    .await??;
    let size = file.metadata().await.map_err(ApiError::internal)?.len();

    audit(&st.db, crate::now(), &principal.actor(), "database_downloaded", None, json!({ "bytes": size })).await?;
    send_file(file, size, &format!("predatarr-{}.db", crate::now()))
}

/// `file` as an attachment called `name`, streamed in chunks.
fn send_file(file: tokio::fs::File, size: u64, name: &str) -> Result<Response, ApiError> {
    let stream = futures_util::stream::unfold(file, |mut file| async move {
        let mut buf = vec![0u8; CHUNK];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(buf), file))
            }
            Err(e) => Some((Err(e), file)),
        }
    });
    Response::builder()
        .header(CONTENT_TYPE, "application/octet-stream")
        .header(CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))
        .header("content-length", size)
        .body(Body::from_stream(stream))
        .map_err(ApiError::internal)
}

#[derive(Serialize, ToSchema)]
pub struct SnapshotSchedule {
    pub settings: Schedule,
    /// Where the snapshots are written, inside the container.
    pub dir: String,
    /// When the next scheduled snapshot is written (Unix seconds); a time already past means at
    /// once. `null` while the schedule is off.
    pub next_run_at: Option<i64>,
    /// A snapshot is being written now.
    pub running: bool,
    /// When the last stored snapshot was started, by the schedule or by hand.
    pub last_run_at: Option<i64>,
    /// When the last stored snapshot that worked finished.
    pub last_ok_at: Option<i64>,
    /// Why the last one failed: `disk_full` or `failed` (details are in the log). `null` when it
    /// worked.
    pub last_error: Option<String>,
    pub last_bytes: Option<i64>,
    /// The snapshots in the directory, newest first.
    pub snapshots: Vec<Stored>,
}

async fn schedule_out(st: &AppState) -> Result<SnapshotSchedule, ApiError> {
    let state = backup::State::load(&st.db).await?;
    let now = crate::now();
    let data_dir = st.cfg.data_dir.clone();
    let snapshots = tokio::task::spawn_blocking(move || backup::list(&data_dir)).await?.map_err(ApiError::internal)?;
    Ok(SnapshotSchedule {
        next_run_at: state.next_run(now),
        running: backup::running(),
        dir: backup::dir(&st.cfg.data_dir).display().to_string(),
        settings: state.schedule,
        last_run_at: state.last_run_at,
        last_ok_at: state.last_ok_at,
        last_error: state.last_error,
        last_bytes: state.last_bytes,
        snapshots,
    })
}

/// The snapshot schedule, what the last snapshot did and the snapshots kept.
#[utoipa::path(
    get, path = "/api/v1/backup/schedule", tag = "backup", responses((status = 200, body = SnapshotSchedule)),
)]
pub async fn get_schedule(State(st): State<AppState>, _: Principal) -> Result<Json<SnapshotSchedule>, ApiError> {
    Ok(Json(schedule_out(&st).await?))
}

/// Replace the snapshot schedule (a field left out takes its default). The schedule counts from
/// now; snapshots the new settings no longer keep go after the next snapshot.
#[utoipa::path(
    put, path = "/api/v1/backup/schedule", tag = "backup", request_body = Schedule,
    responses((status = 200, body = SnapshotSchedule), (status = 400, body = ErrorBody)),
)]
pub async fn put_schedule(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(mut next): ApiJson<Schedule>,
) -> Result<Json<SnapshotSchedule>, ApiError> {
    next.validate().map_err(ApiError::invalid)?;
    next.cron = next.cron.trim().to_owned();
    let now = crate::now();
    backup::save(&st.db, &next, now).await?;
    audit(&st.db, now, &principal.actor(), "snapshot_schedule_changed", None, json!(next)).await?;
    Ok(Json(schedule_out(&st).await?))
}

/// Write a snapshot into the backups directory now, then delete what the settings no longer keep.
/// Runs in the background: the schedule reports when it is done.
#[utoipa::path(
    post, path = "/api/v1/backup/snapshots", tag = "backup",
    responses((status = 202, body = SnapshotSchedule), (status = 409, body = ErrorBody)),
)]
pub async fn take_snapshot(
    State(st): State<AppState>,
    principal: Principal,
) -> Result<(StatusCode, Json<SnapshotSchedule>), ApiError> {
    let Some(running) = backup::begin() else {
        return Err(ApiError::new(StatusCode::CONFLICT, "snapshot_running", "A snapshot is already being written."));
    };
    audit(&st.db, crate::now(), &principal.actor(), "snapshot_started", None, json!({})).await?;
    let (db, data_dir) = (st.db.clone(), st.cfg.data_dir.clone());
    // On its own task: it outlives the request, and the result lands in the schedule's state.
    tokio::spawn(async move { backup::run(&db, &data_dir, running).await }.in_current_span());
    Ok((StatusCode::ACCEPTED, Json(schedule_out(&st).await?)))
}

const NO_SNAPSHOT: ApiError = ApiError::new(StatusCode::NOT_FOUND, "not_found", "There is no such snapshot.");

/// Download a stored snapshot.
#[utoipa::path(
    get, path = "/api/v1/backup/snapshots/{name}", tag = "backup", params(("name" = String, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", description = "A SQLite database file"),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn download_snapshot(
    State(st): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    principal.deny_read_only()?;
    let path = backup::path_of(&st.cfg.data_dir, &name).ok_or(NO_SNAPSHOT)?;
    let file = tokio::fs::File::open(&path).await.map_err(|_| NO_SNAPSHOT)?;
    let size = file.metadata().await.map_err(ApiError::internal)?.len();
    audit(&st.db, crate::now(), &principal.actor(), "snapshot_downloaded", Some(&name), json!({ "bytes": size }))
        .await?;
    send_file(file, size, &name)
}

/// Delete a stored snapshot.
#[utoipa::path(
    delete, path = "/api/v1/backup/snapshots/{name}", tag = "backup", params(("name" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn delete_snapshot(
    State(st): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Not while one is written: its rotation could be deleting the same file.
    let Some(_running) = backup::begin() else {
        return Err(ApiError::new(StatusCode::CONFLICT, "snapshot_running", "A snapshot is being written."));
    };
    let path = backup::path_of(&st.cfg.data_dir, &name).ok_or(NO_SNAPSHOT)?;
    std::fs::remove_file(&path).map_err(ApiError::internal)?;
    audit(&st.db, crate::now(), &principal.actor(), "snapshot_deleted", Some(&name), json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}
