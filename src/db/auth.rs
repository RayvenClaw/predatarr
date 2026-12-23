//! Users, sessions, API keys and the audit log.

use sqlx::{SqliteExecutor, SqlitePool};

pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
}

pub struct SessionRow {
    pub id: i64,
    pub ip: Option<String>,
    pub device: Option<String>,
    pub user_id: i64,
    pub username: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    /// The user's role is `viewer`.
    pub viewer: bool,
}

pub struct ApiKeyRow {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub scope: String,
}

pub async fn count_users(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "user""#).fetch_one(db).await
}

pub async fn find_user(db: &SqlitePool, username: &str) -> Result<Option<UserRow>, sqlx::Error> {
    let row: Option<(i64, String, String)> =
        sqlx::query_as(r#"SELECT id, username, password_hash FROM "user" WHERE username = ?"#)
            .bind(username)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(id, username, password_hash)| UserRow { id, username, password_hash }))
}

pub async fn user_by_id(db: &SqlitePool, id: i64) -> Result<Option<UserRow>, sqlx::Error> {
    let row: Option<(i64, String, String)> =
        sqlx::query_as(r#"SELECT id, username, password_hash FROM "user" WHERE id = ?"#)
            .bind(id)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(id, username, password_hash)| UserRow { id, username, password_hash }))
}

/// At most this many users, API keys and AI keys: their lists show 1000 rows, and a key or user
/// past the list would work while nobody could see, revoke or delete it.
pub const MAX_USERS: i64 = 100;
pub const MAX_API_KEYS: i64 = 500;
pub const MAX_AI_KEYS: i64 = 100;

/// Whether the user of this name has the `viewer` role, or, without such a user, the last one had it.
/// A name never seen does not.
pub async fn is_viewer(db: &SqlitePool, username: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        r#"SELECT COALESCE((SELECT role = 'viewer' FROM "user" WHERE username = ?1),
                           EXISTS (SELECT 1 FROM former_viewer WHERE username = ?1))"#,
    )
    .bind(username)
    .fetch_one(db)
    .await
}

/// Notes what the user `name` was as their name is given up: behind a proxy that name is all there is,
/// and without a user it would be an admin's.
async fn name_given_up(tx: &mut sqlx::SqliteConnection, name: &str, viewer: bool) -> Result<(), sqlx::Error> {
    let sql = if viewer {
        "INSERT INTO former_viewer (username) VALUES (?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM former_viewer WHERE username = ?"
    };
    sqlx::query(sql).bind(name).execute(tx).await?;
    Ok(())
}

/// What setting a user's role came to.
#[derive(Debug, PartialEq, Eq)]
pub enum RoleSet {
    Done,
    /// They have it already.
    Same,
    Missing,
    /// The only admin left: without one nobody could look after predatarr.
    LastAdmin,
}

/// Set a user's role (`admin` or `viewer`) and end their sessions, so nothing opened under the old
/// one goes on. The last-admin check and the change are one statement.
pub async fn set_role(db: &SqlitePool, id: i64, role: &str) -> Result<RoleSet, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let now: Option<String> =
        sqlx::query_scalar(r#"SELECT role FROM "user" WHERE id = ?"#).bind(id).fetch_optional(&mut *tx).await?;
    match now {
        None => return Ok(RoleSet::Missing),
        Some(r) if r == role => return Ok(RoleSet::Same),
        Some(_) => {}
    }
    let res = sqlx::query(
        r#"UPDATE "user" SET role = ?1 WHERE id = ?2
           AND (?1 = 'admin' OR (SELECT COUNT(*) FROM "user" WHERE role = 'admin') > 1)"#,
    )
    .bind(role)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 0 {
        return Ok(RoleSet::LastAdmin);
    }
    sqlx::query("DELETE FROM session WHERE user_id = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(RoleSet::Done)
}

/// Insert a user. Returns `None` if the username (case-insensitively) exists or `MAX_USERS`
/// users do (`count_users` tells which).
pub async fn insert_user(
    db: &SqlitePool,
    username: &str,
    password_hash: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    insert_user_as(db, username, password_hash, "admin", now).await
}

/// [`insert_user`] with a role.
pub async fn insert_user_as(
    db: &SqlitePool,
    username: &str,
    password_hash: &str,
    role: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO "user" (username, password_hash, role, created_at)
           SELECT ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM "user") < ?
           ON CONFLICT (username) DO NOTHING"#,
    )
    .bind(username)
    .bind(password_hash)
    .bind(role)
    .bind(now)
    .bind(MAX_USERS)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

