//! `db::open_memory` migrates once per process and hands out copies: each copy must be the
//! database a fresh migration gives, and private to its caller.

use std::str::FromStr;

use predatarr::db;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

/// What open_memory did before it kept an image: migrate a fresh `:memory:` database.
async fn migrated_the_long_way() -> SqlitePool {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true)
        .auto_vacuum(sqlx::sqlite::SqliteAutoVacuum::Incremental);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
    sqlx::migrate!().run(&pool).await.unwrap();
    pool
}

async fn describe(pool: &SqlitePool) -> Vec<String> {
    let mut out = vec![];
    for pragma in ["foreign_keys", "auto_vacuum", "journal_mode", "page_size", "user_version", "encoding"] {
        let v: String =
            sqlx::query(sqlx::AssertSqlSafe(format!("SELECT CAST(({pragma}) AS TEXT) FROM pragma_{pragma}")))
                .fetch_one(pool)
                .await
                .unwrap()
                .get(0);
        out.push(format!("{pragma}={v}"));
    }
    let schema =
        sqlx::query("SELECT type || ' ' || name || ': ' || COALESCE(sql, '') FROM sqlite_schema ORDER BY name")
            .fetch_all(pool)
            .await
            .unwrap();
    out.extend(schema.iter().map(|r| r.get::<String, _>(0)));
    let migrations =
        sqlx::query("SELECT version || ' ' || success || ' ' || hex(checksum) FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap();
    out.extend(migrations.iter().map(|r| r.get::<String, _>(0)));
    // Rows the migrations seed, table by table.
    for r in sqlx::query("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' ORDER BY name")
        .fetch_all(pool)
        .await
        .unwrap()
    {
        let table: String = r.get(0);
        let n: i64 = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM \"{table}\"")))
            .fetch_one(pool)
            .await
            .unwrap()
            .get(0);
        out.push(format!("rows {table}={n}"));
    }
    out
}

#[tokio::test]
async fn a_copy_is_the_database_a_fresh_migration_gives() {
    let expected = describe(&migrated_the_long_way().await).await;
    // The first call migrates, the second loads the kept image: both must match.
    for _ in 0..2 {
        let pool = db::open_memory().await.unwrap();
        assert_eq!(describe(&pool).await, expected);
        // Nothing left to apply.
        sqlx::migrate!().run(&pool).await.unwrap();
    }
    assert!(expected.contains(&"foreign_keys=1".to_owned()), "{expected:?}");
    assert!(expected.contains(&"auto_vacuum=2".to_owned()), "{expected:?}");
}

#[tokio::test]
async fn copies_are_private_and_enforce_foreign_keys() {
    let a = db::open_memory().await.unwrap();
    let b = db::open_memory().await.unwrap();
    sqlx::query("CREATE TABLE probe_parent (id INTEGER PRIMARY KEY)").execute(&a).await.unwrap();
    sqlx::query("CREATE TABLE probe_child (parent INTEGER NOT NULL REFERENCES probe_parent(id))")
        .execute(&a)
        .await
        .unwrap();
    assert!(sqlx::query("INSERT INTO probe_child VALUES (1)").execute(&a).await.is_err(), "foreign key not enforced");
    let in_b: i64 = sqlx::query("SELECT count(*) FROM sqlite_schema WHERE name = 'probe_parent'")
        .fetch_one(&b)
        .await
        .unwrap()
        .get(0);
    assert_eq!(in_b, 0, "a table made in one copy shows in another");
}
