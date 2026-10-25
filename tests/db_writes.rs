//! SQLite has one write lock: a library-sized write must not keep the other
//! writers out past their busy timeout ("database is locked").

use std::time::{Duration, Instant};

use predatarr::db::{self, indexers as idx, library as lib, titles as tdb};
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;

const ITEMS: usize = 40_000;

fn item(i: usize) -> lib::ItemRecord {
    lib::ItemRecord {
        kind: "episode",
        arr_id: i as i64 + 1,
        series_arr_id: Some((i / 50) as i64 + 1),
        season: Some(1),
        episode: Some((i % 50) as i64 + 1),
        title: format!("Series {}", i / 50),
        sort_title: format!("series {}", i / 50),
        monitored: true,
        available: true,
        // About the size of a real file's evidence.
        file_json: Some(format!("{{\"relative_path\":\"{}\"}}", "x".repeat(1500))),
        ..lib::ItemRecord::default()
    }
}

async fn add_instance(pool: &sqlx::SqlitePool, name: &str) -> i64 {
    let new = lib::NewInstance {
        kind: "sonarr",
        name,
        base_url: "http://127.0.0.1:1",
        allow_http: true,
        enabled: false,
        settings_json: "{}",
    };
    lib::insert_instance(pool, &new, |_| vec![1], 1).await.unwrap().unwrap()
}

/// An on-disk database (WAL, several connections) with one instance.
async fn open_with_instance(dir: &std::path::Path) -> (sqlx::SqlitePool, i64) {
    let pool = db::open(dir).await.unwrap();
    let id = add_instance(&pool, "big").await;
    (pool, id)
}

async fn count(pool: &sqlx::SqlitePool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(pool).await.unwrap()
}