/// Set a new password and drop the user's pending two-factor sign-ins: a challenge was earned
/// with the old password, so it must not outlive it.
pub async fn set_password(db: &SqlitePool, user_id: i64, password_hash: &str) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query(r#"UPDATE "user" SET password_hash = ? WHERE id = ?"#)
        .bind(password_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM login_challenge WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    tx.commit().await
}

/// Who a new session is for, and what the sign-in checked: the session opens only while the user
/// still has that password hash, and, for a sign-in without a code, still has no second factor on.
/// A password change, a reset or turning two-factor on while the check ran wins over it.
pub struct NewSession<'a> {
    pub user_id: i64,
    pub password_hash: &'a str,
    pub without_second_factor: bool,
}

/// Opens a session; `None` when the user changed (or lost) what the sign-in was checked against.
pub async fn insert_session(
    db: &SqlitePool,
    token_sha256: &[u8; 32],
    who: &NewSession<'_>,
    now: i64,
    expires_at: i64,
    ip: Option<&str>,
    device: Option<&str>,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO session (token_sha256, user_id, created_at, last_seen_at, expires_at, ip, device)
           SELECT ?, u.id, ?, ?, ?, ?, ? FROM "user" u
           WHERE u.id = ? AND u.password_hash = ?
             AND (? = 0 OR NOT EXISTS (
               SELECT 1 FROM user_totp t WHERE t.user_id = u.id AND t.enabled_at IS NOT NULL))"#,
    )
    .bind(&token_sha256[..])
    .bind(now)
    .bind(now)
    .bind(expires_at)
    .bind(ip)
    .bind(device)
    .bind(who.user_id)
    .bind(who.password_hash)
    .bind(who.without_second_factor)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

type SessionTuple = (i64, i64, String, i64, i64, i64, Option<String>, Option<String>, bool);

fn session_row(
    (id, user_id, username, created_at, last_seen_at, expires_at, ip, device, viewer): SessionTuple,
) -> SessionRow {
    SessionRow { id, ip, device, user_id, username, created_at, last_seen_at, expires_at, viewer }
}

pub async fn find_session(db: &SqlitePool, token_sha256: &[u8; 32]) -> Result<Option<SessionRow>, sqlx::Error> {
    let row: Option<SessionTuple> = sqlx::query_as(
        r#"SELECT s.id, s.user_id, u.username, s.created_at, s.last_seen_at, s.expires_at, s.ip, s.device,
                  u.role = 'viewer'
           FROM session s JOIN "user" u ON u.id = s.user_id
           WHERE s.token_sha256 = ?"#,
    )
    .bind(&token_sha256[..])
    .fetch_optional(db)
    .await?;
    Ok(row.map(session_row))
}

/// Whether session `id` still has this token and is within its idle and absolute limits.
/// Reads only, so a long-lived response that asks doesn't keep the session alive.
pub async fn session_active(
    db: &SqlitePool,
    id: i64,
    token_sha256: &[u8; 32],
    now: i64,
    idle_secs: i64,
) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM session WHERE id = ? AND token_sha256 = ? AND expires_at > ? AND last_seen_at > ?",
    )
    .bind(id)
    .bind(&token_sha256[..])
    .bind(now)
    .bind(now - idle_secs)
    .fetch_optional(db)
    .await?;
    Ok(found.is_some())
}

pub async fn touch_session(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE session SET last_seen_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}

/// Sessions that still sign someone in: run-out ones wait for the hourly purge, but are gone.
pub async fn list_sessions(db: &SqlitePool, now: i64, idle_secs: i64) -> Result<Vec<SessionRow>, sqlx::Error> {
    let rows: Vec<SessionTuple> = sqlx::query_as(
        r#"SELECT s.id, s.user_id, u.username, s.created_at, s.last_seen_at, s.expires_at, s.ip, s.device,
                  u.role = 'viewer'
           FROM session s JOIN "user" u ON u.id = s.user_id
           WHERE s.expires_at > ? AND s.last_seen_at > ?
           ORDER BY s.last_seen_at DESC LIMIT 1000"#,
    )
    .bind(now)
    .bind(now - idle_secs)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(session_row).collect())
}

