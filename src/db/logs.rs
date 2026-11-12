//! The warnings and errors kept across restarts (`log_stored`, spec §7.14).

use sqlx::SqlitePool;

use crate::logs::LogEntry;

/// The table's name, as it stands in the statements that write it.
pub const TABLE: &str = "log_stored";
/// Never more rows than this, whatever their age.
pub const KEEP_ROWS: i64 = 20_000;

pub async fn insert_batch(db: &SqlitePool, entries: &[LogEntry]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for e in entries {
        sqlx::query("INSERT INTO log_stored (ts, level, target, message, fields_json) VALUES (?, ?, ?, ?, ?)")
            .bind(e.ts)
            .bind(&e.level)
            .bind(&e.target)
            .bind(&e.message)
            .bind(serde_json::Value::Object(e.fields.clone()).to_string())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// The newest stored entries, oldest first. `error_only` leaves out warnings; `before` is a row id;
/// `q` is a case-insensitive substring of message or target; `targets` picks modules by prefix,
/// `span` a time window.
pub async fn query(
    db: &SqlitePool,
    error_only: bool,
    q: Option<&str>,
    before: Option<i64>,
    targets: &crate::logs::Targets,
    span: crate::logs::TimeWindow,
    limit: i64,
) -> Result<Vec<LogEntry>, sqlx::Error> {
    let only = serde_json::to_string(&targets.only).unwrap_or_else(|_| "[]".into());
    let skip = serde_json::to_string(&targets.skip).unwrap_or_else(|_| "[]".into());
    let rows: Vec<(i64, i64, String, String, String, String)> = sqlx::query_as(
        "SELECT id, ts, level, target, message, fields_json FROM log_stored
         WHERE (? = 0 OR level = 'error')
           AND (? IS NULL OR id < ?)
           AND (? IS NULL OR ts >= ?)
           AND (? IS NULL OR ts < ?)
           AND (? IS NULL OR instr(lower(message), lower(?)) > 0 OR instr(lower(target), lower(?)) > 0
                OR instr(lower(fields_json), lower(?)) > 0)
           AND (json_array_length(?) = 0 OR EXISTS (SELECT 1 FROM json_each(?) p
                WHERE target = p.value OR substr(target, 1, length(p.value) + 2) = p.value || '::'))
           AND NOT EXISTS (SELECT 1 FROM json_each(?) p
                WHERE target = p.value OR substr(target, 1, length(p.value) + 2) = p.value || '::')
         ORDER BY id DESC LIMIT ?",
    )
    .bind(error_only)
    .bind(before)
    .bind(before)
    .bind(span.since)
    .bind(span.since)
    .bind(span.until)
    .bind(span.until)
    .bind(q)
    .bind(q)
    .bind(q)
    .bind(q)
    .bind(&only)
    .bind(&only)
    .bind(&skip)
    .bind(limit)
    .fetch_all(db)
    .await?;
    let mut out: Vec<LogEntry> = rows
        .into_iter()
        .map(|(id, ts, level, target, message, fields)| LogEntry {
            seq: id as u64,
            ts,
            level,
            target,
            message,
            fields: serde_json::from_str(&fields).unwrap_or_default(),
        })
        .collect();
    out.reverse();
    Ok(out)
}

/// Delete rows older than `before_ms` and rows past [`KEEP_ROWS`]. Returns how many went.
pub async fn trim(db: &SqlitePool, before_ms: i64) -> Result<u64, sqlx::Error> {
    let mut n = super::delete_batched(
        db,
        "DELETE FROM log_stored WHERE id IN (SELECT id FROM log_stored WHERE ts < ? LIMIT ?)",
        |q| q.bind(before_ms),
    )
    .await?;
    let cut: Option<i64> = sqlx::query_scalar("SELECT id FROM log_stored ORDER BY id DESC LIMIT 1 OFFSET ?")
        .bind(KEEP_ROWS)
        .fetch_optional(db)
        .await?;
    if let Some(cut) = cut {
        n += super::delete_batched(
            db,
            "DELETE FROM log_stored WHERE id IN (SELECT id FROM log_stored WHERE id <= ? LIMIT ?)",
            |q| q.bind(cut),
        )
        .await?;
    }
    Ok(n)
}
