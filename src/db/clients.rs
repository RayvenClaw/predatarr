//! Keys for tools other than Radarr and Sonarr (docs/specs/indexer-proxy.md §5.11). Every query
//! binds its parameters.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ClientRow {
    pub id: i64,
    pub name: String,
    pub key_enc: Vec<u8>,
    pub enabled: bool,
    /// JSON array of indexer ids; empty = every enabled indexer.
    pub indexer_ids: String,
    /// JSON array of category ids; empty = every category.
    pub categories: String,
    pub min_seeders: i64,
    pub requests_per_minute: i64,
    pub grabs_per_day: Option<i64>,
    /// Searches per UTC day; `None`: no limit of its own.
    pub queries_per_day: Option<i64>,
    pub created_at: i64,
    pub rotated_at: Option<i64>,
    pub last_used_at: Option<i64>,
}

impl ClientRow {
    /// `None` when the stored list can't be read. An empty list means every indexer, so an
    /// unreadable one must never fall back to it: it allows none.
    pub fn allowed_indexers(&self) -> Option<Vec<i64>> {
        serde_json::from_str(&self.indexer_ids).ok()
    }

    /// `None` when the stored list can't be read (see `allowed_indexers`).
    pub fn allowed_categories(&self) -> Option<Vec<u32>> {
        serde_json::from_str(&self.categories).ok()
    }

    /// Switched on, with both of its lists readable.
    pub fn usable(&self) -> bool {
        self.enabled && self.allowed_indexers().is_some() && self.allowed_categories().is_some()
    }

    /// Whether this client may use indexer `id`.
    pub fn may_use(&self, id: i64) -> bool {
        self.usable() && self.allowed_indexers().is_some_and(|list| list.is_empty() || list.contains(&id))
    }
}

pub fn key_aad(id: i64) -> Vec<u8> {
    format!("clientkey:{id}").into_bytes()
}

/// The settings of a client, as written.
pub struct ClientSettings<'a> {
    pub name: &'a str,
    pub enabled: bool,
    pub indexer_ids: &'a str,
    pub categories: &'a str,
    pub min_seeders: i64,
    pub requests_per_minute: i64,
    pub grabs_per_day: Option<i64>,
    pub queries_per_day: Option<i64>,
}

const COLS: &str = "id, name, key_enc, enabled, indexer_ids, categories, min_seeders, requests_per_minute,
    grabs_per_day, queries_per_day, created_at, rotated_at, last_used_at";

pub async fn list(db: &SqlitePool) -> Result<Vec<ClientRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM client_key ORDER BY name"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ClientRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM client_key WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn name_taken(db: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM client_key WHERE name = ? AND (? IS NULL OR id <> ?))")
        .bind(name)
        .bind(except)
        .bind(except)
        .fetch_one(db)
        .await
}

/// At most this many keys: what a configuration restore takes.
pub const MAX_CLIENTS: i64 = 200;

/// Insert with a placeholder key (`None` once `MAX_CLIENTS` exist), then store the key under its own id (the AAD names the id).
pub async fn insert(
    db: &SqlitePool,
    s: &ClientSettings<'_>,
    encrypt_key: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO client_key (name, key_enc, enabled, indexer_ids, categories, min_seeders,
            requests_per_minute, grabs_per_day, queries_per_day, created_at)
         SELECT ?, x'', ?, ?, ?, ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM client_key) < ? RETURNING id",
    )
    .bind(s.name)
    .bind(s.enabled)
    .bind(s.indexer_ids)
    .bind(s.categories)
    .bind(s.min_seeders)
    .bind(s.requests_per_minute)
    .bind(s.grabs_per_day)
    .bind(s.queries_per_day)
    .bind(now)
    .bind(MAX_CLIENTS)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = id else { return Ok(None) };
    sqlx::query("UPDATE client_key SET key_enc = ? WHERE id = ?")
        .bind(encrypt_key(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn update(db: &SqlitePool, id: i64, s: &ClientSettings<'_>) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "UPDATE client_key SET name = ?, enabled = ?, indexer_ids = ?, categories = ?, min_seeders = ?,
           requests_per_minute = ?, grabs_per_day = ?, queries_per_day = ? WHERE id = ?",
    )
    .bind(s.name)
    .bind(s.enabled)
    .bind(s.indexer_ids)
    .bind(s.categories)
    .bind(s.min_seeders)
    .bind(s.requests_per_minute)
    .bind(s.grabs_per_day)
    .bind(s.queries_per_day)
    .bind(id)
    .execute(db)
    .await?
    .rows_affected()
        > 0)
}

