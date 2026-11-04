//! Download clients (docs/specs/nzb-library.md, "Sending a release on"). Every query binds its
//! parameters; the sealed secret is read only by [`get`] and [`list`] for the sender.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ClientRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub allow_http: bool,
    pub username: Option<String>,
    pub secret_enc: Vec<u8>,
    pub category: Option<String>,
    pub enabled: bool,
    pub proxy_id: Option<i64>,
    /// The proxy's sealed URL, read with the client so a send needs one query.
    pub proxy_url_enc: Option<Vec<u8>>,
    pub last_sent_at: Option<i64>,
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The editable fields; the sealed secret is passed apart, because its AAD needs the id.
pub struct NewClient<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub base_url: &'a str,
    pub allow_http: bool,
    pub username: Option<&'a str>,
    pub category: Option<&'a str>,
    pub enabled: bool,
    pub proxy_id: Option<i64>,
}

const SELECT: &str = "SELECT c.id, c.name, c.kind, c.base_url, c.allow_http, c.username, c.secret_enc, c.category,
        c.enabled, c.proxy_id, p.url_enc AS proxy_url_enc, c.last_sent_at, c.last_error, c.last_error_at,
        c.created_at, c.updated_at
    FROM download_client c LEFT JOIN proxy_server p ON p.id = c.proxy_id";

pub fn secret_aad(id: i64) -> Vec<u8> {
    format!("download_client:{id}").into_bytes()
}

pub async fn list(db: &SqlitePool) -> Result<Vec<ClientRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY c.name"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ClientRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE c.id = ?"))).bind(id).fetch_optional(db).await
}

/// How many enabled clients there are: the GUI shows its Send buttons only when this is above zero.
pub async fn count_enabled(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM download_client WHERE enabled = 1").fetch_one(db).await
}

pub async fn name_taken(db: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM download_client WHERE name = ? AND id IS NOT ?")
        .bind(name)
        .bind(except)
        .fetch_optional(db)
        .await?;
    Ok(found.is_some())
}

pub async fn insert(
    db: &SqlitePool,
    n: &NewClient<'_>,
    seal: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO download_client (name, kind, base_url, allow_http, username, secret_enc, category, enabled,
             proxy_id, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, x'', ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(n.name)
    .bind(n.kind)
    .bind(n.base_url)
    .bind(n.allow_http)
    .bind(n.username)
    .bind(n.category)
    .bind(n.enabled)
    .bind(n.proxy_id)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE download_client SET secret_enc = ? WHERE id = ?")
        .bind(seal(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// Updates the editable fields; the sealed secret changes only when one is given.
pub async fn update(
    db: &SqlitePool,
    id: i64,
    n: &NewClient<'_>,
    secret_enc: Option<&[u8]>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let done = sqlx::query(
        "UPDATE download_client SET name = ?, base_url = ?, allow_http = ?, username = ?, category = ?,
             enabled = ?, proxy_id = ?, updated_at = ?, last_error = NULL, last_error_at = NULL
         WHERE id = ? AND kind = ?",
    )
    .bind(n.name)
    .bind(n.base_url)
    .bind(n.allow_http)
    .bind(n.username)
    .bind(n.category)
    .bind(n.enabled)
    .bind(n.proxy_id)
    .bind(now)
    .bind(id)
    .bind(n.kind)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if done && let Some(enc) = secret_enc {
        sqlx::query("UPDATE download_client SET secret_enc = ? WHERE id = ?")
            .bind(enc)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(done)
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM download_client WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// What the last send did: a success clears the error, a failure keeps the last success.
pub async fn record(db: &SqlitePool, id: i64, error: Option<&str>, now: i64) -> Result<(), sqlx::Error> {
    match error {
        None => sqlx::query(
            "UPDATE download_client SET last_sent_at = ?, last_error = NULL, last_error_at = NULL WHERE id = ?",
        )
        .bind(now)
        .bind(id),
        Some(code) => sqlx::query("UPDATE download_client SET last_error = ?, last_error_at = ? WHERE id = ?")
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

    fn new(name: &str) -> NewClient<'_> {
        NewClient {
            name,
            kind: "sabnzbd",
            base_url: "https://sab.example",
            allow_http: false,
            username: None,
            category: Some("tv"),
            enabled: true,
            proxy_id: None,
        }
    }

    #[tokio::test]
    async fn crud_keeps_the_sealed_secret_until_a_new_one_comes() {
        let db = crate::db::open_memory().await.unwrap();
        assert_eq!(count_enabled(&db).await.unwrap(), 0);
        let id = insert(&db, &new("sab"), |id| format!("sealed-{id}").into_bytes(), 10).await.unwrap();
        assert_eq!(count_enabled(&db).await.unwrap(), 1);
        assert!(name_taken(&db, "sab", None).await.unwrap() && !name_taken(&db, "sab", Some(id)).await.unwrap());
        record(&db, id, Some("timeout"), 11).await.unwrap();
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!((row.secret_enc, row.last_error.as_deref()), (format!("sealed-{id}").into_bytes(), Some("timeout")));

        assert!(update(&db, id, &NewClient { enabled: false, ..new("sab 2") }, None, 12).await.unwrap());
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.enabled, row.last_error), ("sab 2", false, None));
        assert_eq!(row.secret_enc, format!("sealed-{id}").into_bytes(), "kept without a new secret");
        assert_eq!(count_enabled(&db).await.unwrap(), 0);
        assert!(!update(&db, id, &NewClient { kind: "nzbget", ..new("x") }, None, 13).await.unwrap(), "kind is fixed");
        assert!(delete(&db, id).await.unwrap() && !delete(&db, id).await.unwrap());
    }
}
