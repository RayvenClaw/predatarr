//! Discovery storage: settings, rules, candidates, mappings, decisions,
//! runs and id-list metadata (anime-discovery spec §7.2).

use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite, SqliteExecutor, SqlitePool};

use crate::discover::model::Candidate;

// ---- settings --------------------------------------------------------------

pub async fn get_settings(db: &SqlitePool) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT settings_json FROM discovery_settings WHERE id = 1").fetch_optional(db).await
}

pub async fn put_settings(db: impl SqliteExecutor<'_>, json: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO discovery_settings (id, settings_json) VALUES (1, ?)
         ON CONFLICT (id) DO UPDATE SET settings_json = excluded.settings_json",
    )
    .bind(json)
    .execute(db)
    .await?;
    Ok(())
}

// ---- rules -----------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RuleRow {
    pub id: i64,
    pub position: i64,
    pub name: String,
    pub definition_json: String,
    pub updated_at: i64,
}

pub async fn list_rules(db: &SqlitePool) -> Result<Vec<RuleRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, position, name, definition_json, updated_at FROM discovery_rule ORDER BY position, id")
        .fetch_all(db)
        .await
}

pub async fn get_rule(db: &SqlitePool, id: i64) -> Result<Option<RuleRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, position, name, definition_json, updated_at FROM discovery_rule WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn count_rules(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM discovery_rule").fetch_one(db).await
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(d) if d.is_unique_violation())
}

/// None if the name is taken.
pub async fn insert_rule(
    db: &SqlitePool,
    position: i64,
    name: &str,
    json: &str,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    Ok(insert_rule_below(db, position, name, json, now, i64::MAX).await?.ok())
}

/// Why a rule was not stored.
#[derive(Debug, PartialEq, Eq)]
pub enum NotInserted {
    NameTaken,
    /// `max` rules exist already.
    Full,
}

/// Store a rule unless `max` exist: the count is part of the insert, so two saves at once cannot
/// both pass it.
pub async fn insert_rule_below(
    db: &SqlitePool,
    position: i64,
    name: &str,
    json: &str,
    now: i64,
    max: i64,
) -> Result<Result<i64, NotInserted>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO discovery_rule (position, name, definition_json, updated_at)
         SELECT ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM discovery_rule) < ?",
    )
    .bind(position)
    .bind(name)
    .bind(json)
    .bind(now)
    .bind(max)
    .execute(db)
    .await;
    match res {
        Ok(r) if r.rows_affected() == 0 => Ok(Err(NotInserted::Full)),
        Ok(r) => Ok(Ok(r.last_insert_rowid())),
        Err(e) if is_unique_violation(&e) => Ok(Err(NotInserted::NameTaken)),
        Err(e) => Err(e),
    }
}

/// Why `update_rule` changed nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum NotUpdated {
    /// Another rule has the name.
    NameTaken,
    /// The rule is gone (deleted while the change was checked).
    Gone,
}

pub async fn update_rule(
    db: &SqlitePool,
    id: i64,
    position: i64,
    name: &str,
    json: &str,
    now: i64,
) -> Result<Result<(), NotUpdated>, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE discovery_rule SET position = ?, name = ?, definition_json = ?, updated_at = ? WHERE id = ?",
    )
    .bind(position)
    .bind(name)
    .bind(json)
    .bind(now)
    .bind(id)
    .execute(db)
    .await;
    match res {
        Ok(r) if r.rows_affected() == 0 => Ok(Err(NotUpdated::Gone)),
        Ok(_) => Ok(Ok(())),
        Err(e) if is_unique_violation(&e) => Ok(Err(NotUpdated::NameTaken)),
        Err(e) => Err(e),
    }
}