pub async fn set_key(db: &SqlitePool, id: i64, key_enc: &[u8], now: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("UPDATE client_key SET key_enc = ?, rotated_at = ? WHERE id = ?")
        .bind(key_enc)
        .bind(now)
        .bind(id)
        .execute(db)
        .await?
        .rows_affected()
        > 0)
}

/// Drop ids of indexers that no longer exist from every key's list. Indexer ids can be reused, so a
/// kept id could later open a new indexer; and an emptied list would mean every indexer, so a key
/// left with none is switched off instead and reaches nothing until someone chooses again.
/// Migration 0103 runs the same two statements once.
pub async fn prune_indexers(conn: &mut sqlx::SqliteConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE client_key SET enabled = 0
         WHERE json_array_length(indexer_ids) > 0
           AND NOT EXISTS (SELECT 1 FROM json_each(client_key.indexer_ids) j JOIN indexer i ON i.id = j.value)",
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE client_key SET indexer_ids = (
            SELECT json_group_array(id) FROM (
                SELECT i.id FROM json_each(client_key.indexer_ids) j JOIN indexer i ON i.id = j.value ORDER BY i.id))
         WHERE EXISTS (
            SELECT 1 FROM json_each(client_key.indexer_ids) j WHERE j.value NOT IN (SELECT id FROM indexer))",
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM client_key WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// Note a use, at most once a minute.
pub async fn touch(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE client_key SET last_used_at = ? WHERE id = ? AND COALESCE(last_used_at, 0) < ? - 60")
        .bind(now)
        .bind(id)
        .bind(now)
        .execute(db)
        .await?;
    Ok(())
}

/// Count one grab for the day unless the limit is spent. `false` = no grab left.
pub async fn take_grab(db: &SqlitePool, id: i64, day: i64, limit: Option<i64>) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO client_usage (client_id, day, grabs) SELECT ?1, ?2, 1 WHERE ?3 IS NULL OR ?3 > 0
         ON CONFLICT (client_id, day) DO UPDATE SET grabs = grabs + 1 WHERE ?3 IS NULL OR grabs < ?3",
    )
    .bind(id)
    .bind(day)
    .bind(limit)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Count one search of a client on `day` if it is below `limit` (`None`: no limit). False when
/// the day's searches are used up.
pub async fn take_query(db: &SqlitePool, id: i64, day: i64, limit: Option<i64>) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO client_usage (client_id, day, queries) SELECT ?1, ?2, 1 WHERE ?3 IS NULL OR ?3 > 0
         ON CONFLICT (client_id, day) DO UPDATE SET queries = queries + 1 WHERE ?3 IS NULL OR queries < ?3",
    )
    .bind(id)
    .bind(day)
    .bind(limit)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Searches a client made on a day.
pub async fn queries_on(db: &SqlitePool, id: i64, day: i64) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query_scalar("SELECT queries FROM client_usage WHERE client_id = ? AND day = ?")
        .bind(id)
        .bind(day)
        .fetch_optional(db)
        .await?
        .unwrap_or(0))
}

/// Grabs a client took on a day.
pub async fn grabs_on(db: &SqlitePool, id: i64, day: i64) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query_scalar("SELECT grabs FROM client_usage WHERE client_id = ? AND day = ?")
        .bind(id)
        .bind(day)
        .fetch_optional(db)
        .await?
        .unwrap_or(0))
}

/// Forget grab counts older than `before_day`.
pub async fn trim(db: &SqlitePool, before_day: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM client_usage WHERE day < ?").bind(before_day).execute(db).await?.rows_affected())
}
