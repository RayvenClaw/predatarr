//! Findings filters saved under a name (SPEC §9.2.1), each its owner's own.

use sqlx::SqlitePool;

/// Views one person can save.
pub const MAX_VIEWS: i64 = 50;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ViewRow {
    pub id: i64,
    pub name: String,
    pub query: String,
    pub sidebar: bool,
    pub dashboard: bool,
}

pub struct NewView<'a> {
    pub name: &'a str,
    pub query: &'a str,
    pub sidebar: bool,
    pub dashboard: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Done(i64),
    Missing,
    Taken,
    Full,
}

pub async fn list(db: &SqlitePool, owner: &str) -> Result<Vec<ViewRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, query, sidebar, dashboard FROM saved_view WHERE owner = ? ORDER BY name, id")
        .bind(owner)
        .fetch_all(db)
        .await
}

fn taken(e: sqlx::Error) -> Result<Saved, sqlx::Error> {
    match e {
        sqlx::Error::Database(e) if e.is_unique_violation() => Ok(Saved::Taken),
        e => Err(e),
    }
}

pub async fn insert(db: &SqlitePool, owner: &str, v: &NewView<'_>, now: i64) -> Result<Saved, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO saved_view (owner, name, query, sidebar, dashboard, created_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE (SELECT COUNT(*) FROM saved_view WHERE owner = ?1) < ?7",
    )
    .bind(owner)
    .bind(v.name)
    .bind(v.query)
    .bind(v.sidebar)
    .bind(v.dashboard)
    .bind(now)
    .bind(MAX_VIEWS)
    .execute(db)
    .await;
    match res {
        Ok(r) if r.rows_affected() == 1 => Ok(Saved::Done(r.last_insert_rowid())),
        Ok(_) => Ok(Saved::Full),
        Err(e) => taken(e),
    }
}

pub async fn update(db: &SqlitePool, owner: &str, id: i64, v: &NewView<'_>) -> Result<Saved, sqlx::Error> {
    let res =
        sqlx::query("UPDATE saved_view SET name = ?, query = ?, sidebar = ?, dashboard = ? WHERE id = ? AND owner = ?")
            .bind(v.name)
            .bind(v.query)
            .bind(v.sidebar)
            .bind(v.dashboard)
            .bind(id)
            .bind(owner)
            .execute(db)
            .await;
    match res {
        Ok(r) if r.rows_affected() == 1 => Ok(Saved::Done(id)),
        Ok(_) => Ok(Saved::Missing),
        Err(e) => taken(e),
    }
}

pub async fn delete(db: &SqlitePool, owner: &str, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM saved_view WHERE id = ? AND owner = ?").bind(id).bind(owner).execute(db).await?;
    Ok(res.rows_affected() > 0)
}
