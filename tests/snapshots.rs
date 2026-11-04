//! Snapshots before migrating and `predatarr restore` (docs/SPEC.md §7.3.1).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use predatarr::db::{self, snapshot};
use predatarr::testutil::tempdir;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, SqliteConnection};

const BIN: &str = env!("CARGO_BIN_EXE_predatarr");

async fn raw(path: &Path) -> SqliteConnection {
    SqliteConnectOptions::new().filename(path).connect().await.unwrap()
}

/// A database that looks one migration behind: the newest migration's row is gone, but its
/// schema stays (re-running it is not needed by these tests, which never open it with `open`).
async fn one_behind(dir: &Path) {
    let pool = db::open(dir).await.unwrap();
    pool.close().await;
    let mut conn = raw(&dir.join(db::DB_FILE)).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
        .bind(snapshot::build_version())
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

fn files(dir: &Path) -> Vec<String> {
    snapshot::list(dir).unwrap().into_iter().map(|(n, _)| n).collect()
}

#[tokio::test]
async fn a_new_or_current_database_gets_no_snapshot() {
    let dir = tempdir().unwrap();
    assert!(snapshot::before_migration(dir.path(), 2).await.unwrap().is_none());
    db::open(dir.path()).await.unwrap().close().await;
    assert!(!dir.path().join(snapshot::DIR).exists(), "a new database has nothing to save");
    // Opening it again with nothing pending writes nothing either.
    db::open(dir.path()).await.unwrap().close().await;
    assert!(snapshot::before_migration(dir.path(), 2).await.unwrap().is_none());
    assert!(files(dir.path()).is_empty());
}

#[tokio::test]
async fn pending_migrations_are_saved_first_and_the_oldest_copies_go() {
    let dir = tempdir().unwrap();
    one_behind(dir.path()).await;
    let pending = snapshot::pending(&dir.path().join(db::DB_FILE)).await.unwrap().unwrap();
    assert_eq!((pending.count, pending.to), (1, snapshot::build_version()));
    assert!(pending.from < pending.to);

    let (name, p) = snapshot::before_migration(dir.path(), 2).await.unwrap().unwrap();
    assert_eq!(p, pending);
    let path = dir.path().join(snapshot::DIR).join(&name);
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let info = snapshot::inspect(&path).await.unwrap();
    assert_eq!(info.version, pending.from, "the copy holds the schema as it was before");

    // Three more in the same second: the names stay distinct and only two remain.
    for _ in 0..3 {
        snapshot::before_migration(dir.path(), 2).await.unwrap().unwrap();
    }
    assert_eq!(files(dir.path()).len(), 2);
    // keep = 0 writes nothing and deletes nothing.
    assert!(snapshot::before_migration(dir.path(), 0).await.unwrap().is_none());
    assert_eq!(files(dir.path()).len(), 2);
    // Other files in the directory are never touched.
    let other = dir.path().join(snapshot::DIR).join("notes.txt");
    std::fs::write(&other, "mine").unwrap();
    snapshot::before_migration(dir.path(), 1).await.unwrap().unwrap();
    assert_eq!(files(dir.path()).len(), 1);
    assert!(other.exists());
}

#[tokio::test]
async fn open_writes_the_snapshot_before_it_migrates() {
    let dir = tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    sqlx::query("CREATE TABLE marker (x INTEGER)").execute(&pool).await.unwrap();
    // Pretend the last migration was never applied; re-applying it may fail, the copy is written first.
    pool.close().await;
    let mut conn = raw(&dir.path().join(db::DB_FILE)).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
        .bind(snapshot::build_version())
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    let _ = db::open(dir.path()).await; // may fail re-applying an ALTER; the copy exists either way
    let names = files(dir.path());
    assert_eq!(names.len(), 1, "{names:?}");
    let mut copy = raw(&dir.path().join(snapshot::DIR).join(&names[0])).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM marker").fetch_one(&mut copy).await.unwrap();
    assert_eq!(n, 0, "the copy holds the data from before the migration");
}

#[tokio::test]
async fn inspect_refuses_what_is_not_a_known_database() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("x.db");
    std::fs::write(&p, b"hello").unwrap();
    assert!(snapshot::inspect(&p).await.is_err(), "too small");
    std::fs::write(&p, vec![7u8; 8192]).unwrap();
    assert!(snapshot::inspect(&p).await.unwrap_err().to_string().contains("not a SQLite"));
    assert!(snapshot::inspect(&dir.path().join("missing.db")).await.is_err());
    assert!(snapshot::inspect(dir.path()).await.is_err(), "a directory");

    // A plain SQLite file with no migration history.
    let q = dir.path().join("plain.db");
    let mut c = SqliteConnectOptions::new().filename(&q).create_if_missing(true).connect().await.unwrap();
    for i in 0..300 {
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TABLE t{i} (a TEXT)"))).execute(&mut c).await.unwrap();
    }
    c.close().await.unwrap();
    assert!(snapshot::inspect(&q).await.unwrap_err().to_string().contains("not a predatarr database"));

    // A schema from the future, and one whose migration differs.
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    db::open(&data).await.unwrap().close().await;
    let live = data.join(db::DB_FILE);
    assert_eq!(snapshot::inspect(&live).await.unwrap().version, snapshot::build_version());
    let future = dir.path().join("future.db");
    std::fs::copy(&live, &future).unwrap();
    let mut c = raw(&future).await;
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) VALUES (99999, 'x', CURRENT_TIMESTAMP, 1, x'00', 1)")
        .execute(&mut c)
        .await
        .unwrap();
    c.close().await.unwrap();
    let err = snapshot::inspect(&future).await.unwrap_err().to_string();
    assert!(err.contains("newer than this build"), "{err}");
    let other = dir.path().join("other.db");
    std::fs::copy(&live, &other).unwrap();
    let mut c = raw(&other).await;
    sqlx::query("UPDATE _sqlx_migrations SET checksum = x'00' WHERE version = 1").execute(&mut c).await.unwrap();
    c.close().await.unwrap();
    assert!(snapshot::inspect(&other).await.unwrap_err().to_string().contains("another build"));
    let unfinished = dir.path().join("unfinished.db");
    std::fs::copy(&live, &unfinished).unwrap();
    let mut c = raw(&unfinished).await;
    sqlx::query("UPDATE _sqlx_migrations SET success = 0 WHERE version = 1").execute(&mut c).await.unwrap();
    c.close().await.unwrap();
    assert!(snapshot::inspect(&unfinished).await.unwrap_err().to_string().contains("did not finish"));
}

