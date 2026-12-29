//! Instances, targets, assignments, items, findings, checkpoints.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqliteExecutor, SqlitePool};

use super::Bulk;
use super::outcomes::Cause;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct InstanceRow {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub api_key_enc: Vec<u8>,
    pub allow_http: bool,
    pub enabled: bool,
    pub settings_json: String,
    pub paused_reason: Option<String>,
    pub version: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// With `paused_reason = auth_failed`: when the key is tried again (`None`: at once).
    pub auth_retry_at: Option<i64>,
}

pub fn api_key_aad(instance_id: i64) -> Vec<u8> {
    format!("instance:{instance_id}:api_key").into_bytes()
}

const INSTANCE_COLS: &str = "id, kind, name, base_url, api_key_enc, allow_http, enabled, settings_json, \
                             paused_reason, version, created_at, updated_at, auth_retry_at";

pub async fn list_instances(db: &SqlitePool) -> Result<Vec<InstanceRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {INSTANCE_COLS} FROM instance ORDER BY name")))
        .fetch_all(db)
        .await
}

pub async fn get_instance(db: impl SqliteExecutor<'_>, id: i64) -> Result<Option<InstanceRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {INSTANCE_COLS} FROM instance WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub struct NewInstance<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub base_url: &'a str,
    pub allow_http: bool,
    pub enabled: bool,
    pub settings_json: &'a str,
}

/// The most instances an install holds: what a configuration restore takes, so every export of
/// this install restores.
pub const MAX_INSTANCES: i64 = 50;
/// The most targets an install holds, for the same reason.
pub const MAX_TARGETS: i64 = 200;

/// How many instances and targets there are.
pub async fn counts(db: &SqlitePool) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as("SELECT (SELECT COUNT(*) FROM instance), (SELECT COUNT(*) FROM target)").fetch_one(db).await
}

