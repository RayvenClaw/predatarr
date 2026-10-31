//! Saved NZB files (docs/specs/nzb-library.md). Every query binds its parameters, and the sealed
//! columns are only read by [`sealed`].

use sqlx::SqlitePool;

/// Entries the library holds at most.
pub const MAX_ENTRIES: i64 = 5000;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EntryRow {
    pub id: i64,
    pub name: String,
    pub indexer: Option<String>,
    pub files: i64,
    pub posted_bytes: i64,
    pub nzb_bytes: i64,
    pub created_at: i64,
    pub last_played_at: Option<i64>,
}

const COLUMNS: &str = "id, name, indexer, files, posted_bytes, nzb_bytes, created_at, last_played_at";

/// What a stream or a download needs of an entry.
#[derive(sqlx::FromRow)]
pub struct SealedRow {
    pub name: String,
    pub indexer: Option<String>,
    pub digest: Vec<u8>,
    pub password_enc: Option<Vec<u8>>,
    pub body_enc: Vec<u8>,
}

pub struct NewEntry<'a> {
    pub name: &'a str,
    pub indexer: Option<&'a str>,
    pub digest: &'a [u8; 32],
    pub files: i64,
    pub posted_bytes: i64,
    pub nzb_bytes: i64,
    pub password_enc: Option<&'a [u8]>,
    pub body_enc: &'a [u8],
}

pub enum Inserted {
    New(i64),
    /// The same NZB is already saved, as this entry.
    Existing(i64),
    Full,
}

/// Newest first.
pub async fn list(db: &SqlitePool) -> Result<Vec<EntryRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM nzb_library ORDER BY created_at DESC, id DESC")))
        .fetch_all(db)
        .await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<EntryRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM nzb_library WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn sealed(db: &SqlitePool, id: i64) -> Result<Option<SealedRow>, sqlx::Error> {
    sqlx::query_as("SELECT name, indexer, digest, password_enc, body_enc FROM nzb_library WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// The digest of an entry, without reading its sealed columns.
pub async fn digest(db: &SqlitePool, id: i64) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT digest FROM nzb_library WHERE id = ?").bind(id).fetch_optional(db).await
}

/// The entry holding the NZB with this digest.
pub async fn id_of(db: &SqlitePool, digest: &[u8; 32]) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM nzb_library WHERE digest = ?").bind(digest.as_slice()).fetch_optional(db).await
}

/// Stores an entry unless its NZB is already saved or the library is full, in one write transaction so
/// two saves at once can neither pass the limit nor fail on the digest.
pub async fn insert(db: &SqlitePool, e: &NewEntry<'_>, now: i64) -> Result<Inserted, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM nzb_library WHERE digest = ?")
        .bind(e.digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(id) = existing {
        return Ok(Inserted::Existing(id));
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nzb_library").fetch_one(&mut *tx).await?;
    if count >= MAX_ENTRIES {
        return Ok(Inserted::Full);
    }
    let id = sqlx::query_scalar(
        "INSERT INTO nzb_library (name, indexer, digest, files, posted_bytes, nzb_bytes, created_at, password_enc, body_enc)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(e.name)
    .bind(e.indexer)
    .bind(e.digest.as_slice())
    .bind(e.files)
    .bind(e.posted_bytes)
    .bind(e.nzb_bytes)
    .bind(now)
    .bind(e.password_enc)
    .bind(e.body_enc)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Inserted::New(id))
}

/// Whether the entry exists.
pub async fn rename(db: &SqlitePool, id: i64, name: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE nzb_library SET name = ? WHERE id = ?").bind(name).bind(id).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

/// Whether the entry existed.
pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM nzb_library WHERE id = ?").bind(id).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

pub async fn mark_played(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE nzb_library SET last_played_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}
