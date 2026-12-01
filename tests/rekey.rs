//! `predatarr rekey`: every sealed value the database holds moves to the new key, or none does.

use predatarr::db;
use predatarr::rekey::{self, Error};
use predatarr::secrets::SecretKey;
use predatarr::testutil::tempdir;
use sqlx::SqlitePool;

const NOW: i64 = 1_800_000_000;

fn key(n: u8) -> SecretKey {
    SecretKey::from_bytes([n; 32])
}

async fn exec(db: &SqlitePool, sql: &'static str, binds: Vec<Vec<u8>>) -> i64 {
    let mut q = sqlx::query(sql);
    for b in binds {
        q = q.bind(b);
    }
    q.execute(db).await.unwrap().last_insert_rowid()
}

/// One real sealed value of every kind, sealed under `k` with the AAD its owner uses. Returns
/// `(table, id column, id, blob column, plaintext, aad)` for each, so the test can open them again.
async fn seed(
    db: &SqlitePool,
    k: &SecretKey,
) -> Vec<(&'static str, &'static str, i64, &'static str, Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    let mut add = |t, idc, id, c, plain: &[u8], aad: Vec<u8>, sealed: Vec<u8>| {
        out.push((t, idc, id, c, plain.to_vec(), aad));
        sealed
    };

    // instance 1, indexer 1.
    let aad = db::library::api_key_aad(1);
    let sealed = add("instance", "id", 1, "api_key_enc", b"radarr-key", aad.clone(), k.encrypt(b"radarr-key", &aad));
    sqlx::query("INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at) VALUES (1, 'radarr', 'R', 'http://r', ?, '{}', ?, ?)")
        .bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();
    let aad = db::indexers::api_key_aad(1);
    let sealed = add("indexer", "id", 1, "api_key_enc", b"indexer-key", aad.clone(), k.encrypt(b"indexer-key", &aad));
    let legacy_aad = db::indexers::outbound_proxy_aad(1);
    let legacy = add(
        "indexer",
        "id",
        1,
        "legacy_proxy_url_enc",
        b"http://u:p@proxy",
        legacy_aad.clone(),
        k.encrypt(b"http://u:p@proxy", &legacy_aad),
    );
    sqlx::query("INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, legacy_proxy_url_enc, created_at, updated_at) VALUES (1, 'I', 'torrent', 'http://i', ?, ?, ?, ?)")
        .bind(sealed).bind(legacy).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = db::indexers::proxy_key_aad(1);
    let sealed =
        add("proxy_key", "instance_id", 1, "key_enc", b"proxy-key", aad.clone(), k.encrypt(b"proxy-key", &aad));
    sqlx::query("INSERT INTO proxy_key (instance_id, key_enc, created_at, rotated_at) VALUES (1, ?, ?, ?)")
        .bind(sealed)
        .bind(NOW)
        .bind(NOW)
        .execute(db)
        .await
        .unwrap();

    let aad = db::bazarr::api_key_aad(1);
    let sealed =
        add("bazarr", "instance_id", 1, "api_key_enc", b"bazarr-key", aad.clone(), k.encrypt(b"bazarr-key", &aad));
    sqlx::query("INSERT INTO bazarr (instance_id, base_url, api_key_enc, created_at, updated_at) VALUES (1, 'http://b', ?, ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let (a1, a2) = (db::webhook::secret_aad(1), db::webhook::pending_aad(1));
    let s1 =
        add("arr_webhook", "instance_id", 1, "secret_enc", b"hook-secret", a1.clone(), k.encrypt(b"hook-secret", &a1));
    let s2 = add(
        "arr_webhook",
        "instance_id",
        1,
        "pending_secret_enc",
        b"hook-next",
        a2.clone(),
        k.encrypt(b"hook-next", &a2),
    );
    sqlx::query(
        "INSERT INTO arr_webhook (instance_id, secret_enc, pending_secret_enc, updated_at) VALUES (1, ?, ?, ?)",
    )
    .bind(s1)
    .bind(s2)
    .bind(NOW)
    .execute(db)
    .await
    .unwrap();

    let aad = db::usenet::password_aad(1);
    let sealed =
        add("usenet_provider", "id", 1, "password_enc", b"usenet-pass", aad.clone(), k.encrypt(b"usenet-pass", &aad));
    sqlx::query("INSERT INTO usenet_provider (id, name, host, port, username, password_enc, max_connections, created_at, updated_at) VALUES (1, 'P', 'news.example', 563, 'u', ?, 4, ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = predatarr::proxy::aad(1);
    let sealed = add(
        "proxy_server",
        "id",
        1,
        "url_enc",
        b"socks5h://u:p@proxy.example:1080",
        aad.clone(),
        k.encrypt(b"socks5h://u:p@proxy.example:1080", &aad),
    );
    sqlx::query("INSERT INTO proxy_server (id, name, scheme, host, port, url_enc, created_at, updated_at) VALUES (1, 'X', 'socks5h', 'proxy.example', 1080, ?, ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = db::notify::config_aad(1);
    let sealed = add(
        "notify_channel",
        "id",
        1,
        "config_enc",
        br#"{"kind":"ntfy","url":"https://ntfy.sh/x"}"#,
        aad.clone(),
        k.encrypt(br#"{"kind":"ntfy","url":"https://ntfy.sh/x"}"#, &aad),
    );
    sqlx::query("INSERT INTO notify_channel (id, name, kind, config_enc, summary, created_at, updated_at) VALUES (1, 'N', 'ntfy', ?, 'ntfy.sh', ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = db::mediaserver::config_aad(1);
    let sealed = add(
        "media_server",
        "id",
        1,
        "config_enc",
        br#"{"url":"https://jelly.example","token":"k"}"#,
        aad.clone(),
        k.encrypt(br#"{"url":"https://jelly.example","token":"k"}"#, &aad),
    );
    sqlx::query("INSERT INTO media_server (id, name, kind, config_enc, summary, created_at, updated_at) VALUES (1, 'M', 'jellyfin', ?, 'jelly.example', ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = db::download_client::secret_aad(1);
    let sealed = add("download_client", "id", 1, "secret_enc", b"sab-key", aad.clone(), k.encrypt(b"sab-key", &aad));
    sqlx::query("INSERT INTO download_client (id, name, kind, base_url, secret_enc, created_at, updated_at) VALUES (1, 'D', 'sabnzbd', 'https://sab.example', ?, ?, ?)").bind(sealed).bind(NOW).bind(NOW).execute(db).await.unwrap();

    let aad = db::clients::key_aad(1);
    let sealed = add("client_key", "id", 1, "key_enc", b"client-key", aad.clone(), k.encrypt(b"client-key", &aad));
    sqlx::query("INSERT INTO client_key (id, name, key_enc, created_at) VALUES (1, 'C', ?, ?)")
        .bind(sealed)
        .bind(NOW)
        .execute(db)
        .await
        .unwrap();

    // A user with a sealed authenticator secret and a recovery code.
    sqlx::query(r#"INSERT INTO "user" (id, username, password_hash, created_at) VALUES (1, 'admin', 'x', ?)"#)
        .bind(NOW)
        .execute(db)
        .await
        .unwrap();
    let aad = b"user_totp:1".to_vec();
    let sealed = add(
        "user_totp",
        "user_id",
        1,
        "secret",
        b"JBSWY3DPEHPK3PXP",
        aad.clone(),
        k.encrypt(b"JBSWY3DPEHPK3PXP", &aad),
    );
    sqlx::query("INSERT INTO user_totp (user_id, secret, created_at) VALUES (1, ?, ?)")
        .bind(sealed)
        .bind(NOW)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_recovery_code (user_id, code_tag) VALUES (1, 'abcd')").execute(db).await.unwrap();
    sqlx::query("INSERT INTO stream_position (actor, resume_key, seconds, updated_at) VALUES ('user:admin', ?, 5, ?)")
        .bind("a".repeat(64))
        .bind(NOW)
        .execute(db)
        .await
        .unwrap();

    // A saved NZB with its password, and the recall of its start.
    let digest = [7u8; 32];
    let body = predatarr::stream::source::seal_body(k, &digest, b"<nzb/>").unwrap();
    let pass_aad = predatarr::stream::source::aad(&digest, "password");
    let password = k.encrypt(b"nzb-pass", &pass_aad);
    out.push(("nzb_library", "id", 1, "password_enc", b"nzb-pass".to_vec(), pass_aad));
    let body_aad = predatarr::stream::source::aad(&digest, "body");
    out.push(("nzb_library", "id", 1, "body_enc", Vec::new(), body_aad));
    exec(db, "INSERT INTO nzb_library (id, name, digest, files, posted_bytes, nzb_bytes, created_at, password_enc, body_enc) VALUES (1, 'n', ?, 1, 1, 1, 1, ?, ?)", vec![digest.to_vec(), password, body]).await;
    let start_aad = predatarr::stream::source::aad(&digest, "start");
    let start = k.encrypt(b"start-facts", &start_aad);
    out.push(("nzb_start", "entry_id", 1, "facts_enc", b"start-facts".to_vec(), start_aad));
    sqlx::query("INSERT INTO nzb_start (entry_id, updated_at, bytes, facts_enc) VALUES (1, 1, 1, ?)")
        .bind(start)
        .execute(db)
        .await
        .unwrap();

    // A subtitle file saved with the entry, sealed to its entry.
    let sub_aad = predatarr::db::nzb_subtitle::aad(1);
    out.push((
        "nzb_subtitle",
        "id",
        1,
        "body_enc",
        b"1\n00:00:01,000 --> 00:00:02,000\nHi\n".to_vec(),
        sub_aad.clone(),
    ));
    exec(
        db,
        "INSERT INTO nzb_subtitle (id, entry_id, created_at, language, forced, bytes, body_enc) VALUES (1, 1, 1, 'eng', 0, 1, ?)",
        vec![k.encrypt(b"1\n00:00:01,000 --> 00:00:02,000\nHi\n", &sub_aad)],
    )
    .await;

    // The cache: sealed under the old key too, and deleted.
    exec(db, "INSERT INTO cache_entry (key, indexer_id, kind, bytes, created_at, fresh_until, stale_until, last_hit_at) VALUES (?, 1, 'search', 1, 1, 1, 1, 1)", vec![vec![1u8; 32]]).await;
    exec(db, "INSERT INTO cache_body (key, body) VALUES (?, ?)", vec![vec![1u8; 32], k.encrypt(b"x", b"cachebody")])
        .await;
    exec(
        db,
        "INSERT INTO file_cache (key, indexer_id, content_type, body, expires_at) VALUES (?, 1, 'x', ?, 1)",
        vec![vec![2u8; 32], k.encrypt(b"y", b"file")],
    )
    .await;

    // An NZB the manual search kept: moved. The release pictures' list: deleted (its files are
    // sealed on disk under the old key).
    let link = predatarr::http::routes::kept_nzb::link_key(1, "https://x/nzb/1");
    let kept = predatarr::http::routes::kept_nzb::seal(k, &link, b"<nzb/>").unwrap();
    out.push(("search_nzb", "rowid", 1, "body_enc", Vec::new(), predatarr::http::routes::kept_nzb::aad(&link)));
    sqlx::query(
        "INSERT INTO search_nzb (rowid, link_key, indexer_id, nzb_bytes, created_at, body_enc) VALUES (1, ?, 1, 6, 1, ?)",
    )
    .bind(&link)
    .bind(kept)
    .execute(db)
    .await
    .unwrap();
    // Its title and the key from it, as the library search reads them: moved.
    let (name_aad, password_aad) =
        (predatarr::http::routes::kept_nzb::name_aad(&link), predatarr::http::routes::kept_nzb::password_aad(&link));
    out.push(("search_nzb_info", "rowid", 1, "name_enc", b"Some.Release-GRP".to_vec(), name_aad.clone()));
    out.push(("search_nzb_info", "rowid", 1, "password_enc", b"s3cret".to_vec(), password_aad.clone()));
    sqlx::query(
        "INSERT INTO search_nzb_info
             (rowid, link_key, indexer_id, digest, files, posted_bytes, nzb_bytes, created_at, name_enc, password_enc)
         VALUES (1, ?, 1, ?, 1, 1, 6, 1, ?, ?)",
    )
    .bind(&link)
    .bind(vec![9u8; 32])
    .bind(k.encrypt(b"Some.Release-GRP", &name_aad))
    .bind(k.encrypt(b"s3cret", &password_aad))
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO search_image_set (link_key, indexer_id, created_at, bytes) VALUES (?, 1, 1, 9)")
        .bind(&link)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO search_image (link_key, position, mime, bytes, file) VALUES (?, 0, 'image/png', 9, ?)")
        .bind(&link)
        .bind("0".repeat(32))
        .execute(db)
        .await
        .unwrap();
    out
}

async fn blob(db: &SqlitePool, table: &str, idc: &str, id: i64, col: &str) -> Vec<u8> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {col} FROM {table} WHERE {idc} = ?")))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn every_blob_column_is_moved_dropped_or_known_not_to_be_sealed() {
    let pool = db::open_memory().await.unwrap();
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table'").fetch_all(&pool).await.unwrap();
    let mut known: Vec<String> = rekey::sealed_columns();
    known.extend(rekey::DROPPED.iter().map(|s| s.to_string()));
    known.extend(rekey::NOT_SEALED.iter().map(|s| s.to_string()));
    let mut unknown = Vec::new();
    for t in tables {
        let cols: Vec<(String, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT name, type FROM pragma_table_info('{t}')")))
                .fetch_all(&pool)
                .await
                .unwrap();
        for (name, ty) in cols {
            let sealed_looking = name.ends_with("_enc") || name.contains("secret");
            let full = format!("{t}.{name}");
            if (ty == "BLOB" || sealed_looking) && t != "_sqlx_migrations" && !known.contains(&full) {
                unknown.push(full);
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "a column that may hold a sealed value is not handled by `predatarr rekey` (add it to src/rekey.rs): {unknown:?}"
    );
}

#[tokio::test]
async fn rekey_moves_every_kind_and_a_second_run_changes_nothing() {
    let dir = tempdir().unwrap();
    let pool = db::open(dir.path()).await.unwrap();
    let (old, new) = (key(1), key(2));
    let seeded = seed(&pool, &old).await;

    let report = rekey::rekey(&pool, &old, &new).await.unwrap();
    assert_eq!(report.resealed as usize, seeded.len(), "{report:?}");
    assert_eq!((report.already, report.cache_rows, report.recovery_codes, report.positions), (0, 5, 1, 1));
    for (table, idc, id, col, plain, aad) in &seeded {
        let sealed = blob(&pool, table, idc, *id, col).await;
        assert!(old.decrypt(&sealed, aad).is_err(), "{table}.{col} still opens with the old key");
        let opened =
            new.decrypt(&sealed, aad).unwrap_or_else(|_| panic!("{table}.{col} does not open with the new key"));
        if !plain.is_empty() {
            assert_eq!(&*opened, plain, "{table}.{col}");
        }
    }
    // The saved NZB body opens through the code that reads it.
    let body = blob(&pool, "nzb_library", "id", 1, "body_enc").await;
    assert_eq!(&*predatarr::stream::source::open_body(&new, &[7u8; 32], &body).unwrap(), b"<nzb/>");
    let kept = blob(&pool, "search_nzb", "rowid", 1, "body_enc").await;
    let link = predatarr::http::routes::kept_nzb::link_key(1, "https://x/nzb/1");
    assert_eq!(&*predatarr::http::routes::kept_nzb::open(&new, &link, &kept).unwrap(), b"<nzb/>");
    for table in [
        "cache_entry",
        "cache_body",
        "file_cache",
        "user_recovery_code",
        "stream_position",
        "search_image",
        "search_image_set",
    ] {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    // The user, the instance and the rest stay.
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM instance").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1);

    // Run again (an interrupted rekey, or a repeated command): everything is already under the new key.
    let again = rekey::rekey(&pool, &old, &new).await.unwrap();
    assert_eq!((again.resealed, again.already as usize), (0, seeded.len()), "{again:?}");
}

#[tokio::test]
async fn a_value_neither_key_opens_stops_everything_and_changes_nothing() {
    let pool = db::open_memory().await.unwrap();
    let (old, new, stranger) = (key(1), key(2), key(3));
    seed(&pool, &old).await;
    // One value sealed under a third key, among the others.
    let aad = db::usenet::password_aad(1);
    sqlx::query("UPDATE usenet_provider SET password_enc = ? WHERE id = 1")
        .bind(stranger.encrypt(b"x", &aad))
        .execute(&pool)
        .await
        .unwrap();
    let before = blob(&pool, "instance", "id", 1, "api_key_enc").await;

    let err = rekey::rekey(&pool, &old, &new).await.unwrap_err();
    assert!(matches!(err, Error::Unreadable { table: "usenet_provider", id: 1 }), "{err}");
    assert!(!err.to_string().contains("x"), "no value in the message");
    assert_eq!(blob(&pool, "instance", "id", 1, "api_key_enc").await, before, "the rollback left earlier rows alone");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cache_body").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1, "the cache is only deleted when everything moved");
    assert!(matches!(rekey::rekey(&pool, &old, &old).await, Err(Error::SameKey)));
}

#[test]
fn a_previous_key_opens_old_values_and_new_values_use_the_new_key() {
    let (old, new) = (key(1), key(2));
    let sealed_old = old.encrypt(b"secret", b"aad");
    assert!(new.decrypt(&sealed_old, b"aad").is_err());
    let both = key(2).with_previous(key(1));
    assert_eq!(&*both.decrypt(&sealed_old, b"aad").unwrap(), b"secret");
    assert!(both.decrypt(&sealed_old, b"other aad").is_err(), "the AAD still binds");
    let sealed_new = both.encrypt(b"fresh", b"aad");
    assert_eq!(&*new.decrypt(&sealed_new, b"aad").unwrap(), b"fresh", "new values need only the new key");
    assert!(old.decrypt(&sealed_new, b"aad").is_err());
}

const BIN: &str = env!("CARGO_BIN_EXE_predatarr");

fn rekey_cmd(data: &std::path::Path, vars: &[(&str, &str)]) -> std::process::Output {
    std::process::Command::new(BIN)
        .arg("rekey")
        .env_clear()
        .env("PREDATARR_DATA_DIR", data)
        .envs(vars.iter().copied())
        .output()
        .unwrap()
}

#[tokio::test]
async fn the_rekey_command_copies_first_refuses_a_running_instance_and_moves_the_secrets() {
    let dir = tempdir().unwrap();
    let (a, b) = ("01".repeat(32), "02".repeat(32));
    let pool = db::open(dir.path()).await.unwrap();
    let seeded = seed(&pool, &key(1)).await;
    pool.close().await;
    let both = [("PREDATARR_SECRET_KEY", b.as_str()), ("PREDATARR_SECRET_KEY_PREVIOUS", a.as_str())];

    let missing = rekey_cmd(dir.path(), &[("PREDATARR_SECRET_KEY", b.as_str())]);
    assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains("PREVIOUS"));
    let lock = db::snapshot::DataLock::try_take(dir.path()).unwrap().unwrap();
    let busy = rekey_cmd(dir.path(), &both);
    assert!(
        !busy.status.success() && String::from_utf8_lossy(&busy.stderr).contains("is running"),
        "{}",
        String::from_utf8_lossy(&busy.stderr)
    );
    drop(lock);

    let out = rekey_cmd(dir.path(), &both);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("Wrote ") && err.contains(&format!("Sealed {} value(s)", seeded.len())), "{err}");
    assert!(!err.contains(&a) && !err.contains(&b), "no key in the output");
    assert_eq!(db::snapshot::list(dir.path()).unwrap().len(), 1, "the copy before the change");

    let pool = db::open(dir.path()).await.unwrap();
    for (table, idc, id, col, plain, aad) in &seeded {
        let sealed = blob(&pool, table, idc, *id, col).await;
        assert!(key(1).decrypt(&sealed, aad).is_err() && key(2).decrypt(&sealed, aad).is_ok(), "{table}.{col}");
        let _ = plain;
    }
    let audit: Vec<String> = sqlx::query_scalar("SELECT action FROM audit").fetch_all(&pool).await.unwrap();
    assert!(audit.contains(&"secret_key_rotated".to_owned()));
}
