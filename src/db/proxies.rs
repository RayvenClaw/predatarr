//! Saved outbound proxies (SPEC §7.11).

use sqlx::SqlitePool;

use crate::proxy::Endpoint;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ProxyRow {
    pub id: i64,
    pub name: String,
    pub scheme: String,
    pub host: String,
    pub port: i64,
    pub username: Option<String>,
    pub url_enc: Vec<u8>,
    pub has_password: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_test_at: Option<i64>,
    pub last_test_ok: Option<bool>,
    pub last_exit_ip: Option<String>,
    /// Indexers that go through it.
    pub indexers: i64,
    /// Whether Usenet goes through it.
    pub usenet: bool,
}

const SELECT: &str = "SELECT id, name, scheme, host, port, username, url_enc, has_password, created_at, updated_at,
        last_test_at, last_test_ok, last_exit_ip,
        (SELECT COUNT(*) FROM indexer i WHERE i.proxy_id = proxy_server.id) AS indexers,
        EXISTS (SELECT 1 FROM stream_settings s WHERE s.proxy_id = proxy_server.id) AS usenet
    FROM proxy_server";

pub async fn list(db: &SqlitePool) -> Result<Vec<ProxyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY name"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ProxyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = ?"))).bind(id).fetch_optional(db).await
}

/// How many indexers on plain http go through this proxy.
pub async fn plain_http_indexers(db: &SqlitePool, id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM indexer WHERE proxy_id = ? AND base_url LIKE 'http://%'")
        .bind(id)
        .fetch_one(db)
        .await
}

pub async fn name_taken(db: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM proxy_server WHERE name = ? AND id IS NOT ?")
        .bind(name)
        .bind(except)
        .fetch_optional(db)
        .await?;
    Ok(found.is_some())
}

/// Insert a proxy; `seal` gets the new id, which is part of what the URL is sealed to.
pub async fn insert(
    db: &SqlitePool,
    name: &str,
    endpoint: &Endpoint,
    seal: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id = sqlx::query(
        "INSERT INTO proxy_server (name, scheme, host, port, username, url_enc, has_password, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, x'', ?, ?, ?)",
    )
    .bind(name)
    .bind(endpoint.scheme.as_str())
    .bind(&endpoint.host)
    .bind(i64::from(endpoint.port))
    .bind(endpoint.username())
    .bind(endpoint.password().is_some())
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    sqlx::query("UPDATE proxy_server SET url_enc = ? WHERE id = ?").bind(seal(id)).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn update(
    db: &SqlitePool,
    id: i64,
    name: &str,
    endpoint: &Endpoint,
    sealed: &[u8],
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE proxy_server SET name = ?, scheme = ?, host = ?, port = ?, username = ?, url_enc = ?, has_password = ?,
             updated_at = ?, last_test_at = NULL, last_test_ok = NULL, last_exit_ip = NULL
         WHERE id = ?",
    )
    .bind(name)
    .bind(endpoint.scheme.as_str())
    .bind(&endpoint.host)
    .bind(i64::from(endpoint.port))
    .bind(endpoint.username())
    .bind(sealed)
    .bind(endpoint.password().is_some())
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn record_test(
    db: &SqlitePool,
    id: i64,
    ok: bool,
    exit_ip: Option<&str>,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE proxy_server SET last_test_at = ?, last_test_ok = ?, last_exit_ip = ? WHERE id = ?")
        .bind(now)
        .bind(ok)
        .bind(exit_ip)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Delete proxy `id`. `Ok(false)`: something still goes through it.
pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    match sqlx::query("DELETE FROM proxy_server WHERE id = ?").bind(id).execute(db).await {
        Ok(_) => Ok(true),
        // By message: SQLite reports RESTRICT with a code sqlx does not call a foreign key violation.
        Err(sqlx::Error::Database(e)) if e.message().contains("FOREIGN KEY") => Ok(false),
        Err(e) => Err(e),
    }
}

/// `(indexer id, name, sealed URL)` of each indexer with a proxy of the old kind.
pub async fn legacy_indexers(db: &SqlitePool) -> Result<Vec<(i64, String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, legacy_proxy_url_enc FROM indexer WHERE legacy_proxy_url_enc IS NOT NULL")
        .fetch_all(db)
        .await
}

pub async fn adopt(db: &SqlitePool, indexer: i64, proxy: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE indexer SET proxy_id = ?, legacy_proxy_url_enc = NULL WHERE id = ?")
        .bind(proxy)
        .bind(indexer)
        .execute(db)
        .await?;
    Ok(())
}

/// The proxy all Usenet traffic goes through.
pub async fn usenet_proxy(db: &SqlitePool) -> Result<Option<ProxyRow>, sqlx::Error> {
    let id: Option<Option<i64>> =
        sqlx::query_scalar("SELECT proxy_id FROM stream_settings WHERE id = 1").fetch_optional(db).await?;
    match id.flatten() {
        Some(id) => get(db, id).await,
        None => Ok(None),
    }
}

pub async fn set_usenet_proxy(db: &SqlitePool, proxy: Option<i64>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO stream_settings (id, proxy_id) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET proxy_id = excluded.proxy_id",
    )
    .bind(proxy)
    .execute(db)
    .await?;
    Ok(())
}
