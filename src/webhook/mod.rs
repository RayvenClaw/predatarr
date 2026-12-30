//! The *arr's webhook (docs/specs/arr-webhook.md): one `Webhook (predatarr)` connection per
//! instance that tells predatarr when something happened. Calls only wake the instance's worker
//! (`Supervisor::nudge`); what changed is still read from the *arr's API.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::SqlitePool;

use crate::arr::{ArrClient, ArrError, ArrKind, HttpClient, validate_base_url};
use crate::db::indexers as ixdb;
use crate::db::library::{self as lib, InstanceRow};
use crate::db::webhook as db;
use crate::secrets::SecretKey;

pub mod payload;
pub mod plan;

use plan::{Action, Desired};

/// How often the loop looks for entries due a drift check, and how old a check may get.
const LOOP_TICK: Duration = Duration::from_secs(600);
const DRIFT_EVERY: i64 = 6 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookError {
    NotFound,
    /// No address the *arr reaches predatarr at.
    AddressRequired,
    /// An entry predatarr did not make is named `Webhook (predatarr)`.
    NameTaken,
    /// The *arr refused the write; its message, scrubbed.
    Rejected(String),
    Arr(&'static str),
    Internal,
}

impl WebhookError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::AddressRequired => "address_required",
            Self::NameTaken => "name_taken",
            Self::Rejected(_) => "arr_rejected",
            Self::Arr(code) => code,
            Self::Internal => "internal",
        }
    }
}

impl From<sqlx::Error> for WebhookError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "webhook storage failed");
        Self::Internal
    }
}

impl From<ArrError> for WebhookError {
    fn from(e: ArrError) -> Self {
        tracing::warn!(error = %e, "webhook sync could not talk to the *arr");
        Self::Arr(e.code())
    }
}

/// The plan for one instance, for the preview.
#[derive(Debug, Clone)]
pub struct Preview {
    pub on: bool,
    pub plan: plan::Plan,
    /// None when no address is set.
    pub hook_url: Option<String>,
}

/// What a sync did.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// `create`, `update`, `delete` or `none`.
    pub action: &'static str,
    pub arr_id: Option<i64>,
}

pub struct Webhooks {
    db: SqlitePool,
    key: Arc<SecretKey>,
    http: HttpClient,
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
}

/// Identifies a stored secret without revealing it: changes whenever the secret does.
fn version(enc: &[u8]) -> String {
    crate::hex::encode(&crate::hash::Sha256::digest(enc)[..12])
}

