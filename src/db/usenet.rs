//! Usenet provider storage (docs/specs/streaming.md §6.4). Every query binds its parameters.

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ProviderRow {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub port: i64,
    pub username: String,
    pub password_enc: Vec<u8>,
    pub max_connections: i64,
    pub pipeline_depth: i64,
    pub priority: i64,
    pub enabled: bool,
    pub ca_pem: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Gigabytes per period, 0 = no quota (docs/specs/streaming.md §37).
    pub quota_gb: i64,
    pub quota_days: i64,
    pub quota_used_bytes: i64,
    pub quota_started: i64,
    /// Days of posts the provider keeps; 0 = not stated.
    pub retention_days: i64,
    /// The last day the account works, as a day number (`crate::accounts`); `None` = not stated.
    pub account_ends_on: Option<i64>,
}

impl ProviderRow {
    /// The quota as the fetcher counts it, when one is set.
    pub fn quota_config(&self) -> Option<crate::usenet::quota::QuotaConfig> {
        let gb = u64::try_from(self.quota_gb).ok().filter(|g| *g > 0)?;
        Some(crate::usenet::quota::QuotaConfig {
            limit_bytes: gb.saturating_mul(1_000_000_000),
            period_s: self.quota_days.saturating_mul(86_400),
            used_bytes: u64::try_from(self.quota_used_bytes).unwrap_or(0),
            started: self.quota_started,
        })
    }
}

/// The additional authenticated data of a provider's sealed password.
pub fn password_aad(id: i64) -> Vec<u8> {
    format!("usenet_provider:{id}:password").into_bytes()
}

/// The editable fields of a provider.
pub struct NewProvider<'a> {
    pub name: &'a str,
    pub host: &'a str,
    pub port: i64,
    pub username: &'a str,
    pub max_connections: i64,
    pub pipeline_depth: i64,
    pub priority: i64,
    pub enabled: bool,
    pub ca_pem: Option<&'a str>,
}

const COLUMNS: &str = "id, name, host, port, username, password_enc, max_connections, pipeline_depth, priority, enabled, ca_pem, created_at, updated_at, quota_gb, quota_days, quota_used_bytes, quota_started, retention_days, account_ends_on";

pub async fn list(db: &SqlitePool) -> Result<Vec<ProviderRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM usenet_provider ORDER BY priority, name")))
        .fetch_all(db)
        .await
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<ProviderRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM usenet_provider WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn name_taken(db: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM usenet_provider WHERE name = ? AND id != ?")
        .bind(name)
        .bind(except.unwrap_or(0))
        .fetch_one(db)
        .await?;
    Ok(n > 0)
}