pub async fn delete_rule(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM discovery_rule WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

// ---- candidates ------------------------------------------------------------

pub async fn upsert_candidate(db: &SqlitePool, c: &Candidate, now: i64) -> Result<(), sqlx::Error> {
    let payload = serde_json::to_string(c).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    sqlx::query(
        "INSERT INTO anime_candidate (anilist_id, source, catalog, payload_json, start_key, title, format, first_seen_at, fetched_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET source = excluded.source, catalog = excluded.catalog,
           payload_json = CASE WHEN excluded.catalog = 'movies' AND json_extract(excluded.payload_json, '$.cover_url') IS NULL
                               AND json_extract(anime_candidate.payload_json, '$.cover_url') IS NOT NULL
                          THEN json_set(excluded.payload_json, '$.cover_url', json_extract(anime_candidate.payload_json, '$.cover_url'))
                          ELSE excluded.payload_json END,
           start_key = excluded.start_key, title = excluded.title, format = excluded.format,
           fetched_at = excluded.fetched_at",
    )
    .bind(c.anilist_id)
    .bind(c.source.as_str())
    .bind(c.catalog.as_str())
    .bind(payload)
    .bind(c.start.key())
    .bind(c.title())
    .bind(c.format.as_str())
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Keep the poster found for a film (it is not part of what Wikidata lists, so a refresh must not
/// drop it). False if the candidate is gone.
pub async fn set_cover_url(db: &SqlitePool, id: i64, url: &str) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "UPDATE anime_candidate SET payload_json = json_set(payload_json, '$.cover_url', ?) WHERE anilist_id = ?",
    )
    .bind(url)
    .bind(id)
    .execute(db)
    .await?
    .rows_affected()
        > 0)
}

fn parse_candidates(rows: Vec<(i64, String)>) -> Vec<Candidate> {
    rows.into_iter()
        .filter_map(|(id, json)| match serde_json::from_str(&json) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::error!(anilist_id = id, error = %e, "stored candidate is unreadable");
                None
            }
        })
        .collect()
}

/// Candidates starting after `from_key` (the current window), plus undated ones.
pub async fn candidates_since(db: &SqlitePool, from_key: i64) -> Result<Vec<Candidate>, sqlx::Error> {
    let rows =
        sqlx::query_as("SELECT anilist_id, payload_json FROM anime_candidate WHERE start_key > ? OR start_key = 0")
            .bind(from_key)
            .fetch_all(db)
            .await?;
    Ok(parse_candidates(rows))
}

pub async fn get_candidate(db: &SqlitePool, id: i64) -> Result<Option<Candidate>, sqlx::Error> {
    let rows = sqlx::query_as("SELECT anilist_id, payload_json FROM anime_candidate WHERE anilist_id = ?")
        .bind(id)
        .fetch_all(db)
        .await?;
    Ok(parse_candidates(rows).pop())
}

pub async fn candidates_by_id(db: &SqlitePool, ids: &[i64]) -> Result<Vec<Candidate>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut q =
        QueryBuilder::<Sqlite>::new("SELECT anilist_id, payload_json FROM anime_candidate WHERE anilist_id IN (");
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(id);
    }
    q.push(")");
    Ok(parse_candidates(q.build_query_as().fetch_all(db).await?))
}

// ---- mappings --------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MappingRow {
    pub anilist_id: i64,
    pub tvdb_id: Option<i64>,
    pub tvdb_season: Option<i64>,
    /// Movies only.
    pub tmdb_id: Option<i64>,
    pub via: String,
    pub confidence: String,
    pub detail_json: String,
    pub checked_at: i64,
}

pub async fn mappings(db: &SqlitePool) -> Result<HashMap<i64, MappingRow>, sqlx::Error> {
    let rows: Vec<MappingRow> = sqlx::query_as(
        "SELECT anilist_id, tvdb_id, tvdb_season, tmdb_id, via, confidence, detail_json, checked_at FROM anime_mapping",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.anilist_id, r)).collect())
}

pub async fn get_mapping(db: &SqlitePool, id: i64) -> Result<Option<MappingRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT anilist_id, tvdb_id, tvdb_season, tmdb_id, via, confidence, detail_json, checked_at
         FROM anime_mapping WHERE anilist_id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