/// Insert an instance and encrypt its API key under the new row's id, atomically. `None` when
/// the name is taken or [`MAX_INSTANCES`] are there (checked in the same statement, so two at
/// once cannot pass it together).
pub async fn insert_instance(
    db: &SqlitePool,
    new: &NewInstance<'_>,
    encrypt: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let res = sqlx::query(
        "INSERT INTO instance (kind, name, base_url, api_key_enc, allow_http, enabled, settings_json, created_at, updated_at)
         SELECT ?, ?, ?, x'', ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM instance) < ?
         ON CONFLICT (name) DO NOTHING",
    )
    .bind(new.kind)
    .bind(new.name)
    .bind(new.base_url)
    .bind(new.allow_http)
    .bind(new.enabled)
    .bind(new.settings_json)
    .bind(now)
    .bind(now)
    .bind(MAX_INSTANCES)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 0 {
        return Ok(None);
    }
    let id = res.last_insert_rowid();
    sqlx::query("UPDATE instance SET api_key_enc = ? WHERE id = ?")
        .bind(encrypt(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Overwrite the editable fields. Returns false if the new name is taken.
pub async fn update_instance(db: impl SqliteExecutor<'_>, row: &InstanceRow, now: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE instance SET name = ?, base_url = ?, api_key_enc = ?, allow_http = ?, enabled = ?,
                settings_json = ?, paused_reason = ?, updated_at = ?,
                auth_retries = CASE WHEN ? = 'auth_failed' THEN auth_retries ELSE 0 END,
                auth_retry_at = CASE WHEN ? = 'auth_failed' THEN auth_retry_at ELSE NULL END
         WHERE id = ? AND NOT EXISTS (SELECT 1 FROM instance WHERE name = ? AND id <> ?)",
    )
    .bind(&row.name)
    .bind(&row.base_url)
    .bind(&row.api_key_enc)
    .bind(row.allow_http)
    .bind(row.enabled)
    .bind(&row.settings_json)
    .bind(&row.paused_reason)
    .bind(now)
    .bind(&row.paused_reason)
    .bind(&row.paused_reason)
    .bind(row.id)
    .bind(&row.name)
    .bind(row.id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Pause or resume by hand. Any change clears the key retry: a pause by hand is never retried, and
/// a resume starts the count again.
pub async fn set_paused(db: &SqlitePool, id: i64, reason: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE instance SET paused_reason = ?, auth_retries = 0, auth_retry_at = NULL WHERE id = ?")
        .bind(reason)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// The next key retry after `retries` refusals in a row: 1 h, 6 h, then 24 h.
pub fn auth_retry_step(retries: i64) -> i64 {
    match retries {
        ..=1 => 3600,
        2 => 21_600,
        _ => 86_400,
    }
}

/// The *arr refused the key: pause with `auth_failed` and set the next retry. A pause by hand is
/// left as it is. True when this paused a running instance (not one paused for the key already).
pub async fn pause_for_auth(db: &SqlitePool, id: i64, now: i64) -> Result<bool, sqlx::Error> {
    let before: Option<Option<String>> =
        sqlx::query_scalar("SELECT paused_reason FROM instance WHERE id = ?").bind(id).fetch_optional(db).await?;
    let Some(before) = before else { return Ok(false) };
    if before.as_deref() == Some("user") {
        return Ok(false);
    }
    let retries: i64 = sqlx::query_scalar(
        "UPDATE instance SET paused_reason = 'auth_failed', auth_retries = auth_retries + 1
         WHERE id = ? AND (paused_reason IS NULL OR paused_reason = 'auth_failed') RETURNING auth_retries",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .unwrap_or(0);
    if retries == 0 {
        return Ok(false);
    }
    sqlx::query("UPDATE instance SET auth_retry_at = ? WHERE id = ? AND paused_reason = 'auth_failed'")
        .bind(now + auth_retry_step(retries))
        .bind(id)
        .execute(db)
        .await?;
    Ok(before.is_none())
}

/// A key retry did not get an answer that says anything about the key (unreachable, a timeout):
/// try again in an hour, without taking the next step.
pub async fn auth_retry_later(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE instance SET auth_retry_at = ? WHERE id = ? AND paused_reason = 'auth_failed'")
        .bind(now + 3600)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// A key retry was answered: lift the `auth_failed` pause (never a pause by hand). True if it did.
pub async fn resume_after_auth_retry(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE instance SET paused_reason = NULL, auth_retries = 0, auth_retry_at = NULL
         WHERE id = ? AND paused_reason = 'auth_failed'",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Whether it was another version before.
pub async fn set_version(db: &SqlitePool, id: i64, version: &str) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("UPDATE instance SET version = ?1 WHERE id = ?2 AND version IS NOT ?1")
        .bind(version)
        .bind(id)
        .execute(db)
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Delete an instance with everything of it. The tables that grow with its library or its age go
/// first, in batches: the instance row alone cascaded through all of them in one statement.
pub async fn delete_instance(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    for sql in [
        "DELETE FROM item WHERE id IN (SELECT id FROM item WHERE instance_id = ? LIMIT ?)",
        "DELETE FROM media_title WHERE id IN (SELECT id FROM media_title WHERE instance_id = ? LIMIT ?)",
        "DELETE FROM hunt WHERE id IN (SELECT id FROM hunt WHERE instance_id = ? LIMIT ?)",
        "DELETE FROM queue_action WHERE id IN (SELECT id FROM queue_action WHERE instance_id = ? LIMIT ?)",
    ] {
        super::delete_batched(db, sql, |q| q.bind(id)).await?;
    }
    let res = sqlx::query("DELETE FROM instance WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
}

// --- targets -----------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TargetRow {
    pub id: i64,
    pub name: String,
    pub definition_json: String,
    pub updated_at: i64,
}

pub async fn list_targets(db: impl SqliteExecutor<'_>) -> Result<Vec<TargetRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, definition_json, updated_at FROM target ORDER BY name").fetch_all(db).await
}

pub async fn get_target(db: impl SqliteExecutor<'_>, id: i64) -> Result<Option<TargetRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, definition_json, updated_at FROM target WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Adds a target; `None` when the name is taken or [`MAX_TARGETS`] are there.
pub async fn insert_target(
    db: impl SqliteExecutor<'_>,
    name: &str,
    json: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO target (name, definition_json, updated_at)
         SELECT ?, ?, ? WHERE (SELECT COUNT(*) FROM target) < ? ON CONFLICT (name) DO NOTHING",
    )
    .bind(name)
    .bind(json)
    .bind(now)
    .bind(MAX_TARGETS)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

/// A target of an imported preset: the name it asked for, the name it got, the row.
pub struct Imported {
    pub id: i64,
    pub name: String,
}

/// Adds the targets in one transaction, each under its own name or, when that is taken (by a stored
/// target or an earlier one of the batch), "name (2)", "name (3)"…. `None` when they do not all fit
/// under [`MAX_TARGETS`]; nothing is written then.
pub async fn insert_targets(
    db: &SqlitePool,
    defs: &[(String, String)],
    now: i64,
) -> Result<Option<Vec<Imported>>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let have: Vec<String> = sqlx::query_scalar("SELECT name FROM target").fetch_all(&mut *tx).await?;
    if i64::try_from(have.len() + defs.len()).map_or(true, |n| n > MAX_TARGETS) {
        return Ok(None);
    }
    let mut taken: std::collections::HashSet<String> = have.iter().map(|n| n.to_lowercase()).collect();
    let mut out = Vec::with_capacity(defs.len());
    for (name, json) in defs {
        let name = free_name(name, &taken);
        taken.insert(name.to_lowercase());
        let id: i64 =
            sqlx::query_scalar("INSERT INTO target (name, definition_json, updated_at) VALUES (?, ?, ?) RETURNING id")
                .bind(&name)
                .bind(json)
                .bind(now)
                .fetch_one(&mut *tx)
                .await?;
        out.push(Imported { id, name });
    }
    tx.commit().await?;
    Ok(Some(out))
}

/// `name`, or the first "name (n)" (n from 2) that is not in `taken` (lower case), cut so the whole
/// stays within [`crate::rules::NAME_MAX`] characters.
fn free_name(name: &str, taken: &std::collections::HashSet<String>) -> String {
    if !taken.contains(&name.to_lowercase()) {
        return name.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let room = crate::rules::NAME_MAX - suffix.chars().count();
            format!("{}{suffix}", name.chars().take(room).collect::<String>().trim_end())
        })
        .find(|c| !taken.contains(&c.to_lowercase()))
        .unwrap_or_default()
}

pub enum Update {
    Done,
    NotFound,
    NameTaken,
}

pub async fn update_target(db: &SqlitePool, id: i64, name: &str, json: &str, now: i64) -> Result<Update, sqlx::Error> {
    update_target_in(&mut *db.acquire().await?, id, name, json, now).await
}

/// [`update_target`] on the caller's connection (a restore's transaction).
pub async fn update_target_in(
    conn: &mut SqliteConnection,
    id: i64,
    name: &str,
    json: &str,
    now: i64,
) -> Result<Update, sqlx::Error> {
    if get_target(&mut *conn, id).await?.is_none() {
        return Ok(Update::NotFound);
    }
    let res = sqlx::query(
        "UPDATE target SET name = ?, definition_json = ?, updated_at = ?
         WHERE id = ? AND NOT EXISTS (SELECT 1 FROM target WHERE name = ? AND id <> ?)",
    )
    .bind(name)
    .bind(json)
    .bind(now)
    .bind(id)
    .bind(name)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(if res.rows_affected() == 1 { Update::Done } else { Update::NameTaken })
}

/// Instances whose assignments reference the target.
pub async fn target_users(db: impl SqliteExecutor<'_>, target_id: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT DISTINCT instance_id FROM assignment WHERE target_id = ?")
        .bind(target_id)
        .fetch_all(db)
        .await
}

pub async fn delete_target(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM target WHERE id = ?").bind(id).execute(db).await?;
    Ok(res.rows_affected() > 0)
}

// --- assignments -----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct AssignmentRow {
    pub arr_tag_id: Option<i64>,
    /// `standard`, `daily` or `anime`; `None` applies to every series type.
    pub series_type: Option<String>,
    pub target_id: Option<i64>,
}

pub async fn assignments(db: &SqlitePool, instance_id: i64) -> Result<Vec<AssignmentRow>, sqlx::Error> {
    sqlx::query_as("SELECT arr_tag_id, series_type, target_id FROM assignment WHERE instance_id = ? ORDER BY position")
        .bind(instance_id)
        .fetch_all(db)
        .await
}

pub async fn set_assignments(db: &SqlitePool, instance_id: i64, rows: &[AssignmentRow]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    set_assignments_in(&mut tx, instance_id, rows).await?;
    tx.commit().await
}

/// [`set_assignments`] inside the caller's transaction.
pub async fn set_assignments_in(
    tx: &mut SqliteConnection,
    instance_id: i64,
    rows: &[AssignmentRow],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM assignment WHERE instance_id = ?").bind(instance_id).execute(&mut *tx).await?;
    for (position, row) in rows.iter().enumerate() {
        sqlx::query(
            "INSERT INTO assignment (instance_id, position, arr_tag_id, series_type, target_id) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(instance_id)
        .bind(position as i64)
        .bind(row.arr_tag_id)
        .bind(&row.series_type)
        .bind(row.target_id)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

// --- items -----------------------------------------------------------------------

/// One synced movie or episode, ready to upsert.
#[derive(Debug, Clone, Default)]
pub struct ItemRecord {
    pub kind: &'static str,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// An episode's number across the series (anime), when the *arr has one.
    pub absolute_episode: Option<i64>,
    /// The seasons and episodes the *arr may search an episode by, when not only its own.
    pub search_numbers: Vec<(i64, i64)>,
    pub title: String,
    pub episode_title: Option<String>,
    pub year: Option<i64>,
    pub sort_title: String,
    pub monitored: bool,
    pub available: bool,
    pub quality_profile_id: Option<i64>,
    pub original_lang: Option<String>,
    pub original_lang_raw: Option<String>,
    pub tags: Vec<i64>,
    /// Sonarr's type of the episode's series (`standard`, `daily`, `anime`).
    pub series_type: Option<String>,
    pub file_json: Option<String>,
    pub poster_path: Option<String>,
    pub added_at: Option<i64>,
    pub air_date: Option<i64>,
    /// Minutes of the movie or episode, when the *arr knows them.
    pub runtime: Option<i64>,
    /// Releases of the episode's series may number it differently (`Series::renumbered`).
    pub renumbered: bool,
    pub audio_langs: String,
    pub sub_langs: String,
    pub quality_name: Option<String>,
    /// TMDB / TVDB / IMDb ids of the movie, or of the episode's series.
    pub ext: ExtIds,
}

/// The external ids that tell a title across its removal and re-adding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtIds {
    pub tmdb: Option<i64>,
    pub tvdb: Option<i64>,
    pub imdb: Option<String>,
}

impl ExtIds {
    /// From what the *arr lists; an id that does not look like one is dropped.
    pub fn new(tmdb: Option<i64>, tvdb: Option<i64>, imdb: Option<&str>) -> Self {
        let imdb = imdb
            .filter(|s| {
                s.len() >= 3 && s.len() <= 12 && s.starts_with("tt") && s[2..].bytes().all(|b| b.is_ascii_digit())
            })
            .map(str::to_owned);
        Self { tmdb: tmdb.filter(|&i| i > 0), tvdb: tvdb.filter(|&i| i > 0), imdb }
    }
}

pub struct ExistingFile {
    pub arr_id: i64,
    pub file_json: Option<String>,
}

/// The stored file evidence per arr id, to reuse cached extrafile results.
pub async fn existing_files(db: &SqlitePool, instance_id: i64, kind: &str) -> Result<Vec<ExistingFile>, sqlx::Error> {
    let rows: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT arr_id, file_json FROM item WHERE instance_id = ? AND kind = ?")
            .bind(instance_id)
            .bind(kind)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().map(|(arr_id, file_json)| ExistingFile { arr_id, file_json }).collect())
}

/// [`existing_files`] of these movies only.
pub async fn existing_movie_files(
    db: &SqlitePool,
    instance_id: i64,
    movies: &[i64],
) -> Result<Vec<ExistingFile>, sqlx::Error> {
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT arr_id, file_json FROM item
         WHERE instance_id = ? AND kind = 'movie' AND arr_id IN (SELECT value FROM json_each(?))",
    )
    .bind(instance_id)
    .bind(serde_json::to_string(movies).unwrap_or_else(|_| "[]".into()))
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(arr_id, file_json)| ExistingFile { arr_id, file_json }).collect())
}

/// [`existing_files`] of one series' episodes.
pub async fn existing_series_files(
    db: &SqlitePool,
    instance_id: i64,
    series: i64,
) -> Result<Vec<ExistingFile>, sqlx::Error> {
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT arr_id, file_json FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ?",
    )
    .bind(instance_id)
    .bind(series)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(arr_id, file_json)| ExistingFile { arr_id, file_json }).collect())
}

