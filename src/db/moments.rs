//! Moments: spots in a saved video a person marked (docs/specs/moments.md), each its owner's own.

use sqlx::SqlitePool;

/// Moments one person can keep. They are typed by hand, so a full list refuses rather than forgets.
pub const MAX_PER_OWNER: i64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MomentRow {
    pub id: i64,
    pub library_id: i64,
    /// The file that played, as the release names it.
    pub video: String,
    /// The release held no other video.
    pub only_video: bool,
    pub at_ms: i64,
    pub note: String,
    pub created_at: i64,
}

/// A moment with the library entry it lies in.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ListedRow {
    #[sqlx(flatten)]
    pub moment: MomentRow,
    pub name: String,
    pub poster_version: Option<String>,
}

pub struct NewMoment<'a> {
    pub library_id: i64,
    pub video: &'a str,
    pub only_video: bool,
    pub at_ms: i64,
    pub note: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    Done(i64),
    Full,
    /// The library entry was deleted meanwhile.
    NoEntry,
}

/// All of the owner's moments, newest first.
pub async fn list(db: &SqlitePool, owner: &str) -> Result<Vec<ListedRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.id, m.library_id, m.video, m.only_video, m.at_ms, m.note, m.created_at, l.name,
                p.image_version AS poster_version
         FROM moment m JOIN nzb_library l ON l.id = m.library_id LEFT JOIN nzb_poster p ON p.entry_id = l.id
         WHERE m.owner = ? ORDER BY m.created_at DESC, m.id DESC",
    )
    .bind(owner)
    .fetch_all(db)
    .await
}

/// The owner's moments in one library entry, in playing order.
pub async fn of_entry(db: &SqlitePool, owner: &str, library: i64) -> Result<Vec<MomentRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, library_id, video, only_video, at_ms, note, created_at FROM moment
         WHERE library_id = ? AND owner = ? ORDER BY at_ms, id",
    )
    .bind(library)
    .bind(owner)
    .fetch_all(db)
    .await
}

pub async fn get(db: &SqlitePool, owner: &str, id: i64) -> Result<Option<MomentRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, library_id, video, only_video, at_ms, note, created_at FROM moment WHERE id = ? AND owner = ?",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(db)
    .await
}

pub async fn insert(db: &SqlitePool, owner: &str, m: &NewMoment<'_>, now: i64) -> Result<Added, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let entry: Option<i64> = sqlx::query_scalar("SELECT id FROM nzb_library WHERE id = ?")
        .bind(m.library_id)
        .fetch_optional(&mut *tx)
        .await?;
    if entry.is_none() {
        return Ok(Added::NoEntry);
    }
    let kept: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM moment WHERE owner = ?").bind(owner).fetch_one(&mut *tx).await?;
    if kept >= MAX_PER_OWNER {
        return Ok(Added::Full);
    }
    let done = sqlx::query(
        "INSERT INTO moment (owner, library_id, video, only_video, at_ms, note, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(owner)
    .bind(m.library_id)
    .bind(m.video)
    .bind(m.only_video)
    .bind(m.at_ms)
    .bind(m.note)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Added::Done(done.last_insert_rowid()))
}

pub async fn set_note(db: &SqlitePool, owner: &str, id: i64, note: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE moment SET note = ? WHERE id = ? AND owner = ?")
        .bind(note)
        .bind(id)
        .bind(owner)
        .execute(db)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn delete(db: &SqlitePool, owner: &str, id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM moment WHERE id = ? AND owner = ?").bind(id).bind(owner).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_full_list_refuses_and_a_deleted_entry_takes_its_moments() {
        let db = crate::db::open_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO nzb_library (id, name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
             VALUES (7, 'x', zeroblob(32), 1, 1, 1, 1, zeroblob(1))",
        )
        .execute(&db)
        .await
        .unwrap();
        let new = |library_id| NewMoment { library_id, video: "v.mkv", only_video: true, at_ms: 5, note: "" };
        assert_eq!(insert(&db, "u", &new(8), 1).await.unwrap(), Added::NoEntry);
        for _ in 0..MAX_PER_OWNER {
            assert!(matches!(insert(&db, "u", &new(7), 1).await.unwrap(), Added::Done(_)));
        }
        assert_eq!(insert(&db, "u", &new(7), 1).await.unwrap(), Added::Full);
        assert!(matches!(insert(&db, "other", &new(7), 1).await.unwrap(), Added::Done(_)), "each has their own");
        sqlx::query("DELETE FROM nzb_library WHERE id = 7").execute(&db).await.unwrap();
        assert!(list(&db, "u").await.unwrap().is_empty() && list(&db, "other").await.unwrap().is_empty());
    }
}