pub async fn delete_session(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM session WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
}

/// The name of the user session `id` belongs to.
pub async fn session_username(db: &SqlitePool, id: i64) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT u.username FROM session s JOIN "user" u ON u.id = s.user_id WHERE s.id = ?"#)
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Revoke every session of `user_id` except `keep` (the caller's own).
pub async fn delete_user_sessions(db: &SqlitePool, user_id: i64, keep: Option<i64>) -> Result<u64, sqlx::Error> {
    let res = sqlx::query("DELETE FROM session WHERE user_id = ? AND id IS NOT ?")
        .bind(user_id)
        .bind(keep)
        .execute(db)
        .await?;
    Ok(res.rows_affected())
}

/// Drop sessions past their absolute expiry or idle for longer than `idle_secs`.
pub async fn purge_sessions(db: &SqlitePool, now: i64, idle_secs: i64) -> Result<u64, sqlx::Error> {
    let res = sqlx::query("DELETE FROM session WHERE expires_at <= ? OR last_seen_at <= ?")
        .bind(now)
        .bind(now - idle_secs)
        .execute(db)
        .await?;
    Ok(res.rows_affected())
}

/// Insert an API key; `None` once `MAX_API_KEYS` exist.
pub async fn insert_api_key(
    db: &SqlitePool,
    name: &str,
    key_sha256: &[u8; 32],
    now: i64,
    expires_at: Option<i64>,
    scope: &str,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO api_key (name, key_sha256, created_at, expires_at, scope)
         SELECT ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM api_key) < ?",
    )
    .bind(name)
    .bind(&key_sha256[..])
    .bind(now)
    .bind(expires_at)
    .bind(scope)
    .bind(MAX_API_KEYS)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

/// The name, stored secret hash, expiry and scope of API key `id`.
pub async fn api_key_hash(
    db: &SqlitePool,
    id: i64,
) -> Result<Option<(String, Vec<u8>, Option<i64>, String)>, sqlx::Error> {
    sqlx::query_as("SELECT name, key_sha256, expires_at, scope FROM api_key WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn touch_api_key(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE api_key SET last_used_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}

pub async fn list_api_keys(db: &SqlitePool) -> Result<Vec<ApiKeyRow>, sqlx::Error> {
    type Row = (i64, String, i64, Option<i64>, Option<i64>, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, created_at, last_used_at, expires_at, scope FROM api_key ORDER BY id LIMIT 1000",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, created_at, last_used_at, expires_at, scope)| ApiKeyRow {
            id,
            name,
            created_at,
            last_used_at,
            expires_at,
            scope,
        })
        .collect())
}

/// Revoke a key and drop its playback positions and moments: SQLite may hand the id to the next key.
pub async fn delete_api_key(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let res = sqlx::query("DELETE FROM api_key WHERE id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM stream_position WHERE actor = ?").bind(format!("api_key:{id}")).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM moment WHERE owner = ?").bind(format!("api_key:{id}")).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

/// Insert an AI key; `None` once `MAX_AI_KEYS` exist.
pub async fn insert_ai_key(
    db: &SqlitePool,
    name: &str,
    key_sha256: &[u8; 32],
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO ai_key (name, key_sha256, created_at) SELECT ?, ?, ? WHERE (SELECT COUNT(*) FROM ai_key) < ?",
    )
    .bind(name)
    .bind(&key_sha256[..])
    .bind(now)
    .bind(MAX_AI_KEYS)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

/// The stored secret hash and name for AI key `id`.
pub async fn ai_key_hash(db: &SqlitePool, id: i64) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as("SELECT name, key_sha256 FROM ai_key WHERE id = ?").bind(id).fetch_optional(db).await
}

pub async fn touch_ai_key(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE ai_key SET last_used_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}

pub async fn list_ai_keys(db: &SqlitePool) -> Result<Vec<ApiKeyRow>, sqlx::Error> {
    let rows: Vec<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used_at FROM ai_key ORDER BY id LIMIT 1000")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, created_at, last_used_at)| ApiKeyRow {
            id,
            name,
            created_at,
            last_used_at,
            expires_at: None,
            scope: "read".to_owned(),
        })
        .collect())
}

pub async fn delete_ai_key(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM ai_key WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
}

