//! Saved NZB files (docs/specs/nzb-library.md). Every query binds its parameters, and the sealed
//! columns are only read by [`sealed`].

use std::collections::HashMap;

use sqlx::SqlitePool;

/// Entries the library holds at most.
pub const MAX_ENTRIES: i64 = 5000;
/// Folders it holds at most.
pub const MAX_FOLDERS: i64 = 1000;
/// Folders inside each other, counting the outermost.
pub const MAX_DEPTH: usize = 4;
/// The folder a saved NZB lands in. It stays at the top and cannot be deleted.
pub const UNSORTED: i64 = 1;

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
    pub folder_id: i64,
    pub poster_version: Option<String>,
    /// Size of what the entry's last start left, sealed.
    pub start_bytes: Option<i64>,
    /// When the oldest file of the NZB was posted (its own `date`), if known.
    pub posted_at: Option<i64>,
    /// The last availability check: `ok`, `partial` or `expired`; none yet if absent.
    pub avail_state: Option<String>,
    pub avail_checked_at: Option<i64>,
    pub avail_sampled: i64,
    pub avail_missing: i64,
    /// The offline copy's columns, all absent without one.
    pub offline_state: Option<String>,
    pub offline_total: Option<i64>,
    pub offline_done: Option<i64>,
    pub offline_missing: Option<i64>,
    pub offline_bytes: Option<i64>,
    pub offline_error: Option<String>,
}

/// Reads no sealed column and no image: the poster's version and the record's size sit ahead of their bytes.
const ENTRIES: &str =
    "SELECT l.id, l.name, l.indexer, l.files, l.posted_bytes, l.nzb_bytes, l.created_at, l.last_played_at,
        l.folder_id, p.image_version AS poster_version, s.bytes AS start_bytes,
        l.posted_at, l.avail_state, l.avail_checked_at, l.avail_sampled, l.avail_missing,
        o.state AS offline_state, o.total AS offline_total, o.done AS offline_done, o.missing AS offline_missing,
        o.bytes AS offline_bytes, o.error AS offline_error
     FROM nzb_library l LEFT JOIN nzb_poster p ON p.entry_id = l.id
     LEFT JOIN nzb_start s ON s.entry_id = l.id
     LEFT JOIN nzb_offline o ON o.entry_id = l.id";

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

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FolderRow {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub icon: Option<String>,
    pub image_version: Option<String>,
}

const FOLDER_COLUMNS: &str = "id, parent_id, name, icon, image_version";

/// An uploaded image of a folder or an entry, as it was checked on the way in.
#[derive(sqlx::FromRow)]
pub struct StoredImage {
    pub image_type: String,
    pub image_version: String,
    pub image: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error("no such folder or entry")]
    NotFound,
    #[error("too many folders inside each other")]
    TooDeep,
    #[error("a folder cannot go inside itself")]
    IntoItself,
    #[error("the Unsorted folder stays where it is")]
    Unsorted,
    #[error("the library holds as many folders as it can")]
    Full,
}

/// Each folder's parent.
type Tree = HashMap<i64, Option<i64>>;

/// `id` and the folders around it, inwards out. It stops at a loop, which [`place`] never lets in.
fn outwards(tree: &Tree, id: i64) -> impl Iterator<Item = i64> {
    std::iter::successors(Some(id), |f| tree.get(f).copied().flatten()).take(tree.len() + 1)
}

/// Levels of the subtree under `id`, counting itself.
fn height(tree: &Tree, id: i64) -> usize {
    tree.iter().filter(|(_, parent)| **parent == Some(id)).map(|(child, _)| height(tree, *child) + 1).max().unwrap_or(1)
}

/// Whether `folder` may go inside `parent` (at the top with `None`), with all it holds.
fn place(tree: &Tree, folder: i64, parent: Option<i64>) -> Result<(), FolderError> {
    let Some(parent) = parent else { return Ok(()) };
    if !tree.contains_key(&parent) {
        return Err(FolderError::NotFound);
    }
    if outwards(tree, parent).any(|f| f == folder) {
        return Err(FolderError::IntoItself);
    }
    if outwards(tree, parent).count() + height(tree, folder) > MAX_DEPTH {
        return Err(FolderError::TooDeep);
    }
    Ok(())
}

