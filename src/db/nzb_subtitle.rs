//! Subtitle files saved with a library entry (docs/specs/streaming.md §38). Every query binds its
//! parameters; the sealed body is only read by [`list`] for the entry that asks.

use sqlx::SqlitePool;

/// Files an entry keeps at most.
pub const MAX_PER_ENTRY: i64 = 8;

#[derive(Debug, sqlx::FromRow)]
pub struct Row {
    pub id: i64,
    pub language: String,
    pub forced: bool,
    pub sdh: bool,
    pub body_enc: Vec<u8>,
}

pub struct New<'a> {
    pub entry_id: i64,
    pub language: &'a str,
    pub forced: bool,
    pub sdh: bool,
    pub bytes: i64,
    pub body_enc: &'a [u8],
}

/// How many files the entry keeps.
pub async fn count(db: &SqlitePool, entry_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM nzb_subtitle WHERE entry_id = ?").bind(entry_id).fetch_one(db).await
}

/// Adds a file unless the entry is full (`None`). The count and the insert are one statement, so two
/// uploads at once cannot pass the limit together.
pub async fn add(db: &SqlitePool, n: &New<'_>, now: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO nzb_subtitle (entry_id, created_at, language, forced, sdh, bytes, body_enc)
         SELECT ?, ?, ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM nzb_subtitle WHERE entry_id = ?) < ?
         RETURNING id",
    )
    .bind(n.entry_id)
    .bind(now)
    .bind(n.language)
    .bind(n.forced)
    .bind(n.sdh)
    .bind(n.bytes)
    .bind(n.body_enc)
    .bind(n.entry_id)
    .bind(MAX_PER_ENTRY)
    .fetch_optional(db)
    .await
}

/// What a subtitle file is sealed to: its entry (`predatarr rekey` reseals under the same).
pub fn aad(entry_id: i64) -> Vec<u8> {
    format!("nzb_subtitle:{entry_id}").into_bytes()
}

/// The entry's files, oldest first.
pub async fn list(db: &SqlitePool, entry_id: i64) -> Result<Vec<Row>, sqlx::Error> {
    sqlx::query_as("SELECT id, language, forced, sdh, body_enc FROM nzb_subtitle WHERE entry_id = ? ORDER BY id")
        .bind(entry_id)
        .fetch_all(db)
        .await
}

/// Deletes one file of the entry; whether there was one.
pub async fn remove(db: &SqlitePool, entry_id: i64, id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM nzb_subtitle WHERE id = ? AND entry_id = ?")
        .bind(id)
        .bind(entry_id)
        .execute(db)
        .await?;
    Ok(done.rows_affected() > 0)
}