/// The movies and series (by *arr id) whose rows a library write inserted, changed or deleted.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ItemChanges {
    pub movies: HashSet<i64>,
    pub series: HashSet<i64>,
}

impl ItemChanges {
    fn add_item(&mut self, kind: &str, arr_id: i64, series_arr_id: Option<i64>) {
        match (kind, series_arr_id) {
            ("movie", _) => self.add("movie", arr_id),
            (_, Some(s)) => self.add("series", s),
            _ => {}
        }
    }

    /// A movie or series (`kind` as `media_title` has it) by its *arr id.
    pub(crate) fn add(&mut self, kind: &str, arr_id: i64) {
        match kind {
            "movie" => self.movies.insert(arr_id),
            _ => self.series.insert(arr_id),
        };
    }

    pub fn extend(&mut self, other: ItemChanges) {
        self.movies.extend(other.movies);
        self.series.extend(other.series);
    }

    pub fn is_empty(&self) -> bool {
        self.movies.is_empty() && self.series.is_empty()
    }
}

/// Replace the instance's library with `items`. Items not in `items` are
/// deleted, except episodes of `keep_series` (series whose fetch failed this
/// time and must not lose their rows). A library is too large for one
/// transaction, so readers see the rows change batch by batch. Rows that read
/// the same as stored are left alone: the hourly sync rewrote all of them, in
/// a large library tens of MB of WAL that each checkpoint then copied for
/// seconds, and the release filter re-read the whole library after it.
pub async fn replace_items(
    db: &SqlitePool,
    instance_id: i64,
    items: &[ItemRecord],
    keep_series: &[i64],
    now: i64,
) -> Result<ItemChanges, sqlx::Error> {
    let stored: Vec<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, kind, arr_id, series_arr_id FROM item WHERE instance_id = ?")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    let seen: HashSet<(&str, i64)> = items.iter().map(|it| (it.kind, it.arr_id)).collect();
    let keep: HashSet<i64> = keep_series.iter().copied().collect();
    let gone: Vec<(i64, String, i64, Option<i64>)> = stored
        .into_iter()
        .filter(|(_, kind, arr_id, series)| {
            !(seen.contains(&(kind.as_str(), *arr_id))
                || (kind == "episode" && series.is_some_and(|s| keep.contains(&s))))
        })
        .collect();
    // What the removed items had is kept first, so that a title which is back in this very answer
    // (removed and added again, with new ids) gets it back from `upsert` below.
    ghost_items(db, &gone.iter().map(|g| g.0).collect::<Vec<_>>(), now).await?;
    let mut changes = ItemChanges::default();
    let mut bulk = Bulk::new(db);
    for (id, kind, arr_id, series) in gone {
        sqlx::query("DELETE FROM item WHERE id = ?").bind(id).execute(bulk.conn().await?).await?;
        changes.add_item(&kind, arr_id, series);
    }
    bulk.commit().await?;
    changes.extend(upsert(db, instance_id, items, now).await?);
    Ok(changes)
}

/// Insert or update items without touching others (incremental refetch).
pub async fn upsert_items(
    db: &SqlitePool,
    instance_id: i64,
    items: &[ItemRecord],
    now: i64,
) -> Result<(), sqlx::Error> {
    upsert(db, instance_id, items, now).await.map(drop)
}