async fn tree(tx: &mut sqlx::SqliteConnection) -> Result<Tree, sqlx::Error> {
    let rows: Vec<(i64, Option<i64>)> = sqlx::query_as("SELECT id, parent_id FROM nzb_folder").fetch_all(tx).await?;
    Ok(rows.into_iter().collect())
}

pub enum Inserted {
    New(i64),
    /// The same NZB is already saved, as this entry.
    Existing(i64),
    Full,
}

/// Newest first.
pub async fn list(db: &SqlitePool) -> Result<Vec<EntryRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{ENTRIES} ORDER BY l.created_at DESC, l.id DESC"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<EntryRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{ENTRIES} WHERE l.id = ?"))).bind(id).fetch_optional(db).await
}

pub async fn sealed(db: &SqlitePool, id: i64) -> Result<Option<SealedRow>, sqlx::Error> {
    sqlx::query_as("SELECT name, indexer, digest, password_enc, body_enc FROM nzb_library WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// What the last start of an entry left, sealed.
pub async fn start_facts(db: &SqlitePool, id: i64) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT facts_enc FROM nzb_start WHERE entry_id = ?").bind(id).fetch_optional(db).await
}

/// Replaces what the start of the entry with this NZB left. An NZB nobody saved has no row to write.
/// The sealed password of the entry that holds this NZB, if one does.
pub async fn set_password(db: &SqlitePool, digest: &[u8], password_enc: &[u8]) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE nzb_library SET password_enc = ? WHERE digest = ?")
        .bind(password_enc)
        .bind(digest)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_start_facts(db: &SqlitePool, digest: &[u8; 32], sealed: &[u8], now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO nzb_start (entry_id, updated_at, bytes, facts_enc)
         SELECT id, ?, ?, ? FROM nzb_library WHERE digest = ?
         ON CONFLICT (entry_id) DO UPDATE SET
            updated_at = excluded.updated_at, bytes = excluded.bytes, facts_enc = excluded.facts_enc",
    )
    .bind(now)
    .bind(i64::try_from(sealed.len()).unwrap_or(i64::MAX))
    .bind(sealed)
    .bind(digest.as_slice())
    .execute(db)
    .await?;
    Ok(())
}

/// The digest of an entry, without reading its sealed columns.
pub async fn digest(db: &SqlitePool, id: i64) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT digest FROM nzb_library WHERE id = ?").bind(id).fetch_optional(db).await
}

/// The entry holding the NZB with this digest.
pub async fn id_of(db: &SqlitePool, digest: &[u8; 32]) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM nzb_library WHERE digest = ?").bind(digest.as_slice()).fetch_optional(db).await
}

/// The entry holding the NZB with this digest, and whether it has a poster.
pub async fn saved_as(db: &SqlitePool, digest: &[u8; 32]) -> Result<Option<(i64, bool)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT l.id, p.entry_id IS NOT NULL FROM nzb_library l LEFT JOIN nzb_poster p ON p.entry_id = l.id
         WHERE l.digest = ?",
    )
    .bind(digest.as_slice())
    .fetch_optional(db)
    .await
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

/// A new NZB for an existing entry ("Find a replacement").
pub struct NewBody<'a> {
    pub indexer: Option<&'a str>,
    pub digest: &'a [u8; 32],
    pub files: i64,
    pub posted_bytes: i64,
    pub nzb_bytes: i64,
    pub password_enc: Option<&'a [u8]>,
    pub body_enc: &'a [u8],
    pub posted_at: Option<i64>,
}

pub enum Replaced {
    /// `old_copy`: the digest whose files on this server are to be deleted, when it had a copy.
    Done {
        old_copy: Option<Vec<u8>>,
    },
    NotFound,
    /// Another entry holds this NZB already.
    SavedElsewhere,
}

