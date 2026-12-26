//! Saved outbound proxies (SPEC §7.11).

use sqlx::{SqliteExecutor, SqlitePool};

use crate::proxy::Summary;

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
    /// Notification channels and download clients that go through it.
    pub notify_channels: i64,
    pub download_clients: i64,
    /// The VPN that takes over while this one does not answer or has no internet.
    pub backup_id: Option<i64>,
    /// VPNs this one is the backup of, and whether Usenet goes through one of them.
    pub backup_for: i64,
    pub backs_usenet: bool,
}

const SELECT: &str = "SELECT id, name, scheme, host, port, username, url_enc, has_password, created_at, updated_at,
        last_test_at, last_test_ok, last_exit_ip,
        (SELECT COUNT(*) FROM indexer i WHERE i.proxy_id = proxy_server.id) AS indexers,
        EXISTS (SELECT 1 FROM stream_settings s WHERE s.proxy_id = proxy_server.id) AS usenet,
        (SELECT COUNT(*) FROM notify_channel n WHERE n.proxy_id = proxy_server.id) AS notify_channels,
        (SELECT COUNT(*) FROM download_client d WHERE d.proxy_id = proxy_server.id) AS download_clients,
        backup_id,
        (SELECT COUNT(*) FROM proxy_server m WHERE m.backup_id = proxy_server.id) AS backup_for,
        EXISTS (SELECT 1 FROM stream_settings s JOIN proxy_server m ON m.id = s.proxy_id
                WHERE m.backup_id = proxy_server.id) AS backs_usenet
    FROM proxy_server";

pub async fn list(db: &SqlitePool) -> Result<Vec<ProxyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY name"))).fetch_all(db).await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ProxyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = ?"))).bind(id).fetch_optional(db).await
}

/// How many users of this proxy may send a key or password through it in the clear: indexers on
/// plain http or with `allow_http` (an https one may still hand out http links), and notification
/// channels and download clients with `allow_http`. The same cases make their forms ask for the
/// secret again when they choose a proxy. A backup sees what the VPNs it stands in for see.
pub async fn plain_key_users(db: impl SqliteExecutor<'_>, id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "WITH via (id) AS (SELECT ?1 UNION SELECT id FROM proxy_server WHERE backup_id = ?1)
         SELECT (SELECT COUNT(*) FROM indexer
                 WHERE proxy_id IN via AND (base_url LIKE 'http://%' OR allow_http = 1))
              + (SELECT COUNT(*) FROM notify_channel WHERE proxy_id IN via AND allow_http = 1)
              + (SELECT COUNT(*) FROM download_client WHERE proxy_id IN via AND allow_http = 1)",
    )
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
    summary: &Summary<'_>,
    backup: Option<i64>,
    seal: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id = sqlx::query(
        "INSERT INTO proxy_server (name, scheme, host, port, username, url_enc, has_password, backup_id,
             created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, x'', ?, ?, ?, ?)",
    )
    .bind(name)
    .bind(summary.scheme.as_str())
    .bind(summary.host)
    .bind(i64::from(summary.port))
    .bind(summary.username)
    .bind(summary.has_password)
    .bind(backup)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    sqlx::query("UPDATE proxy_server SET url_enc = ? WHERE id = ?").bind(seal(id)).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(id)
}

/// Write what a proxy now holds. With `moves` (it or its backup is now someone else), refused
/// (`Ok(false)`) while something sends a key through it in the clear: counted in the same write, so
/// none can be added between the check and the move.
#[allow(clippy::too_many_arguments)]
pub async fn update(
    db: &SqlitePool,
    id: i64,
    name: &str,
    summary: &Summary<'_>,
    backup: Option<i64>,
    sealed: &[u8],
    moves: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    if moves && plain_key_users(&mut *tx, id).await? > 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE proxy_server SET name = ?, scheme = ?, host = ?, port = ?, username = ?, url_enc = ?, has_password = ?,
             backup_id = ?, updated_at = ?, last_test_at = NULL, last_test_ok = NULL, last_exit_ip = NULL
         WHERE id = ?",
    )
    .bind(name)
    .bind(summary.scheme.as_str())
    .bind(summary.host)
    .bind(i64::from(summary.port))
    .bind(summary.username)
    .bind(sealed)
    .bind(summary.has_password)
    .bind(backup)
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// A new name or backup and nothing else: the sealed endpoint, its tunnel and its last test stay.
/// With `moves`, refused as in [`update`].
pub async fn rename(
    db: &SqlitePool,
    id: i64,
    name: &str,
    backup: Option<i64>,
    moves: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    if moves && plain_key_users(&mut *tx, id).await? > 0 {
        return Ok(false);
    }
    sqlx::query("UPDATE proxy_server SET name = ?, backup_id = ?, updated_at = ? WHERE id = ?")
        .bind(name)
        .bind(backup)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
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
