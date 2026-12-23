//! The parts of a configuration restore beyond the original one (docs/specs/config-transfer.md):
//! Usenet providers, notification channels, data retention, the snapshot schedule and the stream
//! settings, and creating what is missing here from secrets typed at restore time.
//!
//! The export never holds a secret. A restore that should create a missing instance, indexer or
//! Usenet provider takes its API key or password in `secrets`, which only ever travels in the
//! restore request, is never stored in the file, and is never echoed back.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::backup::{BackupIndexer, BackupInstance};
use super::instances::{url_error, validate_key};
use crate::arr::{ArrKind, validate_base_url};
use crate::backup::Schedule;
use crate::db::auth::audit;
use crate::db::indexers::{self as idb, IndexerRow, NewIndexer};
use crate::db::library::{self as lib, InstanceRow, NewInstance};
use crate::db::notify as ndb;
use crate::db::usenet::{self as udb, NewProvider};
use crate::http::{ApiError, AppState};
use crate::notify::Kind;
use crate::retention::Retention;
use crate::settings::InstanceSettings;
use crate::usenet::provider as check;

/// Secrets one restore may carry per kind.
const MAX_SECRETS: usize = 200;
const MAX_SECRET: usize = 512;
const MAX_PROVIDERS: usize = 50;
const MAX_CHANNELS: usize = 20;

/// A Usenet provider without its password and CA.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupProvider {
    /// Restore matches an existing provider by this name.
    pub name: String,
    pub host: String,
    pub port: i64,
    pub username: String,
    pub max_connections: i64,
    pub pipeline_depth: i64,
    /// 0 = primary, 1 = backup.
    pub priority: i64,
    pub enabled: bool,
    /// Gigabytes per period, 0 = no quota; absent (older backups) keeps the quota here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_gb: Option<i64>,
    /// Days of the quota's period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_days: Option<i64>,
    /// Days of posts the provider keeps, 0 = not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<i64>,
    /// The last day the paid account works (`YYYY-MM-DD`). Absent keeps the date set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_ends_on: Option<String>,
}

/// A notification channel without its address, token, password or recipients.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupChannel {
    /// Restore matches an existing channel by this name and kind, and sets its events and switch.
    pub name: String,
    pub kind: String,
    pub events: Vec<Kind>,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupStreamSettings {
    pub convert_video: bool,
    /// The settings below are absent in older backups: what is set here stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grab_check: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_http: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_per_user: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_total: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_idle_s: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_detach_s: Option<i64>,
    /// Megabits per second, 0 = no cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_limit_mbps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serve_limit_mbps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_check_days: Option<i64>,
}

impl BackupStreamSettings {
    /// The limits this file asks for on top of `now`, checked against the ranges of
    /// `PATCH /usenet/settings`.
    pub fn limits(&self, now: udb::StreamLimits) -> Result<udb::StreamLimits, ApiError> {
        let mut l = now;
        for (new, field, lo, hi) in [
            (self.stream_per_user, &mut l.per_user, 1, 10),
            (self.stream_total, &mut l.total, 1, 32),
            (self.stream_idle_s, &mut l.idle_s, 30, 3600),
            (self.stream_detach_s, &mut l.detach_s, 5, 300),
            (self.download_limit_mbps, &mut l.download_mbps, 0, 100_000),
            (self.serve_limit_mbps, &mut l.serve_mbps, 0, 100_000),
            (self.library_check_days, &mut l.library_check_days, 0, 365),
        ] {
            if let Some(v) = new {
                if !(lo..=hi).contains(&v) {
                    return Err(ApiError::invalid("A stream limit or cap in the backup is outside its range."));
                }
                *field = v;
            }
        }
        if l.per_user > l.total {
            return Err(ApiError::invalid("One user cannot have more streams than the server allows in all."));
        }
        Ok(l)
    }
}