/// Swaps an entry's NZB, keeping its id, name, folder, poster and saved subtitles (and so the places
/// and marks that point at it). The availability starts over and what the old NZB's last start left
/// goes: it describes other files. So does its copy on this server, which is queued again for the
/// new NZB; its files are the caller's to delete.
pub async fn replace_body(db: &SqlitePool, id: i64, b: &NewBody<'_>, now: i64) -> Result<Replaced, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let holder: Option<i64> = sqlx::query_scalar("SELECT id FROM nzb_library WHERE digest = ?")
        .bind(b.digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
    if holder.is_some_and(|h| h != id) {
        return Ok(Replaced::SavedElsewhere);
    }
    let Some(old) = sqlx::query_scalar::<_, Vec<u8>>("SELECT digest FROM nzb_library WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(Replaced::NotFound);
    };
    sqlx::query(
        "UPDATE nzb_library SET indexer = ?, digest = ?, files = ?, posted_bytes = ?, nzb_bytes = ?,
             password_enc = ?, body_enc = ?, posted_at = ?, avail_state = NULL, avail_checked_at = NULL,
             avail_sampled = 0, avail_missing = 0
         WHERE id = ?",
    )
    .bind(b.indexer)
    .bind(b.digest.as_slice())
    .bind(b.files)
    .bind(b.posted_bytes)
    .bind(b.nzb_bytes)
    .bind(b.password_enc)
    .bind(b.body_enc)
    .bind(b.posted_at)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM nzb_start WHERE entry_id = ?").bind(id).execute(&mut *tx).await?;
    let mut old_copy = None;
    if old != b.digest.as_slice() {
        let requeued = sqlx::query(
            "UPDATE nzb_offline SET state = 'queued', total = 0, done = 0, missing = 0, bytes = 0, error = NULL,
                 queued_at = ?
             WHERE entry_id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        old_copy = (requeued.rows_affected() > 0).then_some(old);
    }
    tx.commit().await?;
    Ok(Replaced::Done { old_copy })
}

/// Remembers when the NZB's oldest file was posted.
pub async fn set_posted_at(db: &SqlitePool, id: i64, at: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE nzb_library SET posted_at = ? WHERE id = ?").bind(at).bind(id).execute(db).await?;
    Ok(())
}

/// Stores what the last check of an entry found.
pub async fn set_availability(
    db: &SqlitePool,
    id: i64,
    state: &str,
    checked_at: i64,
    sampled: i64,
    missing: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE nzb_library SET avail_state = ?, avail_checked_at = ?, avail_sampled = ?, avail_missing = ? WHERE id = ?",
    )
    .bind(state)
    .bind(checked_at)
    .bind(sampled)
    .bind(missing)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// The entry whose check is the oldest (never checked first), if it is older than `before`.
pub async fn next_to_check(db: &SqlitePool, before: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM nzb_library WHERE avail_checked_at IS NULL OR avail_checked_at < ?
         ORDER BY avail_checked_at IS NOT NULL, avail_checked_at, id LIMIT 1",
    )
    .bind(before)
    .fetch_optional(db)
    .await
}

/// The longest retention, in days, any enabled provider advertises; 0 when none says.
pub async fn max_retention(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(MAX(retention_days), 0) FROM usenet_provider WHERE enabled = 1")
        .fetch_one(db)
        .await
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

/// Moves an entry to a folder.
pub async fn move_entry(db: &SqlitePool, id: i64, folder: i64) -> Result<(), FolderError> {
    let mut tx = super::begin_write(db).await?;
    if !tree(&mut tx).await?.contains_key(&folder) {
        return Err(FolderError::NotFound);
    }
    let done = sqlx::query("UPDATE nzb_library SET folder_id = ? WHERE id = ?")
        .bind(folder)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(FolderError::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

/// Every folder, by name.
pub async fn folders(db: &SqlitePool) -> Result<Vec<FolderRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {FOLDER_COLUMNS} FROM nzb_folder ORDER BY name COLLATE NOCASE, id"
    )))
    .fetch_all(db)
    .await
}

