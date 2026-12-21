//! Kept NZBs and release images of the manual search (docs/specs/indexer-proxy.md §8.8). Every query
//! binds its parameters; the sealed NZB is only read by [`nzb_get`].

use std::collections::HashMap;

use sqlx::SqlitePool;

/// Releases whose pictures are remembered at most, with or without pictures.
pub const MAX_SETS: i64 = 20_000;

// ---- kept NZBs -----------------------------------------------------------------------------------

pub async fn nzb_get(db: &SqlitePool, key: &str) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT body_enc FROM search_nzb WHERE link_key = ?").bind(key).fetch_optional(db).await
}

/// What the library search shows of a kept NZB, sealed where it names the release.
pub struct NewInfo<'a> {
    pub digest: &'a [u8; 32],
    pub files: i64,
    pub posted_bytes: i64,
    pub name_enc: &'a [u8],
    pub password_enc: Option<&'a [u8]>,
}

/// Keeps a sealed NZB and what describes it; one already kept under the key stays (it is the same
/// release).
pub async fn nzb_put(
    db: &SqlitePool,
    key: &str,
    indexer_id: i64,
    nzb_bytes: usize,
    body_enc: &[u8],
    info: &NewInfo<'_>,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query(
        "INSERT INTO search_nzb (link_key, indexer_id, nzb_bytes, created_at, body_enc) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (link_key) DO NOTHING",
    )
    .bind(key)
    .bind(indexer_id)
    .bind(i64::try_from(nzb_bytes).unwrap_or(i64::MAX))
    .bind(now)
    .bind(body_enc)
    .execute(&mut *tx)
    .await?;
    info_put(&mut tx, key, info).await?;
    tx.commit().await
}

/// Describes the kept NZB `key`, unless it is described already or gone meanwhile. The indexer, the
/// size and the time are the kept row's own.
pub async fn nzb_describe(db: &SqlitePool, key: &str, info: &NewInfo<'_>) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    info_put(&mut tx, key, info).await?;
    tx.commit().await
}

async fn info_put(tx: &mut sqlx::SqliteConnection, key: &str, info: &NewInfo<'_>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO search_nzb_info
             (link_key, indexer_id, digest, files, posted_bytes, nzb_bytes, created_at, name_enc, password_enc)
         SELECT link_key, indexer_id, ?, ?, ?, nzb_bytes, created_at, ?, ? FROM search_nzb WHERE link_key = ?
         ON CONFLICT (link_key) DO NOTHING",
    )
    .bind(&info.digest[..])
    .bind(info.files)
    .bind(info.posted_bytes)
    .bind(info.name_enc)
    .bind(info.password_enc)
    .bind(key)
    .execute(tx)
    .await?;
    Ok(())
}

/// Whether the kept NZB `key` has its description.
pub async fn nzb_described(db: &SqlitePool, key: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM search_nzb_info WHERE link_key = ?)").bind(key).fetch_one(db).await
}

/// A kept NZB as the library search lists it. `name_enc` and `password_enc` are still sealed.
#[derive(Debug, sqlx::FromRow)]
pub struct KeptRow {
    pub link_key: String,
    pub indexer_id: i64,
    pub indexer: String,
    pub files: i64,
    pub posted_bytes: i64,
    pub nzb_bytes: i64,
    pub created_at: i64,
    pub name_enc: Vec<u8>,
    pub password_enc: Option<Vec<u8>>,
    /// The NZB Library entry that holds the same NZB, if one does.
    pub library_id: Option<i64>,
}

const KEPT_COLUMNS: &str = "SELECT i.link_key, i.indexer_id, x.name AS indexer, i.files, i.posted_bytes, i.nzb_bytes,
            i.created_at, i.name_enc, i.password_enc, l.id AS library_id
     FROM search_nzb_info i
     JOIN indexer x ON x.id = i.indexer_id
     LEFT JOIN nzb_library l ON l.digest = i.digest";