pub async fn audit(
    db: impl SqliteExecutor<'_>,
    now: i64,
    actor: &str,
    action: &str,
    target: Option<&str>,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO audit (at, actor, action, target, detail_json) VALUES (?, ?, ?, ?, ?)")
        .bind(now)
        .bind(actor)
        .bind(action)
        .bind(target)
        .bind(detail.to_string())
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
pub struct AuditRow {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub target: Option<String>,
    pub detail_json: String,
}

/// Newest first; `before` is an exclusive id cursor.
/// Which audit entries [`list_audit`] returns; `None` is no filter.
#[derive(Default)]
pub struct AuditFilter<'a> {
    /// A prefix of the action.
    pub action: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub since: Option<i64>,
    pub before: Option<i64>,
}

pub async fn list_audit(db: &SqlitePool, f: &AuditFilter<'_>, limit: i64) -> Result<Vec<AuditRow>, sqlx::Error> {
    // `substr` instead of LIKE: an action holds `_`, which LIKE reads as a wildcard.
    sqlx::query_as(
        "SELECT id, at, actor, action, target, detail_json FROM audit
         WHERE id < ?1 AND (?2 IS NULL OR substr(action, 1, length(?2)) = ?2)
           AND (?3 IS NULL OR actor = ?3) AND (?4 IS NULL OR at >= ?4)
         ORDER BY id DESC LIMIT ?5",
    )
    .bind(f.before.unwrap_or(i64::MAX))
    .bind(f.action)
    .bind(f.actor)
    .bind(f.since)
    .bind(limit)
    .fetch_all(db)
    .await
}

#[derive(sqlx::FromRow)]
pub struct TotpRow {
    pub secret: Vec<u8>,
    pub enabled_at: Option<i64>,
    pub last_step: i64,
    pub failed: i64,
    pub locked_until: i64,
}

