//! How much room the database takes: freed pages go back to the filesystem (`auto_vacuum =
//! INCREMENTAL`, `db::reclaim`), and a file from before that is rewritten once. (How cached indexer
//! answers are stored compressed is tested in `indexers::service`.)

use std::path::Path;
use std::time::Instant;

use predatarr::db;
use sqlx::{ConnectOptions, Connection, SqlitePool};

async fn pragma(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("PRAGMA {name}"))).fetch_one(pool).await.unwrap()
}

fn file_len(dir: &Path) -> u64 {
    std::fs::metadata(dir.join(db::DB_FILE)).unwrap().len()
}

#[tokio::test]
async fn the_database_files_are_for_their_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = predatarr::testutil::tempdir().unwrap();
    let path = dir.path().join(db::DB_FILE);
    // A file from before this rule, and one from a new start.
    std::fs::write(&path, b"").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    sqlx::query("INSERT INTO audit (at, actor, action, detail_json) VALUES (1, 'a', 'b', '{}')")
        .execute(&pool)
        .await
        .unwrap();
    let mut seen = 0;
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_string_lossy().starts_with(db::DB_FILE) {
            assert_eq!(entry.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{:?}", entry.file_name());
            seen += 1;
        }
    }
    assert!(seen >= 2, "the database and its write-ahead log");
}

/// Pseudo-random bytes: they don't compress, so they keep their room on disk.
fn noise(n: usize, mut seed: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 56) as u8
        })
        .collect()
}

#[tokio::test]
async fn a_new_database_gives_free_pages_back() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    assert_eq!(pragma(&pool, "auto_vacuum").await, 2, "INCREMENTAL");
    let journal: String = sqlx::query_scalar("PRAGMA journal_mode").fetch_one(&pool).await.unwrap();
    assert_eq!(journal, "wal");
}

/// A database from before (auto_vacuum NONE, in WAL mode, with most of its pages free) is
/// rewritten when it is opened: the same rows, the new mode, and the free pages gone.
#[tokio::test]
async fn an_old_database_is_rewritten_once_without_its_free_pages() {
    let dir = predatarr::testutil::tempdir().unwrap();
    // The schema first, then the old mode back (as every older file was made).
    db::open(dir.path()).await.unwrap().close().await;
    let path = dir.path().join(db::DB_FILE);
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .connect()
        .await
        .unwrap();
    sqlx::query("PRAGMA auto_vacuum = NONE").execute(&mut conn).await.unwrap();
    sqlx::query("VACUUM").execute(&mut conn).await.unwrap();
    sqlx::query("CREATE TABLE junk (n INTEGER PRIMARY KEY, b BLOB NOT NULL) STRICT").execute(&mut conn).await.unwrap();
    for n in 0..2000 {
        sqlx::query("INSERT INTO junk (n, b) VALUES (?, ?)")
            .bind(n)
            .bind(noise(4000, n as u64 + 1))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM junk WHERE n >= 100").execute(&mut conn).await.unwrap();
    let mode: i64 = sqlx::query_scalar("PRAGMA auto_vacuum").fetch_one(&mut conn).await.unwrap();
    let free: i64 = sqlx::query_scalar("PRAGMA freelist_count").fetch_one(&mut conn).await.unwrap();
    assert_eq!(mode, 0);
    assert!(free > 1800, "{free} free pages");
    conn.close().await.unwrap();
    let before = file_len(dir.path());

    let started = Instant::now();
    let pool = db::open(dir.path()).await.unwrap();
    println!("rewrote {before} bytes in {:?}", started.elapsed());
    assert_eq!(pragma(&pool, "auto_vacuum").await, 2);
    assert_eq!(pragma(&pool, "freelist_count").await, 0);
    let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as("SELECT n, b FROM junk ORDER BY n").fetch_all(&pool).await.unwrap();
    assert_eq!(rows.len(), 100);
    assert!(rows.iter().all(|(n, b)| *b == noise(4000, *n as u64 + 1)), "the rows survived as they were");
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(integrity, "ok");
    let after = file_len(dir.path());
    assert!(after * 4 < before, "{before} → {after} bytes");
    assert!(!dir.path().join("predatarr.db.compact").exists(), "no copy is left behind");
    pool.close().await;

    // Opened again, it is left alone.
    let pool = db::open(dir.path()).await.unwrap();
    assert_eq!(pragma(&pool, "auto_vacuum").await, 2);
    assert_eq!(file_len(dir.path()), after);
}

/// Pages freed by deletes go back to the filesystem, all but a small reserve for the next inserts.
#[tokio::test]
async fn reclaim_gives_free_pages_back() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    sqlx::query("CREATE TABLE junk (n INTEGER PRIMARY KEY, b BLOB NOT NULL) STRICT").execute(&pool).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    for n in 0..5000 {
        sqlx::query("INSERT INTO junk (n, b) VALUES (?, ?)")
            .bind(n)
            .bind(noise(4000, n as u64 + 1))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    sqlx::query("DELETE FROM junk WHERE n >= 500").execute(&pool).await.unwrap();
    let (pages, free) = (pragma(&pool, "page_count").await, pragma(&pool, "freelist_count").await);
    assert!(free > 4000, "{free} free pages");

    let started = Instant::now();
    let released = db::reclaim(&pool).await.unwrap();
    println!("gave back {released} pages in {:?}", started.elapsed());
    let (pages_after, free_after) = (pragma(&pool, "page_count").await, pragma(&pool, "freelist_count").await);
    assert_eq!(free - free_after, released);
    assert_eq!(free_after, 1024, "the reserve stays");
    // The pointer-map pages that tracked the released ones go too.
    assert!(pages - pages_after >= released, "{pages} → {pages_after} pages");
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&pool).await.unwrap();
    assert!(file_len(dir.path()) <= (pages_after * 4096) as u64, "the file shrank");
    assert_eq!(db::reclaim(&pool).await.unwrap(), 0, "nothing more to give back");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM junk").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 500);
}

async fn request_rows(pool: &SqlitePool) -> Vec<(String, Option<String>, Option<String>)> {
    sqlx::query_as("SELECT source, query, title FROM indexer_request ORDER BY id").fetch_all(pool).await.unwrap()
}

/// Manual searches are anonymous however a caller logs them, and the migration empties older rows,
/// without touching what the *arr asked.
#[tokio::test]
async fn manual_requests_keep_no_query_or_title() {
    let pool = db::open_memory().await.unwrap();
    sqlx::query(
        "INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, created_at, updated_at)
         VALUES (1, 'x', 'usenet', 'https://x.test', x'00', 0, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let row = |source, query: &str, title: &str| db::indexers::RequestAdd {
        at: 1,
        instance_id: None,
        indexer_id: 1,
        kind: "grab",
        source,
        query: Some(query.to_owned()),
        title: Some(title.to_owned()),
        origin: "miss",
        error: None,
        ms: 1,
        releases: 0,
        filtered: 0,
        extras: 0,
    };
    db::indexers::requests_add_many(
        &pool,
        &[row("manual", "t=search&q=secret", "Secret.2020"), row("prefetch", "q", "t")],
    )
    .await
    .unwrap();
    let expected =
        vec![("manual".to_owned(), None, None), ("prefetch".to_owned(), Some("q".to_owned()), Some("t".to_owned()))];
    assert_eq!(request_rows(&pool).await, expected);

    sqlx::query("UPDATE indexer_request SET query = 'q', title = 't'").execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0052_manual_requests_anonymous.sql")).execute(&pool).await.unwrap();
    assert_eq!(request_rows(&pool).await, expected);
}
