//! What a person set for a whole movie or series that the *arr does not hold (SPEC §4.4): kept
//! here, never written to the *arr, and laid over every sync.

use std::collections::HashMap;

use sqlx::SqlitePool;

use super::library::ItemRecord;
use crate::hunt::sync::lang_column;
use crate::lang::Lang;
use crate::rules::FileEvidence;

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

/// The season of a language set for a whole title.
pub const WHOLE_TITLE: i64 = -1;

/// Languages set for untagged audio (SPEC §4.4.1), per title and season.
#[derive(Default)]
pub struct Declared(HashMap<(String, i64, i64), Lang>);

impl Declared {
    pub async fn load(db: &SqlitePool, instance_id: i64) -> Result<Self, sqlx::Error> {
        let rows: Vec<(String, i64, i64, String)> =
            sqlx::query_as("SELECT kind, arr_id, season, lang FROM title_audio WHERE instance_id = ?")
                .bind(instance_id)
                .fetch_all(db)
                .await?;
        Ok(Self(rows.into_iter().filter_map(|(k, a, s, l)| Some(((k, a, s), Lang::parse(&l)?))).collect()))
    }

    /// The language in force for a title's season: the season's own, else the title's.
    fn of(&self, kind: &str, arr_id: i64, season: Option<i64>) -> Option<Lang> {
        let at = |s: i64| self.0.get(&(kind.to_owned(), arr_id, s)).copied();
        season.and_then(at).or_else(|| at(WHOLE_TITLE))
    }

    /// The item's file and audio columns with the language in force, when that changes them.
    pub fn lay_over(&self, it: &ItemRecord) -> Option<(Option<String>, String)> {
        if self.0.is_empty() {
            return None;
        }
        let kind = title_kind(it.kind);
        let arr_id = it.series_arr_id.filter(|_| kind == "series").unwrap_or(it.arr_id);
        let lang = self.of(kind, arr_id, it.season)?;
        let mut file: FileEvidence = serde_json::from_str(it.file_json.as_deref()?).ok()?;
        file.declare_audio(Some(lang));
        Some((serde_json::to_string(&file).ok(), lang_column(&file.audio_langs())))
    }
}

/// A title or one season of it, by the *arr's ids.
#[derive(Debug, Clone, Copy)]
pub struct AudioScope<'a> {
    pub instance_id: i64,
    /// `movie` or `series`.
    pub kind: &'a str,
    pub arr_id: i64,
    /// `None`: the whole title.
    pub season: Option<i64>,
}

/// The language set for untagged audio of exactly this scope.
pub async fn declared_audio(db: &SqlitePool, s: AudioScope<'_>) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT lang FROM title_audio WHERE instance_id = ? AND kind = ? AND arr_id = ? AND season = ?")
        .bind(s.instance_id)
        .bind(s.kind)
        .bind(s.arr_id)
        .bind(s.season.unwrap_or(WHOLE_TITLE))
        .fetch_optional(db)
        .await
}

/// Set (`Some`) or clear (`None`) the language of a title's or season's untagged audio and give the
/// stored files the language in force at once. Returns the items whose file changed; `None` when the
/// title has no items here.
pub async fn declare_audio(
    db: &SqlitePool,
    s: AudioScope<'_>,
    lang: Option<Lang>,
    now: i64,
) -> Result<Option<Vec<i64>>, sqlx::Error> {
    let season = s.season.unwrap_or(WHOLE_TITLE);
    let mut tx = super::begin_write(db).await?;
    let items: Vec<(i64, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT id, season, file_json FROM item
         WHERE instance_id = ?1 AND ((?2 = 'movie' AND kind = 'movie' AND arr_id = ?3)
                                  OR (?2 = 'series' AND kind = 'episode' AND series_arr_id = ?3))
           AND (?4 = -1 OR season = ?4)",
    )
    .bind(s.instance_id)
    .bind(s.kind)
    .bind(s.arr_id)
    .bind(season)
    .fetch_all(&mut *tx)
    .await?;
    if items.is_empty() {
        return Ok(None);
    }
    match lang {
        Some(l) => {
            sqlx::query(
                "INSERT INTO title_audio (instance_id, kind, arr_id, season, lang, updated_at) VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (instance_id, kind, arr_id, season)
                 DO UPDATE SET lang = excluded.lang, updated_at = excluded.updated_at",
            )
            .bind(s.instance_id)
            .bind(s.kind)
            .bind(s.arr_id)
            .bind(season)
            .bind(l.to_string())
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM title_audio WHERE instance_id = ? AND kind = ? AND arr_id = ? AND season = ?")
                .bind(s.instance_id)
                .bind(s.kind)
                .bind(s.arr_id)
                .bind(season)
                .execute(&mut *tx)
                .await?;
        }
    }
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT season, lang FROM title_audio WHERE instance_id = ? AND kind = ? AND arr_id = ?")
            .bind(s.instance_id)
            .bind(s.kind)
            .bind(s.arr_id)
            .fetch_all(&mut *tx)
            .await?;
    let in_force = Declared(
        rows.into_iter().filter_map(|(n, l)| Some(((s.kind.to_owned(), s.arr_id, n), Lang::parse(&l)?))).collect(),
    );
    let mut changed = Vec::new();
    for (id, season, json) in items {
        let Some(before) = json.as_deref().and_then(|j| serde_json::from_str::<FileEvidence>(j).ok()) else { continue };
        let mut file = before.clone();
        file.declare_audio(in_force.of(s.kind, s.arr_id, season));
        if file == before {
            continue;
        }
        sqlx::query("UPDATE item SET file_json = ?, audio_langs = ? WHERE id = ?")
            .bind(serde_json::to_string(&file).map_err(|e| sqlx::Error::Encode(e.into()))?)
            .bind(lang_column(&file.audio_langs()))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        changed.push(id);
    }
    tx.commit().await?;
    Ok(Some(changed))
}

/// Every language set for untagged audio: (instance id, kind, arr id, season, language), for the
/// configuration export.
pub async fn list_declared(db: &SqlitePool) -> Result<Vec<(i64, String, i64, i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, kind, arr_id, season, lang FROM title_audio ORDER BY instance_id, kind, arr_id, season",
    )
    .fetch_all(db)
    .await
}
