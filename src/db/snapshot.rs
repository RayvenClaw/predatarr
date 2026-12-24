//! Snapshots around schema changes, and restoring one (docs/SPEC.md §7.3.1).
//!
//! Before pending migrations run on an existing database, [`before_migration`] writes a
//! consistent copy next to it (`VACUUM INTO`) and keeps the newest few. [`restore`] puts a
//! snapshot, or a stored backup, back in place while predatarr is stopped. [`DataLock`] is
//! what tells the two apart from a running instance: `serve` holds it for the life of the
//! process, and `restore` refuses to touch a directory whose lock is held.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, SqliteConnection};

use super::DB_FILE;
use crate::date::DateTime;

/// The directory under the data directory.
pub const DIR: &str = "migration-snapshots";
/// The lock file of a data directory.
pub const LOCK_FILE: &str = "predatarr.lock";
/// How many snapshots are kept when nothing says otherwise.
pub const DEFAULT_KEEP: u32 = 2;
/// The most `PREDATARR_MIGRATION_SNAPSHOTS` may ask for.
pub const MAX_KEEP: u32 = 20;
const PREFIX: &str = "premigrate-";
const SUFFIX: &str = ".db";
/// Length of `YYYYMMDD-HHMMSSZ`.
const STAMP: usize = 16;
const PARTIAL: &str = ".partial-";
const MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// The most a snapshot restored through the CLI may be: far past any real database, so a mistyped
/// path to a huge file fails before it fills the disk.
const MAX_RESTORE_BYTES: u64 = 1 << 40;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("file system: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Refused(String),
}

fn refuse<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::Refused(msg.into()))
}

/// Which migrations an existing database still lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    /// The newest migration the database has.
    pub from: i64,
    /// The newest migration this build has.
    pub to: i64,
    pub count: usize,
}

/// The newest migration this build ships.
pub fn build_version() -> i64 {
    sqlx::migrate!().iter().map(|m| m.version).max().unwrap_or(0)
}

async fn connect_existing(path: &Path, read_only: bool) -> Result<SqliteConnection, sqlx::Error> {
    // `immutable` keeps a read from creating `-wal`/`-shm` files next to a snapshot.
    let mut opts = SqliteConnectOptions::new().filename(path).create_if_missing(false).read_only(read_only);
    if read_only {
        opts = opts.immutable(true);
    }
    opts.connect().await
}

pub(super) async fn applied(conn: &mut SqliteConnection) -> Result<Option<Vec<(i64, Vec<u8>, bool)>>, sqlx::Error> {
    let has: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'")
            .fetch_optional(&mut *conn)
            .await?;
    if has.is_none() {
        return Ok(None);
    }
    let rows: Vec<(i64, Vec<u8>, bool)> =
        sqlx::query_as("SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&mut *conn)
            .await?;
    Ok(Some(rows))
}

/// What the database file at `path` lacks. `None` for a file that does not exist yet, one with no
/// migrations applied (a new database) or one that is up to date.
pub async fn pending(path: &Path) -> Result<Option<Pending>, sqlx::Error> {
    if !path.exists() {
        return Ok(None);
        // Not `immutable`: that ignores the write-ahead log, and a database a process left without
        // checkpointing (the CLI exits that way) would look as if its newest migrations were missing.
    }
    let mut conn = connect_existing(path, false).await?;
    let rows = applied(&mut conn).await;
    let _ = conn.close().await;
    let Some(rows) = rows? else { return Ok(None) };
    let have: std::collections::HashSet<i64> = rows.iter().filter(|r| r.2).map(|r| r.0).collect();
    let Some(&from) = have.iter().max() else { return Ok(None) };
    let missing =
        sqlx::migrate!().iter().filter(|m| !m.migration_type.is_down_migration() && !have.contains(&m.version)).count();
    Ok((missing > 0).then(|| Pending { from, to: build_version(), count: missing }))
}

fn snapshot_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

fn name_for(at: i64, from: i64, n: u32) -> String {
    let t = DateTime::from_unix(at).unwrap_or_else(|| DateTime::from_unix(0).expect("the epoch exists"));
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}Z",
        t.date.year(),
        t.date.month(),
        t.date.day(),
        t.hour,
        t.minute,
        t.second
    );
    if n < 2 { format!("{PREFIX}{stamp}-v{from}{SUFFIX}") } else { format!("{PREFIX}{stamp}-v{from}-{n}{SUFFIX}") }
}