pub async fn folder(db: &SqlitePool, id: i64) -> Result<Option<FolderRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {FOLDER_COLUMNS} FROM nzb_folder WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Creates a folder, in one write transaction so two at once can pass neither limit.
pub async fn create_folder(db: &SqlitePool, parent: Option<i64>, name: &str, now: i64) -> Result<i64, FolderError> {
    let mut tx = super::begin_write(db).await?;
    let tree = tree(&mut tx).await?;
    if i64::try_from(tree.len()).unwrap_or(i64::MAX) >= MAX_FOLDERS {
        return Err(FolderError::Full);
    }
    // A new folder has no id yet: 0 is no row's, and it holds nothing.
    place(&tree, 0, parent)?;
    let id = sqlx::query_scalar("INSERT INTO nzb_folder (parent_id, name, created_at) VALUES (?, ?, ?) RETURNING id")
        .bind(parent)
        .bind(name)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// Whether the folder exists.
pub async fn rename_folder(db: &SqlitePool, id: i64, name: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE nzb_folder SET name = ? WHERE id = ?").bind(name).bind(id).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

/// Moves a folder with all it holds, inside `parent` or to the top.
pub async fn move_folder(db: &SqlitePool, id: i64, parent: Option<i64>) -> Result<(), FolderError> {
    if id == UNSORTED {
        return Err(FolderError::Unsorted);
    }
    let mut tx = super::begin_write(db).await?;
    let tree = tree(&mut tx).await?;
    if !tree.contains_key(&id) {
        return Err(FolderError::NotFound);
    }
    place(&tree, id, parent)?;
    sqlx::query("UPDATE nzb_folder SET parent_id = ? WHERE id = ?").bind(parent).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// The folder with the folders inside it, for a statement's `IN subtree`.
const SUBTREE: &str = "WITH RECURSIVE subtree(id) AS (
    SELECT id FROM nzb_folder WHERE id = ?
    UNION ALL SELECT f.id FROM nzb_folder f JOIN subtree ON f.parent_id = subtree.id
)";

/// Deletes a folder and the folders inside it. The NZBs they held go to Unsorted, in the same
/// transaction: deleting a folder never deletes a saved release. Unsorted cannot be in the subtree,
/// because it stays at the top.
pub async fn delete_folder(db: &SqlitePool, id: i64) -> Result<(), FolderError> {
    let mut tx = super::begin_write(db).await?;
    if !remove_folder(&mut tx, id).await? {
        return Err(FolderError::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

/// The writes of [`delete_folder`]. Whether the folder existed.
async fn remove_folder(tx: &mut sqlx::SqliteConnection, id: i64) -> Result<bool, FolderError> {
    if id == UNSORTED {
        return Err(FolderError::Unsorted);
    }
    let (rehome, remove) = (
        format!("{SUBTREE} UPDATE nzb_library SET folder_id = {UNSORTED} WHERE folder_id IN subtree"),
        format!("{SUBTREE} DELETE FROM nzb_folder WHERE id IN subtree"),
    );
    sqlx::query(sqlx::AssertSqlSafe(rehome)).bind(id).execute(&mut *tx).await?;
    let done = sqlx::query(sqlx::AssertSqlSafe(remove)).bind(id).execute(&mut *tx).await?;
    Ok(done.rows_affected() > 0)
}

/// Moves entries and folders into `target` in one transaction: all of them, or none when one cannot go.
/// Entries need a folder, so with any of them the top (`None`) is no such place.
pub async fn move_many(
    db: &SqlitePool,
    entries: &[i64],
    folders: &[i64],
    target: Option<i64>,
) -> Result<(), FolderError> {
    let mut tx = super::begin_write(db).await?;
    let mut tree = tree(&mut tx).await?;
    if target.is_some_and(|t| !tree.contains_key(&t)) || (target.is_none() && !entries.is_empty()) {
        return Err(FolderError::NotFound);
    }
    for &id in folders {
        if id == UNSORTED {
            return Err(FolderError::Unsorted);
        }
        if !tree.contains_key(&id) {
            return Err(FolderError::NotFound);
        }
        // Against the tree as the folders before it left it.
        place(&tree, id, target)?;
        tree.insert(id, target);
        sqlx::query("UPDATE nzb_folder SET parent_id = ? WHERE id = ?").bind(target).bind(id).execute(&mut *tx).await?;
    }
    for &id in entries {
        let done = sqlx::query("UPDATE nzb_library SET folder_id = ? WHERE id = ?")
            .bind(target)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() == 0 {
            return Err(FolderError::NotFound);
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Deletes entries and folders in one transaction, folders as [`delete_folder`] does. What is gone
/// already is no failure: it is what was asked for. Returns the digests of the entries it deleted.
pub async fn delete_many(db: &SqlitePool, entries: &[i64], folders: &[i64]) -> Result<Vec<Vec<u8>>, FolderError> {
    let mut tx = super::begin_write(db).await?;
    let mut digests = Vec::new();
    for &id in entries {
        let digest: Option<Vec<u8>> = sqlx::query_scalar("DELETE FROM nzb_library WHERE id = ? RETURNING digest")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        digests.extend(digest);
    }
    for &id in folders {
        remove_folder(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(digests)
}

/// Shows an icon of the library, or the plain folder with `None`. Any image goes. Whether it existed.
pub async fn set_icon(db: &SqlitePool, id: i64, icon: Option<&str>) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE nzb_folder SET icon = ?, image = NULL, image_type = NULL, image_version = NULL WHERE id = ?",
    )
    .bind(icon)
    .bind(id)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Shows an uploaded image instead of an icon. Whether the folder existed.
pub async fn set_image(db: &SqlitePool, id: i64, image: &StoredImage) -> Result<bool, sqlx::Error> {
    let done =
        sqlx::query("UPDATE nzb_folder SET icon = NULL, image = ?, image_type = ?, image_version = ? WHERE id = ?")
            .bind(&image.image)
            .bind(&image.image_type)
            .bind(&image.image_version)
            .bind(id)
            .execute(db)
            .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn image(db: &SqlitePool, id: i64) -> Result<Option<StoredImage>, sqlx::Error> {
    sqlx::query_as("SELECT image_type, image_version, image FROM nzb_folder WHERE id = ? AND image IS NOT NULL")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Sets or replaces an entry's poster. Whether the entry exists.
pub async fn set_poster(db: &SqlitePool, id: i64, image: &StoredImage) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO nzb_poster (entry_id, image_type, image_version, image)
         SELECT id, ?, ?, ? FROM nzb_library WHERE id = ?
         ON CONFLICT (entry_id) DO UPDATE SET
             image_type = excluded.image_type, image_version = excluded.image_version, image = excluded.image",
    )
    .bind(&image.image_type)
    .bind(&image.image_version)
    .bind(&image.image)
    .bind(id)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn clear_poster(db: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM nzb_poster WHERE entry_id = ?").bind(id).execute(db).await?;
    Ok(())
}

pub async fn poster(db: &SqlitePool, id: i64) -> Result<Option<StoredImage>, sqlx::Error> {
    sqlx::query_as("SELECT image_type, image_version, image FROM nzb_poster WHERE entry_id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn mark_played(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE nzb_library SET last_played_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 Unsorted, 2 > 3 > 4 > 5 four deep, 6 > 7 two deep, 8 alone.
    fn sample() -> Tree {
        [(1, None), (2, None), (3, Some(2)), (4, Some(3)), (5, Some(4)), (6, None), (7, Some(6)), (8, None)].into()
    }

    #[test]
    fn four_levels_is_the_limit_and_it_counts_what_moves_along() {
        let t = sample();
        assert_eq!((outwards(&t, 2).count(), outwards(&t, 5).count()), (1, 4));
        assert_eq!((height(&t, 2), height(&t, 5), height(&t, 6)), (4, 1, 2));
        assert!(place(&t, 8, Some(4)).is_ok(), "the fourth level");
        assert!(matches!(place(&t, 8, Some(5)), Err(FolderError::TooDeep)), "a fifth");
        assert!(place(&t, 6, Some(3)).is_ok(), "two levels on the second");
        assert!(matches!(place(&t, 6, Some(4)), Err(FolderError::TooDeep)), "two levels on the third");
        assert!(place(&t, 0, Some(4)).is_ok(), "a new folder");
        assert!(matches!(place(&t, 0, Some(5)), Err(FolderError::TooDeep)));
    }

    #[test]
    fn a_folder_cannot_go_inside_itself_or_a_missing_one() {
        let t = sample();
        assert!(matches!(place(&t, 3, Some(3)), Err(FolderError::IntoItself)));
        assert!(matches!(place(&t, 2, Some(5)), Err(FolderError::IntoItself)));
        assert!(matches!(place(&t, 8, Some(99)), Err(FolderError::NotFound)));
        assert!(place(&t, 5, None).is_ok(), "the top holds anything");
    }
}

/// A title of the Library page, as far as matching a saved release to it needs.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TitleRef {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
}

/// The titles that have a poster, for suggestions: one read per bulk request, never per entry.
pub async fn titles_with_poster(db: &SqlitePool) -> Result<Vec<TitleRef>, sqlx::Error> {
    sqlx::query_as("SELECT id, kind, title, year FROM library_title WHERE images_json LIKE '%\"poster\"%' ORDER BY id")
        .fetch_all(db)
        .await
}
