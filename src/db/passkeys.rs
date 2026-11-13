//! Passkey storage (SPEC §8.1). Every query binds its parameters.

use sqlx::SqlitePool;

/// The most passkeys one user holds.
pub const MAX_PER_USER: i64 = 10;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PasskeyRow {
    pub id: i64,
    pub user_id: i64,
    pub credential_id: Vec<u8>,
    pub algorithm: i64,
    pub public_key: Vec<u8>,
    pub sign_count: i64,
    pub name: String,
    pub rp_id: String,
    pub backed_up: bool,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

const COLS: &str = "id, user_id, credential_id, algorithm, public_key, sign_count, name, rp_id, backed_up,
    created_at, last_used_at";

pub async fn list(db: &SqlitePool, user_id: i64) -> Result<Vec<PasskeyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM passkey WHERE user_id = ? ORDER BY created_at, id")))
        .bind(user_id)
        .fetch_all(db)
        .await
}

pub async fn by_credential(db: &SqlitePool, credential_id: &[u8]) -> Result<Option<PasskeyRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM passkey WHERE credential_id = ?")))
        .bind(credential_id)
        .fetch_optional(db)
        .await
}

pub struct NewPasskey<'a> {
    pub user_id: i64,
    pub credential_id: &'a [u8],
    pub algorithm: i64,
    pub public_key: &'a [u8],
    pub sign_count: i64,
    pub name: &'a str,
    pub rp_id: &'a str,
    pub backed_up: bool,
}

/// Why a passkey was not stored.
#[derive(Debug, PartialEq, Eq)]
pub enum NotAdded {
    /// The user holds [`MAX_PER_USER`] already.
    Full,
    /// This credential is stored already, for this user or another.
    Known,
}

/// Store a passkey. The limit is checked in the statement that inserts, so parallel requests
/// cannot pass it together.
pub async fn insert(db: &SqlitePool, n: &NewPasskey<'_>, now: i64) -> Result<Result<i64, NotAdded>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO passkey (user_id, credential_id, algorithm, public_key, sign_count, name, rp_id, backed_up,
           created_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
         WHERE (SELECT COUNT(*) FROM passkey WHERE user_id = ?1) < ?10",
    )
    .bind(n.user_id)
    .bind(n.credential_id)
    .bind(n.algorithm)
    .bind(n.public_key)
    .bind(n.sign_count)
    .bind(n.name)
    .bind(n.rp_id)
    .bind(n.backed_up)
    .bind(now)
    .bind(MAX_PER_USER)
    .execute(db)
    .await;
    match res {
        Ok(r) if r.rows_affected() == 1 => Ok(Ok(r.last_insert_rowid())),
        Ok(_) => Ok(Err(NotAdded::Full)),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(Err(NotAdded::Known)),
        Err(e) => Err(e),
    }
}

/// Note a sign-in: the new counter, only if it is in order against the stored one (the same rule
/// as `webauthn::counter_in_order`, in the statement, so two answers cannot both pass on one
/// count). False when the counter is out of order.
pub async fn used(db: &SqlitePool, id: i64, sign_count: i64, backed_up: bool, now: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE passkey SET sign_count = ?2, backed_up = ?3, last_used_at = ?4
         WHERE id = ?1 AND ((sign_count = 0 AND ?2 = 0) OR ?2 > sign_count)",
    )
    .bind(id)
    .bind(sign_count)
    .bind(backed_up)
    .bind(now)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn rename(db: &SqlitePool, user_id: i64, id: i64, name: &str) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("UPDATE passkey SET name = ? WHERE id = ? AND user_id = ?")
        .bind(name)
        .bind(id)
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(res.rows_affected() == 1)
}

/// Remove one passkey of `user_id`; its name when it was there.
pub async fn delete(db: &SqlitePool, user_id: i64, id: i64) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("DELETE FROM passkey WHERE id = ? AND user_id = ? RETURNING name")
        .bind(id)
        .bind(user_id)
        .fetch_optional(db)
        .await
}

/// Remove every passkey of a user; how many went.
pub async fn delete_all(db: &SqlitePool, user_id: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM passkey WHERE user_id = ?").bind(user_id).execute(db).await?.rows_affected())
}

/// Use up a challenge. False when it was used before.
pub async fn take_challenge(db: &SqlitePool, sha256: &[u8; 32], expires_at: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO passkey_challenge_used (challenge_sha256, expires_at) VALUES (?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(&sha256[..])
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Forget the used challenges that have run out.
pub async fn purge_challenges(db: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM passkey_challenge_used WHERE expires_at <= ?").bind(now).execute(db).await?;
    Ok(())
}
