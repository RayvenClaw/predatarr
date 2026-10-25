//! Users, sessions, API keys and the audit log.

use sqlx::{SqliteExecutor, SqlitePool};

pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
}

pub struct SessionRow {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
}

pub struct ApiKeyRow {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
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

/// Insert a user. Returns `None` if the username (case-insensitively) exists.
pub async fn insert_user(
    db: &SqlitePool,
    username: &str,
    password_hash: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        r#"INSERT INTO "user" (username, password_hash, created_at) VALUES (?, ?, ?)
           ON CONFLICT (username) DO NOTHING"#,
    )
    .bind(username)
    .bind(password_hash)
    .bind(now)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

pub async fn set_password(db: &SqlitePool, user_id: i64, password_hash: &str) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE "user" SET password_hash = ? WHERE id = ?"#)
        .bind(password_hash)
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn insert_session(
    db: &SqlitePool,
    token_sha256: &[u8; 32],
    user_id: i64,
    now: i64,
    expires_at: i64,
) -> Result<i64, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO session (token_sha256, user_id, created_at, last_seen_at, expires_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&token_sha256[..])
    .bind(user_id)
    .bind(now)
    .bind(now)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(res.last_insert_rowid())
}

type SessionTuple = (i64, i64, String, i64, i64, i64);

fn session_row((id, user_id, username, created_at, last_seen_at, expires_at): SessionTuple) -> SessionRow {
    SessionRow { id, user_id, username, created_at, last_seen_at, expires_at }
}

pub async fn find_session(db: &SqlitePool, token_sha256: &[u8; 32]) -> Result<Option<SessionRow>, sqlx::Error> {
    let row: Option<SessionTuple> = sqlx::query_as(
        r#"SELECT s.id, s.user_id, u.username, s.created_at, s.last_seen_at, s.expires_at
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

pub async fn list_sessions(db: &SqlitePool) -> Result<Vec<SessionRow>, sqlx::Error> {
    let rows: Vec<SessionTuple> = sqlx::query_as(
        r#"SELECT s.id, s.user_id, u.username, s.created_at, s.last_seen_at, s.expires_at
           FROM session s JOIN "user" u ON u.id = s.user_id
           ORDER BY s.last_seen_at DESC LIMIT 1000"#,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(session_row).collect())
}

pub async fn delete_session(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM session WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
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

pub async fn insert_api_key(db: &SqlitePool, name: &str, key_sha256: &[u8; 32], now: i64) -> Result<i64, sqlx::Error> {
    let res = sqlx::query("INSERT INTO api_key (name, key_sha256, created_at) VALUES (?, ?, ?)")
        .bind(name)
        .bind(&key_sha256[..])
        .bind(now)
        .execute(db)
        .await?;
    Ok(res.last_insert_rowid())
}

/// The stored secret hash and name for API key `id`.
pub async fn api_key_hash(db: &SqlitePool, id: i64) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as("SELECT name, key_sha256 FROM api_key WHERE id = ?").bind(id).fetch_optional(db).await
}

pub async fn touch_api_key(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE api_key SET last_used_at = ? WHERE id = ?").bind(now).bind(id).execute(db).await?;
    Ok(())
}

pub async fn list_api_keys(db: &SqlitePool) -> Result<Vec<ApiKeyRow>, sqlx::Error> {
    let rows: Vec<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used_at FROM api_key ORDER BY id LIMIT 1000")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, created_at, last_used_at)| ApiKeyRow { id, name, created_at, last_used_at })
        .collect())
}

pub async fn delete_api_key(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM api_key WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
}

pub async fn insert_ai_key(db: &SqlitePool, name: &str, key_sha256: &[u8; 32], now: i64) -> Result<i64, sqlx::Error> {
    let res = sqlx::query("INSERT INTO ai_key (name, key_sha256, created_at) VALUES (?, ?, ?)")
        .bind(name)
        .bind(&key_sha256[..])
        .bind(now)
        .execute(db)
        .await?;
    Ok(res.last_insert_rowid())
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
        .map(|(id, name, created_at, last_used_at)| ApiKeyRow { id, name, created_at, last_used_at })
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
pub async fn list_audit(db: &SqlitePool, before: Option<i64>, limit: i64) -> Result<Vec<AuditRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, at, actor, action, target, detail_json FROM audit WHERE id < ? ORDER BY id DESC LIMIT ?")
        .bind(before.unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(db)
        .await
}
