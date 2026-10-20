//! SQLite storage (SPEC §7.3). Every query binds its parameters.

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub mod auth;
pub mod bazarr;
pub mod discover;
pub mod history;
pub mod hunts;
pub mod indexers;
pub mod items;
pub mod library;
pub mod outcomes;
pub mod probes;
pub mod queue;
pub mod titles;

pub const DB_FILE: &str = "predatarr.db";

/// Open (creating if needed) `<data_dir>/predatarr.db` and run migrations.
pub async fn open(data_dir: &Path) -> Result<SqlitePool, sqlx::Error> {
    let opts = SqliteConnectOptions::new()
        .filename(data_dir.join(DB_FILE))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new().max_connections(8).connect_with(opts).await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

/// A private in-memory database for tests.
pub async fn open_memory() -> Result<SqlitePool, sqlx::Error> {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
    // One connection that never expires: each in-memory connection is its own database.
    let pool =
        SqlitePoolOptions::new().max_connections(1).idle_timeout(None).max_lifetime(None).connect_with(opts).await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}