pub async fn put_mapping(db: &SqlitePool, row: &MappingRow) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO anime_mapping (anilist_id, tvdb_id, tvdb_season, tmdb_id, via, confidence, detail_json, checked_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET tvdb_id = excluded.tvdb_id, tvdb_season = excluded.tvdb_season,
           tmdb_id = excluded.tmdb_id, via = excluded.via, confidence = excluded.confidence,
           detail_json = excluded.detail_json, checked_at = excluded.checked_at",
    )
    .bind(row.anilist_id)
    .bind(row.tvdb_id)
    .bind(row.tvdb_season)
    .bind(row.tmdb_id)
    .bind(&row.via)
    .bind(&row.confidence)
    .bind(&row.detail_json)
    .bind(row.checked_at)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn manual_mappings(db: &SqlitePool) -> Result<HashMap<i64, (i64, Option<i64>)>, sqlx::Error> {
    let rows: Vec<(i64, i64, Option<i64>)> =
        sqlx::query_as("SELECT anilist_id, tvdb_id, tvdb_season FROM anime_manual_mapping").fetch_all(db).await?;
    Ok(rows.into_iter().map(|(a, t, s)| (a, (t, s))).collect())
}

pub async fn set_manual_mapping(
    db: &SqlitePool,
    id: i64,
    tvdb_id: i64,
    season: Option<i64>,
    by: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO anime_manual_mapping (anilist_id, tvdb_id, tvdb_season, set_by, set_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET tvdb_id = excluded.tvdb_id, tvdb_season = excluded.tvdb_season,
           set_by = excluded.set_by, set_at = excluded.set_at",
    )
    .bind(id)
    .bind(tvdb_id)
    .bind(season)
    .bind(by)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn manual_movie_mappings(db: &SqlitePool) -> Result<HashMap<i64, i64>, sqlx::Error> {
    let rows: Vec<(i64, i64)> =
        sqlx::query_as("SELECT anilist_id, tmdb_id FROM anime_manual_movie_mapping").fetch_all(db).await?;
    Ok(rows.into_iter().collect())
}

pub async fn set_manual_movie_mapping(
    db: &SqlitePool,
    id: i64,
    tmdb_id: i64,
    by: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO anime_manual_movie_mapping (anilist_id, tmdb_id, set_by, set_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET tmdb_id = excluded.tmdb_id, set_by = excluded.set_by,
           set_at = excluded.set_at",
    )
    .bind(id)
    .bind(tmdb_id)
    .bind(by)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

// ---- relations -------------------------------------------------------------

/// Cached prequels fetched after `since`.
pub async fn prequels(db: &SqlitePool, ids: &[i64], since: i64) -> Result<HashMap<i64, Vec<i64>>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut q = QueryBuilder::<Sqlite>::new("SELECT anilist_id, prequels_json FROM anime_relation WHERE fetched_at > ");
    q.push_bind(since).push(" AND anilist_id IN (");
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(id);
    }
    q.push(")");
    let rows: Vec<(i64, String)> = q.build_query_as().fetch_all(db).await?;
    Ok(rows.into_iter().filter_map(|(id, json)| Some((id, serde_json::from_str(&json).ok()?))).collect())
}

pub async fn put_prequels(db: &SqlitePool, id: i64, prequels: &[i64], now: i64) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(prequels).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    sqlx::query(
        "INSERT INTO anime_relation (anilist_id, prequels_json, fetched_at) VALUES (?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET prequels_json = excluded.prequels_json, fetched_at = excluded.fetched_at",
    )
    .bind(id)
    .bind(json)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

// ---- decisions -------------------------------------------------------------

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct DecisionRow {
    pub anilist_id: i64,
    pub rule_id: Option<i64>,
    pub instance_id: Option<i64>,
    pub state: String,
    pub reason: Option<String>,
    pub plan_json: Option<String>,
    /// The Sonarr series, or for an `add_movie` plan the Radarr movie.
    pub sonarr_series_id: Option<i64>,
    pub warnings_json: String,
    pub trace_json: String,
    pub decided_by: Option<String>,
    pub acted_at: Option<i64>,
    pub updated_at: i64,
    /// Tries the *arr could not take at the moment.
    pub attempts: i64,
    /// When an approved or adding row is due again; `None`: at the next occasion.
    pub retry_at: Option<i64>,
}

const DECISION_COLS: &str = "anilist_id, rule_id, instance_id, state, reason, plan_json, sonarr_series_id, \
                             warnings_json, trace_json, decided_by, acted_at, updated_at, attempts, retry_at";