/// Remove one movie, or the episodes of `series` not in `keep` (refetch saw them gone).
pub async fn delete_movie(db: &SqlitePool, instance_id: i64, arr_id: i64) -> Result<(), sqlx::Error> {
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM item WHERE instance_id = ? AND kind = 'movie' AND arr_id = ?")
            .bind(instance_id)
            .bind(arr_id)
            .fetch_all(db)
            .await?;
    ghost_items(db, &ids, crate::now()).await?;
    sqlx::query("DELETE FROM item WHERE instance_id = ? AND kind = 'movie' AND arr_id = ?")
        .bind(instance_id)
        .bind(arr_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete_series_except(
    db: &SqlitePool,
    instance_id: i64,
    series: i64,
    keep: &[i64],
) -> Result<(), sqlx::Error> {
    let tail = |q: &mut QueryBuilder<Sqlite>| {
        q.push_bind(instance_id).push(" AND series_arr_id = ").push_bind(series);
        if !keep.is_empty() {
            q.push(" AND arr_id NOT IN (");
            let mut sep = q.separated(", ");
            for k in keep {
                sep.push_bind(*k);
            }
            sep.push_unseparated(")");
        }
    };
    let mut ids: QueryBuilder<Sqlite> =
        QueryBuilder::new("SELECT id FROM item WHERE kind = 'episode' AND instance_id = ");
    tail(&mut ids);
    let ids: Vec<i64> = ids.build_query_scalar().fetch_all(db).await?;
    ghost_items(db, &ids, crate::now()).await?;
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("DELETE FROM item WHERE kind = 'episode' AND instance_id = ");
    tail(&mut q);
    q.build().execute(db).await?;
    Ok(())
}

/// Insert new items and update the ones that differ from what is stored; `synced_at` is when the
/// row last changed.
async fn upsert(db: &SqlitePool, instance_id: i64, items: &[ItemRecord], now: i64) -> Result<ItemChanges, sqlx::Error> {
    let mut changes = ItemChanges::default();
    // Languages set here for untagged audio win over the file's silence (db::overrides).
    let declared = super::overrides::Declared::load(db, instance_id).await?;
    let mut bulk = Bulk::new(db);
    for it in items {
        let laid = declared.lay_over(it);
        let (file_json, audio_langs) =
            laid.as_ref().map_or((&it.file_json, &it.audio_langs), |(file, langs)| (file, langs));
        let done = sqlx::query(
            "INSERT INTO item (instance_id, kind, arr_id, series_arr_id, season, episode, title, episode_title, year,
                               sort_title, monitored, available, quality_profile_id, original_lang, original_lang_raw,
                               tags_json, file_json, poster_path, added_at, air_date, audio_langs, sub_langs,
                               quality_name, series_type, tmdb_id, tvdb_id, imdb_id, absolute_episode, search_numbers,
                               runtime, renumbered, synced_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                     -- A language set here wins over the *arr's (db::overrides).
                     COALESCE((SELECT o.original_lang FROM title_original o
                               WHERE o.instance_id = ? AND o.kind = ? AND o.arr_id = ?), ?),
                     ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (instance_id, kind, arr_id) DO UPDATE SET
               series_arr_id = excluded.series_arr_id, season = excluded.season, episode = excluded.episode,
               title = excluded.title, episode_title = excluded.episode_title, year = excluded.year,
               sort_title = excluded.sort_title, monitored = excluded.monitored, available = excluded.available,
               quality_profile_id = excluded.quality_profile_id, original_lang = excluded.original_lang,
               original_lang_raw = excluded.original_lang_raw, tags_json = excluded.tags_json,
               file_json = excluded.file_json, poster_path = excluded.poster_path, added_at = excluded.added_at,
               air_date = excluded.air_date, audio_langs = excluded.audio_langs, sub_langs = excluded.sub_langs,
               quality_name = excluded.quality_name, series_type = excluded.series_type,
               tmdb_id = excluded.tmdb_id, tvdb_id = excluded.tvdb_id, imdb_id = excluded.imdb_id,
               absolute_episode = excluded.absolute_episode, search_numbers = excluded.search_numbers,
               runtime = excluded.runtime, renumbered = excluded.renumbered, synced_at = excluded.synced_at
             WHERE (item.series_arr_id, item.season, item.episode, item.title, item.episode_title, item.year,
                    item.sort_title, item.monitored, item.available, item.quality_profile_id, item.original_lang,
                    item.original_lang_raw, item.tags_json, item.file_json, item.poster_path, item.added_at,
                    item.air_date, item.audio_langs, item.sub_langs, item.quality_name, item.series_type,
                    item.tmdb_id, item.tvdb_id, item.imdb_id, item.absolute_episode, item.search_numbers,
                    item.runtime, item.renumbered)
               IS NOT (excluded.series_arr_id, excluded.season, excluded.episode, excluded.title,
                    excluded.episode_title, excluded.year, excluded.sort_title, excluded.monitored,
                    excluded.available, excluded.quality_profile_id, excluded.original_lang,
                    excluded.original_lang_raw, excluded.tags_json, excluded.file_json, excluded.poster_path,
                    excluded.added_at, excluded.air_date, excluded.audio_langs, excluded.sub_langs,
                    excluded.quality_name, excluded.series_type, excluded.tmdb_id, excluded.tvdb_id,
                    excluded.imdb_id, excluded.absolute_episode, excluded.search_numbers, excluded.runtime,
                    excluded.renumbered)",
        )
        .bind(instance_id)
        .bind(it.kind)
        .bind(it.arr_id)
        .bind(it.series_arr_id)
        .bind(it.season)
        .bind(it.episode)
        .bind(&it.title)
        .bind(&it.episode_title)
        .bind(it.year)
        .bind(&it.sort_title)
        .bind(it.monitored)
        .bind(it.available)
        .bind(it.quality_profile_id)
        .bind(instance_id)
        .bind(super::overrides::title_kind(it.kind))
        .bind(it.series_arr_id.filter(|_| it.kind != "movie").unwrap_or(it.arr_id))
        .bind(&it.original_lang)
        .bind(&it.original_lang_raw)
        .bind(serde_json::to_string(&it.tags).unwrap_or_else(|_| "[]".into()))
        .bind(file_json)
        .bind(&it.poster_path)
        .bind(it.added_at.unwrap_or(0))
        .bind(it.air_date)
        .bind(audio_langs)
        .bind(&it.sub_langs)
        .bind(&it.quality_name)
        .bind(&it.series_type)
        .bind(it.ext.tmdb)
        .bind(it.ext.tvdb)
        .bind(&it.ext.imdb)
        .bind(it.absolute_episode)
        .bind((!it.search_numbers.is_empty()).then(|| serde_json::to_string(&it.search_numbers).unwrap_or_default()))
        .bind(it.runtime)
        .bind(it.renumbered)
        .bind(now)
        .execute(bulk.conn().await?)
        .await?;
        if done.rows_affected() > 0 {
            changes.add_item(it.kind, it.arr_id, it.series_arr_id);
        }
    }
    bulk.commit().await?;
    // A title that was removed and added again gets back what its old items had (below).
    if !items.is_empty() {
        carry_ghosts(db, instance_id, now).await?;
    }
    // Episodes the sync added to an ignored series are ignored with it (SPEC §4.5).
    if !items.is_empty() {
        super::series_ignore::apply(db, instance_id, now).await?;
    }
    Ok(changes)
}

/// How long what a removed item had is kept, in case the title comes back.
const GHOST_TTL: i64 = 30 * 86_400;

/// Items snapshotted per statement.
const GHOST_CHUNK: usize = 500;

/// Keep what the items have that a person or the hunt built up (an ignore, a note, attempts, a
/// waiver, outcome history) before they are deleted, for titles with an external id. One statement
/// per `GHOST_CHUNK` items; the ones with nothing to keep write nothing.
pub async fn ghost_items(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<(), sqlx::Error> {
    for chunk in item_ids.chunks(GHOST_CHUNK) {
        sqlx::query(
            "INSERT INTO item_ghost (instance_id, kind, tmdb_id, tvdb_id, imdb_id, season, episode, removed_at,
                                     state_json)
             SELECT i.instance_id, i.kind, i.tmdb_id, i.tvdb_id, i.imdb_id, i.season, i.episode, ?,
                    json_object(
                      'hunt', json((SELECT json_object('state', h.state, 'attempts', h.attempts,
                                      'last_searched_at', h.last_searched_at, 'cooldown_until', h.cooldown_until,
                                      'ignored_until', h.ignored_until, 'ignore_reason', h.ignore_reason,
                                      'note', h.note, 'exhausted_at', h.exhausted_at, 'looped_at', h.looped_at,
                                      'loop_since', h.loop_since, 'series_ignored', h.series_ignored)
                                    FROM item_hunt h WHERE h.item_id = i.id)),
                      'waiver', json((SELECT json_object('kinds', w.kinds, 'file_key', w.file_key,
                                      'file_kinds', w.file_kinds, 'file_source', w.file_source, 'note', w.note,
                                      'updated_at', w.updated_at)
                                    FROM item_waiver w WHERE w.item_id = i.id)),
                      'outcomes', json((SELECT json_group_array(json_object('target_id', o.target_id,
                                      'kinds', o.kinds, 'opened_at', o.opened_at, 'closed_at', o.closed_at,
                                      'searches', o.searches, 'fixed_by', o.fixed_by))
                                    FROM item_outcome o WHERE o.item_id = i.id)),
                      'grabs', json((SELECT json_group_array(json_object('indexer', g.indexer,
                                      'grabbed_at', g.grabbed_at, 'result', g.result, 'finished_at', g.finished_at,
                                      'release', g.release, 'release_group', g.release_group, 'kinds', g.kinds,
                                      'audio', g.audio, 'download_id', g.download_id, 'upgrade', g.upgrade))
                                    FROM grab g WHERE g.item_id = i.id AND g.result IS NOT NULL)))
             FROM item i
             WHERE i.id IN (SELECT value FROM json_each(?))
               AND (i.tmdb_id IS NOT NULL OR i.tvdb_id IS NOT NULL OR i.imdb_id IS NOT NULL)
               AND (EXISTS (SELECT 1 FROM item_hunt h WHERE h.item_id = i.id
                              AND (h.attempts > 0 OR h.ignored_until IS NOT NULL OR h.note IS NOT NULL
                                   OR h.state IN ('exhausted', 'looping') OR h.series_ignored <> 0))
                    OR EXISTS (SELECT 1 FROM item_waiver w WHERE w.item_id = i.id)
                    OR EXISTS (SELECT 1 FROM item_outcome o WHERE o.item_id = i.id))",
        )
        .bind(now)
        .bind(serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into()))
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Give items that came back what their ghosts kept, then forget the ghosts that were used or are
/// older than `GHOST_TTL`. A ghost costs one indexed lookup, and only while one exists.
async fn carry_ghosts(db: &SqlitePool, instance_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM item_ghost WHERE instance_id = ? AND removed_at < ?")
        .bind(instance_id)
        .bind(now - GHOST_TTL)
        .execute(db)
        .await?;
    type Ghost = (i64, String, Option<i64>, Option<i64>, Option<String>, Option<i64>, Option<i64>, String);
    let ghosts: Vec<Ghost> = sqlx::query_as(
        "SELECT id, kind, tmdb_id, tvdb_id, imdb_id, season, episode, state_json FROM item_ghost
         WHERE instance_id = ? ORDER BY removed_at DESC LIMIT 10000",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await?;
    for (ghost, kind, tmdb, tvdb, imdb, season, episode, state) in ghosts {
        let mut found: Option<i64> = None;
        for (column, value) in
            [("tmdb_id", tmdb.map(Value::from)), ("tvdb_id", tvdb.map(Value::from)), ("imdb_id", imdb.map(Value::from))]
        {
            let Some(value) = value else { continue };
            let sql = format!(
                "SELECT id FROM item WHERE instance_id = ?1 AND {column} = ?2 AND kind = ?3
                   AND (?4 IS NULL OR season = ?4) AND (?5 IS NULL OR episode = ?5) LIMIT 1"
            );
            let q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql)).bind(instance_id);
            let q = match &value {
                Value::Number(n) => q.bind(n.as_i64()),
                other => q.bind(other.as_str().map(str::to_owned)),
            };
            found = q.bind(&kind).bind(season).bind(episode).fetch_optional(db).await?;
            if found.is_some() {
                break;
            }
        }
        let Some(item) = found else { continue };
        let state: Value = serde_json::from_str(&state).unwrap_or(Value::Null);
        carry_state(db, item, &state, now).await?;
        sqlx::query("DELETE FROM item_ghost WHERE id = ?").bind(ghost).execute(db).await?;
    }
    Ok(())
}

/// Write a ghost's state onto the item. An item that has activity of its own is left alone.
async fn carry_state(db: &SqlitePool, item: i64, state: &Value, now: i64) -> Result<(), sqlx::Error> {
    let int = |v: &Value, k: &str| v.get(k).and_then(Value::as_i64);
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let mut tx = super::begin_write(db).await?;
    if let Some(h) = state.get("hunt").filter(|h| h.is_object()) {
        // An in-flight state means nothing for an item that was never searched: it is idle.
        let kept =
            text(h, "state").filter(|s| matches!(s.as_str(), "exhausted" | "looping")).unwrap_or_else(|| "idle".into());
        sqlx::query(
            "INSERT INTO item_hunt (item_id, state, attempts, last_searched_at, cooldown_until, ignored_until,
                                    ignore_reason, note, exhausted_at, looped_at, loop_since, series_ignored,
                                    updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (item_id) DO UPDATE SET state = excluded.state, attempts = excluded.attempts,
               last_searched_at = excluded.last_searched_at, cooldown_until = excluded.cooldown_until,
               ignored_until = excluded.ignored_until, ignore_reason = excluded.ignore_reason,
               note = excluded.note, exhausted_at = excluded.exhausted_at, looped_at = excluded.looped_at,
               loop_since = excluded.loop_since, series_ignored = excluded.series_ignored,
               updated_at = excluded.updated_at
             WHERE item_hunt.state = 'idle' AND item_hunt.attempts = 0 AND item_hunt.ignored_until IS NULL",
        )
        .bind(item)
        .bind(kept)
        .bind(int(h, "attempts").unwrap_or(0))
        .bind(int(h, "last_searched_at"))
        .bind(int(h, "cooldown_until"))
        .bind(int(h, "ignored_until"))
        .bind(text(h, "ignore_reason"))
        .bind(text(h, "note"))
        .bind(int(h, "exhausted_at"))
        .bind(int(h, "looped_at"))
        .bind(int(h, "loop_since"))
        .bind(int(h, "series_ignored").unwrap_or(0))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(w) = state.get("waiver").filter(|w| w.is_object()) {
        sqlx::query(
            "INSERT OR IGNORE INTO item_waiver (item_id, kinds, file_key, file_kinds, file_source, note, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(item)
        .bind(int(w, "kinds").unwrap_or(0))
        .bind(text(w, "file_key"))
        .bind(int(w, "file_kinds").unwrap_or(0))
        .bind(text(w, "file_source"))
        .bind(text(w, "note"))
        .bind(int(w, "updated_at").unwrap_or(now))
        .execute(&mut *tx)
        .await?;
    }
    for o in state.get("outcomes").and_then(Value::as_array).into_iter().flatten() {
        sqlx::query(
            "INSERT OR IGNORE INTO item_outcome (item_id, instance_id, target_id, kinds, opened_at, closed_at, searches,
                                                 fixed_by)
             SELECT ?, instance_id, ?, ?, ?, ?, ?, ? FROM item WHERE id = ?",
        )
        .bind(item)
        .bind(int(o, "target_id"))
        .bind(int(o, "kinds").unwrap_or(0))
        .bind(int(o, "opened_at").unwrap_or(now))
        .bind(int(o, "closed_at"))
        .bind(int(o, "searches").unwrap_or(0))
        .bind(text(o, "fixed_by"))
        .bind(item)
        .execute(&mut *tx)
        .await?;
    }
    for g in state.get("grabs").and_then(Value::as_array).into_iter().flatten() {
        sqlx::query(
            "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at, release, release_group,
                               kinds, audio, download_id, upgrade)
             SELECT instance_id, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? FROM item WHERE id = ?",
        )
        .bind(item)
        .bind(text(g, "indexer").unwrap_or_default())
        .bind(int(g, "grabbed_at").unwrap_or(now))
        .bind(text(g, "result"))
        .bind(int(g, "finished_at"))
        .bind(text(g, "release"))
        .bind(text(g, "release_group"))
        .bind(int(g, "kinds"))
        .bind(text(g, "audio"))
        .bind(text(g, "download_id"))
        .bind(int(g, "upgrade").unwrap_or(0))
        .bind(item)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// What the evaluator reads per item.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EvalRow {
    pub id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub monitored: bool,
    pub available: bool,
    pub quality_profile_id: Option<i64>,
    pub original_lang: Option<String>,
    pub tags_json: String,
    pub series_type: Option<String>,
    pub file_json: Option<String>,
    /// The item's waiver (`db::waivers`): kinds waived for good, and kinds waived while the file
    /// with this key stays.
    pub waiver_kinds: i64,
    pub waiver_file_key: Option<String>,
    pub waiver_file_kinds: i64,
}

/// The columns `EvalRow` reads, from `item i` and `item_waiver w`.
const EVAL_COLUMNS: &str = "SELECT i.id, i.kind, i.arr_id, i.series_arr_id, i.season, i.monitored, i.available, \
    i.quality_profile_id, i.original_lang, i.tags_json, i.series_type, i.file_json, \
    COALESCE(w.kinds, 0) AS waiver_kinds, w.file_key AS waiver_file_key, \
    COALESCE(w.file_kinds, 0) AS waiver_file_kinds \
    FROM item i LEFT JOIN item_waiver w ON w.item_id = i.id";

pub async fn eval_rows(db: &SqlitePool, instance_id: i64) -> Result<Vec<EvalRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{EVAL_COLUMNS} WHERE i.instance_id = ?")))
        .bind(instance_id)
        .fetch_all(db)
        .await
}

/// Ids bound per statement when a lookup is by a list of ids.
const ID_CHUNK: usize = 500;

/// The evaluation inputs of just these items.
pub async fn eval_rows_for(db: &SqlitePool, item_ids: &[i64]) -> Result<Vec<EvalRow>, sqlx::Error> {
    let mut out = Vec::with_capacity(item_ids.len());
    for chunk in item_ids.chunks(ID_CHUNK) {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("{EVAL_COLUMNS} WHERE i.id IN ("));
        let mut sep = q.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        out.extend(q.build_query_as::<EvalRow>().fetch_all(db).await?);
    }
    Ok(out)
}

pub struct FindingRecord {
    pub item_id: i64,
    pub target_id: Option<i64>,
    pub status: &'static str,
    pub kinds: u8,
    pub inferred: bool,
    pub blocked_reason: Option<&'static str>,
    pub warnings_json: String,
    /// `unknown` only because the file has no mediaInfo (a rescan may help).
    pub media_info_missing: bool,
    /// Unclear subtitle data alone decides the status (`Trace::subtitles_unclear`).
    pub subs_unclear: bool,
    /// The kinds a waiver took off (`rules::waive`).
    pub waived: u8,
}

/// A finding as stored, to compare with a fresh evaluation.
#[derive(sqlx::FromRow)]
struct StoredFinding {
    item_id: i64,
    target_id: Option<i64>,
    status: String,
    kinds: i64,
    inferred: bool,
    blocked_reason: Option<String>,
    warnings_json: String,
    media_info_missing: bool,
    subs_unclear: bool,
    waived: i64,
}

impl StoredFinding {
    fn same(&self, f: &FindingRecord) -> bool {
        self.target_id == f.target_id
            && self.status == f.status
            && self.kinds == i64::from(f.kinds)
            && self.inferred == f.inferred
            && self.blocked_reason.as_deref() == f.blocked_reason
            && self.warnings_json == f.warnings_json
            && self.media_info_missing == f.media_info_missing
            && self.subs_unclear == f.subs_unclear
            && self.waived == i64::from(f.waived)
    }

    /// What the item needs, or the target judging it, changed (or a block went away): searches that
    /// found nothing before say little about the new need (SPEC §5.4).
    fn need_changed(&self, f: &FindingRecord) -> bool {
        self.target_id != f.target_id
            || self.kinds != i64::from(f.kinds)
            || (self.blocked_reason.is_some() && f.blocked_reason.is_none())
    }
}

/// Make the findings of an instance's items match `findings`; items left out
/// lose theirs. Only rows that differ are written (`evaluated_at` is when a
/// finding last changed): most evaluations follow a refetch of a few items, and
/// rewriting every finding of a large library held the write lock for seconds.
/// Callers hold the instance's lock, so the stored rows stay as read.
pub async fn write_findings(
    db: &SqlitePool,
    instance_id: i64,
    findings: &[FindingRecord],
    now: i64,
    cause: Cause,
) -> Result<(), sqlx::Error> {
    write_findings_in(db, instance_id, None, findings, now, cause).await
}

/// Like [`write_findings`] for only `scope`'s items, just read again: `findings` are theirs, and
/// the findings of every other item stay as they are.
pub async fn write_findings_for(
    db: &SqlitePool,
    instance_id: i64,
    scope: &[i64],
    findings: &[FindingRecord],
    now: i64,
) -> Result<(), sqlx::Error> {
    write_findings_in(db, instance_id, Some(scope), findings, now, Cause::Library).await
}

async fn write_findings_in(
    db: &SqlitePool,
    instance_id: i64,
    scope: Option<&[i64]>,
    findings: &[FindingRecord],
    now: i64,
    cause: Cause,
) -> Result<(), sqlx::Error> {
    const COLS: &str = "SELECT f.item_id, f.target_id, f.status, f.kinds, f.inferred, f.blocked_reason, \
                        f.warnings_json, f.media_info_missing, f.subs_unclear, f.waived FROM finding f JOIN item i ON i.id = f.item_id";
    let stored: Vec<StoredFinding> = match scope {
        None => {
            sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLS} WHERE i.instance_id = ?")))
                .bind(instance_id)
                .fetch_all(db)
                .await?
        }
        Some(ids) => {
            let mut all = Vec::new();
            for chunk in ids.chunks(ID_CHUNK) {
                let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("{COLS} WHERE f.item_id IN ("));
                let mut sep = q.separated(", ");
                for id in chunk {
                    sep.push_bind(*id);
                }
                sep.push_unseparated(")");
                all.extend(q.build_query_as::<StoredFinding>().fetch_all(db).await?);
            }
            all
        }
    };
    let mut stored: HashMap<i64, StoredFinding> = stored.into_iter().map(|s| (s.item_id, s)).collect();
    let mut bulk = Bulk::new(db);
    let mut renewed: Vec<i64> = Vec::new();
    for f in findings {
        match stored.remove(&f.item_id) {
            Some(s) if s.same(f) => continue,
            Some(s) if s.need_changed(f) => renewed.push(f.item_id),
            _ => {}
        }
        sqlx::query(
            "INSERT INTO finding (item_id, target_id, status, kinds, inferred, blocked_reason, warnings_json, evaluated_at,
                                  media_info_missing, subs_unclear, waived)
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM item WHERE id = ?)
             ON CONFLICT (item_id) DO UPDATE SET target_id = excluded.target_id, status = excluded.status,
               kinds = excluded.kinds, inferred = excluded.inferred, blocked_reason = excluded.blocked_reason,
               warnings_json = excluded.warnings_json, evaluated_at = excluded.evaluated_at,
               media_info_missing = excluded.media_info_missing, subs_unclear = excluded.subs_unclear,
               waived = excluded.waived",
        )
        .bind(f.item_id)
        .bind(f.target_id)
        .bind(f.status)
        .bind(f.kinds as i64)
        .bind(f.inferred)
        .bind(f.blocked_reason)
        .bind(&f.warnings_json)
        .bind(now)
        .bind(f.media_info_missing)
        .bind(f.subs_unclear)
        .bind(i64::from(f.waived))
        .bind(f.item_id)
        .execute(bulk.conn().await?)
        .await?;
    }
    for item_id in stored.into_keys() {
        sqlx::query("DELETE FROM finding WHERE item_id = ?").bind(item_id).execute(bulk.conn().await?).await?;
    }
    for chunk in renewed.chunks(ID_CHUNK) {
        sqlx::query(
            "UPDATE item_hunt SET empty_searches = 0
             WHERE empty_searches > 0 AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into()))
        .execute(bulk.conn().await?)
        .await?;
    }
    bulk.commit().await?;
    let mut tx = super::begin_write(db).await?;
    super::outcomes::sync_outcomes(&mut tx, instance_id, scope, now, cause).await?;
    tx.commit().await
}