/// The newest `limit` kept NZBs, newest first. The sealed NZBs are not read.
pub async fn kept_list(db: &SqlitePool, limit: i64) -> Result<Vec<KeptRow>, sqlx::Error> {
    // A constant with one bound limit.
    let sql = format!("{KEPT_COLUMNS} ORDER BY i.created_at DESC, i.link_key LIMIT ?");
    sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(limit).fetch_all(db).await
}

pub async fn kept_one(db: &SqlitePool, key: &str) -> Result<Option<KeptRow>, sqlx::Error> {
    let sql = format!("{KEPT_COLUMNS} WHERE i.link_key = ?");
    sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(key).fetch_optional(db).await
}

/// Keys of kept NZBs that have pictures but no description yet (kept before descriptions existed and
/// not used since), newest first, at most `limit`. The library search lists only described ones.
pub async fn undescribed_with_images(db: &SqlitePool, limit: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT n.link_key FROM search_nzb n
         WHERE NOT EXISTS (SELECT 1 FROM search_nzb_info i WHERE i.link_key = n.link_key)
           AND EXISTS (SELECT 1 FROM search_image m WHERE m.link_key = n.link_key)
         ORDER BY n.created_at DESC, n.link_key LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Drops a kept NZB that no longer opens (another key, damage), so the indexer is asked again.
pub async fn nzb_forget(db: &SqlitePool, key: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM search_nzb WHERE link_key = ?").bind(key).execute(db).await?;
    Ok(())
}

// ---- release images ------------------------------------------------------------------------------

/// One stored picture.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ImageRow {
    pub id: i64,
    pub link_key: String,
    pub position: i64,
    pub mime: String,
    pub bytes: i64,
    pub file: String,
}

/// A picture about to be stored.
pub struct NewImage {
    pub mime: &'static str,
    pub bytes: i64,
    pub file: String,
}

/// The pictures of every key in `keys` that has a set, in order; a set with none maps to an empty list.
pub async fn sets_of(db: &SqlitePool, keys: &[String]) -> Result<HashMap<String, Vec<ImageRow>>, sqlx::Error> {
    let mut out: HashMap<String, Vec<ImageRow>> = HashMap::new();
    for chunk in keys.chunks(200) {
        let marks = vec!["?"; chunk.len()].join(",");
        // Only `?` marks are formatted in; the keys are bound.
        let sets = format!("SELECT link_key FROM search_image_set WHERE link_key IN ({marks})");
        let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sets));
        for k in chunk {
            q = q.bind(k);
        }
        for k in q.fetch_all(db).await? {
            out.entry(k).or_default();
        }
        let images = format!(
            "SELECT id, link_key, position, mime, bytes, file FROM search_image WHERE link_key IN ({marks})
             ORDER BY link_key, position"
        );
        let mut q = sqlx::query_as::<_, ImageRow>(sqlx::AssertSqlSafe(images));
        for k in chunk {
            q = q.bind(k);
        }
        for row in q.fetch_all(db).await? {
            out.entry(row.link_key.clone()).or_default().push(row);
        }
    }
    Ok(out)
}

pub async fn image(db: &SqlitePool, id: i64) -> Result<Option<ImageRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, link_key, position, mime, bytes, file FROM search_image WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Stores a release's pictures (none is a set too) in place of any it had, in one transaction. The
/// files of a set it replaces are returned for deletion.
pub async fn put_set(
    db: &SqlitePool,
    key: &str,
    indexer_id: i64,
    images: &[NewImage],
    now: i64,
) -> Result<Vec<String>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let old: Vec<String> =
        sqlx::query_scalar("SELECT file FROM search_image WHERE link_key = ?").bind(key).fetch_all(&mut *tx).await?;
    sqlx::query("DELETE FROM search_image_set WHERE link_key = ?").bind(key).execute(&mut *tx).await?;
    let total = images.iter().fold(0i64, |a, i| a.saturating_add(i.bytes));
    sqlx::query("INSERT INTO search_image_set (link_key, indexer_id, created_at, bytes) VALUES (?, ?, ?, ?)")
        .bind(key)
        .bind(indexer_id)
        .bind(now)
        .bind(total)
        .execute(&mut *tx)
        .await?;
    for (position, image) in images.iter().enumerate() {
        sqlx::query(
            "INSERT INTO search_image (link_key, position, mime, bytes, file, checked) VALUES (?, ?, ?, ?, ?, 1)",
        )
        .bind(key)
        .bind(i64::try_from(position).unwrap_or(i64::MAX))
        .bind(image.mime)
        .bind(image.bytes)
        .bind(&image.file)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(old)
}

