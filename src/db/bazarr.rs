//! The optional Bazarr connection of an instance (docs/specs/bazarr.md).

use sqlx::{SqliteExecutor, SqlitePool};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BazarrRow {
    pub instance_id: i64,
    pub base_url: String,
    pub api_key_enc: Vec<u8>,
    pub allow_http: bool,
    pub version: Option<String>,
    pub last_error: Option<String>,
    pub last_ok_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

pub fn api_key_aad(instance_id: i64) -> Vec<u8> {
    format!("bazarr:{instance_id}:api_key").into_bytes()
}

const COLS: &str =
    "instance_id, base_url, api_key_enc, allow_http, version, last_error, last_ok_at, created_at, updated_at";

pub async fn get(db: impl SqliteExecutor<'_>, instance_id: i64) -> Result<Option<BazarrRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM bazarr WHERE instance_id = ?")))
        .bind(instance_id)
        .fetch_optional(db)
        .await
}

/// Store the connection, replacing any earlier one.
pub async fn put(
    db: &SqlitePool,
    instance_id: i64,
    base_url: &str,
    api_key_enc: &[u8],
    allow_http: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO bazarr (instance_id, base_url, api_key_enc, allow_http, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET base_url = excluded.base_url, api_key_enc = excluded.api_key_enc,
           allow_http = excluded.allow_http, version = NULL, last_error = NULL, last_ok_at = NULL,
           updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(base_url)
    .bind(api_key_enc)
    .bind(allow_http)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Change the URL or `allow_http` without touching the key.
pub async fn put_url(
    db: &SqlitePool,
    instance_id: i64,
    base_url: &str,
    allow_http: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE bazarr SET base_url = ?, allow_http = ?, updated_at = ? WHERE instance_id = ?")
        .bind(base_url)
        .bind(allow_http)
        .bind(now)
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete(db: impl SqliteExecutor<'_>, instance_id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM bazarr WHERE instance_id = ?").bind(instance_id).execute(db).await?.rows_affected() > 0)
}

/// Record how the last request went: `error` is a code, `None` a success.
pub async fn record(
    db: &SqlitePool,
    instance_id: i64,
    error: Option<&str>,
    version: Option<&str>,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE bazarr SET last_error = ?1, last_ok_at = CASE WHEN ?1 IS NULL THEN ?2 ELSE last_ok_at END,
           version = COALESCE(?3, version) WHERE instance_id = ?4",
    )
    .bind(error)
    .bind(now)
    .bind(version)
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Ids of the instances that have a Bazarr connection.
pub async fn instance_ids(db: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT instance_id FROM bazarr").fetch_all(db).await
}