pub async fn decisions(db: &SqlitePool) -> Result<HashMap<i64, DecisionRow>, sqlx::Error> {
    let rows: Vec<DecisionRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {DECISION_COLS} FROM discovery_decision")))
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().map(|r| (r.anilist_id, r)).collect())
}

pub async fn get_decision(db: &SqlitePool, id: i64) -> Result<Option<DecisionRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {DECISION_COLS} FROM discovery_decision WHERE anilist_id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn decisions_in_state(db: &SqlitePool, state: &str) -> Result<Vec<DecisionRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {DECISION_COLS} FROM discovery_decision WHERE state = ? ORDER BY updated_at, anilist_id"
    )))
    .bind(state)
    .fetch_all(db)
    .await
}

pub async fn put_decision(db: &SqlitePool, d: &DecisionRow) -> Result<(), sqlx::Error> {
    upsert_decision(db, d, false).await.map(|_| ())
}

/// Like `put_decision`, but never overwrites a row a human or a Sonarr write
/// owns (approved, adding, added, season_monitored, rejected, failed). A run
/// decides from a snapshot; an approval made meanwhile must survive it.
/// Returns false if the stored row was left alone.
pub async fn put_decision_if_open(db: &SqlitePool, d: &DecisionRow) -> Result<bool, sqlx::Error> {
    upsert_decision(db, d, true).await
}

async fn upsert_decision(db: &SqlitePool, d: &DecisionRow, only_open: bool) -> Result<bool, sqlx::Error> {
    let guard = if only_open {
        " WHERE discovery_decision.state NOT IN ('approved', 'adding', 'added', 'season_monitored', 'rejected', 'failed')"
    } else {
        ""
    };
    let sql = format!(
        "INSERT INTO discovery_decision (anilist_id, rule_id, instance_id, state, reason, plan_json, sonarr_series_id,
           warnings_json, trace_json, decided_by, acted_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (anilist_id) DO UPDATE SET rule_id = excluded.rule_id, instance_id = excluded.instance_id,
           state = excluded.state, reason = excluded.reason, plan_json = excluded.plan_json,
           sonarr_series_id = excluded.sonarr_series_id, warnings_json = excluded.warnings_json,
           trace_json = excluded.trace_json, decided_by = excluded.decided_by, acted_at = excluded.acted_at,
           updated_at = excluded.updated_at, attempts = 0, retry_at = NULL{guard}"
    );
    let res = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(d.anilist_id)
        .bind(d.rule_id)
        .bind(d.instance_id)
        .bind(&d.state)
        .bind(&d.reason)
        .bind(&d.plan_json)
        .bind(d.sonarr_series_id)
        .bind(&d.warnings_json)
        .bind(&d.trace_json)
        .bind(&d.decided_by)
        .bind(d.acted_at)
        .bind(d.updated_at)
        .execute(db)
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Like `put_decision`, but only while the stored row is still in one of `from`. The act phase
/// writes through this: a reject or reset made during its Sonarr round trips must win, not be
/// overwritten. Returns false if the stored row was left alone.
pub async fn put_decision_from(db: &SqlitePool, d: &DecisionRow, from: &[&str]) -> Result<bool, sqlx::Error> {
    if from.is_empty() {
        return Ok(false);
    }
    let mut q = QueryBuilder::<Sqlite>::new("UPDATE discovery_decision SET rule_id = ");
    q.push_bind(d.rule_id);
    q.push(", instance_id = ").push_bind(d.instance_id);
    q.push(", state = ").push_bind(&d.state);
    q.push(", reason = ").push_bind(&d.reason);
    q.push(", plan_json = ").push_bind(&d.plan_json);
    q.push(", sonarr_series_id = ").push_bind(d.sonarr_series_id);
    q.push(", warnings_json = ").push_bind(&d.warnings_json);
    q.push(", trace_json = ").push_bind(&d.trace_json);
    q.push(", decided_by = ").push_bind(&d.decided_by);
    q.push(", acted_at = ").push_bind(d.acted_at);
    q.push(", updated_at = ").push_bind(d.updated_at);
    q.push(", attempts = ").push_bind(d.attempts);
    q.push(", retry_at = ").push_bind(d.retry_at);
    q.push(" WHERE anilist_id = ").push_bind(d.anilist_id).push(" AND state IN (");
    let mut sep = q.separated(", ");
    for s in from {
        sep.push_bind(*s);
    }
    q.push(")");
    Ok(q.build().execute(db).await?.rows_affected() > 0)
}

/// Move `ids` that are currently in one of `from` to `to`. Returns the ids moved.
pub async fn transition(
    db: &SqlitePool,
    ids: &[i64],
    from: &[&str],
    to: &str,
    actor: &str,
    now: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    if ids.is_empty() || from.is_empty() {
        return Ok(vec![]);
    }
    let mut q = QueryBuilder::<Sqlite>::new("UPDATE discovery_decision SET state = ");
    q.push_bind(to)
        .push(", reason = NULL, attempts = 0, retry_at = NULL, decided_by = ")
        .push_bind(actor)
        .push(", updated_at = ")
        .push_bind(now);
    q.push(" WHERE anilist_id IN (");
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(id);
    }
    q.push(") AND state IN (");
    let mut sep = q.separated(", ");
    for s in from {
        sep.push_bind(*s);
    }
    q.push(") RETURNING anilist_id");
    q.build_query_scalar().fetch_all(db).await
}