/// Standard base64 with padding, for the Basic credentials the *arr sends.
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= chunk.len() { char::from(T[((n >> shift) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// The `Authorization` value the *arr sends for `secret`, without the scheme.
fn basic_token(secret: &str) -> String {
    base64(format!("{}:{secret}", plan::USERNAME).as_bytes())
}

/// The *arr's validation message for a refused write.
fn rejection(body: &[u8]) -> String {
    let msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.as_array()?.first()?.get("errorMessage")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "The *arr refused the webhook.".to_owned());
    crate::indexers::sync::scrub(&msg)
}

impl Webhooks {
    pub fn new(db: SqlitePool, key: Arc<SecretKey>, http: HttpClient) -> Arc<Self> {
        Arc::new(Self { db, key, http, locks: Mutex::default() })
    }

    fn lock_for(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
    }

    fn decrypt(&self, enc: &[u8], aad: &[u8]) -> Option<String> {
        String::from_utf8(self.key.decrypt(enc, aad).ok()?.to_vec()).ok()
    }

    /// Does `authorization` carry this instance's secret (or the one being pushed)? Constant time;
    /// unknown instance, webhook off and a bad header all answer false.
    pub async fn verify(&self, instance_id: i64, authorization: Option<&str>) -> bool {
        let presented = authorization
            .and_then(|h| h.get(..6).filter(|s| s.eq_ignore_ascii_case("basic ")).map(|_| h[6..].trim()))
            .unwrap_or("");
        let row = match db::get(&self.db, instance_id).await {
            Ok(r) => r.filter(|r| r.level == "on"),
            Err(e) => {
                tracing::error!(error = %e, "reading the webhook secret failed");
                None
            }
        };
        let mut candidates = Vec::new();
        if let Some(row) = &row {
            if let Some(s) = row.secret_enc.as_deref().and_then(|e| self.decrypt(e, &db::secret_aad(instance_id))) {
                candidates.push(basic_token(&s));
            }
            if let Some(s) =
                row.pending_secret_enc.as_deref().and_then(|e| self.decrypt(e, &db::pending_aad(instance_id)))
            {
                candidates.push(basic_token(&s));
            }
        }
        if candidates.is_empty() {
            // Compare anyway, so the answer takes as long for an id that does not exist.
            candidates.push(basic_token(&"0".repeat(64)));
            let _ = crate::hash::ct_eq(candidates[0].as_bytes(), presented.as_bytes());
            return false;
        }
        candidates.iter().fold(false, |ok, c| ok | crate::hash::ct_eq(c.as_bytes(), presented.as_bytes()))
    }

    /// The current secret and its version, made when there is none. A secret stored meanwhile by
    /// another request is used, never replaced.
    async fn ensure_secret(&self, instance_id: i64) -> Result<(String, String), WebhookError> {
        let aad = db::secret_aad(instance_id);
        for _ in 0..3 {
            if let Some(enc) = db::get(&self.db, instance_id).await?.and_then(|r| r.secret_enc) {
                return self.decrypt(&enc, &aad).map(|s| (s, version(&enc))).ok_or(WebhookError::Internal);
            }
            let enc = self.key.encrypt(crate::secrets::random_token().as_bytes(), &aad);
            db::add_secret(&self.db, instance_id, &enc, crate::now()).await?;
        }
        Err(WebhookError::Internal)
    }

    fn client(&self, inst: &InstanceRow) -> Result<ArrClient, WebhookError> {
        let kind = ArrKind::parse(&inst.kind).ok_or(WebhookError::Internal)?;
        let base = validate_base_url(&inst.base_url, inst.allow_http).map_err(|_| WebhookError::Internal)?;
        let key = self.decrypt(&inst.api_key_enc, &lib::api_key_aad(inst.id)).ok_or(WebhookError::Internal)?;
        Ok(ArrClient::new(&self.http, kind, base, key.into()))
    }

    /// The address the *arr reaches predatarr at (index sync's `proxy_url`), if valid.
    pub async fn address(&self, instance_id: i64) -> Result<Option<String>, sqlx::Error> {
        Ok(ixdb::get_sync(&self.db, instance_id)
            .await?
            .and_then(|s| s.proxy_url)
            .and_then(|u| crate::indexers::syncer::valid_proxy_url(&u)))
    }

    async fn desired(&self, inst: &InstanceRow) -> Result<Option<Desired>, WebhookError> {
        let kind = ArrKind::parse(&inst.kind).ok_or(WebhookError::Internal)?;
        Ok(self.address(inst.id).await?.map(|a| Desired::new(kind, &a, inst.id)))
    }

    pub async fn preview(&self, instance_id: i64) -> Result<Preview, WebhookError> {
        let inst = lib::get_instance(&self.db, instance_id).await?.ok_or(WebhookError::NotFound)?;
        let row = db::get(&self.db, instance_id).await?;
        let on = row.as_ref().is_some_and(|r| r.level == "on");
        let want = self.desired(&inst).await?;
        let hook_url = want.as_ref().map(|w| w.url.clone());
        let existing: Vec<Value> = self.client(&inst)?.get("/api/v3/notification", &[]).await?;
        let pushed = row.as_ref().and_then(|r| r.pushed_hash.clone());
        let ver = row.as_ref().and_then(|r| r.secret_enc.as_deref()).map(version).unwrap_or_default();
        // Off (or no address yet): show what switching on would do.
        let plan = plan::plan(want.as_ref(), &existing, instance_id, pushed.as_deref(), &ver);
        Ok(Preview { on, plan, hook_url })
    }

    /// How many connections predatarr made in the instance's *arr. With `apply`, the webhook goes
    /// off and they are deleted.
    pub async fn detach(&self, instance_id: i64, apply: bool, actor: &str) -> Result<usize, WebhookError> {
        let inst = lib::get_instance(&self.db, instance_id).await?.ok_or(WebhookError::NotFound)?;
        let existing: Vec<Value> = self.client(&inst)?.get("/api/v3/notification", &[]).await?;
        let ours = existing.iter().filter(|e| plan::is_managed(e, instance_id)).count();
        if apply {
            db::set_level(&self.db, instance_id, "off", crate::now()).await?;
            if ours > 0 {
                self.sync(instance_id, actor).await?;
            }
        }
        Ok(ours)
    }

    /// Make the *arr's entry match the level: create, repair or delete it. `actor` is audited.
    pub async fn sync(&self, instance_id: i64, actor: &str) -> Result<Outcome, WebhookError> {
        let lock = self.lock_for(instance_id);
        let _guard = lock.lock().await;
        let result = self.sync_locked(instance_id, actor, None).await;
        if let Err(e) = &result
            && !matches!(e, WebhookError::NotFound)
        {
            let msg = match e {
                WebhookError::Rejected(m) => m.clone(),
                other => other.code().to_owned(),
            };
            let _ = db::record_error(&self.db, instance_id, &msg, crate::now()).await;
        }
        result
    }

    /// `secret`: push this one instead of the current one (a rotation).
    async fn sync_locked(
        &self,
        instance_id: i64,
        actor: &str,
        secret: Option<(String, String)>,
    ) -> Result<Outcome, WebhookError> {
        let inst = lib::get_instance(&self.db, instance_id).await?.ok_or(WebhookError::NotFound)?;
        let row = db::get(&self.db, instance_id).await?;
        let on = row.as_ref().is_some_and(|r| r.level == "on");
        let want = if on { Some(self.desired(&inst).await?.ok_or(WebhookError::AddressRequired)?) } else { None };
        let (secret, ver) = match secret {
            Some(s) => s,
            None if on => self.ensure_secret(instance_id).await?,
            None => (String::new(), String::new()),
        };
        let client = self.client(&inst)?;
        let existing: Vec<Value> = client.get("/api/v3/notification", &[]).await?;
        let pushed = row.as_ref().and_then(|r| r.pushed_hash.clone());
        let p = plan::plan(want.as_ref(), &existing, instance_id, pushed.as_deref(), &ver);
        if p.blocked == Some("name_taken") {
            return Err(WebhookError::NameTaken);
        }
        let now = crate::now();
        let target = format!("instance:{instance_id}");
        let mut outcome = Outcome { action: "none", arr_id: p.keep };
        for action in &p.actions {
            match action {
                Action::Create => {
                    let want = want.as_ref().ok_or(WebhookError::Internal)?;
                    let schema: Vec<Value> = client.get("/api/v3/notification/schema", &[]).await?;
                    let base = schema
                        .iter()
                        .find(|s| s.get("implementation").and_then(Value::as_str) == Some("Webhook"))
                        .ok_or(WebhookError::Arr("arr_schema_missing"))?;
                    let body = plan::resource(base, want, &secret);
                    let id = match client.write_despite_warnings(Method::POST, "/api/v3/notification", &body).await? {
                        (200..=299, bytes) => {
                            serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("id")?.as_i64())
                        }
                        (_, bytes) => return Err(WebhookError::Rejected(rejection(&bytes))),
                    };
                    db::record_sync(&self.db, instance_id, id, Some(&want.hash(&ver)), None, now).await?;
                    crate::db::auth::audit(
                        &self.db,
                        now,
                        actor,
                        "webhook_created",
                        Some(&target),
                        json!({ "arr_id": id }),
                    )
                    .await?;
                    outcome = Outcome { action: "create", arr_id: id };
                }
                Action::Update { id, changes } => {
                    let want = want.as_ref().ok_or(WebhookError::Internal)?;
                    let current = existing
                        .iter()
                        .find(|e| e.get("id").and_then(Value::as_i64) == Some(*id))
                        .ok_or(WebhookError::Internal)?;
                    let body = plan::resource(current, want, &secret);
                    match client
                        .write_despite_warnings(Method::PUT, &format!("/api/v3/notification/{id}"), &body)
                        .await?
                    {
                        (200..=299, _) => {}
                        (_, bytes) => return Err(WebhookError::Rejected(rejection(&bytes))),
                    }
                    db::record_sync(&self.db, instance_id, Some(*id), Some(&want.hash(&ver)), None, now).await?;
                    crate::db::auth::audit(
                        &self.db,
                        now,
                        actor,
                        "webhook_updated",
                        Some(&target),
                        json!({ "arr_id": id, "changes": changes }),
                    )
                    .await?;
                    outcome = Outcome { action: "update", arr_id: Some(*id) };
                }
                Action::Delete { id } => {
                    client.delete_notification(*id).await?;
                    crate::db::auth::audit(
                        &self.db,
                        now,
                        actor,
                        "webhook_deleted",
                        Some(&target),
                        json!({ "arr_id": id }),
                    )
                    .await?;
                    if p.keep.is_none() {
                        db::record_sync(&self.db, instance_id, None, None, None, now).await?;
                        outcome = Outcome { action: "delete", arr_id: None };
                    }
                }
            }
        }
        if p.actions.is_empty() {
            let hash = want.as_ref().map(|w| w.hash(&ver));
            db::record_sync(&self.db, instance_id, p.keep, hash.as_deref(), None, now).await?;
        }
        Ok(outcome)
    }

    /// A new secret, pushed before it replaces the old one (§6.5). Both are accepted meanwhile,
    /// so the *arr's save test passes; if the push fails nothing changes.
    pub async fn rotate(&self, instance_id: i64, actor: &str) -> Result<Outcome, WebhookError> {
        let lock = self.lock_for(instance_id);
        let _guard = lock.lock().await;
        let row = db::get(&self.db, instance_id).await?.ok_or(WebhookError::NotFound)?;
        if row.level != "on" {
            return Err(WebhookError::NotFound);
        }
        let plain = crate::secrets::random_token();
        let pending = self.key.encrypt(plain.as_bytes(), &db::pending_aad(instance_id));
        db::set_pending(&self.db, instance_id, Some(&pending)).await?;
        let current = self.key.encrypt(plain.as_bytes(), &db::secret_aad(instance_id));
        let result = self.sync_locked(instance_id, actor, Some((plain, version(&current)))).await;
        match result {
            Ok(outcome) => {
                db::promote_pending(&self.db, instance_id, &pending, &current, crate::now()).await?;
                crate::db::auth::audit(
                    &self.db,
                    crate::now(),
                    actor,
                    "webhook_rotated",
                    Some(&format!("instance:{instance_id}")),
                    json!({}),
                )
                .await?;
                Ok(outcome)
            }
            Err(e) => {
                db::set_pending(&self.db, instance_id, None).await?;
                Err(e)
            }
        }
    }

    /// Sync in the background (after a settings change); errors are stored for the GUI.
    pub fn request_sync(self: &Arc<Self>, instance_id: i64, actor: String) {
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.sync(instance_id, &actor).await {
                tracing::warn!(instance = instance_id, code = e.code(), "webhook sync failed");
            }
        });
    }

    /// Repair drift: every entry that is on and was not checked for `DRIFT_EVERY` is synced.
    pub fn start_loop(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOP_TICK).await;
                let Ok(rows) = db::list(&me.db).await else { continue };
                let now = crate::now();
                for row in rows.into_iter().filter(|r| r.level == "on") {
                    if row.last_synced_at.is_some_and(|t| now - t < DRIFT_EVERY) {
                        continue;
                    }
                    if let Err(e) = me.sync(row.instance_id, "predatarr").await {
                        tracing::warn!(instance = row.instance_id, code = e.code(), "webhook drift check failed");
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (raw, enc) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE=")]
        {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
        // What the probe saw Radarr send for predatarr:secret.
        assert_eq!(basic_token("probe-secret-1234567890"), "cHJlZGF0YXJyOnByb2JlLXNlY3JldC0xMjM0NTY3ODkw");
    }
}
