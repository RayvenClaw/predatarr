//! The per-instance webhook (docs/specs/arr-webhook.md §7).

use sqlx::{SqliteExecutor, SqlitePool};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct WebhookRow {
    pub instance_id: i64,
    pub level: String,
    pub secret_enc: Option<Vec<u8>>,
    pub pending_secret_enc: Option<Vec<u8>>,
    pub rotated_at: Option<i64>,
    pub arr_notification_id: Option<i64>,
    pub pushed_hash: Option<String>,
    pub last_synced_at: Option<i64>,
    pub last_sync_error: Option<String>,
    pub last_event_at: Option<i64>,
    pub last_event_type: Option<String>,
    pub last_test_at: Option<i64>,
    pub events_received: i64,
    pub events_ignored: i64,
}

const COLS: &str = "instance_id, level, secret_enc, pending_secret_enc, rotated_at, arr_notification_id, pushed_hash,
    last_synced_at, last_sync_error, last_event_at, last_event_type, last_test_at, events_received, events_ignored";

pub fn secret_aad(instance_id: i64) -> Vec<u8> {
    format!("hooksecret:{instance_id}").into_bytes()
}

pub fn pending_aad(instance_id: i64) -> Vec<u8> {
    format!("hooksecret:{instance_id}:pending").into_bytes()
}

pub async fn get(db: impl SqliteExecutor<'_>, instance_id: i64) -> Result<Option<WebhookRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM arr_webhook WHERE instance_id = ?")))
        .bind(instance_id)
        .fetch_optional(db)
        .await
}

pub async fn list(db: &SqlitePool) -> Result<Vec<WebhookRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM arr_webhook ORDER BY instance_id")))
        .fetch_all(db)
        .await
}

pub async fn set_level(
    db: impl SqliteExecutor<'_>,
    instance_id: i64,
    level: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_webhook (instance_id, level, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET level = excluded.level, updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(level)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Store the first secret; false when one is there already (it is kept).
pub async fn add_secret(db: &SqlitePool, instance_id: i64, enc: &[u8], now: i64) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO arr_webhook (instance_id, secret_enc, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET secret_enc = excluded.secret_enc, updated_at = excluded.updated_at
         WHERE arr_webhook.secret_enc IS NULL",
    )
    .bind(instance_id)
    .bind(enc)
    .bind(now)
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn set_pending(db: &SqlitePool, instance_id: i64, enc: Option<&[u8]>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE arr_webhook SET pending_secret_enc = ? WHERE instance_id = ?")
        .bind(enc)
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Make the pending secret (stored under its pending AAD, passed re-encrypted as `enc`) the
/// current one. Only while `pending` is still the pending secret.
pub async fn promote_pending(
    db: &SqlitePool,
    instance_id: i64,
    pending: &[u8],
    enc: &[u8],
    now: i64,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "UPDATE arr_webhook SET secret_enc = ?, pending_secret_enc = NULL, rotated_at = ?, updated_at = ?
         WHERE instance_id = ? AND pending_secret_enc = ?",
    )
    .bind(enc)
    .bind(now)
    .bind(now)
    .bind(instance_id)
    .bind(pending)
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn record_sync(
    db: &SqlitePool,
    instance_id: i64,
    arr_id: Option<i64>,
    pushed_hash: Option<&str>,
    error: Option<&str>,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE arr_webhook SET arr_notification_id = ?, pushed_hash = ?, last_sync_error = ?, last_synced_at = ?
         WHERE instance_id = ?",
    )
    .bind(arr_id)
    .bind(pushed_hash)
    .bind(error)
    .bind(now)
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn record_error(db: &SqlitePool, instance_id: i64, error: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE arr_webhook SET last_sync_error = ?, last_synced_at = ? WHERE instance_id = ?")
        .bind(error)
        .bind(now)
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Count one received call: `ignored` when predatarr had no use for it.
pub async fn record_event(
    db: &SqlitePool,
    instance_id: i64,
    event_type: &str,
    test: bool,
    ignored: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE arr_webhook SET last_event_at = ?, last_event_type = ?,
           last_test_at = CASE WHEN ? THEN ? ELSE last_test_at END,
           events_received = events_received + 1, events_ignored = events_ignored + ?
         WHERE instance_id = ?",
    )
    .bind(now)
    .bind(event_type)
    .bind(test)
    .bind(now)
    .bind(i64::from(ignored))
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(())
}