/// Inserts a provider; `seal_password` gets the new id (the AAD needs it) and returns the sealed
/// password, stored in the same transaction.
pub async fn insert(
    db: &SqlitePool,
    n: &NewProvider<'_>,
    seal_password: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO usenet_provider (name, host, port, username, password_enc, max_connections, pipeline_depth,
            priority, enabled, ca_pem, created_at, updated_at)
         VALUES (?, ?, ?, ?, x'', ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(n.name)
    .bind(n.host)
    .bind(n.port)
    .bind(n.username)
    .bind(n.max_connections)
    .bind(n.pipeline_depth)
    .bind(n.priority)
    .bind(n.enabled)
    .bind(n.ca_pem)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE usenet_provider SET password_enc = ? WHERE id = ?")
        .bind(seal_password(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// Updates the editable fields; the sealed password changes only when one is given.
pub async fn update(
    db: &SqlitePool,
    id: i64,
    n: &NewProvider<'_>,
    password_enc: Option<&[u8]>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let done = sqlx::query(
        "UPDATE usenet_provider SET name = ?, host = ?, port = ?, username = ?, max_connections = ?,
            pipeline_depth = ?, priority = ?, enabled = ?, ca_pem = ?, updated_at = ? WHERE id = ?",
    )
    .bind(n.name)
    .bind(n.host)
    .bind(n.port)
    .bind(n.username)
    .bind(n.max_connections)
    .bind(n.pipeline_depth)
    .bind(n.priority)
    .bind(n.enabled)
    .bind(n.ca_pem)
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if done && let Some(enc) = password_enc {
        sqlx::query("UPDATE usenet_provider SET password_enc = ? WHERE id = ?")
            .bind(enc)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(done)
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM usenet_provider WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// Whether MPEG-4 part 2 video is converted to H.264 for playback (docs/specs/streaming.md §17.4).
pub async fn convert_video(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    let v: Option<i64> =
        sqlx::query_scalar("SELECT convert_video FROM stream_settings WHERE id = 1").fetch_optional(db).await?;
    Ok(v.is_none_or(|v| v != 0))
}

pub async fn set_convert_video(db: &SqlitePool, on: bool) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO stream_settings (id, convert_video) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET convert_video = excluded.convert_video")
        .bind(i64::from(on))
        .execute(db)
        .await?;
    Ok(())
}

/// Whether a Usenet release fetched through `/dl` is checked for completeness first
/// (indexer-proxy spec §5.8).
pub async fn grab_check(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    let v: Option<i64> =
        sqlx::query_scalar("SELECT grab_check FROM stream_settings WHERE id = 1").fetch_optional(db).await?;
    Ok(v.is_none_or(|v| v != 0))
}

pub async fn set_grab_check(db: &SqlitePool, on: bool) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO stream_settings (id, grab_check) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET grab_check = excluded.grab_check")
        .bind(i64::from(on))
        .execute(db)
        .await?;
    Ok(())
}

/// Whether any Usenet provider is enabled.
pub async fn any_enabled(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM usenet_provider WHERE enabled = 1)").fetch_one(db).await
}

/// Sets a provider's quota: `gb` gigabytes per `days` days, 0 for none. A change starts the period over.
pub async fn set_quota(db: &SqlitePool, id: i64, gb: i64, days: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("UPDATE usenet_provider SET quota_gb = ?, quota_days = ? WHERE id = ?")
        .bind(gb)
        .bind(days)
        .bind(id)
        .execute(db)
        .await?
        .rows_affected()
        > 0)
}

/// Sets how many days of posts a provider keeps (0 = not stated).
pub async fn set_retention(db: &SqlitePool, id: i64, days: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE usenet_provider SET retention_days = ? WHERE id = ?").bind(days).bind(id).execute(db).await?;
    Ok(())
}

/// Stores what the fetcher counted for the provider called `name`.
pub async fn save_usage(db: &SqlitePool, name: &str, used: i64, started: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE usenet_provider SET quota_used_bytes = ?, quota_started = ? WHERE name = ?")
        .bind(used)
        .bind(started)
        .bind(name)
        .execute(db)
        .await?;
    Ok(())
}

/// The stream limits and bandwidth caps (docs/specs/streaming.md §36). The ranges are the table's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct StreamLimits {
    pub per_user: i64,
    pub total: i64,
    pub idle_s: i64,
    pub detach_s: i64,
    /// Megabits per second; 0 = no cap.
    pub download_mbps: i64,
    pub serve_mbps: i64,
    /// Days between checks of a saved NZB (docs/specs/nzb-library.md); 0 = no periodic check.
    pub library_check_days: i64,
}

impl Default for StreamLimits {
    fn default() -> Self {
        StreamLimits {
            per_user: 1,
            total: 3,
            idle_s: 120,
            detach_s: 30,
            download_mbps: 0,
            serve_mbps: 0,
            library_check_days: 0,
        }
    }
}

pub async fn stream_limits(db: &SqlitePool) -> Result<StreamLimits, sqlx::Error> {
    let found = sqlx::query_as(
        "SELECT stream_per_user AS per_user, stream_total AS total, stream_idle_s AS idle_s, stream_detach_s AS detach_s,
                download_limit_mbps AS download_mbps, serve_limit_mbps AS serve_mbps, library_check_days
         FROM stream_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await?;
    Ok(found.unwrap_or_default())
}

pub async fn set_stream_limits(db: &SqlitePool, l: &StreamLimits) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO stream_settings (id, stream_per_user, stream_total, stream_idle_s, stream_detach_s, download_limit_mbps, serve_limit_mbps, library_check_days)
         VALUES (1, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET stream_per_user = excluded.stream_per_user, stream_total = excluded.stream_total,
             stream_idle_s = excluded.stream_idle_s, stream_detach_s = excluded.stream_detach_s,
             download_limit_mbps = excluded.download_limit_mbps, serve_limit_mbps = excluded.serve_limit_mbps,
             library_check_days = excluded.library_check_days",
    )
    .bind(l.per_user)
    .bind(l.total)
    .bind(l.idle_s)
    .bind(l.detach_s)
    .bind(l.download_mbps)
    .bind(l.serve_mbps)
    .bind(l.library_check_days)
    .execute(db)
    .await?;
    Ok(())
}

/// Whether a cast link also works over plain http (docs/specs/streaming.md §27).
pub async fn cast_http(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    let v: Option<i64> =
        sqlx::query_scalar("SELECT cast_http FROM stream_settings WHERE id = 1").fetch_optional(db).await?;
    Ok(v.is_some_and(|v| v != 0))
}

pub async fn set_cast_http(db: &SqlitePool, on: bool) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO stream_settings (id, cast_http) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET cast_http = excluded.cast_http")
        .bind(i64::from(on))
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(name: &str) -> NewProvider<'_> {
        NewProvider {
            name,
            host: "news.example",
            port: 563,
            username: "u",
            max_connections: 8,
            pipeline_depth: 2,
            priority: 0,
            enabled: true,
            ca_pem: None,
        }
    }

    #[tokio::test]
    async fn crud_with_a_sealed_password() {
        let db = crate::db::open_memory().await.unwrap();
        let id = insert(&db, &new("main"), |id| format!("sealed-{id}").into_bytes(), 10).await.unwrap();
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.port, row.max_connections, row.enabled), ("main", 563, 8, true));
        assert_eq!(row.password_enc, format!("sealed-{id}").into_bytes());
        assert!(name_taken(&db, "main", None).await.unwrap());
        assert!(!name_taken(&db, "main", Some(id)).await.unwrap());

        let mut upd = new("renamed");
        upd.priority = 1;
        upd.ca_pem = Some("PEM");
        assert!(update(&db, id, &upd, None, 20).await.unwrap());
        let row = get(&db, id).await.unwrap().unwrap();
        assert_eq!(
            (row.name.as_str(), row.priority, row.ca_pem.as_deref(), row.updated_at),
            ("renamed", 1, Some("PEM"), 20)
        );
        assert_eq!(row.password_enc, format!("sealed-{id}").into_bytes(), "unchanged without a new password");
        assert!(update(&db, id, &upd, Some(b"new"), 30).await.unwrap());
        assert_eq!(get(&db, id).await.unwrap().unwrap().password_enc, b"new");
        assert!(!update(&db, 999, &upd, None, 30).await.unwrap());

        let other = insert(&db, &new("a-first"), |_| vec![1], 40).await.unwrap();
        let names: Vec<_> = list(&db).await.unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, vec!["a-first", "renamed"], "primaries first, then backups, by name");
        assert!(delete(&db, other).await.unwrap() && !delete(&db, other).await.unwrap());
    }

    #[tokio::test]
    async fn the_schema_refuses_out_of_range_values() {
        let db = crate::db::open_memory().await.unwrap();
        for bad in [
            NewProvider { port: 0, ..new("a") },
            NewProvider { port: 70000, ..new("b") },
            NewProvider { max_connections: 0, ..new("c") },
            NewProvider { max_connections: 101, ..new("d") },
            NewProvider { pipeline_depth: 5, ..new("e") },
            NewProvider { priority: 2, ..new("f") },
            NewProvider { host: "", ..new("g") },
        ] {
            assert!(insert(&db, &bad, |_| vec![1], 1).await.is_err());
        }
        insert(&db, &new("dup"), |_| vec![1], 1).await.unwrap();
        assert!(insert(&db, &new("dup"), |_| vec![1], 1).await.is_err(), "names are unique");
    }
}