/// The tests that write a library run one at a time: their disk writes slow each other's commits
/// (WAL checkpoints), which shows up as long waits that have nothing to do with the lock.
static HEAVY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Run `bulk` while small writes go on beside it, and watch `progress` (a `SELECT COUNT(*) …` of
/// what it writes). Each small write must get the lock in time, and a count between the first and
/// the last must show up: the bulk write committed part by part. In one transaction or one
/// statement nothing in between was ever visible, and the small writes failed once they had
/// waited the 5 s busy timeout. How long they wait depends on the host's load, so it is only shown.
async fn alongside<F>(pool: &sqlx::SqlitePool, id: i64, what: &str, progress: &str, bulk: F)
where
    F: Future<Output = Result<(), sqlx::Error>> + Send + 'static,
{
    let count = || sqlx::query_scalar::<_, i64>(progress).fetch_one(pool);
    let first = count().await.unwrap();
    let started = Instant::now();
    let bulk = tokio::spawn(bulk);
    let (mut worst, mut writes, mut seen) = (Duration::ZERO, 0, Vec::new());
    while !bulk.is_finished() {
        let t = Instant::now();
        lib::set_version(pool, id, &writes.to_string()).await.expect("a small write got the lock in time");
        worst = worst.max(t.elapsed());
        writes += 1;
        seen.push(count().await.unwrap());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    bulk.await.unwrap().unwrap();
    let last = count().await.unwrap();
    seen.dedup();
    println!("{what} in {:?}; {writes} small writes, the slowest {worst:?}", started.elapsed());
    assert_ne!(first, last, "{what} changed nothing");
    assert!(
        seen.iter().any(|n| *n != first && *n != last),
        "{what} committed at once: {first} → {last}, seen {seen:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_library_sized_write_lets_other_writers_in() {
    let _one_at_a_time = HEAVY.lock().await;
    let dir = predatarr::testutil::tempdir().unwrap();
    let (pool, id) = open_with_instance(dir.path()).await;
    let items: Vec<lib::ItemRecord> = (0..ITEMS).map(item).collect();
    let p = pool.clone();
    let store = async move { lib::replace_items(&p, id, &items, &[], 1).await };
    alongside(&pool, id, "storing the items", "SELECT COUNT(*) FROM item", store).await;
    assert_eq!(lib::item_count(&pool, id).await.unwrap(), ITEMS as i64);
}

const TITLES: usize = 6_000;
/// Alternate titles from the *arr per title.
const ALIASES: usize = 5;
/// Aliases a source finds per title.
const FOUND: usize = 8;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn title_store_writes_let_other_writers_in() {
    let _one_at_a_time = HEAVY.lock().await;
    let dir = predatarr::testutil::tempdir().unwrap();
    let (pool, id) = open_with_instance(dir.path()).await;
    let titles: Vec<LibraryTitle> = (0..TITLES)
        .map(|i| LibraryTitle {
            kind: MediaKind::Series,
            arr_id: i as i64 + 1,
            tvdb_id: None,
            tmdb_id: None,
            imdb_id: None,
            title: format!("Series {i}"),
            year: None,
            original_title: None,
            original_lang: None,
            alternates: (0..ALIASES).map(|a| format!("Series {i} alternate {a}")).collect(),
        })
        .collect();
    let p = pool.clone();
    let store = async move { tdb::replace_library(&p, id, &titles, 1).await };
    alongside(&pool, id, "storing the titles", "SELECT COUNT(*) FROM media_title", store).await;

    let media: Vec<i64> = sqlx::query_scalar("SELECT id FROM media_title").fetch_all(&pool).await.unwrap();
    assert_eq!(media.len(), TITLES);
    let found: Vec<tdb::FoundAlias> = media
        .iter()
        .flat_map(|&m| {
            (0..FOUND).map(move |a| tdb::FoundAlias {
                media_id: m,
                title: format!("Titel {m} {a}"),
                role: "official",
                region: Some("DE".into()),
                lang: "de",
            })
        })
        .collect();
    let p = pool.clone();
    let pass = async move { tdb::replace_source_aliases(&p, "imdb", &media, &found, 2).await };
    let imdb = "SELECT COUNT(*) FROM title_alias WHERE source = 'imdb'";
    alongside(&pool, id, "storing an alias pass", imdb, pass).await;
    assert_eq!(count(&pool, "title_alias WHERE source = 'arr'").await, (TITLES * ALIASES) as i64);
    assert_eq!(count(&pool, "title_alias WHERE source = 'imdb'").await, (TITLES * FOUND) as i64);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_large_instance_lets_other_writers_in() {
    let _one_at_a_time = HEAVY.lock().await;
    let dir = predatarr::testutil::tempdir().unwrap();
    let (pool, keep) = open_with_instance(dir.path()).await;
    let doomed = add_instance(&pool, "doomed").await;
    // A library with findings and outcomes, so the delete cascades like a real one.
    sqlx::query(
        "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < ?)
         INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, file_json, synced_at)
         SELECT ?, 'episode', n, 'Series ' || (n / 50), 'series ' || (n / 50), 1, 1, hex(zeroblob(750)), 1 FROM c",
    )
    .bind(ITEMS as i64)
    .bind(doomed)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) SELECT id, 'violation', 4, 0, 1 FROM item",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at) SELECT id, instance_id, 4, 1 FROM item",
    )
    .execute(&pool)
    .await
    .unwrap();

    let p = pool.clone();
    let delete = async move { lib::delete_instance(&p, doomed).await.map(drop) };
    alongside(&pool, keep, "deleting the instance", "SELECT COUNT(*) FROM item", delete).await;
    assert!(lib::get_instance(&pool, doomed).await.unwrap().is_none());
    for table in ["item", "finding", "item_outcome"] {
        assert_eq!(count(&pool, table).await, 0, "{table}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_an_indexer_with_a_large_cache_lets_other_writers_in() {
    let _one_at_a_time = HEAVY.lock().await;
    let dir = predatarr::testutil::tempdir().unwrap();
    let (pool, keep) = open_with_instance(dir.path()).await;
    let indexer = sqlx::query(
        "INSERT INTO indexer (name, protocol, base_url, api_key_enc, created_at, updated_at)
         VALUES ('busy', 'torrent', 'https://idx.example', x'00', 1, 1)",
    )
    .execute(&pool)
    .await
    .unwrap()
    .last_insert_rowid();
    sqlx::query(
        "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < ?)
         INSERT INTO cache_entry (key, indexer_id, kind, body, bytes, created_at, fresh_until, stale_until, last_hit_at)
         SELECT randomblob(32), ?, 'search', zeroblob(1024), 1024, 1, 1, 1, 1 FROM c",
    )
    .bind(ITEMS as i64)
    .bind(indexer)
    .execute(&pool)
    .await
    .unwrap();

    let p = pool.clone();
    let delete = async move { idx::delete(&p, indexer).await.map(drop) };
    alongside(&pool, keep, "deleting the indexer", "SELECT COUNT(*) FROM cache_entry", delete).await;
    assert_eq!(count(&pool, "indexer").await, 0);
    assert_eq!(count(&pool, "cache_entry").await, 0);
}

/// Hunt and rescan requests write one row per item through `Bulk`; what they report and store
/// stays per item, at the API's limit of 1000 ids, whichever transaction each row lands in.
#[tokio::test]
async fn per_item_requests_count_every_item_once() {
    let pool = db::open_memory().await.unwrap();
    let id = add_instance(&pool, "big").await;
    sqlx::query(
        "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 1000)
         INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         SELECT ?, 'movie', n, 'Movie ' || n, 'movie ' || n, 1, 1, 1 FROM c",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    // Every tenth is being searched already, and two ids are unknown.
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, updated_at) SELECT id, 'dispatched', 1 FROM item WHERE id % 10 = 0",
    )
    .execute(&pool)
    .await
    .unwrap();
    let ids: Vec<i64> = (1..=998).chain([5000, 5001]).collect();

    assert_eq!(predatarr::db::hunts::queue_items(&pool, &ids, 2).await.unwrap(), 998 - 99);
    assert_eq!(count(&pool, "item_hunt WHERE state = 'queued'").await, 998 - 99);
    assert_eq!(count(&pool, "item_hunt WHERE state = 'dispatched'").await, 100);
    assert_eq!(predatarr::db::hunts::request_rescan(&pool, &ids, 3).await.unwrap(), 998);
    assert_eq!(count(&pool, "item_hunt WHERE rescan_requested = 1").await, 998);
}

async fn version(pool: &sqlx::SqlitePool, id: i64) -> Option<String> {
    lib::get_instance(pool, id).await.unwrap().unwrap().version
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_transaction_that_reads_first_survives_a_concurrent_commit() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let (pool, id) = open_with_instance(dir.path()).await;
    let read_then_write = "UPDATE instance SET version = 'tx' WHERE id = ?";

    // Deferred: the read pins a snapshot, another writer commits, and the write
    // fails at once (517) instead of waiting for the busy timeout.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT version FROM instance WHERE id = ?").bind(id).fetch_one(&mut *tx).await.unwrap();
    lib::set_version(&pool, id, "other").await.unwrap();
    let err = sqlx::query(read_then_write).bind(id).execute(&mut *tx).await.unwrap_err();
    let code = err.as_database_error().and_then(|e| e.code()).map(|c| c.into_owned());
    assert_eq!(code.as_deref(), Some("517"), "{err}");
    drop(tx);

    // begin_write holds the lock from the start: the other writer waits for the commit instead.
    let mut tx = db::begin_write(&pool).await.unwrap();
    sqlx::query("SELECT version FROM instance WHERE id = ?").bind(id).fetch_one(&mut *tx).await.unwrap();
    let other = {
        let pool = pool.clone();
        tokio::spawn(async move { lib::set_version(&pool, id, "other").await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!other.is_finished(), "the other writer waits for the lock");
    sqlx::query(read_then_write).bind(id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    other.await.unwrap().unwrap();
    assert_eq!(version(&pool, id).await.as_deref(), Some("other"), "it wrote after the transaction");
}

/// Deleting a parent row looks its children up by the foreign key. Without an index that starts
/// with the child columns (a partial index does not count) that is a scan of the child table for
/// every deleted row: deleting a large instance's items scanned the outcome and grab tables once
/// per item, holding the write lock throughout.
#[tokio::test]
async fn every_foreign_key_has_an_index() {
    let pool = db::open_memory().await.unwrap();
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut checked = 0;
    let mut missing = Vec::new();
    for table in &tables {
        // The leading columns of every full index, and the rowid alias.
        let mut leads: Vec<Vec<String>> = Vec::new();
        let indexes: Vec<(String, bool)> = sqlx::query_as("SELECT name, partial FROM pragma_index_list(?)")
            .bind(table)
            .fetch_all(&pool)
            .await
            .unwrap();
        for (index, _) in indexes.into_iter().filter(|(_, partial)| !partial) {
            let cols: Vec<Option<String>> = sqlx::query_scalar("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
                .bind(index)
                .fetch_all(&pool)
                .await
                .unwrap();
            leads.push(cols.into_iter().map_while(|c| c).collect());
        }
        let pk: Vec<(String, String)> = sqlx::query_as("SELECT name, type FROM pragma_table_info(?) WHERE pk > 0")
            .bind(table)
            .fetch_all(&pool)
            .await
            .unwrap();
        if let [(name, kind)] = pk.as_slice()
            && kind.eq_ignore_ascii_case("INTEGER")
        {
            leads.push(vec![name.clone()]);
        }

        let fks: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT id, \"table\", \"from\" FROM pragma_foreign_key_list(?) ORDER BY id, seq")
                .bind(table)
                .fetch_all(&pool)
                .await
                .unwrap();
        let mut by_id: std::collections::BTreeMap<i64, (String, Vec<String>)> = std::collections::BTreeMap::new();
        for (id, parent, col) in fks {
            by_id.entry(id).or_insert_with(|| (parent, Vec::new())).1.push(col);
        }
        for (parent, mut cols) in by_id.into_values() {
            checked += 1;
            cols.sort();
            let covered = leads.iter().any(|lead| {
                let mut head = lead.iter().take(cols.len()).cloned().collect::<Vec<_>>();
                head.sort();
                head == cols
            });
            if !covered {
                missing.push(format!("{table}({}) -> {parent}", cols.join(", ")));
            }
        }
    }
    assert!(checked > 30, "the scan found too few foreign keys: {checked}");
    assert!(missing.is_empty(), "foreign keys without an index:\n{}", missing.join("\n"));
}

/// A plain `begin()` is deferred; write transactions use `db::begin_write`.
#[test]
fn write_transactions_take_the_lock_at_begin() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(files.len() > 30, "the scan found too few files: {}", files.len());
    let deferred: Vec<String> = files
        .iter()
        .flat_map(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            text.lines()
                .enumerate()
                .filter(|(_, l)| l.contains(".begin()"))
                .map(|(n, _)| format!("{}:{}", f.display(), n + 1))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(deferred.is_empty(), "use db::begin_write for these transactions:\n{}", deferred.join("\n"));
}