/// Up to `limit` pictures (id, file) stored before pictures were re-encoded.
pub async fn unchecked(db: &SqlitePool, limit: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id, file FROM search_image WHERE checked = 0 ORDER BY id LIMIT ?")
        .bind(limit)
        .fetch_all(db)
        .await
}

/// Marks picture `id` as done, with its new type and size on disk if given, and recounts its set.
/// `false` when the picture is gone.
pub async fn set_checked(db: &SqlitePool, id: i64, stored: Option<(&str, i64)>) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let (mime, bytes) = stored.unzip();
    let found = sqlx::query(
        "UPDATE search_image SET checked = 1, mime = COALESCE(?, mime), bytes = COALESCE(?, bytes) WHERE id = ?",
    )
    .bind(mime)
    .bind(bytes)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    sqlx::query(
        "UPDATE search_image_set
         SET bytes = (SELECT COALESCE(SUM(bytes), 0) FROM search_image i WHERE i.link_key = search_image_set.link_key)
         WHERE link_key = (SELECT link_key FROM search_image WHERE id = ?)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(found)
}

/// Deletes the set `key` and returns its files.
pub async fn drop_set(db: &SqlitePool, key: &str) -> Result<Vec<String>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let files: Vec<String> =
        sqlx::query_scalar("SELECT file FROM search_image WHERE link_key = ?").bind(key).fetch_all(&mut *tx).await?;
    sqlx::query("DELETE FROM search_image WHERE link_key = ?").bind(key).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM search_image_set WHERE link_key = ?").bind(key).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(files)
}

/// Deletes the oldest sets, never `keep`, until the pictures take at most `cap` bytes and at most
/// [`MAX_SETS`] sets are left. Returns the files of the deleted sets.
pub async fn evict(db: &SqlitePool, cap: i64, keep: &str) -> Result<Vec<String>, sqlx::Error> {
    let mut files = Vec::new();
    loop {
        let (total, count): (i64, i64) =
            sqlx::query_as("SELECT COALESCE(SUM(bytes), 0), COUNT(*) FROM search_image_set").fetch_one(db).await?;
        if total <= cap && count <= MAX_SETS {
            return Ok(files);
        }
        // A batch of the oldest at a time: a set is at most 64 MiB, so a few cover most overshoots.
        let oldest: Vec<(String, i64)> = sqlx::query_as(
            "SELECT link_key, bytes FROM search_image_set WHERE link_key <> ? ORDER BY created_at, link_key LIMIT 64",
        )
        .bind(keep)
        .fetch_all(db)
        .await?;
        if oldest.is_empty() {
            return Ok(files);
        }
        let (mut over, mut extra) = (total.saturating_sub(cap), count.saturating_sub(MAX_SETS));
        for (key, bytes) in oldest {
            if over <= 0 && extra <= 0 {
                break;
            }
            files.extend(drop_set(db, &key).await?);
            over = over.saturating_sub(bytes);
            extra = extra.saturating_sub(1);
        }
    }
}

/// Every stored picture's file and its set, for the sweep that matches them with the disk.
pub async fn all_files(db: &SqlitePool) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT file, link_key FROM search_image").fetch_all(db).await
}

