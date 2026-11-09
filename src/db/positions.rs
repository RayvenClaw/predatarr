//! Playback positions per principal and release (docs/specs/streaming.md §24).

use sqlx::SqlitePool;

/// Positions one principal keeps; the oldest go first.
pub const MAX_PER_ACTOR: i64 = 1000;

/// What is saved for one release: seconds (0 = nothing to resume), when, its length and whether it is
/// marked watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Saved {
    pub seconds: i64,
    pub updated_at: i64,
    pub duration: i64,
    pub watched: bool,
}

pub async fn get(db: &SqlitePool, actor: &str, key: &str) -> Result<Option<Saved>, sqlx::Error> {
    sqlx::query_as(
        "SELECT seconds, updated_at, duration, watched FROM stream_position WHERE actor = ? AND resume_key = ?",
    )
    .bind(actor)
    .bind(key)
    .fetch_optional(db)
    .await
}

/// What a save carries besides the seconds. `None` leaves what is stored.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extra {
    pub duration: Option<i64>,
    pub watched: Option<bool>,
    /// The library entry being watched; ignored when no such entry exists.
    pub library: Option<i64>,
}

/// Saves a position and forgets what is over the cap.
pub async fn put(
    db: &SqlitePool,
    actor: &str,
    key: &str,
    seconds: Option<i64>,
    now: i64,
    extra: Extra,
) -> Result<(), sqlx::Error> {
    // Past nine tenths of a known length the release counts as watched, unless the caller says.
    let watched = extra.watched.or_else(|| {
        let seconds = seconds?;
        extra
            .duration
            .filter(|d| *d > 0)
            .and_then(|d| (seconds.saturating_mul(10) >= d.saturating_mul(9)).then_some(true))
    });
    let mut tx = super::begin_write(db).await?;
    sqlx::query(
        "INSERT INTO stream_position (actor, resume_key, seconds, updated_at, duration, watched, library_id)
         VALUES (?, ?, COALESCE(?, 0), ?, COALESCE(?, 0), COALESCE(?, 0), (SELECT id FROM nzb_library WHERE id = ?))
         ON CONFLICT (actor, resume_key) DO UPDATE SET
             seconds = CASE WHEN ? IS NULL THEN seconds ELSE excluded.seconds END,
             updated_at = excluded.updated_at,
             duration = CASE WHEN ? IS NULL THEN duration ELSE excluded.duration END,
             watched = CASE WHEN ? IS NULL THEN watched ELSE excluded.watched END,
             library_id = COALESCE(excluded.library_id, library_id)",
    )
    .bind(actor)
    .bind(key)
    .bind(seconds)
    .bind(now)
    .bind(extra.duration)
    .bind(watched)
    .bind(extra.library)
    .bind(seconds)
    .bind(extra.duration)
    .bind(watched)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM stream_position WHERE actor = ?1 AND resume_key IN (
             SELECT resume_key FROM stream_position WHERE actor = ?1
             ORDER BY updated_at DESC, resume_key LIMIT -1 OFFSET ?2)",
    )
    .bind(actor)
    .bind(MAX_PER_ACTOR)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Moves what `actor` saved under `from` (a release's key, as places were kept before they were
/// kept per film or episode) to `to`, unless something is saved under `to` already. True when a row
/// moved.
pub async fn adopt(db: &SqlitePool, actor: &str, from: &str, to: &str) -> Result<bool, sqlx::Error> {
    if from == to {
        return Ok(false);
    }
    let done = sqlx::query(
        "UPDATE stream_position SET resume_key = ?3
         WHERE actor = ?1 AND resume_key = ?2
           AND NOT EXISTS (SELECT 1 FROM stream_position WHERE actor = ?1 AND resume_key = ?3)",
    )
    .bind(actor)
    .bind(from)
    .bind(to)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// What is saved for each of `keys` (those that have a row), in one query.
pub async fn marks(db: &SqlitePool, actor: &str, keys: &[String]) -> Result<Vec<(String, Saved)>, sqlx::Error> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let json = serde_json::to_string(keys).unwrap_or_else(|_| "[]".to_owned());
    let rows: Vec<(String, i64, i64, i64, bool)> = sqlx::query_as(
        "SELECT resume_key, seconds, updated_at, duration, watched FROM stream_position
         WHERE actor = ? AND resume_key IN (SELECT value FROM json_each(?))",
    )
    .bind(actor)
    .bind(json)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(k, seconds, updated_at, duration, watched)| (k, Saved { seconds, updated_at, duration, watched }))
        .collect())
}

/// Where the actor is in each library entry: the latest position saved for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Progress {
    pub library_id: i64,
    pub seconds: i64,
    pub updated_at: i64,
    pub duration: i64,
    pub watched: bool,
}

pub async fn library_progress(db: &SqlitePool, actor: &str) -> Result<Vec<Progress>, sqlx::Error> {
    sqlx::query_as(
        "SELECT library_id, seconds, updated_at, duration, watched FROM stream_position p
         WHERE actor = ?1 AND library_id IS NOT NULL
           AND updated_at = (SELECT MAX(updated_at) FROM stream_position q WHERE q.actor = ?1 AND q.library_id = p.library_id)
         GROUP BY library_id ORDER BY updated_at DESC",
    )
    .bind(actor)
    .fetch_all(db)
    .await
}

