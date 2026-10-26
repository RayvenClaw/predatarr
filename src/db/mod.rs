//! SQLite storage (SPEC §7.3). Every query binds its parameters.

use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use sqlx::query::Query;
use sqlx::sqlite::{SqliteArguments, SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

pub mod arrcfg;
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
pub mod webhook;

pub const DB_FILE: &str = "predatarr.db";

/// How long a writer waits for SQLite's single write lock before it fails with
/// "database is locked".
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest a [`Bulk`] write keeps the write lock before it commits and lets the
/// other writers in.
const BULK_HOLD: Duration = Duration::from_millis(250);
/// The pause between two [`Bulk`] transactions. SQLite's busy handler retries a
/// blocked writer at most 100 ms apart, so each one gets its turn in it.
const BULK_GAP: Duration = Duration::from_millis(100);

/// Open (creating if needed) `<data_dir>/predatarr.db` and run migrations.
pub async fn open(data_dir: &Path) -> Result<SqlitePool, sqlx::Error> {
    let opts = SqliteConnectOptions::new()
        .filename(data_dir.join(DB_FILE))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT);
    let pool = SqlitePoolOptions::new().max_connections(8).connect_with(opts).await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

/// A transaction that takes the write lock at `BEGIN`, waiting for it up to
/// [`BUSY_TIMEOUT`]. A plain (deferred) `BEGIN` takes it at the first write,
/// and when the connection's read snapshot is older than another writer's
/// commit by then, SQLite fails at once with "database is locked" (517).
/// Every write transaction begins with it (`tests/db_writes.rs` checks).
pub async fn begin_write(db: &SqlitePool) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    db.begin_with("BEGIN IMMEDIATE").await
}

/// A write of many rows, split into transactions that hold the write lock for
/// about [`BULK_HOLD`] each. One transaction over a whole library held it for
/// seconds, past [`BUSY_TIMEOUT`], and every other writer (sessions, the
/// indexer proxy, the other instances' workers) failed meanwhile. Readers may
/// see the write half done, so use it only where each statement stands alone.
pub struct Bulk<'a> {
    db: &'a SqlitePool,
    tx: Option<Transaction<'static, Sqlite>>,
    since: Instant,
}

impl<'a> Bulk<'a> {
    pub fn new(db: &'a SqlitePool) -> Self {
        Self { db, tx: None, since: Instant::now() }
    }

    /// The connection for the next statement: commits first, and pauses, once
    /// the current transaction has run for [`BULK_HOLD`].
    pub async fn conn(&mut self) -> Result<&mut SqliteConnection, sqlx::Error> {
        let tx = match self.tx.take() {
            Some(tx) if self.since.elapsed() < BULK_HOLD => tx,
            held => {
                if let Some(tx) = held {
                    tx.commit().await?;
                    tokio::time::sleep(BULK_GAP).await;
                }
                self.since = Instant::now();
                begin_write(self.db).await?
            }
        };
        Ok(&mut **self.tx.insert(tx))
    }

    pub async fn commit(self) -> Result<(), sqlx::Error> {
        match self.tx {
            Some(tx) => tx.commit().await,
            None => Ok(()),
        }
    }
}

/// Rows one statement of [`delete_batched`] removes.
const DELETE_BATCH: i64 = 200;

/// Delete many rows through [`Bulk`], a batch per statement, until a batch comes up short. `sql`
/// is `DELETE FROM t WHERE <key> IN (SELECT <key> FROM t WHERE … LIMIT ?)` with the batch size as
/// its last parameter; `bind` binds the ones before it. One statement over a whole library or
/// cache, with its cascades, held the write lock for seconds. Returns how many rows went.
pub async fn delete_batched<'q>(
    db: &SqlitePool,
    sql: &'q str,
    bind: impl Fn(Query<'q, Sqlite, SqliteArguments<'q>>) -> Query<'q, Sqlite, SqliteArguments<'q>>,
) -> Result<u64, sqlx::Error> {
    delete_batched_by(db, sql, DELETE_BATCH, bind).await
}

/// [`delete_batched`] with `batch` rows per statement: smaller for rows whose cascades are large.
/// Counts only the rows `sql` names, not their cascades.
pub async fn delete_batched_by<'q>(
    db: &SqlitePool,
    sql: &'q str,
    batch: i64,
    bind: impl Fn(Query<'q, Sqlite, SqliteArguments<'q>>) -> Query<'q, Sqlite, SqliteArguments<'q>>,
) -> Result<u64, sqlx::Error> {
    let mut bulk = Bulk::new(db);
    let mut deleted = 0;
    loop {
        let n = bind(sqlx::query(sql)).bind(batch).execute(bulk.conn().await?).await?.rows_affected();
        deleted += n;
        if n < batch as u64 {
            break;
        }
    }
    bulk.commit().await?;
    Ok(deleted)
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
