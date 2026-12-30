//! SQLite storage (SPEC §7.3). Every query binds its parameters.

use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use sqlx::migrate::{Migration, Migrator};
use sqlx::query::Query;
use sqlx::sqlite::{
    SqliteArguments, SqliteConnectOptions, SqliteJournalMode, SqliteOwnedBuf, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

pub mod arrcfg;
pub mod auth;
pub mod bazarr;
pub mod clients;
pub mod discover;
pub mod download_client;
pub mod dubs;
pub mod forecast;
pub mod grab_offers;
pub mod group_block;
pub mod history;
pub mod hunts;
pub mod indexers;
pub mod items;
pub mod library;
pub mod logs;
pub mod media;
pub mod mediaserver;
pub mod moments;
pub mod notify;
pub mod nzb_library;
pub mod nzb_offline;
pub mod nzb_subtitle;
pub mod outcomes;
pub mod overrides;
pub mod passkeys;
pub mod positions;
pub mod probes;
pub mod proxies;
pub mod queue;
pub mod releases;
pub mod search_images;
pub mod series_ignore;
pub mod snapshot;
pub mod stuck;
pub mod titles;
pub mod usenet;
pub mod views;
pub mod waivers;
pub mod webhook;

pub const DB_FILE: &str = "predatarr.db";

/// How long a writer waits for SQLite's single write lock before it fails with
/// "database is locked". A VM backup freezes the filesystem for a few seconds, and the
/// writes queued behind the frozen commit then catch up on a disk the backup is still reading:
/// with 5 s, hunt cycles and indexer searches failed on the lock.
/// It stays below the HTTP request limit (30 s), so a request that waits still gets its answer.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest a [`Bulk`] write keeps the write lock before it commits and lets the
/// other writers in.
const BULK_HOLD: Duration = Duration::from_millis(250);
/// The pause between two [`Bulk`] transactions. SQLite's busy handler retries a
/// blocked writer at most 100 ms apart, so each one gets its turn in it.
const BULK_GAP: Duration = Duration::from_millis(100);

/// Pool connections, readers and writers together.
const MAX_CONNECTIONS: u32 = 8;
/// Page cache per connection, in KiB (SQLite's default is 2 MiB).
const CACHE_KIB: u32 = 8 * 1024;
/// The size the WAL file is cut back to after a checkpoint resets it. Without it a WAL that grew
/// during a long read stays that size on disk for good.
const WAL_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
/// How often [`maintain`] checkpoints the WAL.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(60);
/// How often [`maintain`] runs `PRAGMA optimize`.
const OPTIMIZE_EVERY: Duration = Duration::from_secs(3600);
/// How often [`start_maintenance`] gives free pages back ([`reclaim`]).
const RECLAIM_EVERY: Duration = Duration::from_secs(600);

/// Migrations whose comment was reworded before the first public release, each with the SHA-384 of
/// the text that a database from before it has applied. Not one statement changed.
const REWORDED: [(i64, &str); 1] =
    [(40, "939e9fc8f6a87a7e7bc45129c59f1419510965d88b299ddcd5817d89f85f1f171d4f4f9adc26ac2cac90b4d7b72f6f6d")];

/// Whether `checksum`, which a database recorded when it applied `migration`, stands for the
/// statements this build has under that number.
fn same_statements(migration: &Migration, checksum: &[u8]) -> bool {
    *migration.checksum == *checksum || REWORDED.contains(&(migration.version, crate::hex::encode(checksum).as_str()))
}

/// This build's migrations for the database `db`. sqlx refuses a database over any checksum that is
/// not the build's, so one that stands for the same statements is taken over from the database,
/// which keeps its record.
async fn migrator(db: &SqlitePool) -> Result<Migrator, sqlx::Error> {
    let applied = snapshot::applied(&mut *db.acquire().await?).await?.unwrap_or_default();
    let mut migrations: Vec<Migration> = sqlx::migrate!().iter().cloned().collect();
    for m in &mut migrations {
        if let Some((_, checksum, _)) = applied.iter().find(|(v, sum, _)| *v == m.version && same_statements(m, sum)) {
            m.checksum = checksum.clone().into();
        }
    }
    Ok(Migrator::with_migrations(migrations))
}

/// Open (creating if needed) `<data_dir>/predatarr.db` and run migrations, keeping
/// [`snapshot::DEFAULT_KEEP`] snapshots of the database from before a schema change.
pub async fn open(data_dir: &Path) -> Result<SqlitePool, sqlx::Error> {
    open_keeping(data_dir, snapshot::DEFAULT_KEEP).await
}

/// [`open`] keeping `keep` pre-migration snapshots (0 writes none).
pub async fn open_keeping(data_dir: &Path, keep: u32) -> Result<SqlitePool, sqlx::Error> {
    if let Err(e) = keep_private(&data_dir.join(DB_FILE)) {
        tracing::warn!(error = %e, "the database file could not be made private to this user");
    }
    make_incremental(&data_dir.join(DB_FILE)).await;
    // A copy from before the schema changes, so a bad upgrade can be rolled back. It fails closed:
    // migrating without the copy would leave nothing to go back to.
    match snapshot::before_migration(data_dir, keep).await {
        Ok(Some((name, p))) => {
            tracing::info!(snapshot = %name, from = p.from, to = p.to, pending = p.count, "wrote a snapshot before migrating")
        }
        Ok(None) => {}
        Err(e) => {
            tracing::error!(error = %e, "the snapshot before migrating failed; set PREDATARR_MIGRATION_SNAPSHOTS=0 to migrate without one");
            return Err(sqlx::Error::Protocol("the snapshot before migrating failed".into()));
        }
    }
    let opts = SqliteConnectOptions::new()
        .filename(data_dir.join(DB_FILE))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT)
        // Sorts and temporary indexes stay in memory: the container's root filesystem is
        // read-only, so a spill to a temp file fails.
        .pragma("temp_store", "memory")
        .pragma("cache_size", format!("-{CACHE_KIB}"))
        .pragma("journal_size_limit", WAL_SIZE_LIMIT.to_string())
        .optimize_on_close(true, 400);
    // Connections live as long as the process: sqlx's defaults closed them after 10 idle minutes
    // and at 30, and each reopen re-ran the connection PRAGMAs (1.8 s was seen for them)
    // and started with a cold page and statement cache.
    let pool = SqlitePoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(opts)
        .await?;
    migrator(&pool).await?.run(&pool).await?;
    Ok(pool)
}

