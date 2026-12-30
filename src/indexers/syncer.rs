//! Applying index sync to an *arr instance (docs/specs/indexer-proxy.md §6.2): read what the
//! *arr has, plan, write, remember. Also the debounced and periodic triggers.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde::Serialize;
use serde_json::Value;

use super::service::Indexers;
use super::sync::{self, Action, Existing, Level, Plan, Spec};
use crate::arr::{ArrClient, ArrError, ArrKind, validate_base_url};
use crate::db::indexers as db;
use crate::db::library::{self as lib, InstanceRow};
use crate::hex;

const DEBOUNCE: Duration = Duration::from_secs(5);
const LOOP_TICK: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    NotFound,
    /// The `proxy_url` setting is missing or invalid.
    ProxyUrl,
    /// Sync level `off`.
    Off,
    /// More entries would be deleted than the guard allows without a confirmation.
    ConfirmRequired {
        deletes: usize,
    },
    Arr(&'static str),
    Internal,
}

impl From<sqlx::Error> for SyncError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "index sync storage failed");
        Self::Internal
    }
}

impl From<ArrError> for SyncError {
    fn from(e: ArrError) -> Self {
        tracing::warn!(error = %e, "index sync could not talk to the *arr");
        Self::Arr(e.code())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryResult {
    pub name: String,
    pub action: &'static str,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncResult {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    pub failed: usize,
    pub entries: Vec<EntryResult>,
}

pub struct Preview {
    pub level: Level,
    pub plan: Plan,
}

fn arr_client(ix: &Indexers, inst: &InstanceRow) -> Result<ArrClient, SyncError> {
    let kind = ArrKind::parse(&inst.kind).ok_or(SyncError::Internal)?;
    let base = validate_base_url(&inst.base_url, inst.allow_http).map_err(|_| SyncError::Internal)?;
    let plain = ix.key.decrypt(&inst.api_key_enc, &lib::api_key_aad(inst.id)).map_err(|_| SyncError::Internal)?;
    let key = String::from_utf8(plain.to_vec()).map_err(|_| SyncError::Internal)?;
    Ok(ArrClient::new(&ix.http, kind, base, key.into()))
}

/// `proxy_url`: http(s), no credentials or query; the base path stays.
pub fn valid_proxy_url(raw: &str) -> Option<String> {
    let url = validate_base_url(raw, true).ok()?;
    Some(url.as_str().trim_end_matches('/').to_owned())
}

struct Gathered {
    inst: InstanceRow,
    level: Level,
    prefix: String,
    desired: Vec<(Spec, String)>,
    pushed: HashMap<String, String>,
    actual: Vec<Existing>,
    /// The instance's tags: label → id.
    tags: HashMap<String, i64>,
    client: ArrClient,
}

/// An instance's proxy key with its version, both from one read of the stored row.
pub struct ProxyKey {
    pub key: String,
    pub version: String,
}

/// Identifies a stored proxy key without revealing it: changes whenever the key does.
fn key_version(key_enc: &[u8]) -> String {
    hex::encode(&crate::hash::Sha256::digest(key_enc)[..12])
}

impl Indexers {
    /// What the instance has and should have; each desired entry carries `key_version`.
    async fn gather(&self, instance_id: i64, key_version: &str) -> Result<Gathered, SyncError> {
        let inst = lib::get_instance(&self.db, instance_id).await?.ok_or(SyncError::NotFound)?;
        let kind = ArrKind::parse(&inst.kind).ok_or(SyncError::Internal)?;
        let settings = db::get_sync(&self.db, instance_id).await?;
        let level = settings.as_ref().map(|s| Level::parse(&s.level)).unwrap_or(Level::Off);
        let proxy_url =
            settings.and_then(|s| s.proxy_url).and_then(|u| valid_proxy_url(&u)).ok_or(SyncError::ProxyUrl)?;
        let prefix = format!("{proxy_url}/torznab/{instance_id}");
        let (mut torrent, mut usenet) = (Vec::new(), Vec::new());
        for link in db::links_for_instance(&self.db, instance_id).await? {
            if !link.enabled {
                continue;
            }
            let Some(ix) = db::get(&self.db, link.indexer_id).await?.filter(|i| i.enabled) else { continue };
            if !sync::serves(kind, &ix, &link) {
                continue;
            }
            if ix.protocol == "torrent" { torrent.push((ix, link)) } else { usenet.push((ix, link)) }
        }
        let mut desired = Vec::new();
        let mut pushed = HashMap::new();
        for (is_torrent, pairs) in [(true, &torrent), (false, &usenet)] {
            let Some(spec) = sync::combined_spec(kind, is_torrent, pairs, &prefix) else { continue };
            // Every link of the entry was stamped with the same hash; one that differs (a link
            // added since) makes the entry look stale, which pushes it again.
            let hashes: std::collections::BTreeSet<Option<&String>> =
                pairs.iter().map(|(_, l)| l.desired_hash.as_ref()).collect();
            if let [Some(h)] = hashes.into_iter().collect::<Vec<_>>()[..] {
                pushed.insert(spec.key.clone(), h.clone());
            }
            desired.push((spec, key_version.to_owned()));
        }
        let client = arr_client(self, &inst)?;
        let raw: Vec<Value> = client.get("/api/v3/indexer", &[]).await?;
        let tag_list: Vec<Value> = client.get("/api/v3/tag", &[]).await?;
        let tags: HashMap<String, i64> = tag_list
            .iter()
            .filter_map(|t| Some((t.get("label")?.as_str()?.to_owned(), t.get("id")?.as_i64()?)))
            .collect();
        let labels: HashMap<i64, String> = tags.iter().map(|(l, i)| (*i, l.clone())).collect();
        let actual = raw
            .into_iter()
            .filter_map(Existing::from_raw)
            .map(|mut e| {
                e.label_tags(&labels);
                e
            })
            .collect();
        Ok(Gathered { inst, level, prefix, desired, pushed, actual, tags, client })
    }

    /// What a sync would do. At level `off` it shows what `full` would do.
    pub async fn sync_preview(&self, instance_id: i64) -> Result<Preview, SyncError> {
        let key_version = self.proxy_key_version(instance_id).await?;
        let g = self.gather(instance_id, &key_version).await?;
        let level = if g.level == Level::Off { Level::Full } else { g.level };
        Ok(Preview { level: g.level, plan: sync::plan(level, &g.desired, &g.actual, &g.prefix, &g.pushed) })
    }

    pub async fn sync_apply(
        self: &Arc<Self>,
        instance_id: i64,
        confirm_deletes: bool,
    ) -> Result<SyncResult, SyncError> {
        let lock = {
            let mut locks = self.sync_locks.lock().unwrap_or_else(|e| e.into_inner());
            locks.entry(instance_id).or_default().clone()
        };
        let _guard = lock.lock().await;
        let result = self.sync_apply_locked(instance_id, confirm_deletes).await;
        let summary = match &result {
            Ok(r) => {
                serde_json::json!({ "created": r.created, "updated": r.updated, "deleted": r.deleted, "failed": r.failed })
            }
            Err(e) => serde_json::json!({ "error": format!("{e:?}") }),
        };
        let _ = db::record_sync_run(&self.db, instance_id, &summary.to_string(), crate::now()).await;
        result
    }

    async fn sync_apply_locked(&self, instance_id: i64, confirm_deletes: bool) -> Result<SyncResult, SyncError> {
        if db::get_sync(&self.db, instance_id).await?.is_none_or(|s| Level::parse(&s.level) == Level::Off) {
            return Err(SyncError::Off);
        }
        // The key the *arr will present, made now if there is none yet, with its version from the
        // same read. Entries get this key, so they are remembered with this version: had it been
        // read again after the *arr, a rotation landing meanwhile would look pushed already.
        let proxy_key = self.ensure_proxy_key(instance_id).await?;
        let g = self.gather(instance_id, &proxy_key.version).await?;
        let plan = sync::plan(g.level, &g.desired, &g.actual, &g.prefix, &g.pushed);

        let managed = g.actual.len() - plan.unmanaged.len();
        if plan.guarded_deletes() > 3.max(managed / 2) && !confirm_deletes {
            return Err(SyncError::ConfirmRequired { deletes: plan.guarded_deletes() });
        }
        let schema: Vec<Value> = if plan.actions.iter().any(|a| matches!(a, Action::Create { .. })) {
            g.client.get("/api/v3/indexer/schema", &[]).await?
        } else {
            Vec::new()
        };
        let now = crate::now();
        let mut out = SyncResult::default();
        let mut tag_ids = g.tags.clone();
        // Combined entries whose save failed: the old per-indexer entries they replace stay, so the
        // instance never loses its indexers to a save the *arr refused.
        let mut not_saved: std::collections::HashSet<String> = std::collections::HashSet::new();
        for action in &plan.actions {
            if let Action::Delete { replaced_by: Some(key), name, .. } = action
                && not_saved.contains(key)
            {
                out.entries.push(EntryResult {
                    name: name.clone(),
                    action: "delete",
                    ok: false,
                    error: Some("kept_until_replaced".to_owned()),
                });
                out.failed += 1;
                continue;
            }
            let entry =
                self.run_action(&g, action, &schema, &proxy_key.key, &proxy_key.version, &mut tag_ids, now).await;
            if let (Action::Create { spec } | Action::Update { spec, .. }, false) = (action, entry.ok) {
                not_saved.insert(spec.key.clone());
            }
            match (entry.action, entry.ok) {
                ("create", true) => out.created += 1,
                ("update", true) => out.updated += 1,
                ("delete", true) => out.deleted += 1,
                _ => out.failed += 1,
            }
            out.entries.push(entry);
        }
        // Entries that were already as wanted: remember the *arr's id for their links.
        for (spec, _) in &g.desired {
            if !plan
                .actions
                .iter()
                .any(|a| matches!(a, Action::Create { spec: s } | Action::Update { spec: s, .. } if s.key == spec.key))
                && let Some(e) =
                    g.actual.iter().find(|e| e.base_url.trim_end_matches('/') == spec.base_url && e.name == spec.name)
            {
                let hash = g.pushed.get(&spec.key).map(String::as_str);
                for ix in &spec.indexer_ids {
                    db::record_sync(&self.db, *ix, instance_id, Some(e.id), hash, None, now).await?;
                }
            }
        }
        tracing::info!(
            instance = instance_id,
            created = out.created,
            updated = out.updated,
            deleted = out.deleted,
            failed = out.failed,
            "index sync finished"
        );
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_action(
        &self,
        g: &Gathered,
        action: &Action,
        schema: &[Value],
        key: &str,
        key_version: &str,
        tag_ids: &mut HashMap<String, i64>,
        now: i64,
    ) -> EntryResult {
        if let Action::Create { spec } | Action::Update { spec, .. } = action
            && let Err(code) = ensure_tags(&g.client, &spec.tags, tag_ids).await
        {
            let name = if matches!(action, Action::Create { .. }) { "create" } else { "update" };
            return self.fail(g, spec, name, code, now).await;
        }
        match action {
            Action::Create { spec } => {
                let want = if spec.torrent { "Torznab" } else { "Newznab" };
                let Some(base) = schema.iter().find(|s| s.get("implementation").and_then(Value::as_str) == Some(want))
                else {
                    return self.fail(g, spec, "create", "arr_schema_missing", now).await;
                };
                let body = sync::resource(base, spec, key, tag_ids);
                match g.client.write(Method::POST, "/api/v3/indexer", &body).await {
                    Ok((200..=299, bytes)) => {
                        let id = serde_json::from_slice::<Value>(&bytes)
                            .ok()
                            .and_then(|v| v.get("id").and_then(Value::as_i64));
                        self.record_saved(g, spec, id, key_version, now).await;
                        EntryResult { name: spec.name.clone(), action: "create", ok: true, error: None }
                    }
                    Ok((_, bytes)) => self.fail(g, spec, "create", &rejection(&bytes), now).await,
                    Err(e) => self.fail(g, spec, "create", e.code(), now).await,
                }
            }
            Action::Update { id, spec } => {
                let Some(existing) = g.actual.iter().find(|e| e.id == *id) else {
                    return self.fail(g, spec, "update", "arr_entry_missing", now).await;
                };
                let body = sync::resource(&existing.raw, spec, key, tag_ids);
                match g.client.write(Method::PUT, &format!("/api/v3/indexer/{id}"), &body).await {
                    Ok((200..=299, _)) => {
                        self.record_saved(g, spec, Some(*id), key_version, now).await;
                        EntryResult { name: spec.name.clone(), action: "update", ok: true, error: None }
                    }
                    Ok((_, bytes)) => self.fail(g, spec, "update", &rejection(&bytes), now).await,
                    Err(e) => self.fail(g, spec, "update", e.code(), now).await,
                }
            }
            // The links of a removed entry are gone or now belong to the combined entry, whose own
            // save recorded them.
            Action::Delete { id, name, .. } => match g.client.delete_indexer(*id).await {
                Ok(_) => EntryResult { name: name.clone(), action: "delete", ok: true, error: None },
                Err(e) => {
                    EntryResult { name: name.clone(), action: "delete", ok: false, error: Some(e.code().to_owned()) }
                }
            },
        }
    }

    /// Every link of a saved entry gets its *arr id and the hash just pushed.
    async fn record_saved(&self, g: &Gathered, spec: &Spec, arr_id: Option<i64>, key_version: &str, now: i64) {
        let hash = spec.hash(key_version);
        for ix in &spec.indexer_ids {
            let _ = db::record_sync(&self.db, *ix, g.inst.id, arr_id, Some(&hash), None, now).await;
        }
    }

    async fn fail(&self, g: &Gathered, spec: &Spec, action: &'static str, error: &str, now: i64) -> EntryResult {
        for ix in &spec.indexer_ids {
            let keep = db::get_link(&self.db, *ix, g.inst.id).await.ok().flatten();
            let _ = db::record_sync(
                &self.db,
                *ix,
                g.inst.id,
                keep.as_ref().and_then(|l| l.arr_indexer_id),
                keep.as_ref().and_then(|l| l.desired_hash.as_deref()),
                Some(error),
                now,
            )
            .await;
        }
        EntryResult { name: spec.name.clone(), action, ok: false, error: Some(error.to_owned()) }
    }

    /// The entries index sync made in the instance's *arr, by name. With `apply`, index sync for it
    /// goes off (so the drift check does not make them again) and they are deleted. Without a
    /// proxy address predatarr never made any.
    pub async fn detach(&self, instance_id: i64, apply: bool) -> Result<Vec<String>, SyncError> {
        let lock = {
            let mut locks = self.sync_locks.lock().unwrap_or_else(|e| e.into_inner());
            locks.entry(instance_id).or_default().clone()
        };
        let _guard = lock.lock().await;
        let g = match self.gather(instance_id, "").await {
            Err(SyncError::ProxyUrl) => return Ok(Vec::new()),
            other => other?,
        };
        let ours: Vec<&Existing> = g.actual.iter().filter(|e| sync::is_ours(e, &g.prefix)).collect();
        if apply {
            if let Some(s) = db::get_sync(&self.db, instance_id).await? {
                let url = s.proxy_url.as_deref();
                db::put_sync(&self.db, instance_id, "off", url, s.drift_check_hours, s.purge_before_hunt, crate::now())
                    .await?;
            }
            for e in &ours {
                g.client.delete_indexer(e.id).await?;
            }
            tracing::info!(instance = instance_id, deleted = ours.len(), "index sync entries removed for a detach");
        }
        Ok(ours.into_iter().map(|e| e.name.clone()).collect())
    }

    /// The stored proxy key's version; empty while there is none.
    async fn proxy_key_version(&self, instance_id: i64) -> Result<String, SyncError> {
        let row = db::get_proxy_key(&self.db, instance_id).await?;
        Ok(row.map(|k| key_version(&k.key_enc)).unwrap_or_default())
    }

    /// The instance's proxy key with the version of that very key. One is made when there is none,
    /// and one that cannot be read is replaced, but a key stored meanwhile (the user creating one,
    /// another sync) is never overwritten: the user may just have been shown it. It is read back
    /// and used instead.
    pub async fn ensure_proxy_key(&self, instance_id: i64) -> Result<ProxyKey, SyncError> {
        let aad = db::proxy_key_aad(instance_id);
        // Each round reads what is stored: after a write, ours, or the one that beat it.
        for _ in 0..3 {
            let row = db::get_proxy_key(&self.db, instance_id).await?;
            if let Some(row) = &row
                && let Ok(plain) = self.key.decrypt(&row.key_enc, &aad)
                && let Ok(key) = String::from_utf8(plain.to_vec())
            {
                return Ok(ProxyKey { key, version: key_version(&row.key_enc) });
            }
            let key_enc = self.key.encrypt(crate::secrets::random_token().as_bytes(), &aad);
            match row {
                None => db::add_proxy_key(&self.db, instance_id, &key_enc, crate::now()).await?,
                Some(unreadable) => {
                    tracing::warn!(instance = instance_id, "the stored proxy key cannot be read; replacing it");
                    db::replace_proxy_key(&self.db, instance_id, &unreadable.key_enc, &key_enc, crate::now()).await?
                }
            };
        }
        tracing::error!(instance = instance_id, "no readable proxy key could be stored");
        Err(SyncError::Internal)
    }

    // ---- triggers --------------------------------------------------------------------------------

    /// Sync every instance whose level is not `off`, shortly (changes arrive in bursts).
    pub fn request_sync(self: &Arc<Self>) {
        // Every change made through the API ends here: what `/torznab` remembered is stale.
        self.invalidate_auth();
        let me = self.clone();
        tokio::spawn(async move {
            let Ok(rows) = db::list_sync(&me.db).await else { return };
            for row in rows.into_iter().filter(|r| Level::parse(&r.level) != Level::Off) {
                {
                    let mut pending = me.syncing.lock().unwrap_or_else(|e| e.into_inner());
                    if !pending.insert(row.instance_id) {
                        continue;
                    }
                }
                let me2 = me.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(DEBOUNCE).await;
                    me2.syncing.lock().unwrap_or_else(|e| e.into_inner()).remove(&row.instance_id);
                    if let Err(e) = me2.sync_apply(row.instance_id, false).await {
                        tracing::warn!(instance = row.instance_id, error = ?e, "automatic index sync did not run");
                    }
                });
            }
        });
    }

    /// The drift check: every `drift_check_hours`, sync instances whose level is not `off`.
    pub fn start_sync_loop(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(LOOP_TICK);
            loop {
                tick.tick().await;
                let Ok(rows) = db::list_sync(&me.db).await else { continue };
                let now = crate::now();
                for row in rows {
                    let due = row.last_run_at.is_none_or(|t| t + row.drift_check_hours * 3600 <= now);
                    if Level::parse(&row.level) != Level::Off
                        && due
                        && let Err(e) = me.sync_apply(row.instance_id, false).await
                    {
                        tracing::warn!(instance = row.instance_id, error = ?e, "scheduled index sync did not run");
                    }
                }
            }
        });
    }
}

/// The first validation message of a rejected save, without the key the *arr echoes.
fn rejection(body: &[u8]) -> String {
    let msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.as_array()?.first()?.get("errorMessage")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "arr_rejected".to_owned());
    sync::scrub(&msg)
}

/// Make sure every label exists as a tag in the instance, creating the missing ones.
async fn ensure_tags(
    client: &ArrClient,
    labels: &[String],
    ids: &mut HashMap<String, i64>,
) -> Result<(), &'static str> {
    for label in labels {
        if ids.contains_key(label) {
            continue;
        }
        match client.write(Method::POST, "/api/v3/tag", &serde_json::json!({ "label": label })).await {
            Ok((200..=299, bytes)) => {
                let id = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("id").and_then(Value::as_i64));
                ids.insert(label.clone(), id.ok_or("arr_tag_failed")?);
            }
            _ => return Err("arr_tag_failed"),
        }
    }
    Ok(())
}