pub async fn totp(db: &SqlitePool, user_id: i64) -> Result<Option<TotpRow>, sqlx::Error> {
    sqlx::query_as("SELECT secret, enabled_at, last_step, failed, locked_until FROM user_totp WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(db)
        .await
}

/// Start a setup, replacing one that was never finished. An enabled row stays as it is.
pub async fn begin_totp(db: &SqlitePool, user_id: i64, secret: &[u8], now: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO user_totp (user_id, secret, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id) DO UPDATE SET secret = ?2, created_at = ?3 WHERE enabled_at IS NULL",
    )
    .bind(user_id)
    .bind(secret)
    .bind(now)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Move `last_step` forward and lift any count of wrong codes; false when a parallel request already
/// used this step or a later one.
pub async fn claim_totp_step(db: &SqlitePool, user_id: i64, step: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE user_totp SET last_step = ?, failed = 0, locked_until = 0 WHERE user_id = ? AND last_step < ?",
    )
    .bind(step)
    .bind(user_id)
    .bind(step)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Reserve one guess at a code, counted as wrong until a right one clears the count. The `limit`-th
/// in a row locks the account's codes until `locked_until`. `None` while they are locked, or else
/// whether this guess is the one that locked them. In one statement, so a parallel burst from many
/// addresses gets `limit` guesses, not one per request that read the row before the lock.
pub async fn reserve_totp_guess(
    db: &SqlitePool,
    user_id: i64,
    limit: i64,
    now: i64,
    locked_until: i64,
) -> Result<Option<bool>, sqlx::Error> {
    let failed: Option<i64> = sqlx::query_scalar(
        "UPDATE user_totp SET
             locked_until = CASE WHEN failed + 1 >= ?1 THEN ?2 ELSE locked_until END,
             failed = CASE WHEN failed + 1 >= ?1 THEN 0 ELSE failed + 1 END
         WHERE user_id = ?3 AND locked_until <= ?4 RETURNING failed",
    )
    .bind(limit)
    .bind(locked_until)
    .bind(user_id)
    .bind(now)
    .fetch_optional(db)
    .await?;
    Ok(failed.map(|n| n == 0))
}

/// Finish a setup: turn the secret on and store the recovery codes, in one step.
pub async fn enable_totp(
    db: &SqlitePool,
    user_id: i64,
    secret: &[u8],
    step: i64,
    code_tags: &[String],
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    // Only the secret the code was checked against: a setup started meanwhile replaced it.
    let res = sqlx::query(
        "UPDATE user_totp SET enabled_at = ?, last_step = ?, failed = 0
         WHERE user_id = ? AND enabled_at IS NULL AND secret = ?",
    )
    .bind(now)
    .bind(step)
    .bind(user_id)
    .bind(secret)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() != 1 {
        return Ok(false);
    }
    store_recovery_codes(&mut tx, user_id, code_tags).await?;
    tx.commit().await?;
    Ok(true)
}

async fn store_recovery_codes(
    tx: &mut sqlx::SqliteConnection,
    user_id: i64,
    code_tags: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM user_recovery_code WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    for tag in code_tags {
        sqlx::query("INSERT INTO user_recovery_code (user_id, code_tag) VALUES (?, ?)")
            .bind(user_id)
            .bind(tag)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

/// Replace every recovery code of the user.
pub async fn replace_recovery_codes(db: &SqlitePool, user_id: i64, code_tags: &[String]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    store_recovery_codes(&mut tx, user_id, code_tags).await?;
    tx.commit().await
}

/// Turn two-factor sign-in off for the user. False if it was not on.
pub async fn delete_two_factor(db: &SqlitePool, user_id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM user_recovery_code WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM login_challenge WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    let res = sqlx::query("DELETE FROM user_totp WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

/// `(row id, keyed digest)` of each unused recovery code.
pub async fn recovery_codes(db: &SqlitePool, user_id: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id, code_tag FROM user_recovery_code WHERE user_id = ?").bind(user_id).fetch_all(db).await
}

pub async fn count_recovery_codes(db: &SqlitePool, user_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM user_recovery_code WHERE user_id = ?").bind(user_id).fetch_one(db).await
}

/// Use up a recovery code. False if a parallel request already did.
pub async fn take_recovery_code(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM user_recovery_code WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() == 1)
}

/// Starts a two-factor sign-in, only while the user still has the password hash it was checked
/// against: a challenge must not outlive the password that earned it. False when it did not start.
pub async fn insert_challenge(
    db: &SqlitePool,
    token_sha256: &[u8; 32],
    user_id: i64,
    password_hash: &str,
    expires_at: i64,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO login_challenge (token_sha256, user_id, expires_at)
           SELECT ?, id, ? FROM "user" WHERE id = ? AND password_hash = ?"#,
    )
    .bind(&token_sha256[..])
    .bind(expires_at)
    .bind(user_id)
    .bind(password_hash)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// The user waiting behind a challenge that has not run out.
pub async fn challenge_user(
    db: &SqlitePool,
    token_sha256: &[u8; 32],
    now: i64,
) -> Result<Option<UserRow>, sqlx::Error> {
    let row: Option<(i64, String, String)> = sqlx::query_as(
        r#"SELECT u.id, u.username, u.password_hash FROM login_challenge c JOIN "user" u ON u.id = c.user_id
           WHERE c.token_sha256 = ? AND c.expires_at > ?"#,
    )
    .bind(&token_sha256[..])
    .bind(now)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id, username, password_hash)| UserRow { id, username, password_hash }))
}

/// Use up a challenge. False if a parallel request already did.
pub async fn take_challenge(db: &SqlitePool, token_sha256: &[u8; 32]) -> Result<bool, sqlx::Error> {
    let res =
        sqlx::query("DELETE FROM login_challenge WHERE token_sha256 = ?").bind(&token_sha256[..]).execute(db).await?;
    Ok(res.rows_affected() == 1)
}

/// Drop run-out challenges and setups never finished by `setup_before`.
pub async fn purge_two_factor(db: &SqlitePool, now: i64, setup_before: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM login_challenge WHERE expires_at <= ?").bind(now).execute(db).await?;
    sqlx::query("DELETE FROM user_totp WHERE enabled_at IS NULL AND created_at <= ?")
        .bind(setup_before)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn clear_totp_failures(db: &SqlitePool, user_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE user_totp SET failed = 0, locked_until = 0 WHERE user_id = ?")
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}

// ---- user management -----------------------------------------------------------------------------

/// A user as the management screen lists it.
#[derive(Debug)]
pub struct UserInfoRow {
    pub id: i64,
    pub username: String,
    pub created_at: i64,
    pub last_login_at: Option<i64>,
    pub two_factor: bool,
    pub sessions: i64,
    pub passkeys: i64,
    pub viewer: bool,
}

/// Users with their live sessions counted, as `list_sessions` lists them.
pub async fn list_users(db: &SqlitePool, now: i64, idle_secs: i64) -> Result<Vec<UserInfoRow>, sqlx::Error> {
    type Row = (i64, String, i64, Option<i64>, bool, i64, i64, bool);
    let rows: Vec<Row> = sqlx::query_as(
        r#"SELECT u.id, u.username, u.created_at, u.last_login_at,
                  EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = u.id AND t.enabled_at IS NOT NULL),
                  (SELECT COUNT(*) FROM session s WHERE s.user_id = u.id AND s.expires_at > ?1 AND s.last_seen_at > ?2),
                  (SELECT COUNT(*) FROM passkey p WHERE p.user_id = u.id), u.role = 'viewer'
           FROM "user" u ORDER BY u.username COLLATE NOCASE LIMIT 1000"#,
    )
    .bind(now)
    .bind(now - idle_secs)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, username, created_at, last_login_at, two_factor, sessions, passkeys, viewer)| UserInfoRow {
            id,
            username,
            created_at,
            last_login_at,
            two_factor,
            sessions,
            passkeys,
            viewer,
        })
        .collect())
}

