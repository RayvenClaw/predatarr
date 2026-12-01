//! How long predatarr keeps its records: logs, statistics and history (one global setting,
//! `retention_settings`). A background job deletes what is older every few minutes; saving the
//! settings applies them at once.

use std::ops::RangeInclusive;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::db;

const DAY: i64 = 86_400;
/// How often the job runs.
const EVERY: Duration = Duration::from_secs(300);
/// The request log never holds more rows than this, whatever its age.
pub const REQUEST_KEEP_ROWS: i64 = 100_000;
/// What *arr requests got is never kept for more requests than this, whatever their age.
pub const ARR_REQUEST_KEEP_ROWS: i64 = 3_000;
/// Quality claims (queue-automation spec §10): evidence for a filter rule, kept a year and at most
/// this many files.
pub const CLAIM_KEEP_ROWS: i64 = 50_000;
const CLAIM_KEEP_DAYS: i64 = 365;

/// Days each kind of record is kept; `null` keeps it forever. The defaults are what predatarr
/// kept before this was a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Retention {
    /// Indexer request log (1–365 days; at most 100,000 requests).
    pub request_log_days: Option<i64>,
    /// What each *arr request got (1–90 days; at most 3,000 requests).
    pub arr_request_days: Option<i64>,
    /// Daily indexer usage and call statistics (30–3650 days).
    pub indexer_stats_days: Option<i64>,
    /// Daily release filter counts (30–3650 days).
    pub filter_stats_days: Option<i64>,
    /// Daily finding counts of the History page (30–3650 days).
    pub history_days: Option<i64>,
    /// Closed outcomes and finished grabs (30–3650 days).
    pub outcome_days: Option<i64>,
    /// Finished hunts (30–3650 days). Running ones are always kept.
    pub hunt_days: Option<i64>,
    /// Finished download actions (7–3650 days). Open ones are always kept.
    pub queue_action_days: Option<i64>,
    /// Audit log (30–3650 days).
    pub audit_days: Option<i64>,
    /// Warnings and errors kept across restarts (1–365 days; at most 20,000 entries).
    pub log_days: Option<i64>,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            request_log_days: Some(30),
            arr_request_days: Some(7),
            indexer_stats_days: Some(365),
            filter_stats_days: Some(365),
            history_days: Some(730),
            outcome_days: Some(730),
            hunt_days: None,
            queue_action_days: None,
            audit_days: None,
            log_days: Some(14),
        }
    }
}

