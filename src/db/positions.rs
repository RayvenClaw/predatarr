//! Playback positions per principal and release (docs/specs/streaming.md §24).

use sqlx::SqlitePool;

/// Positions one principal keeps; the oldest go first.
pub const MAX_PER_ACTOR: i64 = 1000;

/// The saved position: seconds (0 = nothing to resume) and when it was saved.
pub async fn get(db: &SqlitePool, actor: &str, key: &str) -> Result<Option<(i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT seconds, updated_at FROM stream_position WHERE actor = ? AND resume_key = ?")
        .bind(actor)
        .bind(key)
        .fetch_optional(db)
        .await
}

/// Saves a position and forgets what is over the cap.
pub async fn put(db: &SqlitePool, actor: &str, key: &str, seconds: i64, now: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query(
        "INSERT INTO stream_position (actor, resume_key, seconds, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (actor, resume_key) DO UPDATE SET seconds = excluded.seconds, updated_at = excluded.updated_at",
    )
    .bind(actor)
    .bind(key)
    .bind(seconds)
    .bind(now)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: i64) -> String {
        format!("{n:064x}")
    }

    #[tokio::test]
    async fn a_position_belongs_to_one_principal_and_the_newest_stay() {
        let db = crate::db::open_memory().await.unwrap();
        put(&db, "user:a", &key(1), 90, 10).await.unwrap();
        put(&db, "user:a", &key(1), 120, 11).await.unwrap();
        assert_eq!(get(&db, "user:a", &key(1)).await.unwrap(), Some((120, 11)));
        assert_eq!(get(&db, "user:b", &key(1)).await.unwrap(), None);

        for n in 0..=MAX_PER_ACTOR {
            put(&db, "user:b", &key(n), 60, 100 + n).await.unwrap();
        }
        assert_eq!(get(&db, "user:b", &key(0)).await.unwrap(), None, "the oldest went");
        assert!(get(&db, "user:b", &key(1)).await.unwrap().is_some());
        assert!(get(&db, "user:a", &key(1)).await.unwrap().is_some(), "another principal's are not touched");
    }
}