/// A snapshot's name is `premigrate-<UTC stamp>-v<schema version>[-N].db`; nothing else in the
/// directory is listed or deleted.
fn is_snapshot(name: &str) -> bool {
    name.strip_prefix(PREFIX).and_then(|s| s.strip_suffix(SUFFIX)).is_some_and(|stem| {
        stem.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'Z' | b'v')) && stem.contains("-v")
    })
}

/// The stored snapshots, newest first (by name: the stamp sorts in time order).
pub fn list(data_dir: &Path) -> std::io::Result<Vec<(String, u64)>> {
    let entries = match std::fs::read_dir(snapshot_dir(data_dir)) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        let meta = entry.metadata()?;
        if is_snapshot(&name) && meta.is_file() {
            out.push((name, meta.len()));
        }
    }
    // By the stamp, then by the `-N` of copies made in the same second (a longer name is newer).
    let age = |name: &str| (name.get(..PREFIX.len() + STAMP).unwrap_or(name).to_owned(), name.len(), name.to_owned());
    out.sort_by_cached_key(|(name, _)| std::cmp::Reverse(age(name)));
    Ok(out)
}

/// Delete all but the newest `keep` snapshots. Returns how many went.
pub fn prune(data_dir: &Path, keep: u32) -> std::io::Result<usize> {
    let all = list(data_dir)?;
    let mut gone = 0;
    for (name, _) in all.iter().skip(keep as usize) {
        std::fs::remove_file(snapshot_dir(data_dir).join(name))?;
        gone += 1;
    }
    Ok(gone)
}

/// Write a consistent copy of the live database into the snapshot directory, named for schema
/// version `from`. Returns the file name.
async fn write_copy(data_dir: &Path, from: i64) -> Result<String, Error> {
    let path = data_dir.join(DB_FILE);
    let dir = snapshot_dir(data_dir);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    for entry in std::fs::read_dir(&dir)?.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.starts_with(PARTIAL)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let partial = dir.join(format!("{PARTIAL}{}{SUFFIX}", crate::secrets::random_token()));
    // Created empty and private first: `VACUUM INTO` fills an empty file and keeps its mode.
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&partial)?;
    let at = crate::now();
    let written = async {
        let mut conn = connect_existing(&path, false).await?;
        let dest = partial.to_str().ok_or_else(|| Error::Refused("the data path is not UTF-8".into()))?;
        let copy = sqlx::query("VACUUM INTO ?").bind(dest).execute(&mut conn).await;
        let _ = conn.close().await;
        copy?;
        File::open(&partial)?.sync_all()?;
        let name = (1..=99)
            .map(|n| name_for(at, from, n))
            .find(|n| std::fs::symlink_metadata(dir.join(n)).is_err())
            .ok_or_else(|| Error::Refused("no free snapshot name".into()))?;
        std::fs::rename(&partial, dir.join(&name))?;
        File::open(&dir)?.sync_all()?;
        Ok::<_, Error>(name)
    }
    .await;
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// What only the newest copy of the database keeps: NZBs a manual search downloaded (an indexer
/// hands them out again) and the recorded starts of library entries (made again when one is
/// played). Already compressed and sealed, so compressing a copy would not shrink them, and most
/// of a large database.
const ONLY_IN_NEWEST: [&str; 2] = ["search_nzb", "nzb_start"];