/// Bytes the pictures take and how many releases are remembered.
pub async fn usage(db: &SqlitePool) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as("SELECT COALESCE(SUM(bytes), 0), COUNT(*) FROM search_image_set").fetch_one(db).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> SqlitePool {
        let db = crate::db::open_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, created_at, updated_at)
             VALUES (1, 'a', 'usenet', 'https://a', x'00', 0, 0)",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    fn images(n: usize, bytes: i64, tag: &str) -> Vec<NewImage> {
        (0..n).map(|i| NewImage { mime: "image/png", bytes, file: format!("{tag}-{i}") }).collect()
    }

    #[tokio::test]
    async fn sets_are_stored_listed_and_replaced() {
        let db = pool().await;
        assert!(put_set(&db, "k1", 1, &images(2, 10, "a"), 5).await.unwrap().is_empty());
        put_set(&db, "k2", 1, &[], 6).await.unwrap();
        let got = sets_of(&db, &["k1".into(), "k2".into(), "k3".into()]).await.unwrap();
        assert_eq!(got["k1"].iter().map(|r| r.file.as_str()).collect::<Vec<_>>(), ["a-0", "a-1"]);
        assert!(got["k2"].is_empty(), "a release without pictures is remembered");
        assert!(!got.contains_key("k3"));
        let old = put_set(&db, "k1", 1, &images(1, 7, "b"), 7).await.unwrap();
        assert_eq!(old, ["a-0", "a-1"], "the replaced files are handed back");
        assert_eq!(usage(&db).await.unwrap(), (7, 2));
    }

    #[tokio::test]
    async fn the_oldest_sets_go_until_the_cache_fits() {
        let db = pool().await;
        put_set(&db, "old", 1, &images(1, 40, "o"), 1).await.unwrap();
        put_set(&db, "mid", 1, &images(1, 40, "m"), 2).await.unwrap();
        put_set(&db, "new", 1, &images(1, 40, "n"), 3).await.unwrap();
        assert!(evict(&db, 120, "new").await.unwrap().is_empty(), "under the cap nothing goes");
        let gone = evict(&db, 90, "new").await.unwrap();
        assert_eq!(gone, ["o-0"], "only as many as needed, the oldest first");
        let gone = evict(&db, 10, "new").await.unwrap();
        assert_eq!(gone, ["m-0"], "the set just stored stays, even over the cap");
        assert_eq!(usage(&db).await.unwrap(), (40, 1));
    }

    #[tokio::test]
    async fn deleting_the_indexer_takes_its_kept_nzbs_and_pictures() {
        let db = pool().await;
        let info = |name: &'static [u8]| NewInfo {
            digest: &[7; 32],
            files: 2,
            posted_bytes: 9,
            name_enc: name,
            password_enc: None,
        };
        assert!(!nzb_described(&db, "k").await.unwrap());
        nzb_put(&db, "k", 1, 3, b"sealed", &info(b"name"), 1).await.unwrap();
        nzb_put(&db, "k", 1, 3, b"other", &info(b"later"), 2).await.unwrap();
        assert_eq!(nzb_get(&db, "k").await.unwrap().as_deref(), Some(&b"sealed"[..]), "the first stays");
        let listed = kept_list(&db, 10).await.unwrap();
        assert_eq!(listed.len(), 1);
        let row = &listed[0];
        assert_eq!((row.link_key.as_str(), row.name_enc.as_slice(), row.created_at), ("k", &b"name"[..], 1));
        assert_eq!((row.files, row.posted_bytes, row.nzb_bytes, row.library_id), (2, 9, 3, None));
        // One kept before it was described takes the kept row's indexer, size and time; one that is
        // gone takes nothing.
        sqlx::query("DELETE FROM search_nzb_info").execute(&db).await.unwrap();
        nzb_describe(&db, "k", &info(b"again")).await.unwrap();
        nzb_describe(&db, "gone", &info(b"x")).await.unwrap();
        let row = kept_one(&db, "k").await.unwrap().unwrap();
        assert_eq!((row.name_enc.as_slice(), row.nzb_bytes, row.created_at, row.indexer_id), (&b"again"[..], 3, 1, 1));
        assert!(kept_one(&db, "gone").await.unwrap().is_none());
        assert!(kept_list(&db, 0).await.unwrap().is_empty(), "the limit is the caller's");
        put_set(&db, "k", 1, &images(1, 1, "x"), 1).await.unwrap();
        sqlx::query("DELETE FROM indexer WHERE id = 1").execute(&db).await.unwrap();
        assert!(nzb_get(&db, "k").await.unwrap().is_none());
        assert!(!nzb_described(&db, "k").await.unwrap(), "its description goes with it");
        assert!(all_files(&db).await.unwrap().is_empty());
    }
}
