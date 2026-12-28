//! The state of the library's offline copies (docs/specs/nzb-library.md).

use sqlx::SqlitePool;

/// Queues an entry, or queues it again after a failure; what is on disk is kept. `false` when the
/// entry is queued, downloading or done already.
pub async fn queue(db: &SqlitePool, id: i64, now: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO nzb_offline (entry_id, state, queued_at) VALUES (?, 'queued', ?)
         ON CONFLICT (entry_id) DO UPDATE SET state = 'queued', error = NULL, queued_at = excluded.queued_at
         WHERE nzb_offline.state = 'failed' OR nzb_offline.missing > 0 AND nzb_offline.state = 'done'",
    )
    .bind(id)
    .bind(now)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn remove(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM nzb_offline WHERE entry_id = ?").bind(id).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

/// Whether the entry's copy is on this server, as far as the providers had it.
pub async fn is_done(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM nzb_offline WHERE entry_id = ? AND state = 'done')")
        .bind(id)
        .fetch_one(db)
        .await
}

/// The entry to work on: one a restart interrupted, else the longest queued.
pub async fn next(db: &SqlitePool) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT entry_id FROM nzb_offline WHERE state IN ('queued', 'downloading')
         ORDER BY state = 'queued', queued_at, entry_id LIMIT 1",
    )
    .fetch_optional(db)
    .await
}

/// Where a running download stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub total: i64,
    pub done: i64,
    pub missing: i64,
    pub bytes: i64,
}

impl Progress {
    /// Counts an article that is on disk, taking `size` bytes.
    pub fn stored(&mut self, size: u64) {
        self.done += 1;
        self.bytes = self.bytes.saturating_add(i64::try_from(size).unwrap_or(i64::MAX));
    }
}

/// Stores the progress and state of an entry's copy, made from the NZB with `digest`. `false` when
/// the copy was removed or the entry got another NZB meanwhile.
pub async fn update(
    db: &SqlitePool,
    id: i64,
    digest: &[u8],
    state: &str,
    p: Progress,
    error: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE nzb_offline SET state = ?, total = ?, done = ?, missing = ?, bytes = ?, error = ?
         WHERE entry_id = ? AND EXISTS (SELECT 1 FROM nzb_library l WHERE l.id = entry_id AND l.digest = ?)",
    )
    .bind(state)
    .bind(p.total)
    .bind(p.done)
    .bind(p.missing)
    .bind(p.bytes)
    .bind(error)
    .bind(id)
    .bind(digest)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Every library entry's digest, with the state of its copy if it has one.
pub async fn digests(db: &SqlitePool) -> Result<Vec<(i64, Vec<u8>, Option<String>)>, sqlx::Error> {
    sqlx::query_as("SELECT l.id, l.digest, o.state FROM nzb_library l LEFT JOIN nzb_offline o ON o.entry_id = l.id")
        .fetch_all(db)
        .await
}

/// A copy whose files are gone (another disk mounted, a new key): it can be queued again.
pub async fn lost(db: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE nzb_offline SET state = 'failed', done = 0, missing = 0, bytes = 0, error = 'files_missing'
         WHERE entry_id = ?",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Bytes the copies take and how many there are.
pub async fn usage(db: &SqlitePool) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as("SELECT COALESCE(SUM(bytes), 0), COUNT(*) FROM nzb_offline").fetch_one(db).await
}
