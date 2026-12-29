//! The bundled SQLite holds what predatarr uses and nothing more (`.cargo/config.toml`). Every other
//! test opens the same build, so a flag that dropped something in use would fail there too; this
//! one fails when a flag stops taking effect.

use predatarr::db;
use sqlx::SqlitePool;

async fn open() -> (predatarr::testutil::TempDir, SqlitePool) {
    let dir = predatarr::testutil::tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    (dir, pool)
}

async fn runs(pool: &SqlitePool, sql: &'static str) -> Result<(), String> {
    sqlx::query(sql).execute(pool).await.map(|_| ()).map_err(|e| e.to_string())
}

#[tokio::test]
async fn what_predatarr_uses_is_there() {
    let (_dir, pool) = open().await;
    runs(&pool, "CREATE VIRTUAL TABLE t5 USING fts5(a)").await.unwrap();
    runs(&pool, "SELECT count(*) FROM dbstat").await.unwrap();
    runs(&pool, "SELECT json_extract('{\"a\":1}', '$.a')").await.unwrap();
}

/// The connections do not wait for one another to count memory nobody asks about.
#[tokio::test]
async fn connections_share_no_memory_lock() {
    let (_dir, pool) = open().await;
    let options: Vec<String> =
        sqlx::query_scalar("SELECT compile_options FROM pragma_compile_options").fetch_all(&pool).await.unwrap();
    assert!(options.iter().any(|o| o == "DEFAULT_MEMSTATUS=0"), "{options:?}");
    assert!(!options.iter().any(|o| o == "ENABLE_MEMORY_MANAGEMENT"), "{options:?}");
}

#[tokio::test]
async fn what_it_does_not_use_is_gone() {
    let (_dir, pool) = open().await;
    for (sql, expected) in [
        ("CREATE VIRTUAL TABLE t3 USING fts3(a)", "no such module: fts3"),
        ("CREATE VIRTUAL TABLE t4 USING fts4(a)", "no such module: fts4"),
        ("CREATE VIRTUAL TABLE r USING rtree(id, a, b)", "no such module: rtree"),
        ("SELECT soundex('a')", "no such function: soundex"),
        ("SELECT load_extension('x')", "no such function: load_extension"),
    ] {
        let error = runs(&pool, sql).await.expect_err(sql);
        assert!(error.contains(expected), "{sql}: {error}");
    }
}