/// Secrets for what is missing here, by name. Only in a restore request; an export never has it.
#[derive(Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreSecrets {
    /// Instance name → its *arr API key: the instance is created.
    #[serde(default)]
    pub instance_keys: BTreeMap<String, String>,
    /// Indexer name → its API key: the indexer is created (without a proxy).
    #[serde(default)]
    pub indexer_keys: BTreeMap<String, String>,
    /// Usenet provider name → its password: the provider is created.
    #[serde(default)]
    pub usenet_passwords: BTreeMap<String, String>,
}

impl std::fmt::Debug for RestoreSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RestoreSecrets(…)")
    }
}

/// Something in the file that is missing here and needs a secret to be created.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NeededSecret {
    /// `instance` (an API key), `indexer` (an API key) or `usenet_provider` (a password).
    pub kind: &'static str,
    pub name: String,
}

/// What this module did, or would do in a dry run.
#[derive(Default)]
pub struct Created {
    pub instances: Vec<(i64, String)>,
    pub instance_names: Vec<String>,
    pub indexer_names: Vec<String>,
    pub needed: Vec<NeededSecret>,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn secret<'a>(map: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    map.iter().find(|(k, _)| same(k, name)).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

pub fn check_secrets(s: &RestoreSecrets) -> Result<(), ApiError> {
    for map in [&s.instance_keys, &s.indexer_keys, &s.usenet_passwords] {
        if map.len() > MAX_SECRETS || map.iter().any(|(k, v)| k.len() > 64 || v.len() > MAX_SECRET) {
            return Err(ApiError::invalid("The restore carries too many or too long secrets."));
        }
    }
    Ok(())
}

/// Creates the instances and indexers the file has and this predatarr lacks, where `secrets` holds
/// their key; lists the others. A dry run checks the same and creates nothing.
#[allow(clippy::too_many_arguments)]
pub async fn create_missing(
    st: &AppState,
    instances: &[BackupInstance],
    indexers: &[BackupIndexer],
    existing: &[InstanceRow],
    indexers_here: &[IndexerRow],
    secrets: &RestoreSecrets,
    dry_run: bool,
    actor: &str,
) -> Result<Created, ApiError> {
    let mut out = Created::default();
    let now = crate::now();
    let mut seen = HashSet::new();
    for inst in instances {
        let here = existing.iter().any(|r| same(&r.name, &inst.name) && ArrKind::parse(&r.kind) == Some(inst.kind));
        if here || !seen.insert(inst.name.trim().to_lowercase()) {
            continue;
        }
        let Some(key) = secret(&secrets.instance_keys, &inst.name) else {
            out.needed.push(NeededSecret { kind: "instance", name: inst.name.clone() });
            continue;
        };
        let name = inst.name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(ApiError::invalid("An instance name in the backup is not valid."));
        }
        // The backup was taken from a working instance: plain http there was allowed on purpose.
        let allow_http = inst.base_url.trim_start().to_ascii_lowercase().starts_with("http://");
        let url = validate_base_url(&inst.base_url, allow_http).map_err(url_error)?;
        validate_key(key)?;
        out.instance_names.push(name.to_owned());
        if dry_run {
            continue;
        }
        let settings_json = serde_json::to_string(&InstanceSettings::default()).map_err(ApiError::internal)?;
        let new = NewInstance {
            kind: inst.kind.as_str(),
            name,
            base_url: url.as_str(),
            allow_http,
            enabled: true,
            settings_json: &settings_json,
        };
        let id = lib::insert_instance(&st.db, &new, |id| st.key.encrypt(key.as_bytes(), &lib::api_key_aad(id)), now)
            .await?
            .ok_or_else(|| ApiError::invalid("An instance in the backup has a name that is taken here."))?;
        audit(
            &st.db,
            now,
            actor,
            "instance_created",
            Some(&format!("instance:{id}")),
            serde_json::json!({ "name": name, "by": "restore" }),
        )
        .await?;
        out.instances.push((id, name.to_owned()));
    }
    for ix in indexers {
        if indexers_here.iter().any(|r| same(&r.name, &ix.name)) {
            continue;
        }
        let Some(key) = secret(&secrets.indexer_keys, &ix.name) else {
            out.needed.push(NeededSecret { kind: "indexer", name: ix.name.clone() });
            continue;
        };
        let url = validate_base_url(&ix.base_url, ix.allow_http).map_err(url_error)?;
        validate_key(key)?;
        if ix.api_path.is_empty() || ix.api_path.len() > 128 || !ix.api_path.starts_with('/') {
            return Err(ApiError::invalid("An indexer's API path in the backup is not valid."));
        }
        out.indexer_names.push(ix.name.trim().to_owned());
        if dry_run {
            continue;
        }
        let protocol = serde_json::to_value(ix.protocol)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or(ApiError::INTERNAL)?;
        // The backed-up settings come with the restore that follows; these only make a valid row.
        let new = NewIndexer {
            name: ix.name.trim(),
            protocol: &protocol,
            base_url: url.as_str(),
            api_path: &ix.api_path,
            allow_http: ix.allow_http,
            enabled: ix.enabled,
            priority: ix.priority,
            timeout_s: ix.timeout_s,
            queries_per_day: ix.queries_per_day,
            grabs_per_day: ix.grabs_per_day,
            min_interval_ms: ix.min_interval_ms,
            max_concurrent: ix.max_concurrent,
            rss_prefetch_minutes: ix.rss_prefetch_minutes,
            ignores_ids: ix.ignores_ids,
            cache_max_age_minutes: ix.cache_max_age_minutes,
        };
        let id = idb::insert(&st.db, &new, |id| st.key.encrypt(key.as_bytes(), &idb::api_key_aad(id)), now)
            .await?
            .ok_or(ApiError::invalid("The backup would hold more indexers than predatarr keeps."))?;
        audit(
            &st.db,
            now,
            actor,
            "indexer_created",
            Some(&format!("indexer:{id}")),
            serde_json::json!({ "name": ix.name, "by": "restore" }),
        )
        .await?;
    }
    Ok(out)
}