// --- arr metadata cache & checkpoints --------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct CacheRow {
    pub languages_json: String,
    pub profiles_json: String,
    pub custom_formats_json: String,
    pub tags_json: String,
    pub media_mgmt_json: String,
    /// `ArrIndexer` list (release filter).
    pub indexers_json: String,
    /// `ArrLimits` (release filter).
    pub limits_json: String,
    pub fetched_at: i64,
}

impl CacheRow {
    /// The same *arr metadata, whenever it was read.
    pub fn same_content(&self, other: &CacheRow) -> bool {
        CacheRow { fetched_at: other.fetched_at, ..self.clone() } == *other
    }
}

pub async fn get_cache(db: &SqlitePool, instance_id: i64) -> Result<Option<CacheRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT languages_json, profiles_json, custom_formats_json, tags_json, media_mgmt_json, indexers_json,
                limits_json, fetched_at
         FROM arr_cache WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_optional(db)
    .await
}

pub async fn put_cache(db: &SqlitePool, instance_id: i64, c: &CacheRow) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO arr_cache (instance_id, languages_json, profiles_json, custom_formats_json, tags_json,
                                media_mgmt_json, indexers_json, limits_json, fetched_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET languages_json = excluded.languages_json,
           profiles_json = excluded.profiles_json, custom_formats_json = excluded.custom_formats_json,
           tags_json = excluded.tags_json, media_mgmt_json = excluded.media_mgmt_json,
           indexers_json = excluded.indexers_json, limits_json = excluded.limits_json, fetched_at = excluded.fetched_at",
    )
    .bind(instance_id)
    .bind(&c.languages_json)
    .bind(&c.profiles_json)
    .bind(&c.custom_formats_json)
    .bind(&c.tags_json)
    .bind(&c.media_mgmt_json)
    .bind(&c.indexers_json)
    .bind(&c.limits_json)
    .bind(c.fetched_at)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct CheckpointRow {
    pub history_since: Option<i64>,
    pub last_full_sync_at: Option<i64>,
    pub last_sync_ok: Option<bool>,
    pub last_sync_error: Option<String>,
    pub last_sync_report: Option<String>,
}

