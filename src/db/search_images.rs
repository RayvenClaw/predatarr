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

/// Keeps a sealed NZB; one already kept under the key stays (it is the same release).
pub async fn nzb_put(
    db: &SqlitePool,
    key: &str,
    indexer_id: i64,
    nzb_bytes: usize,
    body_enc: &[u8],
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO search_nzb (link_key, indexer_id, nzb_bytes, created_at, body_enc) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (link_key) DO NOTHING",
    )
    .bind(key)
    .bind(indexer_id)
    .bind(i64::try_from(nzb_bytes).unwrap_or(i64::MAX))
    .bind(now)
    .bind(body_enc)
    .execute(db)
    .await?;
    Ok(())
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
        sqlx::query("INSERT INTO search_image (link_key, position, mime, bytes, file) VALUES (?, ?, ?, ?, ?)")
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
        nzb_put(&db, "k", 1, 3, b"sealed", 1).await.unwrap();
        nzb_put(&db, "k", 1, 3, b"other", 2).await.unwrap();
        assert_eq!(nzb_get(&db, "k").await.unwrap().as_deref(), Some(&b"sealed"[..]), "the first stays");
        put_set(&db, "k", 1, &images(1, 1, "x"), 1).await.unwrap();
        sqlx::query("DELETE FROM indexer WHERE id = 1").execute(&db).await.unwrap();
        assert!(nzb_get(&db, "k").await.unwrap().is_none());
        assert!(all_files(&db).await.unwrap().is_empty());
    }
}
