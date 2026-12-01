//! Media servers told to refresh a title after an import (docs/specs/media-servers.md). Every query
//! binds its parameters.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ServerRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config_enc: Vec<u8>,
    pub summary: String,
    pub enabled: bool,
    pub allow_http: bool,
    pub refreshed: i64,
    pub not_found: i64,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The editable fields; the sealed config is passed apart, because its AAD needs the id.
pub struct NewServer<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub summary: &'a str,
    pub enabled: bool,
    pub allow_http: bool,
}

const COLUMNS: &str = "id, name, kind, config_enc, summary, enabled, allow_http, refreshed, not_found, last_ok_at,
    last_error, last_error_at, created_at, updated_at";

pub fn config_aad(id: i64) -> Vec<u8> {
    format!("media_server:{id}").into_bytes()
}

pub async fn list(db: &SqlitePool) -> Result<Vec<ServerRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM media_server ORDER BY name"))).fetch_all(db).await
}

pub async fn list_enabled(db: &SqlitePool) -> Result<Vec<ServerRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM media_server WHERE enabled = 1 ORDER BY id")))
        .fetch_all(db)
        .await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ServerRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM media_server WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Why a write was refused; checked inside the write's transaction, so two saves at once cannot
/// pass the cap or the name together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Full,
    NameTaken,
}

async fn name_taken_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    name: &str,
    except: Option<i64>,
) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM media_server WHERE name = ? AND id IS NOT ?")
        .bind(name)
        .bind(except)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(found.is_some())
}

/// Inserts a server unless `max` exist already or the name is taken.
pub async fn insert(
    db: &SqlitePool,
    n: &NewServer<'_>,
    max: i64,
    seal: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<Result<i64, Refused>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_server").fetch_one(&mut *tx).await?;
    if count >= max {
        return Ok(Err(Refused::Full));
    }
    if name_taken_in(&mut tx, n.name, None).await? {
        return Ok(Err(Refused::NameTaken));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO media_server (name, kind, config_enc, summary, enabled, allow_http, created_at, updated_at)
         VALUES (?, ?, x'', ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(n.name)
    .bind(n.kind)
    .bind(n.summary)
    .bind(n.enabled)
    .bind(n.allow_http)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE media_server SET config_enc = ? WHERE id = ?")
        .bind(seal(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Ok(id))
}

/// Updates the editable fields; the sealed config and the summary change only with a new config.
/// False when the server is gone. The kind never changes: its sealed config is for that kind.
pub async fn update(
    db: &SqlitePool,
    id: i64,
    n: &NewServer<'_>,
    config: Option<(&[u8], &str)>,
    now: i64,
) -> Result<Result<bool, Refused>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    if name_taken_in(&mut tx, n.name, Some(id)).await? {
        return Ok(Err(Refused::NameTaken));
    }
    let done = sqlx::query(
        "UPDATE media_server SET name = ?, enabled = ?, allow_http = ?, updated_at = ?,
             last_error = NULL, last_error_at = NULL
         WHERE id = ? AND kind = ?",
    )
    .bind(n.name)
    .bind(n.enabled)
    .bind(n.allow_http)
    .bind(now)
    .bind(id)
    .bind(n.kind)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if done && let Some((enc, summary)) = config {
        sqlx::query("UPDATE media_server SET config_enc = ?, summary = ? WHERE id = ?")
            .bind(enc)
            .bind(summary)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Ok(done))
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM media_server WHERE id = ?").bind(id).execute(db).await?.rows_affected() == 1)
}

/// A refresh round: titles refreshed and not found, and the error code if it failed (`None`: it
/// worked, which clears the last error).
pub async fn record(
    db: &SqlitePool,
    id: i64,
    refreshed: i64,
    not_found: i64,
    error: Option<&str>,
    now: i64,
) -> Result<(), sqlx::Error> {
    match error {
        None => {
            sqlx::query(
                "UPDATE media_server SET refreshed = refreshed + ?, not_found = not_found + ?, last_ok_at = ?,
                     last_error = NULL, last_error_at = NULL WHERE id = ?",
            )
            .bind(refreshed)
            .bind(not_found)
            .bind(now)
            .bind(id)
            .execute(db)
            .await?;
        }
        Some(code) => {
            sqlx::query(
                "UPDATE media_server SET refreshed = refreshed + ?, not_found = not_found + ?, last_error = ?,
                     last_error_at = ? WHERE id = ?",
            )
            .bind(refreshed)
            .bind(not_found)
            .bind(code)
            .bind(now)
            .bind(id)
            .execute(db)
            .await?;
        }
    }
    Ok(())
}

/// An item's kind and the ids a media server knows it by.
type TitleRow = (String, Option<i64>, Option<i64>, Option<String>);

/// The titles of items whose file just changed, by the ids a media server knows them under, each
/// title once (the episodes of a series are one series). Items without any id are left out: a
/// server cannot be asked about them.
pub async fn titles_of(db: &SqlitePool, item_ids: &[i64]) -> Result<Vec<crate::mediaserver::Title>, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> =
        sqlx::QueryBuilder::new("SELECT DISTINCT kind, tmdb_id, tvdb_id, imdb_id FROM item WHERE id IN (");
    let mut list = qb.separated(", ");
    for id in item_ids {
        list.push_bind(*id);
    }
    qb.push(")");
    let rows: Vec<TitleRow> = qb.build_query_as().fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(kind, tmdb, tvdb, imdb)| crate::mediaserver::Title {
            series: kind == "episode",
            tmdb: tmdb.filter(|&n| n > 0),
            tvdb: tvdb.filter(|&n| n > 0),
            // Only what an IMDb id looks like reaches a request.
            imdb: imdb.filter(|s| {
                s.len() >= 3 && s.len() <= 12 && s.starts_with("tt") && s[2..].bytes().all(|b| b.is_ascii_digit())
            }),
        })
        .collect())
}
