//! What came out lately, and the hunt rows its timing changes (SPEC §5.4.1).

use sqlx::SqlitePool;

/// An open finding of an item that came out lately.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Recent {
    pub item_id: i64,
    pub kinds: i64,
    pub target_id: Option<i64>,
    pub state: String,
    pub cooldown_until: Option<i64>,
    pub last_searched_at: Option<i64>,
    /// When a release check last looked.
    pub checked_at: Option<i64>,
    pub air_date: Option<i64>,
    pub digital_release: Option<i64>,
    pub physical_release: Option<i64>,
}

impl Recent {
    /// The newest of its dates that has passed. A cinema date is none of them: what turns up then
    /// is filmed off a screen.
    pub fn released_at(&self, now: i64) -> Option<i64> {
        [self.air_date, self.digital_release, self.physical_release].into_iter().flatten().filter(|&t| t <= now).max()
    }
}

const COLUMNS: &str = "i.id AS item_id, f.kinds, f.target_id, COALESCE(h.state, 'idle') AS state, h.cooldown_until, \
                       h.last_searched_at, c.checked_at, i.air_date";
const JOINS: &str = "JOIN finding f ON f.item_id = i.id AND f.status IN ('violation', 'missing') \
                     LEFT JOIN item_hunt h ON h.item_id = i.id LEFT JOIN release_check c ON c.item_id = i.id";

/// Open findings of episodes and movies with a release date from `since` to `now`.
pub async fn recent(db: &SqlitePool, instance_id: i64, since: i64, now: i64) -> Result<Vec<Recent>, sqlx::Error> {
    // A movie's dates are in its library browser row, which every read of the movie writes.
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "WITH movie AS MATERIALIZED (
           SELECT arr_id, json_extract(detail_json, '$.digital_release') AS digital_release,
                  json_extract(detail_json, '$.physical_release') AS physical_release
           FROM library_title WHERE instance_id = ?1 AND kind = 'movie')
         SELECT {COLUMNS}, NULL AS digital_release, NULL AS physical_release FROM item i {JOINS}
         WHERE i.instance_id = ?1 AND i.kind = 'episode' AND i.air_date BETWEEN ?2 AND ?3
         UNION ALL
         SELECT {COLUMNS}, m.digital_release, m.physical_release
         FROM movie m JOIN item i ON i.instance_id = ?1 AND i.kind = 'movie' AND i.arr_id = m.arr_id {JOINS}
         WHERE m.digital_release BETWEEN ?2 AND ?3 OR m.physical_release BETWEEN ?2 AND ?3"
    )))
    .bind(instance_id)
    .bind(since)
    .bind(now)
    .fetch_all(db)
    .await
}

/// The release dates of one item: [`Recent::released_at`] of it, whatever its finding.
pub async fn released_at(db: &SqlitePool, item_id: i64, now: i64) -> Result<Option<i64>, sqlx::Error> {
    let dates: Option<(Option<i64>, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT i.air_date, json_extract(t.detail_json, '$.digital_release'),
                json_extract(t.detail_json, '$.physical_release')
         FROM item i LEFT JOIN library_title t
           ON i.kind = 'movie' AND t.instance_id = i.instance_id AND t.kind = 'movie' AND t.arr_id = i.arr_id
         WHERE i.id = ?",
    )
    .bind(item_id)
    .fetch_optional(db)
    .await?;
    Ok(dates.and_then(|(a, d, p)| [a, d, p].into_iter().flatten().filter(|&t| t <= now).max()))
}

/// Keep the automatic hunt off each item until the time given with it.
pub async fn hold(db: &SqlitePool, items: &[(i64, i64)], now: i64) -> Result<(), sqlx::Error> {
    let mut bulk = super::Bulk::new(db);
    for (item, until) in items {
        sqlx::query(
            "INSERT INTO item_hunt (item_id, state, cooldown_until, updated_at) VALUES (?1, 'cooldown', ?2, ?3)
             ON CONFLICT (item_id) DO UPDATE SET state = 'cooldown', cooldown_until = excluded.cooldown_until,
               empty_searches = 0, updated_at = excluded.updated_at",
        )
        .bind(item)
        .bind(until)
        .bind(now)
        .execute(bulk.conn().await?)
        .await?;
    }
    bulk.commit().await
}

/// End the wait of these items; searches that brought nothing count afresh.
pub async fn due(db: &SqlitePool, items: &[i64], now: i64) -> Result<(), sqlx::Error> {
    for chunk in items.chunks(500) {
        sqlx::query(
            "UPDATE item_hunt SET cooldown_until = NULL, empty_searches = 0, updated_at = ?
             WHERE item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(now)
        .bind(serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into()))
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Episodes whose air date passed since they were read are available now, as the next full sync
/// would say. Returns their item ids.
pub async fn mark_aired(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE item SET available = 1, synced_at = ?2
         WHERE instance_id = ?1 AND kind = 'episode' AND available = 0 AND air_date <= ?2 RETURNING id",
    )
    .bind(instance_id)
    .bind(now)
    .fetch_all(db)
    .await
}

/// Movies (*arr ids) Radarr called unavailable, with a date after `since` that has passed.
pub async fn movies_out(db: &SqlitePool, instance_id: i64, since: i64, now: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT i.arr_id FROM item i
         JOIN library_title t ON t.instance_id = i.instance_id AND t.kind = 'movie' AND t.arr_id = i.arr_id
         WHERE i.instance_id = ?1 AND i.kind = 'movie' AND i.available = 0 AND EXISTS (
           SELECT 1 FROM json_each(json_array(json_extract(t.detail_json, '$.in_cinemas'),
             json_extract(t.detail_json, '$.digital_release'), json_extract(t.detail_json, '$.physical_release')))
           WHERE value > ?2 AND value <= ?3)",
    )
    .bind(instance_id)
    .bind(since)
    .bind(now)
    .fetch_all(db)
    .await
}