/// The sections beyond the original restore, checked.
pub struct Extra {
    pub providers: Vec<BackupProvider>,
    pub channels: Vec<BackupChannel>,
    pub retention: Option<Retention>,
    pub schedule: Option<Schedule>,
    pub stream: Option<BackupStreamSettings>,
}

impl Extra {
    pub fn validate(&mut self) -> Result<(), ApiError> {
        if self.providers.len() > MAX_PROVIDERS || self.channels.len() > MAX_CHANNELS {
            return Err(ApiError::invalid("The backup holds too many providers or channels."));
        }
        let mut names = HashSet::new();
        for p in &mut self.providers {
            p.name = check::name(&p.name).map_err(ApiError::invalid)?.to_owned();
            p.host = check::host(&p.host).map_err(ApiError::invalid)?.to_owned();
            check::port(p.port).map_err(ApiError::invalid)?;
            if !p.username.is_empty() {
                check::credential(&p.username, "user").map_err(ApiError::invalid)?;
            }
            if !(1..=100).contains(&p.max_connections)
                || !(1..=4).contains(&p.pipeline_depth)
                || !(0..=1).contains(&p.priority)
            {
                return Err(ApiError::invalid("A Usenet provider in the backup has a setting out of range."));
            }
            if p.quota_gb.is_some_and(|g| !(0..=1_000_000).contains(&g))
                || p.quota_days.is_some_and(|d| !(1..=366).contains(&d))
                || p.retention_days.is_some_and(|d| !(0..=20_000).contains(&d))
            {
                return Err(ApiError::invalid(
                    "A Usenet provider in the backup has a quota or retention out of range.",
                ));
            }
            if p.account_ends_on.as_deref().is_some_and(|d| crate::accounts::parse(d).is_none()) {
                return Err(ApiError::invalid("A Usenet provider's account end date in the backup is not valid."));
            }
            if !names.insert(p.name.to_lowercase()) {
                return Err(ApiError::invalid("A Usenet provider is listed twice."));
            }
        }
        if let Some(r) = &self.retention {
            r.validate().map_err(ApiError::invalid)?;
        }
        if let Some(s) = &self.schedule {
            s.validate().map_err(ApiError::invalid)?;
        }
        if let Some(s) = &self.stream {
            // Ranges only: the pair of per-user and total is checked against what is set here.
            s.limits(udb::StreamLimits { per_user: 1, total: 32, ..udb::StreamLimits::default() })?;
        }
        Ok(())
    }
}