pub async fn get_checkpoint(db: &SqlitePool, instance_id: i64) -> Result<CheckpointRow, sqlx::Error> {
    let row = sqlx::query_as(
        "SELECT history_since, last_full_sync_at, last_sync_ok, last_sync_error, last_sync_report
         FROM checkpoint WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_optional(db)
    .await?;
    Ok(row.unwrap_or_default())
}

/// Record a sync attempt. `full_sync_at` and `history_since` only move on success.
pub async fn record_sync(
    db: &SqlitePool,
    instance_id: i64,
    full_sync_at: Option<i64>,
    history_since: Option<i64>,
    ok: bool,
    error: Option<&str>,
    report_json: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, history_since, last_full_sync_at, last_sync_ok, last_sync_error,
                                 last_sync_report)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET
           history_since = COALESCE(excluded.history_since, checkpoint.history_since),
           last_full_sync_at = COALESCE(excluded.last_full_sync_at, checkpoint.last_full_sync_at),
           last_sync_ok = excluded.last_sync_ok, last_sync_error = excluded.last_sync_error,
           last_sync_report = excluded.last_sync_report",
    )
    .bind(instance_id)
    .bind(history_since)
    .bind(full_sync_at)
    .bind(ok)
    .bind(error)
    .bind(report_json)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn item_count(db: &SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM item WHERE instance_id = ?").bind(instance_id).fetch_one(db).await
}

