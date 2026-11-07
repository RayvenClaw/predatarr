//! Waivers (SPEC §4.4): violation kinds a person told the hunt to leave alone for one item, and a
//! file accepted as it is until it changes. The evaluation takes them off the finding
//! (`rules::waive`), so the hunt, the counts and the outcome report all see the same thing.

use sqlx::SqlitePool;

use super::library::EvalRow;
use crate::rules::{FileEvidence, WAIVABLE, kinds};

/// What identifies a file: the *arr gives every imported file a new id, and the size catches a
/// file replaced in place.
pub fn file_key(f: &FileEvidence) -> String {
    format!("{}:{}", f.file_id, f.size)
}

/// The same key from a stored `item.file_json`, in SQL.
const SQL_FILE_KEY: &str = "json_extract(i.file_json, '$.file_id') || ':' || json_extract(i.file_json, '$.size')";

/// The kinds waived for `row` with `file` as its current file.
pub fn in_force(row: &EvalRow, file: Option<&FileEvidence>) -> u8 {
    in_force_of(row.waiver_kinds, row.waiver_file_key.as_deref(), row.waiver_file_kinds, file)
}

/// `in_force` from the stored columns, for readers other than the evaluation (a target preview).
pub fn in_force_of(kinds: i64, key: Option<&str>, file_kinds: i64, file: Option<&FileEvidence>) -> u8 {
    let mut w = kinds as u8;
    if let (Some(key), Some(f)) = (key, file)
        && key == file_key(f)
    {
        w |= file_kinds as u8;
    }
    w & WAIVABLE
}

/// An item's waiver as stored.
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct Waiver {
    pub kinds: i64,
    pub file_key: Option<String>,
    pub file_kinds: i64,
    /// `user` or `bazarr`.
    pub file_source: Option<String>,
    pub note: Option<String>,
    pub updated_at: i64,
}

pub async fn get(db: &SqlitePool, item_id: i64) -> Result<Option<Waiver>, sqlx::Error> {
    sqlx::query_as(
        "SELECT kinds, file_key, file_kinds, file_source, note, updated_at FROM item_waiver WHERE item_id = ?",
    )
    .bind(item_id)
    .fetch_optional(db)
    .await
}

/// What a person sets: kinds waived for good, whether the current file is accepted, a note.
pub struct NewWaiver<'a> {
    pub kinds: u8,
    pub accept_file: bool,
    pub note: Option<&'a str>,
}

/// Replace the item's waiver; nothing waived removes it, except a Bazarr confirmation of the
/// current file, which stays unless the file is accepted. Accepting needs a file: `Ok(false)` when
/// the item has none (or does not exist).
pub async fn set(db: &SqlitePool, item_id: i64, w: &NewWaiver<'_>, now: i64) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let key: Option<Option<String>> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {SQL_FILE_KEY} FROM item i WHERE i.id = ?")))
            .bind(item_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(key) = key else { return Ok(false) };
    if w.accept_file && key.is_none() {
        return Ok(false);
    }
    // Bazarr's confirmation of the current file is not the person's to lose by leaving "accept the
    // file" off: it stays (accepting the file replaces it, `clear` removes it, a new file ends it).
    let bazarr: Option<i64> = sqlx::query_scalar(
        "SELECT file_kinds FROM item_waiver WHERE item_id = ? AND file_source = 'bazarr' AND file_key IS ?",
    )
    .bind(item_id)
    .bind(key.as_deref())
    .fetch_optional(&mut *tx)
    .await?;
    let bazarr = bazarr.filter(|_| key.is_some() && !w.accept_file);
    let kinds = i64::from(w.kinds & WAIVABLE);
    if kinds == 0 && !w.accept_file && bazarr.is_none() {
        sqlx::query("DELETE FROM item_waiver WHERE item_id = ?").bind(item_id).execute(&mut *tx).await?;
    } else {
        let (file_key, file_kinds, source) = match (w.accept_file, bazarr) {
            (true, _) => (key, i64::from(WAIVABLE), Some("user")),
            (false, Some(file_kinds)) => (key, file_kinds, Some("bazarr")),
            (false, None) => (None, 0, None),
        };
        sqlx::query(
            "INSERT INTO item_waiver (item_id, kinds, file_key, file_kinds, file_source, note, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (item_id) DO UPDATE SET kinds = excluded.kinds, file_key = excluded.file_key,
               file_kinds = excluded.file_kinds, file_source = excluded.file_source, note = excluded.note,
               updated_at = excluded.updated_at",
        )
        .bind(item_id)
        .bind(kinds)
        .bind(file_key)
        .bind(file_kinds)
        .bind(source)
        .bind(w.note)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    // A waiver takes back a manual hunt request still waiting in the queue, as an ignore does.
    sqlx::query("UPDATE item_hunt SET state = 'idle' WHERE item_id = ? AND state = 'queued'")
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// Remove an item's waiver; whether it had one.
pub async fn clear(db: &SqlitePool, item_id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM item_waiver WHERE item_id = ?").bind(item_id).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

/// Drop the file part of waivers whose file changed (or is gone), and waivers left empty by that.
/// Reads only the waiver rows of the instance's items, a small table.
pub async fn clear_stale(db: &SqlitePool, instance_id: i64) -> Result<u64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let stale = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE item_waiver SET file_key = NULL, file_kinds = 0, file_source = NULL
         WHERE file_key IS NOT NULL AND EXISTS (
           SELECT 1 FROM item i WHERE i.id = item_waiver.item_id AND i.instance_id = ?
             AND item_waiver.file_key IS NOT ({SQL_FILE_KEY}))"
    )))
    .bind(instance_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if stale > 0 {
        sqlx::query("DELETE FROM item_waiver WHERE kinds = 0 AND file_key IS NULL").execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(stale)
}

/// Bazarr has the wanted subtitles of these items but the *arr data cannot show them (an `und`
/// track, a file name without a language): count the subtitles as there for the current file,
/// for the items whose finding unclear subtitle data alone decides. Returns the items it marked.
pub async fn bazarr_confirms(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<Vec<i64>, sqlx::Error> {
    let mut marked = Vec::new();
    let mut tx = super::begin_write(db).await?;
    for &id in item_ids {
        let done = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO item_waiver (item_id, kinds, file_key, file_kinds, file_source, updated_at)
             SELECT i.id, 0, {SQL_FILE_KEY}, ?, 'bazarr', ? FROM item i JOIN finding f ON f.item_id = i.id
             WHERE i.id = ? AND f.subs_unclear = 1 AND i.file_json IS NOT NULL
             ON CONFLICT (item_id) DO UPDATE SET file_key = excluded.file_key, file_kinds = excluded.file_kinds,
               file_source = excluded.file_source, updated_at = excluded.updated_at
             WHERE item_waiver.file_key IS NULL"
        )))
        .bind(i64::from(kinds::SUBTITLE))
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() > 0 {
            marked.push(id);
        }
    }
    tx.commit().await?;
    Ok(marked)
}
