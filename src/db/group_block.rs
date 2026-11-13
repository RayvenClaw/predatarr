//! Release groups left out for a title after an upgrade loop (docs/specs/indexer-proxy.md §5.10).
//! Every query binds its parameters.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BlockRow {
    pub id: i64,
    pub instance_id: i64,
    /// `movie` or `series`.
    pub kind: String,
    pub arr_id: i64,
    pub release_group: String,
    pub item_id: Option<i64>,
    pub imports: i64,
    pub created_at: i64,
    pub expires_at: i64,
}

const COLS: &str = "id, instance_id, kind, arr_id, release_group, item_id, imports, created_at, expires_at";

/// Block `group` (lower case) for a title until `expires_at`; a block that exists is extended.
pub async fn put(
    db: &SqlitePool,
    block: (i64, &str, i64, &str),
    item_id: i64,
    imports: i64,
    now: i64,
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    let (instance_id, kind, arr_id, group) = block;
    sqlx::query(
        "INSERT INTO group_block (instance_id, kind, arr_id, release_group, item_id, imports, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, kind, arr_id, release_group) DO UPDATE SET item_id = excluded.item_id,
           imports = excluded.imports, expires_at = excluded.expires_at",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .bind(group)
    .bind(item_id)
    .bind(imports)
    .bind(now)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(())
}

/// Every block still in force.
pub async fn active(db: &SqlitePool, now: i64) -> Result<Vec<BlockRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM group_block WHERE expires_at > ? ORDER BY instance_id, kind, arr_id, release_group"
    )))
    .bind(now)
    .fetch_all(db)
    .await
}

/// A block with the title of its movie or series, when the library has it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TitledBlock {
    #[sqlx(flatten)]
    pub block: BlockRow,
    pub title: Option<String>,
}

/// One page of an instance's blocks still in force, newest first, and how many there are in all.
pub async fn page_of_instance(
    db: &SqlitePool,
    instance_id: i64,
    now: i64,
    limit: i64,
    offset: i64,
) -> Result<(Vec<TitledBlock>, i64), sqlx::Error> {
    let total = sqlx::query_scalar("SELECT COUNT(*) FROM group_block WHERE instance_id = ? AND expires_at > ?")
        .bind(instance_id)
        .bind(now)
        .fetch_one(db)
        .await?;
    let rows = sqlx::query_as(
        "SELECT b.id, b.instance_id, b.kind, b.arr_id, b.release_group, b.item_id, b.imports, b.created_at,
                b.expires_at, m.title
         FROM group_block b
         LEFT JOIN media_title m ON m.instance_id = b.instance_id AND m.kind = b.kind AND m.arr_id = b.arr_id
         WHERE b.instance_id = ? AND b.expires_at > ?
         ORDER BY b.created_at DESC, b.id DESC LIMIT ? OFFSET ?",
    )
    .bind(instance_id)
    .bind(now)
    .bind(limit)
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok((rows, total))
}

/// The blocks of one title still in force.
pub async fn of_title(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    arr_id: i64,
    now: i64,
) -> Result<Vec<BlockRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM group_block WHERE instance_id = ? AND kind = ? AND arr_id = ? AND expires_at > ?
         ORDER BY created_at DESC, id DESC"
    )))
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .bind(now)
    .fetch_all(db)
    .await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<BlockRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM group_block WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM group_block WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// Forget blocks that ended before `before`.
pub async fn trim(db: &SqlitePool, before: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM group_block WHERE expires_at <= ?").bind(before).execute(db).await?.rows_affected())
}

/// The title a looping item belongs to, as the block keys it: a movie, or the series of an episode.
pub async fn title_of_item(db: &SqlitePool, item_id: i64) -> Result<Option<(i64, String, i64)>, sqlx::Error> {
    let row: Option<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT instance_id, kind, arr_id, series_arr_id FROM item WHERE id = ?")
            .bind(item_id)
            .fetch_optional(db)
            .await?;
    Ok(row.and_then(|(instance, kind, arr_id, series)| match kind.as_str() {
        "movie" => Some((instance, "movie".to_owned(), arr_id)),
        _ => series.map(|s| (instance, "series".to_owned(), s)),
    }))
}