/// Seconds to store as `ignored_until` for "ignore forever".
pub const IGNORE_FOREVER: i64 = i64::MAX / 2;

pub async fn set_ignored(
    db: &SqlitePool,
    item_ids: &[i64],
    until: Option<i64>,
    reason: Option<&str>,
) -> Result<u64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let mut changed = 0;
    for id in item_ids {
        // Ignoring takes back a manual hunt request still waiting in the queue. An ignore of the
        // item's own is no longer the series' to change or lift; an unignore keeps the series mark,
        // so a later sync does not ignore the episode again.
        let res = sqlx::query(
            "INSERT INTO item_hunt (item_id, ignored_until, ignore_reason)
             SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM item WHERE id = ?)
             ON CONFLICT (item_id) DO UPDATE SET ignored_until = excluded.ignored_until,
                                                 ignore_reason = excluded.ignore_reason,
                                                 series_ignored = CASE WHEN excluded.ignored_until IS NOT NULL
                                                                  THEN 0 ELSE item_hunt.series_ignored END,
                                                 state = CASE WHEN excluded.ignored_until IS NOT NULL
                                                               AND item_hunt.state = 'queued'
                                                          THEN 'idle' ELSE item_hunt.state END",
        )
        .bind(id)
        .bind(until)
        .bind(reason)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        changed += res.rows_affected();
    }
    tx.commit().await?;
    Ok(changed)
}

