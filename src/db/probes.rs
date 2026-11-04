//! Release checks: the stored result of "is a fix out there?" (SPEC §6.4).

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CheckRow {
    pub item_id: i64,
    pub checked_at: i64,
    pub file_id: i64,
    pub verdict: String,
    pub total: i64,
    pub better: i64,
    pub grabbable: i64,
    pub unverifiable: i64,
    pub detail_json: String,
}

pub async fn put(db: &SqlitePool, c: &CheckRow) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO release_check (item_id, checked_at, file_id, verdict, total, better, grabbable, unverifiable,
                                    detail_json)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (item_id) DO UPDATE SET checked_at = excluded.checked_at, file_id = excluded.file_id,
           verdict = excluded.verdict, total = excluded.total, better = excluded.better,
           grabbable = excluded.grabbable, unverifiable = excluded.unverifiable, detail_json = excluded.detail_json",
    )
    .bind(c.item_id)
    .bind(c.checked_at)
    .bind(c.file_id)
    .bind(&c.verdict)
    .bind(c.total)
    .bind(c.better)
    .bind(c.grabbable)
    .bind(c.unverifiable)
    .bind(&c.detail_json)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn get(db: &SqlitePool, item_id: i64) -> Result<Option<CheckRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT item_id, checked_at, file_id, verdict, total, better, grabbable, unverifiable, detail_json
         FROM release_check WHERE item_id = ?",
    )
    .bind(item_id)
    .fetch_optional(db)
    .await
}

/// Is the check still good for the item? Recent (`valid_for`), made on the item's current file
/// (`file_id`), and after the *arr's setup last changed (`changed_at`, 0 when it never did).
pub fn current(row: &CheckRow, valid_for: i64, file_id: i64, changed_at: i64, now: i64) -> bool {
    now - row.checked_at < valid_for && row.file_id == file_id && row.checked_at >= changed_at
}

/// `(item id, verdict)` of the instance's checks made at or after `since` on
/// the item's current file: an item whose file changed since is not covered.
pub async fn fresh(db: &SqlitePool, instance_id: i64, since: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.item_id, c.verdict FROM release_check c JOIN item i ON i.id = c.item_id
         WHERE i.instance_id = ?1 AND c.checked_at >= ?2
           -- A change in the *arr's setup (profiles, formats, indexers, clients) makes older checks stale.
           AND c.checked_at >= COALESCE((SELECT config_changed_at FROM checkpoint WHERE instance_id = ?1), 0)
           AND c.file_id = COALESCE(json_extract(i.file_json, '$.file_id'), 0)",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_all(db)
    .await
}

/// Count a check against the search caps: the *arr queries its indexers for it
/// as it would for a search. Stored as a finished hunt of its own kind.
pub async fn record_search(db: &SqlitePool, instance_id: i64, item_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at,
                           dispatched_at, finished_at)
         VALUES (?, 'ReleaseCheck', 'manual', ?, 1, 'completed', ?, ?, ?)",
    )
    .bind(instance_id)
    .bind(serde_json::to_string(&[item_id]).unwrap_or_else(|_| "[]".into()))
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}