/// What the extra sections did, or would do.
#[derive(Default)]
pub struct ExtraReport {
    pub providers_restored: Vec<String>,
    pub providers_created: Vec<String>,
    pub channels_restored: Vec<String>,
    pub channels_skipped: Vec<String>,
    pub settings_restored: Vec<&'static str>,
    pub needed: Vec<NeededSecret>,
}

/// Applies (or, in a dry run, only reports) the extra sections.
pub async fn apply_extra(
    st: &AppState,
    extra: &Extra,
    secrets: &RestoreSecrets,
    dry_run: bool,
    actor: &str,
) -> Result<ExtraReport, ApiError> {
    let mut out = ExtraReport::default();
    let now = crate::now();
    let providers = udb::list(&st.db).await?;
    let mut changed_providers = false;
    for p in &extra.providers {
        let fields = NewProvider {
            name: &p.name,
            host: &p.host,
            port: p.port,
            username: &p.username,
            max_connections: p.max_connections,
            pipeline_depth: p.pipeline_depth,
            priority: p.priority,
            enabled: p.enabled,
            ca_pem: None,
        };
        match providers.iter().find(|r| same(&r.name, &p.name)) {
            Some(row) => {
                out.providers_restored.push(p.name.clone());
                if !dry_run {
                    // The password stays, and with it all that says where it goes: the server, the
                    // user and an extra CA. Taken from the file, they would send it wherever the
                    // file names (`update_provider` asks for the password again for the same reason).
                    let keep = NewProvider {
                        host: &row.host,
                        port: row.port,
                        username: &row.username,
                        ca_pem: row.ca_pem.as_deref(),
                        ..fields
                    };
                    udb::update(&st.db, row.id, &keep, None, now).await?;
                    set_quota_if_changed(&st.db, row, p).await?;
                    changed_providers = true;
                }
            }
            None => match secret(&secrets.usenet_passwords, &p.name) {
                Some(password) => {
                    check::credential(password, "password").map_err(ApiError::invalid)?;
                    out.providers_created.push(p.name.clone());
                    if !dry_run {
                        let id = udb::insert(
                            &st.db,
                            &fields,
                            |id| st.key.encrypt(password.as_bytes(), &udb::password_aad(id)),
                            now,
                        )
                        .await?;
                        if let Some(row) = udb::get(&st.db, id).await? {
                            set_quota_if_changed(&st.db, &row, p).await?;
                        }
                        changed_providers = true;
                    }
                }
                None => out.needed.push(NeededSecret { kind: "usenet_provider", name: p.name.clone() }),
            },
        }
    }
    let channels = ndb::list(&st.db).await?;
    for c in &extra.channels {
        match channels.iter().find(|r| same(&r.name, &c.name) && r.kind == c.kind) {
            Some(row) => {
                out.channels_restored.push(c.name.clone());
                if !dry_run {
                    let mut events = c.events.clone();
                    events.dedup();
                    let events = serde_json::to_string(&events).map_err(ApiError::internal)?;
                    let keep = ndb::NewChannel {
                        name: &row.name,
                        kind: &row.kind,
                        summary: &row.summary,
                        events: &events,
                        enabled: c.enabled,
                        allow_http: row.allow_http,
                        proxy_id: row.proxy_id,
                    };
                    // The name is the row's own, so it cannot be taken.
                    let _ = ndb::update(&st.db, row.id, &keep, None, now).await?;
                }
            }
            // Its address is a secret the file does not have: add it in Settings.
            None => out.channels_skipped.push(c.name.clone()),
        }
    }
    if let Some(r) = &extra.retention {
        out.settings_restored.push("retention");
        if !dry_run {
            r.save(&st.db).await?;
        }
    }
    if let Some(s) = &extra.schedule {
        out.settings_restored.push("snapshot_schedule");
        if !dry_run {
            crate::backup::save(&st.db, s, now).await?;
        }
    }
    if let Some(s) = &extra.stream {
        out.settings_restored.push("stream_settings");
        if !dry_run {
            udb::set_convert_video(&st.db, s.convert_video).await?;
            if let Some(on) = s.grab_check {
                udb::set_grab_check(&st.db, on).await?;
            }
            if let Some(on) = s.cast_http {
                udb::set_cast_http(&st.db, on).await?;
            }
            let before = udb::stream_limits(&st.db).await?;
            let limits = s.limits(before)?;
            if limits != before {
                udb::set_stream_limits(&st.db, &limits).await?;
                if let Some(sessions) = st.streams.current().await {
                    super::stream::apply_limits(st, &sessions).await?;
                } else {
                    let bytes = u64::try_from(limits.serve_mbps).unwrap_or(0).saturating_mul(125_000);
                    st.streams.serve().set_rate(bytes);
                }
            }
        }
    }
    if !dry_run && changed_providers {
        // Running streams must not go on with providers that changed under them.
        st.streams.drop_all().await;
    }
    if !dry_run
        && !(out.providers_restored.is_empty()
            && out.providers_created.is_empty()
            && out.channels_restored.is_empty()
            && out.settings_restored.is_empty())
    {
        audit(
            &st.db,
            now,
            actor,
            "config_restored_extra",
            None,
            serde_json::json!({
                "providers": out.providers_restored.len() + out.providers_created.len(),
                "channels": out.channels_restored.len(),
                "settings": out.settings_restored,
            }),
        )
        .await?;
    }
    Ok(out)
}

