//! Replacing the secret key (docs/SPEC.md §8.4). Every value sealed under the old key is opened and
//! sealed again under the new one, in one transaction: either the whole database moves or none of it.
//!
//! What cannot move is listed, not hidden:
//! - the cache of indexer answers and downloaded files is deleted (it refills, and its entries are
//!   sealed under the old key), and so is the list of cached release pictures, whose files on disk
//!   are sealed under the old key (the next start deletes them; indexer-proxy.md §8.8);
//! - two-factor recovery codes are stored as keyed digests of codes nobody can read back, so they
//!   cannot be recomputed: they are deleted and the user makes new ones (the authenticator secret
//!   itself moves and keeps working);
//! - resume positions and watched marks are keyed by digests of file names, so they no longer match
//!   and are deleted.

use sqlx::SqlitePool;

use crate::secrets::SecretKey;

/// A sealed column whose AAD is a function of one integer id column.
struct ById {
    table: &'static str,
    id: &'static str,
    blob: &'static str,
    aad: fn(i64) -> Vec<u8>,
}

const BY_ID: &[ById] = &[
    ById { table: "instance", id: "id", blob: "api_key_enc", aad: crate::db::library::api_key_aad },
    ById { table: "indexer", id: "id", blob: "api_key_enc", aad: crate::db::indexers::api_key_aad },
    ById { table: "indexer", id: "id", blob: "legacy_proxy_url_enc", aad: crate::db::indexers::outbound_proxy_aad },
    ById { table: "proxy_key", id: "instance_id", blob: "key_enc", aad: crate::db::indexers::proxy_key_aad },
    ById { table: "bazarr", id: "instance_id", blob: "api_key_enc", aad: crate::db::bazarr::api_key_aad },
    ById { table: "arr_webhook", id: "instance_id", blob: "secret_enc", aad: crate::db::webhook::secret_aad },
    ById { table: "arr_webhook", id: "instance_id", blob: "pending_secret_enc", aad: crate::db::webhook::pending_aad },
    ById { table: "usenet_provider", id: "id", blob: "password_enc", aad: crate::db::usenet::password_aad },
    ById { table: "proxy_server", id: "id", blob: "url_enc", aad: crate::proxy::aad },
    ById { table: "notify_channel", id: "id", blob: "config_enc", aad: crate::db::notify::config_aad },
    ById { table: "media_server", id: "id", blob: "config_enc", aad: crate::db::mediaserver::config_aad },
    ById { table: "download_client", id: "id", blob: "secret_enc", aad: crate::db::download_client::secret_aad },
    ById { table: "client_key", id: "id", blob: "key_enc", aad: crate::db::clients::key_aad },
    ById {
        table: "user_totp",
        id: "user_id",
        blob: "secret",
        aad: |id| crate::http::routes::two_factor::totp_aad(id).into_bytes(),
    },
];

/// `table.column` of every BLOB column that holds no sealed value, so a new sealed column that is
/// in neither list fails `tests/rekey.rs` instead of being left behind by a rotation.
pub const NOT_SEALED: &[&str] = &[
    "session.token_sha256",
    "api_key.key_sha256",
    "ai_key.key_sha256",
    "login_challenge.token_sha256",
    "passkey.credential_id",
    "passkey.public_key",
    "passkey_challenge_used.challenge_sha256",
    "nzb_library.digest",
    "search_nzb_info.digest",
    "nzb_poster.image",
    "nzb_folder.image",
    "rss_feed.key",
    "item_fts_data.block",
    "item_fts_docsize.sz",
];