/// A movie's or series' tags, series type and original language, from one of its items.
pub async fn title_tags(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    arr_id: i64,
) -> Result<Option<(String, Option<String>, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT tags_json, series_type, original_lang FROM item
         WHERE instance_id = ?1 AND ((?2 = 'movie' AND kind = 'movie' AND arr_id = ?3)
                                  OR (?2 = 'series' AND kind = 'episode' AND series_arr_id = ?3))
         LIMIT 1",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .fetch_optional(db)
    .await
}

/// A sync held back because the *arr answered with far fewer items than are stored, or with many
/// files gone at once (`held_lost`).
#[derive(Debug, Clone, Copy, Default, sqlx::FromRow)]
pub struct HeldRow {
    pub held_items: Option<i64>,
    pub held_stored: Option<i64>,
    pub held_lost: Option<i64>,
    pub held_confirmed: bool,
}

pub async fn get_held(db: &SqlitePool, instance_id: i64) -> Result<HeldRow, sqlx::Error> {
    let row = sqlx::query_as(
        "SELECT held_items, held_stored, held_lost, held_confirmed FROM checkpoint WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_optional(db)
    .await?;
    Ok(row.unwrap_or_default())
}

/// Remember the held answer: items returned, items stored, and files lost (`None` for a shrunk
/// library). `None` clears it, and the confirmation with it.
pub async fn set_held(
    db: &SqlitePool,
    instance_id: i64,
    held: Option<(i64, i64, Option<i64>)>,
) -> Result<(), sqlx::Error> {
    let (items, stored, lost) = match held {
        Some((items, stored, lost)) => (Some(items), Some(stored), lost),
        None => (None, None, None),
    };
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, held_items, held_stored, held_lost, held_confirmed) VALUES (?, ?, ?, ?, 0)
         ON CONFLICT (instance_id) DO UPDATE SET held_items = excluded.held_items,
           held_stored = excluded.held_stored, held_lost = excluded.held_lost, held_confirmed = 0",
    )
    .bind(instance_id)
    .bind(items)
    .bind(stored)
    .bind(lost)
    .execute(db)
    .await?;
    Ok(())
}

/// Of the instance's stored items that have a file, how many come back without one in `items`
/// (an item missing from the answer altogether is the shrink guard's business); and how many have
/// a file.
pub async fn files_lost(
    db: &SqlitePool,
    instance_id: i64,
    items: &[ItemRecord],
) -> Result<(usize, usize), sqlx::Error> {
    let with: Vec<(String, i64)> =
        sqlx::query_as("SELECT kind, arr_id FROM item WHERE instance_id = ? AND file_json IS NOT NULL")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    let without: HashSet<(&str, i64)> =
        items.iter().filter(|i| i.file_json.is_none()).map(|i| (i.kind, i.arr_id)).collect();
    let lost = with.iter().filter(|(kind, arr_id)| without.contains(&(kind.as_str(), *arr_id))).count();
    Ok((lost, with.len()))
}

/// A person accepted the held answer: the next sync applies it. False when nothing is held.
pub async fn confirm_held(db: &SqlitePool, instance_id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE checkpoint SET held_confirmed = 1 WHERE instance_id = ? AND held_items IS NOT NULL")
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(done.rows_affected() > 0)
}

/// The setup fingerprint of the last full sync, and when it last changed.
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct ConfigRow {
    pub config_print: Option<String>,
    pub config_changed_at: Option<i64>,
    pub rearm_pending: bool,
}

pub async fn get_config(db: &SqlitePool, instance_id: i64) -> Result<ConfigRow, sqlx::Error> {
    let row =
        sqlx::query_as("SELECT config_print, config_changed_at, rearm_pending FROM checkpoint WHERE instance_id = ?")
            .bind(instance_id)
            .fetch_optional(db)
            .await?;
    Ok(row.unwrap_or_default())
}

/// Store the fingerprint. `changed_at` marks a change (and waits for a re-arm when `pending`).
pub async fn set_config(
    db: &SqlitePool,
    instance_id: i64,
    print: &str,
    changed_at: Option<i64>,
    pending: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, config_print, config_changed_at, rearm_pending) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET config_print = excluded.config_print,
           config_changed_at = COALESCE(excluded.config_changed_at, checkpoint.config_changed_at),
           rearm_pending = CASE WHEN excluded.config_changed_at IS NULL THEN checkpoint.rearm_pending
                                ELSE excluded.rearm_pending END",
    )
    .bind(instance_id)
    .bind(print)
    .bind(changed_at)
    .bind(pending)
    .execute(db)
    .await?;
    Ok(())
}

/// A re-arm happened: no change waits for one any more.
pub async fn clear_rearm_pending(db: &SqlitePool, instance_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE checkpoint SET rearm_pending = 0 WHERE instance_id = ? AND rearm_pending <> 0")
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(())
}

/// The download client whose queue is read for the instance (queue-automation §5.10).
pub async fn queue_client(db: &SqlitePool, instance_id: i64) -> Result<Option<i64>, sqlx::Error> {
    Ok(sqlx::query_scalar("SELECT queue_client_id FROM instance WHERE id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await?
        .flatten())
}

/// Link a download client to the instance (`None` unlinks). False when the client does not exist.
pub async fn set_queue_client(db: &SqlitePool, instance_id: i64, client_id: Option<i64>) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE instance SET queue_client_id = ? WHERE id = ?
           AND (? IS NULL OR EXISTS (SELECT 1 FROM download_client WHERE id = ?))",
    )
    .bind(client_id)
    .bind(instance_id)
    .bind(client_id)
    .bind(client_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}