/// Take [`ONLY_IN_NEWEST`] out of the copy at `path`. Everything else stays, entries of the NZB
/// library included. Returns the bytes freed, `None` when there is nothing to take out.
///
/// The work happens on a second file that then takes the copy's name, so a crash part way leaves
/// the copy as it was.
pub async fn thin(path: &Path) -> Result<Option<u64>, Error> {
    let mut conn = connect_existing(path, true).await?;
    let found = full_tables(&mut conn).await;
    let _ = conn.close().await;
    let tables = found?;
    if tables.is_empty() {
        return Ok(None);
    }
    let before = std::fs::metadata(path)?.len();
    let dir = path.parent().ok_or_else(|| Error::Refused("the copy has no directory".into()))?;
    // Room for the second file, and as much again left for the live database.
    if crate::sysmon::disk(dir, 0).is_some_and(|d| d.free_bytes < before.saturating_mul(2)) {
        return refuse("not enough free space to make an older copy smaller");
    }
    let partial = dir.join(format!("{PARTIAL}{}{SUFFIX}", crate::secrets::random_token()));
    let done = async {
        let (from, to) = (path.to_owned(), partial.clone());
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let mut to = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
            std::io::copy(&mut File::open(from)?, &mut to)?;
            Ok(())
        })
        .await
        .map_err(std::io::Error::other)??;
        // No journal: the file is thrown away unless all of this works.
        let mut conn = SqliteConnectOptions::new()
            .filename(&partial)
            .create_if_missing(false)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Off)
            .connect()
            .await?;
        for table in &tables {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}"))).execute(&mut conn).await?;
        }
        let mode: i64 = sqlx::query_scalar("PRAGMA auto_vacuum").fetch_one(&mut conn).await?;
        let vacuum = if mode == 2 { "PRAGMA incremental_vacuum" } else { "VACUUM" };
        sqlx::query(vacuum).execute(&mut conn).await?;
        conn.close().await?;
        File::open(&partial)?.sync_all()?;
        let after = std::fs::metadata(&partial)?.len();
        std::fs::rename(&partial, path)?;
        File::open(dir)?.sync_all()?;
        Ok::<_, Error>(before.saturating_sub(after))
    }
    .await;
    if done.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    done.map(Some)
}

/// Which of [`ONLY_IN_NEWEST`] a copy has rows in. A copy from an older schema may lack a table.
async fn full_tables(conn: &mut SqliteConnection) -> Result<Vec<&'static str>, sqlx::Error> {
    let mut out = Vec::new();
    for table in ONLY_IN_NEWEST {
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?")
            .bind(table)
            .fetch_optional(&mut *conn)
            .await?;
        if exists.is_some() {
            let rows: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT EXISTS (SELECT 1 FROM {table})")))
                .fetch_one(&mut *conn)
                .await?;
            if rows {
                out.push(table);
            }
        }
    }
    Ok(out)
}

/// [`thin`] each of `copies`; one that fails stays as it is and is logged.
pub async fn thin_all(copies: &[PathBuf]) {
    for path in copies {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        match thin(path).await {
            Ok(None) => {}
            Ok(Some(freed)) => tracing::info!(name, freed, "took the kept search NZBs out of an older database copy"),
            Err(e) => tracing::warn!(name, error = %e, "making an older database copy smaller failed; it stays whole"),
        }
    }
}

/// The copies made before a migration, all but the newest.
pub fn older(data_dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(list(data_dir)?.into_iter().skip(1).map(|(name, _)| snapshot_dir(data_dir).join(name)).collect())
}

/// A copy of the database now, for something about to change it that migrations do not cover (a key
/// rotation). Not pruned by this call. Returns its path.
pub async fn copy_now(data_dir: &Path) -> Result<PathBuf, Error> {
    let name = write_copy(data_dir, build_version()).await?;
    Ok(snapshot_dir(data_dir).join(name))
}

