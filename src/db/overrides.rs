//! What a person set for a whole movie or series that the *arr does not hold (SPEC §4.4): kept
//! here, never written to the *arr, and laid over every sync.

use sqlx::SqlitePool;

use crate::lang::Lang;

/// `movie` or `series`, as `library_title` names them.
pub fn title_kind(item_kind: &str) -> &'static str {
    if item_kind == "movie" { "movie" } else { "series" }
}

/// The original language set for a title, if any.
pub async fn original(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    arr_id: i64,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT original_lang FROM title_original WHERE instance_id = ? AND kind = ? AND arr_id = ?")
        .bind(instance_id)
        .bind(kind)
        .bind(arr_id)
        .fetch_optional(db)
        .await
}

/// Set (`Some`) or clear (`None`) a title's original language, and give its items the language
/// in force at once: the override, or again what the *arr reports. Returns whether the title has
/// items, or is `known` to exist without any (a series Sonarr has listed no episodes of yet): its
/// override then waits for the items a later sync brings.
pub async fn set_original(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    arr_id: i64,
    lang: Option<Lang>,
    known: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let raw: Option<Option<String>> = sqlx::query_scalar(
        "SELECT original_lang_raw FROM item
         WHERE instance_id = ?1 AND ((?2 = 'movie' AND kind = 'movie' AND arr_id = ?3)
                                  OR (?2 = 'series' AND kind = 'episode' AND series_arr_id = ?3))
         LIMIT 1",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .fetch_optional(&mut *tx)
    .await?;
    let raw = match raw {
        Some(raw) => raw,
        None if known => None,
        None => return Ok(false),
    };
    let effective = match lang {
        Some(l) => {
            sqlx::query(
                "INSERT INTO title_original (instance_id, kind, arr_id, original_lang, updated_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (instance_id, kind, arr_id) DO UPDATE SET original_lang = excluded.original_lang,
                                                                       updated_at = excluded.updated_at",
            )
            .bind(instance_id)
            .bind(kind)
            .bind(arr_id)
            .bind(l.to_string())
            .bind(now)
            .execute(&mut *tx)
            .await?;
            Some(l.to_string())
        }
        None => {
            sqlx::query("DELETE FROM title_original WHERE instance_id = ? AND kind = ? AND arr_id = ?")
                .bind(instance_id)
                .bind(kind)
                .bind(arr_id)
                .execute(&mut *tx)
                .await?;
            // What the sync makes of the *arr's value (`hunt::sync::original`).
            raw.as_deref().and_then(Lang::parse).map(|l| l.to_string())
        }
    };
    sqlx::query(
        "UPDATE item SET original_lang = ?4
         WHERE instance_id = ?1 AND ((?2 = 'movie' AND kind = 'movie' AND arr_id = ?3)
                                  OR (?2 = 'series' AND kind = 'episode' AND series_arr_id = ?3))",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .bind(effective)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// How many titles of an instance have their original language set here.
pub async fn original_count(db: &SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM title_original WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_one(db)
        .await
}

/// Every original language set here: (instance id, `movie` or `series`, arr id, language), for the
/// configuration export.
pub async fn list_originals(db: &SqlitePool) -> Result<Vec<(i64, String, i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, kind, arr_id, original_lang FROM title_original ORDER BY instance_id, kind, arr_id",
    )
    .fetch_all(db)
    .await
}