pub async fn touch_login(db: &SqlitePool, user_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE "user" SET last_login_at = ? WHERE id = ?"#).bind(now).bind(user_id).execute(db).await?;
    Ok(())
}

/// What renaming a user came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Renamed {
    Done,
    Missing,
    /// Another user has that name (names compare without regard to case).
    Taken,
}

/// Rename the user. Playback positions are kept under `user:<name>`, so they move with the name;
/// anything still stored under the new name belonged to an earlier user of that name and goes.
pub async fn rename_user(db: &SqlitePool, id: i64, new_name: &str) -> Result<Renamed, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let old: Option<(String, bool)> = sqlx::query_as(r#"SELECT username, role = 'viewer' FROM "user" WHERE id = ?"#)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some((old, viewer)) = old else {
        return Ok(Renamed::Missing);
    };
    match sqlx::query(r#"UPDATE "user" SET username = ? WHERE id = ?"#).bind(new_name).bind(id).execute(&mut *tx).await
    {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Ok(Renamed::Taken),
        Err(e) => return Err(e),
    }
    if !old.eq_ignore_ascii_case(new_name) {
        name_given_up(&mut tx, &old, viewer).await?;
    }
    let (from, to) = (format!("user:{old}"), format!("user:{new_name}"));
    if from != to {
        sqlx::query("DELETE FROM stream_position WHERE actor = ?").bind(&to).execute(&mut *tx).await?;
        sqlx::query("UPDATE stream_position SET actor = ? WHERE actor = ?")
            .bind(&to)
            .bind(&from)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM moment WHERE owner = ?").bind(&to).execute(&mut *tx).await?;
        sqlx::query("UPDATE moment SET owner = ? WHERE owner = ?").bind(&to).bind(&from).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM saved_view WHERE owner = ?").bind(&to).execute(&mut *tx).await?;
        sqlx::query("UPDATE saved_view SET owner = ? WHERE owner = ?").bind(&to).bind(&from).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Renamed::Done)
}

/// What deleting a user came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Deleted {
    Done,
    Missing,
    /// The only admin left: without one nobody could look after predatarr.
    Last,
}

/// Delete the user. Their sessions, two-factor secret, recovery codes and pending challenges go
/// with them (`ON DELETE CASCADE`), their playback positions, moments and saved views by name. The last-admin check and the delete are one statement, so two
/// deletes racing cannot both pass it.
pub async fn delete_user(db: &SqlitePool, id: i64) -> Result<Deleted, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let user: Option<(String, bool)> = sqlx::query_as(r#"SELECT username, role = 'viewer' FROM "user" WHERE id = ?"#)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some((name, viewer)) = user else {
        return Ok(Deleted::Missing);
    };
    let res = sqlx::query(
        r#"DELETE FROM "user" WHERE id = ?
           AND (role = 'viewer' OR (SELECT COUNT(*) FROM "user" WHERE role = 'admin') > 1)"#,
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 1 {
        name_given_up(&mut tx, &name, viewer).await?;
        // A new user of the same name must not find this one's watch history or views.
        let actor = format!("user:{name}");
        sqlx::query("DELETE FROM stream_position WHERE actor = ?").bind(&actor).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM moment WHERE owner = ?").bind(&actor).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM saved_view WHERE owner = ?").bind(&actor).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(if res.rows_affected() == 1 { Deleted::Done } else { Deleted::Last })
}