/// When the next row the *arr could not take is due again.
pub async fn next_retry(db: &SqlitePool) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT MIN(retry_at) FROM discovery_decision WHERE state IN ('approved', 'adding')")
        .fetch_one(db)
        .await
}

/// An add a crash cut short is due at once.
pub async fn retry_interrupted(db: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE discovery_decision SET retry_at = ? WHERE state = 'adding' AND retry_at IS NULL")
        .bind(now)
        .execute(db)
        .await?;
    Ok(())
}

/// Sonarr writes attempted since `since` for other titles than `id` (the daily cap: a title tried
/// again is one write).
pub async fn other_writes_since(db: &SqlitePool, since: i64, id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM discovery_decision WHERE acted_at > ? AND anilist_id <> ?")
        .bind(since)
        .bind(id)
        .fetch_one(db)
        .await
}

/// Sonarr writes attempted since `since` (the daily cap).
pub async fn writes_since(db: &SqlitePool, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM discovery_decision WHERE acted_at > ?").bind(since).fetch_one(db).await
}

pub async fn state_counts(db: &SqlitePool) -> Result<Vec<(String, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT state, COUNT(*) FROM discovery_decision GROUP BY state ORDER BY state").fetch_all(db).await
}

// ---- listing ---------------------------------------------------------------

/// One row of the Upcoming list: candidate + mapping + decision.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ListRow {
    pub anilist_id: i64,
    pub payload_json: String,
    pub start_key: i64,
    pub tvdb_id: Option<i64>,
    pub tvdb_season: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub via: Option<String>,
    pub confidence: Option<String>,
    pub rule_id: Option<i64>,
    pub instance_id: Option<i64>,
    pub state: Option<String>,
    pub reason: Option<String>,
    pub plan_json: Option<String>,
    pub sonarr_series_id: Option<i64>,
    pub warnings_json: Option<String>,
    pub updated_at: Option<i64>,
    pub retry_at: Option<i64>,
}

#[derive(Debug, Default)]
pub struct ListFilter {
    /// One candidate only.
    pub id: Option<i64>,
    pub states: Vec<String>,
    pub rule_id: Option<i64>,
    pub catalog: Option<&'static str>,
    pub format: Option<String>,
    pub mapped: Option<bool>,
    pub q: Option<String>,
    /// Inclusive `start_key` bounds (season tabs).
    pub start_from: Option<i64>,
    pub start_to: Option<i64>,
    /// Keyset: `(start_key, anilist_id)` of the last row seen.
    pub after: Option<(i64, i64)>,
    pub limit: i64,
}