/// Keep the database in shape in the background, for as long as the process runs.
pub fn start_maintenance(db: SqlitePool) {
    tokio::spawn(async move {
        let mut checkpoint = tokio::time::interval(CHECKPOINT_EVERY);
        let mut optimize = tokio::time::interval(OPTIMIZE_EVERY);
        let mut free = tokio::time::interval(RECLAIM_EVERY);
        checkpoint.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        optimize.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        free.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = checkpoint.tick() => checkpoint_wal(&db).await,
                _ = optimize.tick() => {
                    if let Err(e) = sqlx::query("PRAGMA optimize").execute(&db).await {
                        tracing::warn!(error = %e, "PRAGMA optimize failed");
                    }
                }
                _ = free.tick() => match reclaim(&db).await {
                    Ok(0) => {}
                    Ok(pages) => tracing::debug!(pages, "gave free database pages back"),
                    Err(e) => tracing::warn!(error = %e, "giving free database pages back failed"),
                },
            }
        }
    });
}

/// Copy the WAL back into the database without waiting for readers or writers (`PASSIVE`). Left to
/// itself SQLite checkpoints inside whichever commit crosses 1000 WAL pages, so that one small
/// write paid for copying everything before it.
pub async fn checkpoint_wal(db: &SqlitePool) {
    let r: Result<(i64, i64, i64), _> = sqlx::query_as("PRAGMA wal_checkpoint(PASSIVE)").fetch_one(db).await;
    match r {
        Ok((busy, log, done)) => tracing::trace!(busy, log, done, "WAL checkpoint"),
        Err(e) => tracing::warn!(error = %e, "WAL checkpoint failed"),
    }
}

/// Make the database file give freed pages back to the filesystem (`auto_vacuum = INCREMENTAL`,
/// released by [`reclaim`]). Without it the file never shrinks: rows the janitors delete and
/// cache bodies that get replaced leave free pages behind, which can reach more than half of the
/// file. The mode can only change by rewriting the file, so an existing database is
/// copied once with `VACUUM INTO` next to itself and the copy takes its place. That needs no
/// temporary files (the root filesystem is read-only) but free space for the copy; when anything
/// fails the database stays as it was and predatarr starts on it.
async fn make_incremental(path: &Path) {
    let started = Instant::now();
    match to_incremental(path).await {
        Ok(None) => {}
        Ok(Some((before, after))) => tracing::info!(
            before_bytes = before,
            after_bytes = after,
            ms = started.elapsed().as_millis() as u64,
            "rewrote the database to give free space back"
        ),
        Err(e) => {
            tracing::warn!(error = %e, "rewriting the database to give free space back failed; it stays as it was")
        }
    }
    let _ = std::fs::remove_file(compact_path(path));
}

/// Creates `path` readable by this user alone, or narrows it if it exists. SQLite gives its `-wal`
/// and `-shm` files the database's mode, and left to itself creates it world-readable.
fn keep_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

fn compact_path(path: &Path) -> std::path::PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".compact");
    p.into()
}

