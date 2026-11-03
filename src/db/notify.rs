//! Notification channels (docs/specs/notifications.md). Every query binds its parameters.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ChannelRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config_enc: Vec<u8>,
    pub summary: String,
    pub events: String,
    pub enabled: bool,
    pub allow_http: bool,
    pub proxy_id: Option<i64>,
    /// The proxy's sealed URL, read with the channel so a send needs one query.
    pub proxy_url_enc: Option<Vec<u8>>,
    pub last_sent_at: Option<i64>,
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The editable fields; the sealed config is passed apart, because its AAD needs the id.
pub struct NewChannel<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub summary: &'a str,
    pub events: &'a str,
    pub enabled: bool,
    pub allow_http: bool,
    pub proxy_id: Option<i64>,
}

const SELECT: &str = "SELECT c.id, c.name, c.kind, c.config_enc, c.summary, c.events, c.enabled, c.allow_http,
        c.proxy_id, p.url_enc AS proxy_url_enc, c.last_sent_at, c.last_error, c.last_error_at, c.created_at,
        c.updated_at
    FROM notify_channel c LEFT JOIN proxy_server p ON p.id = c.proxy_id";

pub fn config_aad(id: i64) -> Vec<u8> {
    format!("notify_channel:{id}").into_bytes()
}

pub async fn list(db: &SqlitePool) -> Result<Vec<ChannelRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY c.name"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ChannelRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE c.id = ?"))).bind(id).fetch_optional(db).await
}

/// Whether any enabled channel exists: without one, events are not even gathered.
pub async fn any_enabled(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM notify_channel WHERE enabled = 1)").fetch_one(db).await
}

pub async fn name_taken(db: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM notify_channel WHERE name = ? AND id IS NOT ?")
        .bind(name)
        .bind(except)
        .fetch_optional(db)
        .await?;
    Ok(found.is_some())
}

pub async fn insert(
    db: &SqlitePool,
    n: &NewChannel<'_>,
    seal: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO notify_channel (name, kind, config_enc, summary, events, enabled, allow_http, proxy_id,
             created_at, updated_at)
         VALUES (?, ?, x'', ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(n.name)
    .bind(n.kind)
    .bind(n.summary)
    .bind(n.events)
    .bind(n.enabled)
    .bind(n.allow_http)
    .bind(n.proxy_id)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE notify_channel SET config_enc = ? WHERE id = ?")
        .bind(seal(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// Updates the editable fields; the sealed config changes only when one is given.
pub async fn update(
    db: &SqlitePool,
    id: i64,
    n: &NewChannel<'_>,
    config_enc: Option<&[u8]>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let done = sqlx::query(
        "UPDATE notify_channel SET name = ?, summary = ?, events = ?, enabled = ?, allow_http = ?, proxy_id = ?,
             updated_at = ?, last_error = NULL, last_error_at = NULL
         WHERE id = ? AND kind = ?",
    )
    .bind(n.name)
    .bind(n.summary)
    .bind(n.events)
    .bind(n.enabled)
    .bind(n.allow_http)
    .bind(n.proxy_id)
    .bind(now)
    .bind(id)
    .bind(n.kind)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if done && let Some(enc) = config_enc {
        sqlx::query("UPDATE notify_channel SET config_enc = ? WHERE id = ?")
            .bind(enc)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(done)
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM notify_channel WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// What the last send did: a success clears the error, a failure keeps the last success.
pub async fn record(db: &SqlitePool, id: i64, error: Option<&str>, now: i64) -> Result<(), sqlx::Error> {
    match error {
        None => sqlx::query(
            "UPDATE notify_channel SET last_sent_at = ?, last_error = NULL, last_error_at = NULL WHERE id = ?",
        )
        .bind(now)
        .bind(id),
        Some(code) => sqlx::query("UPDATE notify_channel SET last_error = ?, last_error_at = ? WHERE id = ?")
            .bind(code)
            .bind(now)
            .bind(id),
    }
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(name: &str) -> NewChannel<'_> {
        NewChannel {
            name,
            kind: "ntfy",
            summary: "ntfy.example",
            events: r#"["backup_failed"]"#,
            enabled: true,
            allow_http: false,
            proxy_id: None,
        }
    }

    #[tokio::test]
    async fn crud_keeps_the_sealed_config_until_a_new_one_comes() {
        let db = crate::db::open_memory().await.unwrap();
        assert!(!any_enabled(&db).await.unwrap());
        let id = insert(&db, &new("phone"), |id| format!("sealed-{id}").into_bytes(), 10).await.unwrap();
        assert!(any_enabled(&db).await.unwrap());
        assert!(name_taken(&db, "phone", None).await.unwrap() && !name_taken(&db, "phone", Some(id)).await.unwrap());
        record(&db, id, Some("timeout"), 11).await.unwrap();
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!((row.config_enc, row.last_error.as_deref()), (format!("sealed-{id}").into_bytes(), Some("timeout")));

        assert!(update(&db, id, &NewChannel { enabled: false, ..new("phone 2") }, None, 12).await.unwrap());
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.enabled, row.last_error), ("phone 2", false, None));
        assert_eq!(row.config_enc, format!("sealed-{id}").into_bytes(), "kept without a new config");
        assert!(!any_enabled(&db).await.unwrap());
        assert!(!update(&db, id, &NewChannel { kind: "email", ..new("x") }, None, 13).await.unwrap(), "kind is fixed");
        assert!(delete(&db, id).await.unwrap() && !delete(&db, id).await.unwrap());
    }
}