pub async fn list(db: &SqlitePool, f: &ListFilter) -> Result<Vec<ListRow>, sqlx::Error> {
    let mut q = QueryBuilder::<Sqlite>::new(
        "SELECT c.anilist_id, c.payload_json, c.start_key, m.tvdb_id, m.tvdb_season, m.tmdb_id, m.via, m.confidence,
                d.rule_id, d.instance_id, d.state, d.reason, d.plan_json, d.sonarr_series_id, d.warnings_json,
                d.updated_at, d.retry_at
         FROM anime_candidate c
         LEFT JOIN anime_mapping m ON m.anilist_id = c.anilist_id
         LEFT JOIN discovery_decision d ON d.anilist_id = c.anilist_id
         WHERE 1 = 1",
    );
    if let Some(id) = f.id {
        q.push(" AND c.anilist_id = ").push_bind(id);
    }
    if !f.states.is_empty() {
        q.push(" AND d.state IN (");
        let mut sep = q.separated(", ");
        for s in &f.states {
            sep.push_bind(s);
        }
        q.push(")");
    }
    if let Some(rule) = f.rule_id {
        q.push(" AND d.rule_id = ").push_bind(rule);
    }
    if let Some(catalog) = f.catalog {
        q.push(" AND c.catalog = ").push_bind(catalog);
    }
    if let Some(format) = &f.format {
        q.push(" AND c.format = ").push_bind(format);
    }
    match f.mapped {
        Some(true) => {
            q.push(" AND (m.tvdb_id IS NOT NULL OR m.tmdb_id IS NOT NULL)");
        }
        Some(false) => {
            q.push(" AND m.tvdb_id IS NULL AND m.tmdb_id IS NULL");
        }
        None => {}
    }
    if let Some(text) = &f.q {
        // LIKE wildcards in the search text are matched literally.
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        q.push(" AND c.title LIKE ").push_bind(format!("%{escaped}%")).push(" ESCAPE '\\'");
    }
    if let Some(from) = f.start_from {
        q.push(" AND c.start_key >= ").push_bind(from);
    }
    if let Some(to) = f.start_to {
        q.push(" AND c.start_key <= ").push_bind(to);
    }
    if let Some((key, id)) = f.after {
        q.push(" AND (c.start_key > ").push_bind(key).push(" OR (c.start_key = ").push_bind(key);
        q.push(" AND c.anilist_id > ").push_bind(id).push("))");
    }
    q.push(" ORDER BY c.start_key, c.anilist_id LIMIT ").push_bind(f.limit);
    q.build_query_as().fetch_all(db).await
}

// ---- runs ------------------------------------------------------------------

pub async fn start_run(db: &SqlitePool, now: i64) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query("INSERT INTO discovery_run (started_at) VALUES (?)")
        .bind(now)
        .execute(db)
        .await?
        .last_insert_rowid())
}

pub async fn finish_run(
    db: &SqlitePool,
    id: i64,
    now: i64,
    source: Option<&str>,
    outcome: &str,
    report_json: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE discovery_run SET finished_at = ?, source = ?, outcome = ?, report_json = ? WHERE id = ?")
        .bind(now)
        .bind(source)
        .bind(outcome)
        .bind(report_json)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RunRow {
    pub id: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub source: Option<String>,
    pub outcome: Option<String>,
    pub report_json: String,
}

pub async fn last_run(db: &SqlitePool) -> Result<Option<RunRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, started_at, finished_at, source, outcome, report_json FROM discovery_run ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await
}

// ---- id lists --------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct IdListRow {
    pub name: String,
    pub etag: Option<String>,
    pub sha256: String,
    pub entries: i64,
    pub fetched_at: i64,
    pub changed_at: i64,
}

pub async fn id_lists(db: &SqlitePool) -> Result<Vec<IdListRow>, sqlx::Error> {
    sqlx::query_as("SELECT name, etag, sha256, entries, fetched_at, changed_at FROM id_list ORDER BY name")
        .fetch_all(db)
        .await
}

pub async fn put_id_list(db: &SqlitePool, row: &IdListRow) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO id_list (name, etag, sha256, entries, fetched_at, changed_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (name) DO UPDATE SET etag = excluded.etag, sha256 = excluded.sha256, entries = excluded.entries,
           fetched_at = excluded.fetched_at, changed_at = excluded.changed_at",
    )
    .bind(&row.name)
    .bind(&row.etag)
    .bind(&row.sha256)
    .bind(row.entries)
    .bind(row.fetched_at)
    .bind(row.changed_at)
    .execute(db)
    .await?;
    Ok(())
}