/// Marks a whole library entry watched or not for the actor: every position saved for it, and a row of
/// its own (under `key`) when it has none, so a never-played entry can be marked.
pub async fn set_library_watched(
    db: &SqlitePool,
    actor: &str,
    library: i64,
    key: &str,
    watched: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query(
        "UPDATE stream_position SET watched = ?, updated_at = ?, seconds = CASE WHEN ? = 1 THEN 0 ELSE seconds END
         WHERE actor = ? AND library_id = ?",
    )
    .bind(watched)
    .bind(now)
    .bind(watched)
    .bind(actor)
    .bind(library)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO stream_position (actor, resume_key, seconds, updated_at, duration, watched, library_id)
         SELECT ?, ?, 0, ?, 0, ?, id FROM nzb_library WHERE id = ?
         ON CONFLICT (actor, resume_key) DO NOTHING",
    )
    .bind(actor)
    .bind(key)
    .bind(now)
    .bind(watched)
    .bind(library)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Counts for the AI API: rows, watched marks, rows tied to a library entry. No keys, no names.
pub async fn counts(db: &SqlitePool) -> Result<(i64, i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(watched), 0), COALESCE(SUM(library_id IS NOT NULL), 0) FROM stream_position",
    )
    .fetch_one(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: i64) -> String {
        format!("{n:064x}")
    }

    #[tokio::test]
    async fn a_position_belongs_to_one_principal_and_the_newest_stay() {
        let db = crate::db::open_memory().await.unwrap();
        put(&db, "user:a", &key(1), Some(90), 10, Extra::default()).await.unwrap();
        put(&db, "user:a", &key(1), Some(120), 11, Extra::default()).await.unwrap();
        assert_eq!(
            get(&db, "user:a", &key(1)).await.unwrap(),
            Some(Saved { seconds: 120, updated_at: 11, duration: 0, watched: false })
        );
        assert_eq!(get(&db, "user:b", &key(1)).await.unwrap(), None);

        for n in 0..=MAX_PER_ACTOR {
            put(&db, "user:b", &key(n), Some(60), 100 + n, Extra::default()).await.unwrap();
        }
        assert_eq!(get(&db, "user:b", &key(0)).await.unwrap(), None, "the oldest went");
        assert!(get(&db, "user:b", &key(1)).await.unwrap().is_some());
        assert!(get(&db, "user:a", &key(1)).await.unwrap().is_some(), "another principal's are not touched");
    }

    #[tokio::test]
    async fn watched_comes_at_nine_tenths_or_by_hand_and_stays_until_changed() {
        let db = crate::db::open_memory().await.unwrap();
        let known = |d| Extra { duration: Some(d), ..Extra::default() };
        put(&db, "u", &key(1), Some(500), 10, known(1000)).await.unwrap();
        assert!(!get(&db, "u", &key(1)).await.unwrap().unwrap().watched);
        put(&db, "u", &key(1), Some(900), 11, known(1000)).await.unwrap();
        assert!(get(&db, "u", &key(1)).await.unwrap().unwrap().watched, "nine tenths");
        // Going back does not unmark it; a save without a duration leaves it alone.
        put(&db, "u", &key(1), Some(10), 12, Extra::default()).await.unwrap();
        let s = get(&db, "u", &key(1)).await.unwrap().unwrap();
        assert_eq!((s.watched, s.duration), (true, 1000));
        let off = Extra { watched: Some(false), ..Extra::default() };
        put(&db, "u", &key(1), Some(10), 13, off).await.unwrap();
        assert!(!get(&db, "u", &key(1)).await.unwrap().unwrap().watched);
    }

    #[tokio::test]
    async fn marks_and_library_progress_follow_the_library_entry() {
        let db = crate::db::open_memory().await.unwrap();
        // A library entry is needed for the tie.
        sqlx::query(
            "INSERT INTO nzb_library (id, name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
             VALUES (7, 'x', zeroblob(32), 1, 1, 1, 1, zeroblob(1))",
        )
        .execute(&db)
        .await
        .unwrap();
        let lib = |id| Extra { library: Some(id), duration: Some(100), ..Extra::default() };
        put(&db, "u", &key(1), Some(30), 10, lib(7)).await.unwrap();
        put(&db, "u", &key(2), Some(40), 20, lib(7)).await.unwrap();
        put(&db, "u", &key(3), Some(5), 30, lib(999)).await.unwrap();
        put(&db, "other", &key(4), Some(50), 40, lib(7)).await.unwrap();
        let progress = library_progress(&db, "u").await.unwrap();
        assert_eq!(progress.len(), 1, "the latest position of entry 7 only; 999 does not exist");
        assert_eq!((progress[0].library_id, progress[0].seconds, progress[0].watched), (7, 40, false));
        let found = marks(&db, "u", &[key(1), key(3), key(9)]).await.unwrap();
        assert_eq!(found.len(), 2);
        // Marking the entry watched covers its positions and survives having none.
        set_library_watched(&db, "u", 7, &key(100), true, 50).await.unwrap();
        assert!(library_progress(&db, "u").await.unwrap()[0].watched);
        assert_eq!(counts(&db).await.unwrap().1, 3, "u's two rows and the mark's own; other's stays unmarked");
        set_library_watched(&db, "u", 7, &key(100), false, 60).await.unwrap();
        assert!(!library_progress(&db, "u").await.unwrap()[0].watched);
        // Deleting the entry takes its positions along.
        sqlx::query("DELETE FROM nzb_library WHERE id = 7").execute(&db).await.unwrap();
        assert!(library_progress(&db, "u").await.unwrap().is_empty());
    }
}
