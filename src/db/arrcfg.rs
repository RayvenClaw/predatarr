//! What predatarr changed in an *arr's own settings (docs/specs/arr-settings.md §2).

use sqlx::SqlitePool;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ChangeRow {
    pub object: String,
    pub field: String,
    pub before_json: String,
    pub after_json: String,
    pub changed_at: i64,
}

pub async fn changes(db: &SqlitePool, instance_id: i64, feature: &str) -> Result<Vec<ChangeRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT object, field, before_json, after_json, changed_at FROM arr_change
         WHERE instance_id = ? AND feature = ? ORDER BY object, field",
    )
    .bind(instance_id)
    .bind(feature)
    .fetch_all(db)
    .await
}

/// Record a change. A field changed twice keeps its first `before`: that is what was the user's.
#[allow(clippy::too_many_arguments)]
pub async fn record_change(
    db: &SqlitePool,
    instance_id: i64,
    object: &str,
    field: &str,
    feature: &str,
    before_json: &str,
    after_json: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_change (instance_id, object, field, feature, before_json, after_json, changed_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, object, field) DO UPDATE SET after_json = excluded.after_json,
           changed_at = excluded.changed_at",
    )
    .bind(instance_id)
    .bind(object)
    .bind(field)
    .bind(feature)
    .bind(before_json)
    .bind(after_json)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn forget_change(db: &SqlitePool, instance_id: i64, object: &str, field: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM arr_change WHERE instance_id = ? AND object = ? AND field = ?")
        .bind(instance_id)
        .bind(object)
        .bind(field)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct FormatsState {
    pub last_applied_at: Option<i64>,
    pub last_result: Option<String>,
    pub last_error: Option<String>,
}

pub async fn formats_state(db: &SqlitePool, instance_id: i64) -> Result<FormatsState, sqlx::Error> {
    Ok(sqlx::query_as("SELECT last_applied_at, last_result, last_error FROM arr_formats WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await?
        .unwrap_or_default())
}

/// A successful apply: what it did, and no error.
pub async fn formats_applied(db: &SqlitePool, instance_id: i64, result: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_formats (instance_id, last_applied_at, last_result, last_error, updated_at)
         VALUES (?, ?, ?, NULL, ?)
         ON CONFLICT (instance_id) DO UPDATE SET last_applied_at = excluded.last_applied_at,
           last_result = excluded.last_result, last_error = NULL, updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(now)
    .bind(result)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn formats_failed(db: &SqlitePool, instance_id: i64, error: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_formats (instance_id, last_error, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET last_error = excluded.last_error, updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(error)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct DelayState {
    pub last_applied_at: Option<i64>,
    pub last_error: Option<String>,
}

pub async fn delay_state(db: &SqlitePool, instance_id: i64) -> Result<DelayState, sqlx::Error> {
    Ok(sqlx::query_as("SELECT last_applied_at, last_error FROM arr_delay WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await?
        .unwrap_or_default())
}

/// A write that worked, or found nothing to write (`wrote` false): either way, no error any more.
pub async fn delay_applied(db: &SqlitePool, instance_id: i64, wrote: bool, now: i64) -> Result<(), sqlx::Error> {
    let at = wrote.then_some(now);
    sqlx::query(
        "INSERT INTO arr_delay (instance_id, last_applied_at, last_error, updated_at) VALUES (?, ?, NULL, ?)
         ON CONFLICT (instance_id) DO UPDATE SET
           last_applied_at = COALESCE(excluded.last_applied_at, last_applied_at),
           last_error = NULL, updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(at)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delay_failed(db: &SqlitePool, instance_id: i64, error: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_delay (instance_id, last_error, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET last_error = excluded.last_error, updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(error)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// `(quality profile id, tags JSON, series type, items)` of the instance, for working out which profiles' items
/// want which languages.
pub async fn profile_tag_counts(
    db: &SqlitePool,
    instance_id: i64,
) -> Result<Vec<(i64, String, Option<String>, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT quality_profile_id, tags_json, series_type, COUNT(*) FROM item WHERE instance_id = ? AND quality_profile_id IS NOT NULL
         GROUP BY quality_profile_id, tags_json, series_type",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct HealthRow {
    pub items_json: String,
    pub fetched_at: Option<i64>,
    pub last_error: Option<String>,
    pub changed_at: Option<i64>,
}

pub async fn health(db: &SqlitePool, instance_id: i64) -> Result<Option<HealthRow>, sqlx::Error> {
    sqlx::query_as("SELECT items_json, fetched_at, last_error, changed_at FROM arr_health WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await
}

/// Store a fresh list; true when it differs from the stored one.
pub async fn put_health(db: &SqlitePool, instance_id: i64, items_json: &str, now: i64) -> Result<bool, sqlx::Error> {
    let before = health(db, instance_id).await?;
    let changed = before.as_ref().is_none_or(|b| b.items_json != items_json);
    sqlx::query(
        "INSERT INTO arr_health (instance_id, items_json, fetched_at, last_error, changed_at) VALUES (?, ?, ?, NULL, ?)
         ON CONFLICT (instance_id) DO UPDATE SET items_json = excluded.items_json, fetched_at = excluded.fetched_at,
           last_error = NULL, changed_at = CASE WHEN ? THEN excluded.changed_at ELSE arr_health.changed_at END",
    )
    .bind(instance_id)
    .bind(items_json)
    .bind(now)
    .bind(now)
    .bind(changed)
    .execute(db)
    .await?;
    Ok(changed)
}

/// A failed read keeps the last list.
pub async fn health_failed(db: &SqlitePool, instance_id: i64, error: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_health (instance_id, last_error) VALUES (?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET last_error = excluded.last_error",
    )
    .bind(instance_id)
    .bind(error)
    .execute(db)
    .await?;
    Ok(())
}