pub async fn export_providers(st: &AppState) -> Result<Vec<BackupProvider>, ApiError> {
    Ok(udb::list(&st.db)
        .await?
        .into_iter()
        .map(|r| BackupProvider {
            name: r.name,
            host: r.host,
            port: r.port,
            username: r.username,
            max_connections: r.max_connections,
            pipeline_depth: r.pipeline_depth,
            priority: r.priority,
            enabled: r.enabled,
            quota_gb: Some(r.quota_gb),
            quota_days: Some(r.quota_days),
            retention_days: Some(r.retention_days),
            account_ends_on: r.account_ends_on.and_then(crate::accounts::format),
        })
        .collect())
}

pub async fn export_channels(st: &AppState) -> Result<Vec<BackupChannel>, ApiError> {
    Ok(ndb::list(&st.db)
        .await?
        .into_iter()
        .map(|r| BackupChannel {
            events: serde_json::from_str(&r.events).unwrap_or_default(),
            name: r.name,
            kind: r.kind,
            enabled: r.enabled,
        })
        .collect())
}

/// A quota's period starts over when it changes, so it is only written when the file's differs.
async fn set_quota_if_changed(
    db: &sqlx::SqlitePool,
    row: &udb::ProviderRow,
    p: &BackupProvider,
) -> Result<(), ApiError> {
    let (gb, days) = (p.quota_gb.unwrap_or(row.quota_gb), p.quota_days.unwrap_or(row.quota_days));
    if (gb, days) != (row.quota_gb, row.quota_days) {
        udb::set_quota(db, row.id, gb, days).await?;
    }
    if let Some(r) = p.retention_days.filter(|r| *r != row.retention_days) {
        udb::set_retention(db, row.id, r).await?;
    }
    if let Some(day) = p.account_ends_on.as_deref().and_then(crate::accounts::parse) {
        crate::accounts::set(db, crate::accounts::Account::Usenet, row.id, Some(day)).await?;
    }
    Ok(())
}