/// The file sizes before and after, when it was rewritten.
async fn to_incremental(path: &Path) -> Result<Option<(u64, u64)>, Box<dyn std::error::Error + Send + Sync>> {
    use sqlx::{ConnectOptions, Connection};
    let mut conn = SqliteConnectOptions::new().filename(path).create_if_missing(true).connect().await?;
    let (mode, pages): (i64, i64) =
        sqlx::query_as("SELECT auto_vacuum, page_count FROM pragma_auto_vacuum(), pragma_page_count()")
            .fetch_one(&mut conn)
            .await?;
    if mode == 2 {
        return Ok(None);
    }
    sqlx::query("PRAGMA auto_vacuum = INCREMENTAL").execute(&mut conn).await?;
    if pages == 0 {
        // A new file: the mode is set before the first table and nothing needs copying.
        sqlx::query("VACUUM").execute(&mut conn).await?;
        conn.close().await?;
        return Ok(None);
    }
    let compact = compact_path(path);
    let _ = std::fs::remove_file(&compact);
    // VACUUM INTO fills an empty file, and it replaces the database below.
    keep_private(&compact)?;
    let before = std::fs::metadata(path)?.len();
    sqlx::query("VACUUM INTO ?").bind(compact.to_str().ok_or("the data path is not UTF-8")?).execute(&mut conn).await?;
    // Closing the last connection checkpoints the WAL into the file and deletes it. A WAL left
    // behind would be replayed onto the copy, so the copy only takes over without one.
    conn.close().await?;
    let wal = |suffix: &str| {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        std::path::PathBuf::from(p)
    };
    if std::fs::metadata(wal("-wal")).is_ok_and(|m| m.len() > 0) {
        return Err("the write-ahead log was not checkpointed".into());
    }
    std::fs::File::open(&compact)?.sync_all()?;
    let _ = std::fs::remove_file(wal("-wal"));
    let _ = std::fs::remove_file(wal("-shm"));
    std::fs::rename(&compact, path)?;
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(Some((before, std::fs::metadata(path)?.len())))
}

/// Free pages kept for reuse: inserts take them before the file grows again.
const RECLAIM_KEEP_PAGES: i64 = 1024;
/// Pages one `incremental_vacuum` gives back; each step holds the write lock for milliseconds.
const RECLAIM_STEP_PAGES: i64 = 256;

/// Give free pages beyond [`RECLAIM_KEEP_PAGES`] (or a twentieth of the file, if more) back to the
/// filesystem, a few at a time with pauses between, so other writers keep getting the lock.
/// Does nothing on a file still in the old mode. Returns the pages given back.
pub async fn reclaim(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    let (mode, pages, free): (i64, i64, i64) = sqlx::query_as(
        "SELECT auto_vacuum, page_count, freelist_count FROM pragma_auto_vacuum(), pragma_page_count(),
           pragma_freelist_count()",
    )
    .fetch_one(db)
    .await?;
    if mode != 2 {
        return Ok(0);
    }
    let mut excess = free - RECLAIM_KEEP_PAGES.max(pages / 20);
    let mut released = 0;
    while excess > 0 {
        let step = excess.min(RECLAIM_STEP_PAGES);
        // A pragma argument can't be a bound parameter; `step` is a number computed here.
        sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA incremental_vacuum({step})"))).execute(db).await?;
        released += step;
        excess -= step;
        if excess > 0 {
            tokio::time::sleep(BULK_GAP).await;
        }
    }
    Ok(released)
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
    bind: impl Fn(Query<'q, Sqlite, SqliteArguments>) -> Query<'q, Sqlite, SqliteArguments>,
) -> Result<u64, sqlx::Error> {
    delete_batched_by(db, sql, DELETE_BATCH, bind).await
}

/// [`delete_batched`] with `batch` rows per statement: smaller for rows whose cascades are large.
/// Counts only the rows `sql` names, not their cascades.
pub async fn delete_batched_by<'q>(
    db: &SqlitePool,
    sql: &'q str,
    batch: i64,
    bind: impl Fn(Query<'q, Sqlite, SqliteArguments>) -> Query<'q, Sqlite, SqliteArguments>,
) -> Result<u64, sqlx::Error> {
    let mut bulk = Bulk::new(db);
    let mut deleted = 0;
    loop {
        let n =
            bind(sqlx::query(sqlx::AssertSqlSafe(sql))).bind(batch).execute(bulk.conn().await?).await?.rows_affected();
        deleted += n;
        if n < batch as u64 {
            break;
        }
    }
    bulk.commit().await?;
    Ok(deleted)
}

/// A private in-memory database for tests.
///
/// Migrating one takes most of a second in a debug build, and nearly every test opens one: the
/// first call in a process migrates a database and keeps its image, later calls load a copy of it.
pub async fn open_memory() -> Result<SqlitePool, sqlx::Error> {
    static MIGRATED: tokio::sync::OnceCell<Vec<u8>> = tokio::sync::OnceCell::const_new();
    let image = MIGRATED
        .get_or_try_init(|| async {
            let pool = memory_pool().await?;
            sqlx::migrate!().run(&pool).await?;
            let image = pool.acquire().await?.serialize(None).await?.to_vec();
            pool.close().await;
            Ok::<_, sqlx::Error>(image)
        })
        .await?;
    let pool = memory_pool().await?;
    pool.acquire().await?.deserialize(None, SqliteOwnedBuf::try_from(image.as_slice())?, false).await?;
    Ok(pool)
}

async fn memory_pool() -> Result<SqlitePool, sqlx::Error> {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")?
        .foreign_keys(true)
        .auto_vacuum(sqlx::sqlite::SqliteAutoVacuum::Incremental);
    // One connection that never expires: each in-memory connection is its own database.
    SqlitePoolOptions::new().max_connections(1).idle_timeout(None).max_lifetime(None).connect_with(opts).await
}