/// Columns that hold sealed values and are deleted instead of moved: `table.column`.
pub const DROPPED: &[&str] =
    &["cache_entry.key", "cache_body.key", "cache_body.body", "file_cache.key", "file_cache.body"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Values sealed again under the new key.
    pub resealed: u64,
    /// Values the new key already opened (a rerun after an interrupted or repeated rekey).
    pub already: u64,
    /// Cache rows deleted.
    pub cache_rows: u64,
    /// Recovery codes deleted.
    pub recovery_codes: u64,
    /// Resume positions and watched marks deleted.
    pub positions: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the old and the new key are the same")]
    SameKey,
    /// A value that neither key opens: the database was sealed under some other key. Nothing was changed.
    #[error("{table} row {id} opens with neither key; nothing was changed")]
    Unreadable { table: &'static str, id: i64 },
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

enum Moved {
    Resealed(Vec<u8>),
    Already,
}

fn reseal(old: &SecretKey, new: &SecretKey, blob: &[u8], aad: &[u8]) -> Option<Moved> {
    if let Ok(plain) = old.decrypt(blob, aad) {
        return Some(Moved::Resealed(new.encrypt(&plain, aad)));
    }
    new.decrypt(blob, aad).ok().map(|_| Moved::Already)
}

pub async fn rekey(db: &SqlitePool, old: &SecretKey, new: &SecretKey) -> Result<Report, Error> {
    if old.tag("rekey", b"") == new.tag("rekey", b"") {
        return Err(Error::SameKey);
    }
    let mut report = Report::default();
    let mut tx = crate::db::begin_write(db).await?;

    for s in BY_ID {
        // Table, column and id names are the constants above, never input.
        let select = format!(
            "SELECT {id}, {blob} FROM {table} WHERE {blob} IS NOT NULL",
            id = s.id,
            blob = s.blob,
            table = s.table
        );
        let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(select)).fetch_all(&mut *tx).await?;
        let update = format!("UPDATE {table} SET {blob} = ? WHERE {id} = ?", id = s.id, blob = s.blob, table = s.table);
        for (id, blob) in rows {
            match reseal(old, new, &blob, &(s.aad)(id)) {
                Some(Moved::Resealed(sealed)) => {
                    sqlx::query(sqlx::AssertSqlSafe(update.clone())).bind(sealed).bind(id).execute(&mut *tx).await?;
                    report.resealed += 1;
                }
                Some(Moved::Already) => report.already += 1,
                None => return Err(Error::Unreadable { table: s.table, id }),
            }
        }
    }

    // The saved NZBs: the body and the password are bound to the NZB's digest.
    type Nzb = (i64, Vec<u8>, Option<Vec<u8>>, Vec<u8>);
    let nzbs: Vec<Nzb> =
        sqlx::query_as("SELECT id, digest, password_enc, body_enc FROM nzb_library").fetch_all(&mut *tx).await?;
    for (id, digest, password, body) in nzbs {
        let parts = [("body", Some(body)), ("password", password)];
        for (part, blob) in parts {
            let Some(blob) = blob else { continue };
            match reseal(old, new, &blob, &crate::stream::source::aad(&digest, part)) {
                Some(Moved::Resealed(sealed)) => {
                    let sql = if part == "body" {
                        "UPDATE nzb_library SET body_enc = ? WHERE id = ?"
                    } else {
                        "UPDATE nzb_library SET password_enc = ? WHERE id = ?"
                    };
                    sqlx::query(sql).bind(sealed).bind(id).execute(&mut *tx).await?;
                    report.resealed += 1;
                }
                Some(Moved::Already) => report.already += 1,
                None => return Err(Error::Unreadable { table: "nzb_library", id }),
            }
        }
    }
    let starts: Vec<(i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT s.entry_id, l.digest, s.facts_enc FROM nzb_start s JOIN nzb_library l ON l.id = s.entry_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (id, digest, blob) in starts {
        match reseal(old, new, &blob, &crate::stream::source::aad(&digest, "start")) {
            Some(Moved::Resealed(sealed)) => {
                sqlx::query("UPDATE nzb_start SET facts_enc = ? WHERE entry_id = ?")
                    .bind(sealed)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                report.resealed += 1;
            }
            Some(Moved::Already) => report.already += 1,
            None => return Err(Error::Unreadable { table: "nzb_start", id }),
        }
    }
    let subs: Vec<(i64, i64, Vec<u8>)> =
        sqlx::query_as("SELECT id, entry_id, body_enc FROM nzb_subtitle").fetch_all(&mut *tx).await?;
    for (id, entry, blob) in subs {
        match reseal(old, new, &blob, &crate::db::nzb_subtitle::aad(entry)) {
            Some(Moved::Resealed(sealed)) => {
                sqlx::query("UPDATE nzb_subtitle SET body_enc = ? WHERE id = ?")
                    .bind(sealed)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                report.resealed += 1;
            }
            Some(Moved::Already) => report.already += 1,
            None => return Err(Error::Unreadable { table: "nzb_subtitle", id }),
        }
    }
    // NZBs the manual search kept: bound to the release's link key.
    let kept: Vec<(i64, String, Vec<u8>)> =
        sqlx::query_as("SELECT rowid, link_key, body_enc FROM search_nzb").fetch_all(&mut *tx).await?;
    for (id, key, blob) in kept {
        match reseal(old, new, &blob, &crate::http::routes::kept_nzb::aad(&key)) {
            Some(Moved::Resealed(sealed)) => {
                sqlx::query("UPDATE search_nzb SET body_enc = ? WHERE rowid = ?")
                    .bind(sealed)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                report.resealed += 1;
            }
            Some(Moved::Already) => report.already += 1,
            None => return Err(Error::Unreadable { table: "search_nzb", id }),
        }
    }
    // Their titles and the keys from them, bound the same way.
    type Described = (i64, String, Vec<u8>, Option<Vec<u8>>);
    let described: Vec<Described> =
        sqlx::query_as("SELECT rowid, link_key, name_enc, password_enc FROM search_nzb_info")
            .fetch_all(&mut *tx)
            .await?;
    for (id, key, name, password) in described {
        use crate::http::routes::kept_nzb::{name_aad, password_aad};
        let columns = [("name_enc", Some(name), name_aad(&key)), ("password_enc", password, password_aad(&key))];
        for (column, blob, aad) in columns {
            let Some(blob) = blob else { continue };
            match reseal(old, new, &blob, &aad) {
                Some(Moved::Resealed(sealed)) => {
                    // `column` is one of the two names above.
                    let sql = format!("UPDATE search_nzb_info SET {column} = ? WHERE rowid = ?");
                    sqlx::query(sqlx::AssertSqlSafe(sql)).bind(sealed).bind(id).execute(&mut *tx).await?;
                    report.resealed += 1;
                }
                Some(Moved::Already) => report.already += 1,
                None => return Err(Error::Unreadable { table: "search_nzb_info", id }),
            }
        }
    }

    for table in ["cache_body", "cache_entry", "file_cache", "search_image", "search_image_set"] {
        report.cache_rows +=
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}"))).execute(&mut *tx).await?.rows_affected();
    }
    report.recovery_codes = sqlx::query("DELETE FROM user_recovery_code").execute(&mut *tx).await?.rows_affected();
    report.positions = sqlx::query("DELETE FROM stream_position").execute(&mut *tx).await?.rows_affected();
    tx.commit().await?;
    Ok(report)
}

/// `table.column` of every sealed column [`rekey`] moves.
pub fn sealed_columns() -> Vec<String> {
    let mut all: Vec<String> = BY_ID.iter().map(|s| format!("{}.{}", s.table, s.blob)).collect();
    all.extend(
        [
            "nzb_library.body_enc",
            "nzb_library.password_enc",
            "nzb_start.facts_enc",
            "nzb_subtitle.body_enc",
            "search_nzb.body_enc",
            "search_nzb_info.name_enc",
            "search_nzb_info.password_enc",
        ]
        .map(String::from),
    );
    all
}