impl Retention {
    /// Each field with its allowed days and the message for a value outside them.
    fn fields(&self) -> [(Option<i64>, RangeInclusive<i64>, &'static str); 10] {
        [
            (self.request_log_days, 1..=365, "request_log_days must be 1 to 365 days, or null."),
            (self.arr_request_days, 1..=90, "arr_request_days must be 1 to 90 days, or null."),
            (self.indexer_stats_days, 30..=3650, "indexer_stats_days must be 30 to 3650 days, or null."),
            (self.filter_stats_days, 30..=3650, "filter_stats_days must be 30 to 3650 days, or null."),
            (self.history_days, 30..=3650, "history_days must be 30 to 3650 days, or null."),
            (self.outcome_days, 30..=3650, "outcome_days must be 30 to 3650 days, or null."),
            (self.hunt_days, 30..=3650, "hunt_days must be 30 to 3650 days, or null."),
            (self.queue_action_days, 7..=3650, "queue_action_days must be 7 to 3650 days, or null."),
            (self.audit_days, 30..=3650, "audit_days must be 30 to 3650 days, or null."),
            (self.log_days, 1..=365, "log_days must be 1 to 365 days, or null."),
        ]
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        match self.fields().into_iter().find(|(days, range, _)| days.is_some_and(|d| !range.contains(&d))) {
            Some((_, _, message)) => Err(message),
            None => Ok(()),
        }
    }

    /// The stored settings; the defaults when none were saved or the row does not parse.
    pub async fn load(db: &SqlitePool) -> Result<Self, sqlx::Error> {
        let json: Option<String> =
            sqlx::query_scalar("SELECT settings_json FROM retention_settings WHERE id = 1").fetch_optional(db).await?;
        Ok(json
            .and_then(|j| serde_json::from_str::<Self>(&j).ok())
            .filter(|r| r.validate().is_ok())
            .unwrap_or_default())
    }

    pub async fn save(&self, db: &SqlitePool) -> Result<(), sqlx::Error> {
        let json = serde_json::to_string(self).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        sqlx::query(
            "INSERT INTO retention_settings (id, settings_json) VALUES (1, ?)
             ON CONFLICT (id) DO UPDATE SET settings_json = excluded.settings_json",
        )
        .bind(json)
        .execute(db)
        .await?;
        Ok(())
    }
}

/// Delete everything older than `r` allows. Returns the rows deleted.
pub async fn apply(db: &SqlitePool, r: &Retention, now: i64) -> Result<u64, sqlx::Error> {
    use db::indexers as idb;
    let before = |days: Option<i64>| days.map(|d| now - d * DAY);
    let before_day = |days: Option<i64>| days.map(|d| now.div_euclid(DAY) - d);
    let mut n = 0;
    // The row caps hold even when the age does not.
    n += idb::requests_trim(db, REQUEST_KEEP_ROWS, before(r.request_log_days).unwrap_or(i64::MIN)).await?;
    n += idb::arr_requests_trim(db, ARR_REQUEST_KEEP_ROWS, before(r.arr_request_days).unwrap_or(i64::MIN)).await?;
    n += db::queue::trim_claims(db, CLAIM_KEEP_ROWS, now - CLAIM_KEEP_DAYS * DAY).await?;
    if let Some(day) = before_day(r.indexer_stats_days) {
        n += idb::usage_trim(db, day).await?;
        n += idb::calls_trim(db, day).await?;
    }
    if let Some(day) = before_day(r.filter_stats_days) {
        // One row per instance and day (and no rowid): small enough for one statement.
        n += sqlx::query("DELETE FROM filter_day WHERE day < ?").bind(day).execute(db).await?.rows_affected();
    }
    if let Some(day) = before_day(r.history_days) {
        n += sqlx::query("DELETE FROM stats_snapshot WHERE day < ?").bind(day).execute(db).await?.rows_affected();
        n +=
            sqlx::query("DELETE FROM stats_snapshot_target WHERE day < ?").bind(day).execute(db).await?.rows_affected();
        n += sqlx::query("DELETE FROM version_seen WHERE first_seen_at < ? AND first_seen_at < (SELECT MAX(first_seen_at) FROM version_seen)")
            .bind(day * 86_400)
            .execute(db)
            .await?
            .rows_affected();
    }
    if let Some(at) = before(r.outcome_days) {
        n += delete(
            db,
            "DELETE FROM item_outcome WHERE rowid IN (SELECT rowid FROM item_outcome
               WHERE closed_at IS NOT NULL AND closed_at < ? LIMIT ?)",
            at,
        )
        .await?;
        n += delete(
            db,
            "DELETE FROM grab WHERE rowid IN (SELECT rowid FROM grab WHERE finished_at IS NOT NULL AND finished_at < ? LIMIT ?)",
            at,
        )
        .await?;
        n += db::grab_offers::trim(db, at).await?;
    }
    if let Some(at) = before(r.hunt_days) {
        n += delete(
            db,
            "DELETE FROM hunt WHERE id IN (SELECT id FROM hunt
               WHERE created_at < ? AND state NOT IN ('dispatching', 'dispatched') LIMIT ?)",
            at,
        )
        .await?;
    }
    if let Some(at) = before(r.queue_action_days) {
        n += delete(
            db,
            "DELETE FROM queue_action WHERE id IN (SELECT id FROM queue_action
               WHERE state NOT IN ('proposed', 'approved', 'executing') AND COALESCE(finished_at, updated_at) < ? LIMIT ?)",
            at,
        )
        .await?;
    }
    n += crate::db::logs::trim(db, before(r.log_days).map_or(i64::MIN, |s| s.saturating_mul(1000))).await?;
    if let Some(at) = before(r.audit_days) {
        n += delete(db, "DELETE FROM audit WHERE id IN (SELECT id FROM audit WHERE at < ? LIMIT ?)", at).await?;
    }
    Ok(n)
}

async fn delete(db: &SqlitePool, sql: &'static str, before: i64) -> Result<u64, sqlx::Error> {
    db::delete_batched(db, sql, |q| q.bind(before)).await
}

/// Run `apply` at start and every few minutes after.
pub fn start(db: SqlitePool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let started = std::time::Instant::now();
            let removed = match Retention::load(&db).await {
                Ok(r) => apply(&db, &r, crate::now()).await,
                Err(e) => Err(e),
            };
            match &removed {
                Ok(0) => {}
                Ok(n) => tracing::info!(removed = n, "deleted records past their retention"),
                Err(e) => tracing::warn!(error = %e, "deleting records past their retention failed"),
            }
            crate::sysmon::record("retention", removed.as_ref().map(|_| ()).map_err(|_| "failed"), started);
        }
    });
}
