//! Series-level ignore (SPEC §4.5): one row per ignored series, copied onto its episodes, the
//! ones there and the ones the sync adds later.

use sqlx::SqlitePool;

use super::library::IGNORE_FOREVER;

/// One ignored series.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SeriesIgnore {
    pub instance_id: i64,
    pub series_arr_id: i64,
    pub until: i64,
    pub reason: Option<String>,
    pub created_at: i64,
    /// The series' title, from one of its episodes.
    pub title: Option<String>,
    /// Episodes the ignore covers now.
    pub episodes: i64,
}

impl SeriesIgnore {
    /// `None` for "forever".
    pub fn until_at(&self) -> Option<i64> {
        (self.until < IGNORE_FOREVER).then_some(self.until)
    }
}

const SELECT: &str = "SELECT s.instance_id, s.series_arr_id, s.until, s.reason, s.created_at,
        (SELECT i.title FROM item i WHERE i.instance_id = s.instance_id AND i.kind = 'episode'
                                      AND i.series_arr_id = s.series_arr_id LIMIT 1) AS title,
        (SELECT COUNT(*) FROM item i WHERE i.instance_id = s.instance_id AND i.kind = 'episode'
                                       AND i.series_arr_id = s.series_arr_id) AS episodes
    FROM series_ignore s";

/// The series' ignore, if it is in force.
pub async fn get(
    db: &SqlitePool,
    instance_id: i64,
    series_arr_id: i64,
    now: i64,
) -> Result<Option<SeriesIgnore>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE s.instance_id = ? AND s.series_arr_id = ? AND s.until > ?"
    )))
    .bind(instance_id)
    .bind(series_arr_id)
    .bind(now)
    .fetch_optional(db)
    .await
}

/// Every ignore in force, by title.
pub async fn list(db: &SqlitePool, now: i64) -> Result<Vec<SeriesIgnore>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE s.until > ? ORDER BY title, s.series_arr_id")))
        .bind(now)
        .fetch_all(db)
        .await
}

/// Ignore the series until `until`: its episodes now and, through [`apply`], later ones. An
/// episode a person ignored on its own keeps that ignore while it lasts. Returns the episodes
/// covered, 0 when the series has none (nothing is stored then).
pub async fn set(
    db: &SqlitePool,
    instance_id: i64,
    series_arr_id: i64,
    until: i64,
    reason: Option<&str>,
    now: i64,
) -> Result<u64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let present: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ? LIMIT 1",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .fetch_optional(&mut *tx)
    .await?;
    if present.is_none() {
        return Ok(0);
    }
    sqlx::query(
        "INSERT INTO series_ignore (instance_id, series_arr_id, until, reason, created_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, series_arr_id) DO UPDATE SET until = excluded.until, reason = excluded.reason",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .bind(until)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    // Ignoring takes back a manual hunt request still waiting in the queue, as `set_ignored` does.
    let done = sqlx::query(
        "INSERT INTO item_hunt (item_id, ignored_until, ignore_reason, series_ignored)
         SELECT i.id, ?3, ?4, 1 FROM item i
         WHERE i.instance_id = ?1 AND i.kind = 'episode' AND i.series_arr_id = ?2
         ON CONFLICT (item_id) DO UPDATE SET ignored_until = excluded.ignored_until,
           ignore_reason = excluded.ignore_reason, series_ignored = 1,
           state = CASE WHEN item_hunt.state = 'queued' THEN 'idle' ELSE item_hunt.state END
         WHERE item_hunt.ignored_until IS NULL OR item_hunt.ignored_until <= ?5 OR item_hunt.series_ignored = 1",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .bind(until)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

/// Undo the series' ignore: the episodes it ignored are hunted again. Whether there was one.
pub async fn clear(db: &SqlitePool, instance_id: i64, series_arr_id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let done = sqlx::query("DELETE FROM series_ignore WHERE instance_id = ? AND series_arr_id = ?")
        .bind(instance_id)
        .bind(series_arr_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE item_hunt SET ignored_until = NULL, ignore_reason = NULL, series_ignored = 0
         WHERE series_ignored = 1 AND item_id IN (
           SELECT id FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ?)",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

/// After the sync added or changed episodes: give the ones of an ignored series the ignore, and
/// forget series ignores that ran out. An episode a person unignored (still flagged) stays
/// unignored, and one with an ignore of its own keeps it. One indexed lookup when no series is
/// ignored, which is nearly always.
pub async fn apply(db: &SqlitePool, instance_id: i64, now: i64) -> Result<u64, sqlx::Error> {
    let any: Option<i64> = sqlx::query_scalar("SELECT 1 FROM series_ignore WHERE instance_id = ? LIMIT 1")
        .bind(instance_id)
        .fetch_optional(db)
        .await?;
    if any.is_none() {
        return Ok(0);
    }
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM series_ignore WHERE instance_id = ? AND until <= ?")
        .bind(instance_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let done = sqlx::query(
        "INSERT INTO item_hunt (item_id, ignored_until, ignore_reason, series_ignored)
         SELECT i.id, s.until, s.reason, 1 FROM series_ignore s
         JOIN item i ON i.instance_id = s.instance_id AND i.kind = 'episode' AND i.series_arr_id = s.series_arr_id
         WHERE s.instance_id = ?1
         ON CONFLICT (item_id) DO UPDATE SET ignored_until = excluded.ignored_until,
           ignore_reason = excluded.ignore_reason, series_ignored = 1
         WHERE item_hunt.series_ignored = 0 AND (item_hunt.ignored_until IS NULL OR item_hunt.ignored_until <= ?2)",
    )
    .bind(instance_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}