/// Write a consistent copy of the database before pending migrations change it, and prune old
/// ones. `Ok(None)` when nothing is pending, the database is new, or `keep` is 0.
pub async fn before_migration(data_dir: &Path, keep: u32) -> Result<Option<(String, Pending)>, Error> {
    let path = data_dir.join(DB_FILE);
    let Some(pending) = pending(&path).await? else { return Ok(None) };
    if keep == 0 {
        tracing::warn!(
            from = pending.from,
            to = pending.to,
            "applying migrations without a snapshot (PREDATARR_MIGRATION_SNAPSHOTS=0)"
        );
        return Ok(None);
    }
    let name = write_copy(data_dir, pending.from).await?;
    match prune(data_dir, keep) {
        Ok(0) => {}
        Ok(n) => tracing::info!(removed = n, "deleted old pre-migration snapshots"),
        Err(e) => tracing::warn!(error = %e, "deleting old pre-migration snapshots failed"),
    }
    Ok(Some((name, pending)))
}

/// What [`inspect`] found in a database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inspected {
    /// The newest migration the file has applied.
    pub version: i64,
    pub bytes: u64,
}

/// Check that `path` is a healthy SQLite database of a schema this build knows: the SQLite header,
/// `PRAGMA quick_check`, every applied migration known to this build with the checksum it has,
/// none failed, and none newer than this build. An older schema is fine: it migrates at the next
/// start. Reads the file only.
pub async fn inspect(path: &Path) -> Result<Inspected, Error> {
    let meta = std::fs::metadata(path).map_err(|_| Error::Refused("the snapshot cannot be read".into()))?;
    if !meta.is_file() {
        return refuse("the snapshot is not a file");
    }
    if meta.len() > MAX_RESTORE_BYTES || meta.len() < 512 {
        return refuse("the snapshot is not a SQLite database of a plausible size");
    }
    let mut head = [0u8; 16];
    File::open(path)?.read_exact(&mut head)?;
    if &head != MAGIC {
        return refuse("the file is not a SQLite database");
    }
    let mut conn =
        connect_existing(path, true).await.map_err(|_| Error::Refused("the file is not a usable database".into()))?;
    let result = inspect_open(&mut conn, meta.len()).await;
    let _ = conn.close().await;
    result
}

async fn inspect_open(conn: &mut SqliteConnection, bytes: u64) -> Result<Inspected, Error> {
    let check: Vec<String> = sqlx::query_scalar("PRAGMA quick_check(1)")
        .fetch_all(&mut *conn)
        .await
        .map_err(|_| Error::Refused("the database is damaged (quick_check failed)".into()))?;
    if check != ["ok"] {
        return refuse("the database is damaged (quick_check failed)");
    }
    let Some(rows) = applied(conn).await.map_err(|_| Error::Refused("the file is not a predatarr database".into()))?
    else {
        return refuse("the file is not a predatarr database (no migration history)");
    };
    if rows.is_empty() {
        return refuse("the file is not a predatarr database (no migration history)");
    }
    let migrator = sqlx::migrate!();
    let mut newest = 0;
    for (version, checksum, success) in rows {
        if !success {
            return refuse(format!("migration {version} did not finish in this database"));
        }
        let Some(known) = migrator.iter().find(|m| m.version == version) else {
            return refuse(format!(
                "the snapshot has schema version {version}, newer than this build ({}); restore it with a newer predatarr",
                build_version()
            ));
        };
        if !super::same_statements(known, &checksum) {
            return refuse(format!(
                "migration {version} differs from this build's; the snapshot belongs to another build"
            ));
        }
        newest = newest.max(version);
    }
    Ok(Inspected { version: newest, bytes })
}