async fn marked(dir: &Path, marker: &str) -> std::path::PathBuf {
    let pool = db::open(dir).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TABLE {marker} (x INTEGER)"))).execute(&pool).await.unwrap();
    let snap = dir.join("snap.db");
    sqlx::query("VACUUM INTO ?").bind(snap.to_str().unwrap()).execute(&pool).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP TABLE {marker}"))).execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE after_snapshot (x INTEGER)").execute(&pool).await.unwrap();
    pool.close().await;
    snap
}

async fn has_table(path: &Path, name: &str) -> bool {
    let mut c = raw(path).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE name = ?")
        .bind(name)
        .fetch_one(&mut c)
        .await
        .unwrap();
    c.close().await.unwrap();
    n == 1
}

#[tokio::test]
async fn restore_swaps_the_database_and_keeps_the_old_one() {
    let dir = tempdir().unwrap();
    let snap = marked(dir.path(), "from_snapshot").await;
    let live = dir.path().join(db::DB_FILE);

    let done = snapshot::restore(dir.path(), &snap).await.unwrap();
    assert_eq!(done.version, snapshot::build_version());
    assert!(has_table(&live, "from_snapshot").await);
    assert!(!has_table(&live, "after_snapshot").await);
    let kept = done.kept.unwrap();
    assert!(kept.ends_with("predatarr.db.before-restore"));
    assert!(has_table(&kept, "after_snapshot").await, "the replaced database is kept whole");
    assert_eq!(std::fs::metadata(&live).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!dir.path().join("predatarr.db.restoring").exists());
    // The restored file opens and migrates like any other.
    db::open(dir.path()).await.unwrap().close().await;

    // A second restore must not overwrite the first original.
    let err = snapshot::restore(dir.path(), &snap).await.unwrap_err().to_string();
    assert!(err.contains("before-restore"), "{err}");
    assert!(has_table(&kept, "after_snapshot").await);
}

#[tokio::test]
async fn restore_refuses_a_running_instance_the_live_file_and_a_bad_snapshot() {
    let dir = tempdir().unwrap();
    let snap = marked(dir.path(), "m").await;
    let live = dir.path().join(db::DB_FILE);
    let before = std::fs::read(&live).unwrap();

    let running = snapshot::DataLock::try_take(dir.path()).unwrap().unwrap();
    assert!(snapshot::DataLock::try_take(dir.path()).unwrap().is_none(), "a second holder is refused");
    let err = snapshot::restore(dir.path(), &snap).await.unwrap_err().to_string();
    assert!(err.contains("is running"), "{err}");
    drop(running);

    let err = snapshot::restore(dir.path(), &live).await.unwrap_err().to_string();
    assert!(err.contains("live database"), "{err}");
    let junk = dir.path().join("junk.db");
    std::fs::write(&junk, vec![1u8; 4096]).unwrap();
    assert!(snapshot::restore(dir.path(), &junk).await.is_err());
    assert_eq!(std::fs::read(&live).unwrap(), before, "a refused restore changes nothing");
    assert!(!dir.path().join("predatarr.db.before-restore").exists());
    assert!(snapshot::DataLock::try_take(dir.path()).unwrap().is_some(), "the lock is free again");
}

fn run(args: &[&str], data: &Path) -> Output {
    Command::new(BIN).args(args).env_clear().env("PREDATARR_DATA_DIR", data).output().unwrap()
}

#[tokio::test]
async fn the_restore_command_runs_from_the_binary() {
    let dir = tempdir().unwrap();
    let snap = marked(dir.path(), "from_cli").await;
    let out = run(&["restore", snap.to_str().unwrap()], dir.path());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("Restored the snapshot") && text.contains("before-restore"), "{text}");
    assert!(has_table(&dir.path().join(db::DB_FILE), "from_cli").await);

    assert_eq!(run(&["restore"], dir.path()).status.code(), Some(2));
    assert_eq!(run(&["restore", "-x"], dir.path()).status.code(), Some(2));
    let bad = run(&["restore", "/nonexistent/x.db"], dir.path());
    assert_eq!(bad.status.code(), Some(1));
    // The same refusal applies while serve holds the lock.
    let lock = snapshot::DataLock::try_take(dir.path()).unwrap().unwrap();
    let busy = run(&["restore", snap.to_str().unwrap()], dir.path());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("is running"));
    drop(lock);
}

#[tokio::test]
async fn a_database_still_open_elsewhere_is_read_with_its_write_ahead_log() {
    // A process that has not closed its pool (or died) leaves the migrations in the WAL only.
    let dir = tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    assert_eq!(snapshot::pending(&dir.path().join(db::DB_FILE)).await.unwrap(), None);
    assert!(snapshot::before_migration(dir.path(), 2).await.unwrap().is_none());
    drop(pool);
}