/// Held for the life of a running instance. An advisory `flock` on `<data dir>/predatarr.lock`: the
/// kernel drops it when the process ends, however it ends.
#[derive(Debug)]
pub struct DataLock(#[allow(dead_code)] File);

impl DataLock {
    /// `Ok(None)` when another process holds it.
    pub fn try_take(data_dir: &Path) -> std::io::Result<Option<Self>> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(data_dir.join(LOCK_FILE))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

/// What a restore did.
#[derive(Debug, PartialEq, Eq)]
pub struct Restored {
    pub version: i64,
    pub bytes: u64,
    /// Where the replaced database went, if there was one.
    pub kept: Option<PathBuf>,
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Put `snapshot` in place of the database in `data_dir`. Predatarr must be stopped (its
/// [`DataLock`] is checked). The replaced database stays as `predatarr.db.before-restore`; an
/// earlier one is never overwritten, so a second restore cannot lose the original.
pub async fn restore(data_dir: &Path, snapshot: &Path) -> Result<Restored, Error> {
    if !data_dir.is_dir() {
        return refuse("the data directory does not exist");
    }
    let Some(_lock) = DataLock::try_take(data_dir)? else {
        return refuse("predatarr is running on this data directory; stop it before restoring");
    };
    let live = data_dir.join(DB_FILE);
    let same =
        |a: &Path, b: &Path| matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b);
    if same(snapshot, &live) {
        return refuse("the snapshot is the live database itself");
    }
    let info = inspect(snapshot).await?;
    let kept = sibling(&live, ".before-restore");
    if std::fs::symlink_metadata(&kept).is_ok()
        || std::fs::symlink_metadata(sibling(&live, ".before-restore-wal")).is_ok()
    {
        return refuse(
            "predatarr.db.before-restore exists from an earlier restore; move or delete it first (it holds the database that restore replaced)",
        );
    }
    let incoming = sibling(&live, ".restoring");
    let _ = std::fs::remove_file(&incoming);
    let copied = (|| -> std::io::Result<()> {
        let mut from = File::open(snapshot)?.take(MAX_RESTORE_BYTES);
        let mut to = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&incoming)?;
        std::io::copy(&mut from, &mut to)?;
        to.flush()?;
        to.sync_all()
    })();
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&incoming);
        return Err(e.into());
    }
    // Fold the replaced database's WAL into it when it is readable, so the kept copy is one file.
    let had_live = live.exists();
    if had_live && let Ok(mut conn) = connect_existing(&live, false).await {
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&mut conn).await;
        let _ = conn.close().await;
    }
    let swap = || -> std::io::Result<()> {
        if had_live {
            std::fs::rename(&live, &kept)?;
            let wal = sibling(&live, "-wal");
            if std::fs::metadata(&wal).is_ok_and(|m| m.len() > 0) {
                std::fs::rename(&wal, sibling(&live, ".before-restore-wal"))?;
            }
        }
        // A stale WAL or index file would be replayed onto the restored database.
        let _ = std::fs::remove_file(sibling(&live, "-wal"));
        let _ = std::fs::remove_file(sibling(&live, "-shm"));
        std::fs::rename(&incoming, &live)?;
        File::open(data_dir)?.sync_all()
    };
    if let Err(e) = swap() {
        // Put things back if the live file moved but the new one did not arrive.
        if had_live && !live.exists() {
            let _ = std::fs::rename(&kept, &live);
        }
        let _ = std::fs::remove_file(&incoming);
        return Err(e.into());
    }
    Ok(Restored { version: info.version, bytes: info.bytes, kept: had_live.then_some(kept) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_names_are_snapshots() {
        assert!(is_snapshot("premigrate-20261104-101500Z-v82.db"));
        assert!(is_snapshot("premigrate-20261104-101500Z-v82-2.db"));
        for no in [
            "premigrate-x.db",
            "predatarr.db",
            "premigrate-20261104-101500Z.db",
            "../premigrate-1-v2.db",
            ".partial-1.db",
        ] {
            assert!(!is_snapshot(no), "{no}");
        }
        assert_eq!(name_for(0, 5, 1), "premigrate-19700101-000000Z-v5.db");
        assert_eq!(name_for(0, 5, 3), "premigrate-19700101-000000Z-v5-3.db");
        assert!(is_snapshot(&name_for(1_800_000_000, 82, 7)));
    }
}
