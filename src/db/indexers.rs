//! Indexer proxy storage (docs/specs/indexer-proxy.md §4): indexers, their links to
//! instances, proxy keys and the query cache. Every query binds its parameters.

use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct IndexerRow {
    pub id: i64,
    pub name: String,
    pub protocol: String,
    pub base_url: String,
    pub api_path: String,
    pub api_key_enc: Vec<u8>,
    pub allow_http: bool,
    pub enabled: bool,
    pub priority: i64,
    pub timeout_s: i64,
    pub caps_json: Option<String>,
    pub caps_fetched_at: Option<i64>,
    pub state: String,
    pub failures: i64,
    /// Refused credentials in a row; sets the time to the next try (spec §8.2).
    pub auth_retries: i64,
    pub backoff_until: Option<i64>,
    pub last_error: Option<String>,
    pub last_ok_at: Option<i64>,
    pub queries_per_day: Option<i64>,
    pub grabs_per_day: Option<i64>,
    /// What `queries_per_day` and `grabs_per_day` count over: `day`, `rolling` (24 hours) or `hour`
    /// (spec §8.1).
    pub queries_unit: String,
    pub grabs_unit: String,
    /// The limits the indexer reports itself apply when stricter than the ones set here.
    pub use_reported_limits: bool,
    pub min_interval_ms: i64,
    pub max_concurrent: i64,
    /// The saved proxy (`proxy_server`) this indexer goes through.
    pub proxy_id: Option<i64>,
    /// That proxy's sealed URL, or a substitute's: see `proxy_id`.
    pub proxy_url_enc: Option<Vec<u8>>,
    /// A proxy of the old per-indexer kind, not yet adopted: the indexer may not go out directly.
    pub legacy_proxy_url_enc: Option<Vec<u8>>,
    /// Minutes between predatarr's own RSS fetches (spec §7.6); `None` = off.
    pub rss_prefetch_minutes: Option<i64>,
    /// Longest age, in minutes, at which a cached search or RSS answer is still served; `None` = each kind's own freshness.
    pub cache_max_age_minutes: Option<i64>,
    /// The indexer announces id search but answers it with anything: it is searched by title.
    pub ignores_ids: bool,
    /// The daily query limit learned from the indexer's own rate limiting (spec §8.2), and when.
    pub learned_queries_per_day: Option<i64>,
    pub learned_at: Option<i64>,
    /// The last day the account works, as a day number (`crate::accounts`); `None` = not stated.
    pub account_ends_on: Option<i64>,
    /// predatarr names itself Sonarr to this indexer (spec §9.1).
    pub identify_as_sonarr: bool,
    /// What MULTi in a release name means there, a JSON list (`multi::parse`, spec §5.13).
    pub multi_languages_json: String,
    /// The version of a connected Sonarr, which that name then carries: see `sonarr_version`.
    pub sonarr_version: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl IndexerRow {
    /// The search limit to enforce and what it counts over (spec §8.1): the one set here, and with
    /// `use_reported_limits` the daily figure the indexer reports in its caps (`apimax`) when that is
    /// stricter or nothing is set. A reported figure is per day, so it only joins a per-day limit.
    /// A limit learned from the indexer's rate limiting applies beside a per-day unit (spec §8.2).
    pub fn query_limit(&self) -> (Option<i64>, LimitUnit) {
        let (limit, unit) = self.limit_of(self.queries_per_day, &self.queries_unit, |c| c.api_max);
        match self.learned_queries_per_day.filter(|_| unit == LimitUnit::Day) {
            Some(l) => (Some(limit.map_or(l, |x| x.min(l))), unit),
            None => (limit, unit),
        }
    }

    /// The part of [`Self::query_limit`] a search may use: all but a fifth, which only the *arr's RSS
    /// polls and caps can spend (spec §8.2). One long search run (a long anime's absolute episode
    /// numbers under six aliases) spent a whole rolling day and left the RSS feeds with nothing for
    /// hours. The share is the one client keys and title expansion already leave alone.
    pub fn search_limit(&self) -> (Option<i64>, LimitUnit) {
        let (limit, unit) = self.query_limit();
        (limit.map(|l| l - l / 5), unit)
    }

    /// Whether the learned limit is the one that binds today.
    pub fn learned_binds(&self) -> bool {
        let (limit, unit) = self.query_limit();
        unit == LimitUnit::Day && self.learned_queries_per_day.is_some() && limit == self.learned_queries_per_day
    }

    /// Why a healthy indexer answers no new search, with `used` queries counted in its limit's unit
    /// (spec §8.2): `limit_reached` (the day's limit, until midnight UTC), `learned_limit_reached`
    /// (the learned one), `window_limit_reached` (a rolling or hourly limit, which gets room again
    /// as its hours pass). `None` while it has room.
    pub fn spent(&self, used: i64) -> Option<&'static str> {
        let (limit, unit) = self.search_limit();
        if limit.is_none_or(|l| used < l) {
            return None;
        }
        Some(match unit {
            LimitUnit::Day if self.learned_binds() => "learned_limit_reached",
            LimitUnit::Day => "limit_reached",
            LimitUnit::Rolling | LimitUnit::Hour => "window_limit_reached",
        })
    }

    /// The download limit, as [`Self::query_limit`] (`grabmax`).
    pub fn grab_limit(&self) -> (Option<i64>, LimitUnit) {
        self.limit_of(self.grabs_per_day, &self.grabs_unit, |c| c.grab_max)
    }

    fn limit_of(
        &self,
        own: Option<i64>,
        unit: &str,
        reported: impl Fn(&crate::indexers::xml::Caps) -> Option<u32>,
    ) -> (Option<i64>, LimitUnit) {
        let unit = LimitUnit::parse(unit).unwrap_or_default();
        if !self.use_reported_limits || unit != LimitUnit::Day {
            return (own, unit);
        }
        let theirs = self
            .caps_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<crate::indexers::xml::Caps>(j).ok())
            .and_then(|c| reported(&c))
            .map(i64::from);
        (own.into_iter().chain(theirs).min(), unit)
    }
}

pub fn api_key_aad(indexer_id: i64) -> Vec<u8> {
    format!("indexer:{indexer_id}:api_key").into_bytes()
}

pub fn outbound_proxy_aad(indexer_id: i64) -> Vec<u8> {
    format!("indexerproxy:{indexer_id}").into_bytes()
}

pub fn proxy_key_aad(instance_id: i64) -> Vec<u8> {
    format!("proxykey:{instance_id}").into_bytes()
}

/// The version of the first connected Sonarr that has told one. A query of its own and a column of
/// every [`IndexerRow`]. A literal, so both use the same text.
macro_rules! sonarr_version_sql {
    () => {
        "SELECT i.version FROM instance i WHERE i.kind = 'sonarr' AND i.version IS NOT NULL ORDER BY i.id LIMIT 1"
    };
}

pub async fn sonarr_version(db: &SqlitePool) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(sonarr_version_sql!()).fetch_optional(db).await
}

const COLS: &str = concat!(
    "id, name, protocol, base_url, api_path, api_key_enc, allow_http, enabled, priority, timeout_s,
    caps_json, caps_fetched_at, state, failures, auth_retries, backoff_until, last_error, last_ok_at, queries_per_day,
    grabs_per_day, queries_unit, grabs_unit, use_reported_limits, min_interval_ms, max_concurrent, proxy_id,
    (SELECT p.url_enc FROM proxy_server p WHERE p.id = indexer.proxy_id) AS proxy_url_enc, legacy_proxy_url_enc, rss_prefetch_minutes, ignores_ids, cache_max_age_minutes, learned_queries_per_day, learned_at, account_ends_on, identify_as_sonarr, multi_languages_json, (",
    sonarr_version_sql!(),
    ") AS sonarr_version, created_at, updated_at"
);

pub async fn list(db: &SqlitePool) -> Result<Vec<IndexerRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM indexer ORDER BY name"))).fetch_all(db).await
}

/// Every indexer's id.
pub async fn ids(db: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM indexer ORDER BY id").fetch_all(db).await
}

pub async fn get(db: impl SqliteExecutor<'_>, id: i64) -> Result<Option<IndexerRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM indexer WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn name_taken(db: impl SqliteExecutor<'_>, name: &str, except: Option<i64>) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM indexer WHERE name = ? AND id != ?")
        .bind(name)
        .bind(except.unwrap_or(0))
        .fetch_one(db)
        .await?;
    Ok(n > 0)
}

pub struct NewIndexer<'a> {
    pub name: &'a str,
    pub protocol: &'a str,
    pub base_url: &'a str,
    pub api_path: &'a str,
    pub allow_http: bool,
    pub enabled: bool,
    pub priority: i64,
    pub timeout_s: i64,
    pub queries_per_day: Option<i64>,
    pub grabs_per_day: Option<i64>,
    pub min_interval_ms: i64,
    pub max_concurrent: i64,
    pub rss_prefetch_minutes: Option<i64>,
    pub ignores_ids: bool,
    pub cache_max_age_minutes: Option<i64>,
}

/// The most indexers an install holds: what a configuration restore takes, so every export of
/// this install restores.
pub const MAX_INDEXERS: i64 = 200;

/// Insert with a placeholder key, then store the key under its own id (the AAD names the id).
/// `None` when [`MAX_INDEXERS`] are there (checked in the same statement); a taken name is the
/// table's UNIQUE violation.
pub async fn insert(
    db: &SqlitePool,
    n: &NewIndexer<'_>,
    encrypt_key: impl FnOnce(i64) -> Vec<u8>,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO indexer (name, protocol, base_url, api_path, api_key_enc, allow_http, enabled, priority,
            timeout_s, queries_per_day, grabs_per_day, min_interval_ms, max_concurrent, rss_prefetch_minutes,
            ignores_ids, cache_max_age_minutes, created_at, updated_at)
         SELECT ?, ?, ?, ?, x'', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM indexer) < ?
         RETURNING id",
    )
    .bind(n.name)
    .bind(n.protocol)
    .bind(n.base_url)
    .bind(n.api_path)
    .bind(n.allow_http)
    .bind(n.enabled)
    .bind(n.priority)
    .bind(n.timeout_s)
    .bind(n.queries_per_day)
    .bind(n.grabs_per_day)
    .bind(n.min_interval_ms)
    .bind(n.max_concurrent)
    .bind(n.rss_prefetch_minutes)
    .bind(n.ignores_ids)
    .bind(n.cache_max_age_minutes)
    .bind(now)
    .bind(now)
    .bind(MAX_INDEXERS)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = id else { return Ok(None) };
    sqlx::query("UPDATE indexer SET api_key_enc = ? WHERE id = ?")
        .bind(encrypt_key(id))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Update the editable fields. `api_key_enc` is set only when a new key was given; a changed
/// connection forgets what was learned about the old one (capabilities, health, cache).
pub async fn update(
    db: &SqlitePool,
    id: i64,
    n: &NewIndexer<'_>,
    api_key_enc: Option<&[u8]>,
    connection_changed: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    update_in(&mut tx, id, n, api_key_enc, connection_changed, now).await?;
    tx.commit().await?;
    if connection_changed {
        connection_changed_after(db, id).await;
    }
    Ok(())
}

/// After a committed [`update_in`] that changed the connection: drop the old connection's cache.
pub async fn connection_changed_after(db: &SqlitePool, id: i64) {
    // The cache goes after the commit, in batches: a busy indexer's cache is too large for one
    // statement under the write lock. Until it is gone, an old answer may still be served; if
    // dropping it fails, the update stands and the entries expire on their own.
    crate::indexers::service::cache_changed();
    if let Err(e) = cache_purge(db, Some(id), None).await {
        tracing::warn!(indexer = id, error = %e, "dropping the old connection's cache failed");
    }
}

/// [`update`] inside the caller's transaction, without dropping the cache of a changed connection.
pub async fn update_in(
    tx: &mut SqliteConnection,
    id: i64,
    n: &NewIndexer<'_>,
    api_key_enc: Option<&[u8]>,
    connection_changed: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer SET name = ?, protocol = ?, base_url = ?, api_path = ?, allow_http = ?, enabled = ?,
            priority = ?, timeout_s = ?, queries_per_day = ?, grabs_per_day = ?, min_interval_ms = ?,
            max_concurrent = ?, rss_prefetch_minutes = ?, ignores_ids = ?, cache_max_age_minutes = ?, updated_at = ? WHERE id = ?",
    )
    .bind(n.name)
    .bind(n.protocol)
    .bind(n.base_url)
    .bind(n.api_path)
    .bind(n.allow_http)
    .bind(n.enabled)
    .bind(n.priority)
    .bind(n.timeout_s)
    .bind(n.queries_per_day)
    .bind(n.grabs_per_day)
    .bind(n.min_interval_ms)
    .bind(n.max_concurrent)
    .bind(n.rss_prefetch_minutes)
    .bind(n.ignores_ids)
    .bind(n.cache_max_age_minutes)
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if let Some(enc) = api_key_enc {
        sqlx::query("UPDATE indexer SET api_key_enc = ? WHERE id = ?").bind(enc).bind(id).execute(&mut *tx).await?;
    }
    if connection_changed {
        sqlx::query(
            "UPDATE indexer SET caps_json = NULL, caps_fetched_at = NULL, state = 'ok', failures = 0, auth_retries = 0,
                backoff_until = NULL, last_error = NULL, last_ok_at = NULL WHERE id = ?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Delete an indexer. Its cache goes first, in batches (see `update`); client keys forget its id in
/// the same transaction as the delete (see `clients::prune_indexers`).
pub async fn delete(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    cache_purge(db, Some(id), None).await?;
    let mut tx = super::begin_write(db).await?;
    let gone = sqlx::query("DELETE FROM indexer WHERE id = ?").bind(id).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        super::clients::prune_indexers(&mut tx).await?;
    }
    tx.commit().await?;
    Ok(gone)
}

// ---- health --------------------------------------------------------------------------------

pub async fn record_ok(db: &SqlitePool, id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer SET state = 'ok', failures = 0, auth_retries = 0, backoff_until = NULL, last_error = NULL,
         last_ok_at = ? WHERE id = ?",
    )
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Lower the learned daily query limit to `limit` (spec §8.2). False when it is that low already.
pub async fn learn_query_limit(db: &SqlitePool, id: i64, limit: i64, now: i64) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "UPDATE indexer SET learned_queries_per_day = ?, learned_at = ?
         WHERE id = ? AND (learned_queries_per_day IS NULL OR learned_queries_per_day > ?)",
    )
    .bind(limit)
    .bind(now)
    .bind(id)
    .bind(limit)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Forget the learned daily query limit.
pub async fn reset_learned_limit(db: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "UPDATE indexer SET learned_queries_per_day = NULL, learned_at = NULL
         WHERE id = ? AND learned_queries_per_day IS NOT NULL",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// A transient failure: back off until `backoff_until`, or (credentials refused) disable.
pub async fn record_failure(
    db: &SqlitePool,
    id: i64,
    code: &str,
    state: &str,
    backoff_until: Option<i64>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer SET state = ?, failures = failures + 1, backoff_until = ?, last_error = ? WHERE id = ?",
    )
    .bind(state)
    .bind(backoff_until)
    .bind(code)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Store what the limits count over and whether the reported limits apply; `None` keeps a choice.
pub async fn set_limit_options(
    db: impl SqliteExecutor<'_>,
    id: i64,
    queries: Option<LimitUnit>,
    grabs: Option<LimitUnit>,
    use_reported: Option<bool>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer SET queries_unit = COALESCE(?, queries_unit), grabs_unit = COALESCE(?, grabs_unit),
           use_reported_limits = COALESCE(?, use_reported_limits) WHERE id = ?",
    )
    .bind(queries.map(LimitUnit::as_str))
    .bind(grabs.map(LimitUnit::as_str))
    .bind(use_reported)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Store whether predatarr names itself Sonarr to the indexer (spec §9.1).
pub async fn set_identify_as_sonarr(db: impl SqliteExecutor<'_>, id: i64, on: bool) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE indexer SET identify_as_sonarr = ? WHERE id = ?").bind(on).bind(id).execute(db).await?;
    Ok(())
}

/// Store what MULTi in a release name means on the indexer (spec §5.13).
pub async fn set_multi_languages(
    db: impl SqliteExecutor<'_>,
    id: i64,
    langs: &[crate::rules::LangRef],
) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(langs).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query("UPDATE indexer SET multi_languages_json = ? WHERE id = ?").bind(json).bind(id).execute(db).await?;
    Ok(())
}

/// Switch several indexers on or off at once.
pub async fn set_enabled_many(db: &SqlitePool, ids: &[i64], on: bool, now: i64) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query("UPDATE indexer SET enabled = ?, updated_at = ? WHERE id IN (SELECT value FROM json_each(?))")
        .bind(on)
        .bind(now)
        .bind(json)
        .execute(db)
        .await?;
    Ok(())
}

/// The fields a bulk edit sets; `None` keeps a field, `Some(None)` clears a limit.
#[derive(Debug, Default)]
pub struct BulkEdit {
    pub priority: Option<i64>,
    pub timeout_s: Option<i64>,
    pub min_interval_ms: Option<i64>,
    pub max_concurrent: Option<i64>,
    pub queries_per_day: Option<Option<i64>>,
    pub grabs_per_day: Option<Option<i64>>,
}

/// Apply `e` to every indexer of `ids` in one statement: a flag per limit says whether it changes.
pub async fn edit_many(db: &SqlitePool, ids: &[i64], e: &BulkEdit, now: i64) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query(
        "UPDATE indexer SET
           priority = COALESCE(?1, priority),
           timeout_s = COALESCE(?2, timeout_s),
           min_interval_ms = COALESCE(?3, min_interval_ms),
           max_concurrent = COALESCE(?4, max_concurrent),
           queries_per_day = CASE WHEN ?5 THEN ?6 ELSE queries_per_day END,
           grabs_per_day = CASE WHEN ?7 THEN ?8 ELSE grabs_per_day END,
           updated_at = ?9
         WHERE id IN (SELECT value FROM json_each(?10))",
    )
    .bind(e.priority)
    .bind(e.timeout_s)
    .bind(e.min_interval_ms)
    .bind(e.max_concurrent)
    .bind(e.queries_per_day.is_some())
    .bind(e.queries_per_day.flatten())
    .bind(e.grabs_per_day.is_some())
    .bind(e.grabs_per_day.flatten())
    .bind(now)
    .bind(json)
    .execute(db)
    .await?;
    Ok(())
}

/// The indexer refused the credentials: `disabled` until the next try, 1 h after the first refusal
/// in a row, 6 h after the second, 24 h after every later one (spec §8.2).
pub async fn record_auth_failure(db: &SqlitePool, id: i64, code: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer SET state = 'disabled', failures = failures + 1, auth_retries = auth_retries + 1,
           backoff_until = ? + CASE auth_retries WHEN 0 THEN 3600 WHEN 1 THEN 21600 ELSE 86400 END,
           last_error = ?
         WHERE id = ?",
    )
    .bind(now)
    .bind(code)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn put_caps(db: &SqlitePool, id: i64, caps_json: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE indexer SET caps_json = ?, caps_fetched_at = ? WHERE id = ?")
        .bind(caps_json)
        .bind(now)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

// ---- links ---------------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LinkRow {
    pub indexer_id: i64,
    pub instance_id: i64,
    pub enabled: bool,
    pub categories_json: String,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    pub min_seeders: i64,
    pub priority: Option<i64>,
    pub arr_indexer_id: Option<i64>,
    pub desired_hash: Option<String>,
    pub last_synced_at: Option<i64>,
    pub last_sync_error: Option<String>,
    pub tags_json: String,
    pub titles_expand: bool,
}

const LINK_COLS: &str =
    "indexer_id, instance_id, enabled, categories_json, enable_rss, enable_auto, enable_interactive,
    min_seeders, priority, arr_indexer_id, desired_hash, last_synced_at, last_sync_error, tags_json,
    titles_expand";

pub async fn links_for_indexer(db: &SqlitePool, indexer_id: i64) -> Result<Vec<LinkRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM indexer_link WHERE indexer_id = ? ORDER BY instance_id"
    )))
    .bind(indexer_id)
    .fetch_all(db)
    .await
}

pub async fn links_for_instance(db: &SqlitePool, instance_id: i64) -> Result<Vec<LinkRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM indexer_link WHERE instance_id = ? ORDER BY indexer_id"
    )))
    .bind(instance_id)
    .fetch_all(db)
    .await
}

pub async fn get_link(db: &SqlitePool, indexer_id: i64, instance_id: i64) -> Result<Option<LinkRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM indexer_link WHERE indexer_id = ? AND instance_id = ?"
    )))
    .bind(indexer_id)
    .bind(instance_id)
    .fetch_optional(db)
    .await
}

/// What a user can set on a link; sync state is written by `record_sync`.
pub struct LinkSettings<'a> {
    pub enabled: bool,
    pub categories_json: &'a str,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    pub min_seeders: i64,
    pub priority: Option<i64>,
    pub tags_json: &'a str,
    pub titles_expand: bool,
}

pub async fn put_link(
    db: impl SqliteExecutor<'_>,
    indexer_id: i64,
    instance_id: i64,
    l: &LinkSettings<'_>,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO indexer_link (indexer_id, instance_id, enabled, categories_json, enable_rss, enable_auto,
            enable_interactive, min_seeders, priority, tags_json, titles_expand, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (indexer_id, instance_id) DO UPDATE SET enabled = excluded.enabled,
           categories_json = excluded.categories_json, enable_rss = excluded.enable_rss,
           enable_auto = excluded.enable_auto, enable_interactive = excluded.enable_interactive,
           min_seeders = excluded.min_seeders, priority = excluded.priority, tags_json = excluded.tags_json,
           titles_expand = excluded.titles_expand, updated_at = excluded.updated_at",
    )
    .bind(indexer_id)
    .bind(instance_id)
    .bind(l.enabled)
    .bind(l.categories_json)
    .bind(l.enable_rss)
    .bind(l.enable_auto)
    .bind(l.enable_interactive)
    .bind(l.min_seeders)
    .bind(l.priority)
    .bind(l.tags_json)
    .bind(l.titles_expand)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Add a link with `l` unless one exists; true when added. Never touches an existing link, which
/// may have been saved a moment ago with its own settings.
pub async fn add_link(
    db: impl SqliteExecutor<'_>,
    indexer_id: i64,
    instance_id: i64,
    l: &LinkSettings<'_>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO indexer_link (indexer_id, instance_id, enabled, categories_json, enable_rss, enable_auto,
            enable_interactive, min_seeders, priority, tags_json, titles_expand, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (indexer_id, instance_id) DO NOTHING",
    )
    .bind(indexer_id)
    .bind(instance_id)
    .bind(l.enabled)
    .bind(l.categories_json)
    .bind(l.enable_rss)
    .bind(l.enable_auto)
    .bind(l.enable_interactive)
    .bind(l.min_seeders)
    .bind(l.priority)
    .bind(l.tags_json)
    .bind(l.titles_expand)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// What sync learned about a link: the *arr's id, the hash it pushed, when, and any error.
pub async fn record_sync(
    db: &SqlitePool,
    indexer_id: i64,
    instance_id: i64,
    arr_indexer_id: Option<i64>,
    desired_hash: Option<&str>,
    error: Option<&str>,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE indexer_link SET arr_indexer_id = ?, desired_hash = ?, last_sync_error = ?,
            last_synced_at = CASE WHEN ? IS NULL THEN ? ELSE last_synced_at END
         WHERE indexer_id = ? AND instance_id = ?",
    )
    .bind(arr_indexer_id)
    .bind(desired_hash)
    .bind(error)
    .bind(error)
    .bind(now)
    .bind(indexer_id)
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_link(db: &SqlitePool, indexer_id: i64, instance_id: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM indexer_link WHERE indexer_id = ? AND instance_id = ?")
        .bind(indexer_id)
        .bind(instance_id)
        .execute(db)
        .await?
        .rows_affected()
        > 0)
}

// ---- proxy keys ----------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ProxyKeyRow {
    pub instance_id: i64,
    pub key_enc: Vec<u8>,
    pub rotated_at: i64,
    pub last_used_at: Option<i64>,
}

pub async fn get_proxy_key(db: &SqlitePool, instance_id: i64) -> Result<Option<ProxyKeyRow>, sqlx::Error> {
    sqlx::query_as("SELECT instance_id, key_enc, rotated_at, last_used_at FROM proxy_key WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await
}

pub async fn put_proxy_key(db: &SqlitePool, instance_id: i64, key_enc: &[u8], now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO proxy_key (instance_id, key_enc, created_at, rotated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET key_enc = excluded.key_enc, rotated_at = excluded.rotated_at,
           last_used_at = NULL",
    )
    .bind(instance_id)
    .bind(key_enc)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Store an instance's first key. `false` when it has one already, which is left as it is.
pub async fn add_proxy_key(db: &SqlitePool, instance_id: i64, key_enc: &[u8], now: i64) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "INSERT INTO proxy_key (instance_id, key_enc, created_at, rotated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id) DO NOTHING",
    )
    .bind(instance_id)
    .bind(key_enc)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?
    .rows_affected()
        > 0)
}

/// Replace the key while it still is `old_enc`. `false` when it changed meanwhile.
pub async fn replace_proxy_key(
    db: &SqlitePool,
    instance_id: i64,
    old_enc: &[u8],
    key_enc: &[u8],
    now: i64,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "UPDATE proxy_key SET key_enc = ?, rotated_at = ?, last_used_at = NULL WHERE instance_id = ? AND key_enc = ?",
    )
    .bind(key_enc)
    .bind(now)
    .bind(instance_id)
    .bind(old_enc)
    .execute(db)
    .await?
    .rows_affected()
        > 0)
}

pub async fn touch_proxy_key(db: &SqlitePool, instance_id: i64, now: i64) -> Result<(), sqlx::Error> {
    // At most once a minute: this runs on every proxied request.
    sqlx::query("UPDATE proxy_key SET last_used_at = ? WHERE instance_id = ? AND COALESCE(last_used_at, 0) < ?")
        .bind(now)
        .bind(instance_id)
        .bind(now - 60)
        .execute(db)
        .await?;
    Ok(())
}

// ---- cache ---------------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CacheRow {
    pub body: Vec<u8>,
    pub empty: bool,
    pub created_at: i64,
    pub fresh_until: i64,
    pub stale_until: i64,
}

pub async fn cache_get(db: &SqlitePool, key: &[u8], now: i64) -> Result<Option<CacheRow>, sqlx::Error> {
    let row: Option<CacheRow> = sqlx::query_as(
        "SELECT b.body, c.empty, c.created_at, c.fresh_until, c.stale_until FROM cache_entry c
         JOIN cache_body b ON b.key = c.key WHERE c.key = ? AND c.stale_until > ?",
    )
    .bind(key)
    .bind(now)
    .fetch_optional(db)
    .await?;
    Ok(row)
}

/// A cached search or RSS answer as a cache-only manual search reads it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CacheScanRow {
    pub rowid: i64,
    pub key: Vec<u8>,
    /// The request's `imdb:… tmdb:… tvdb:…` (see `Query::terms`).
    pub terms: String,
    pub body: Vec<u8>,
}

/// Up to `limit` of an indexer's cached search and RSS answers that are still served (`stale_until`
/// not passed) and hold releases, below `before` in rowid order, the last written first. Nothing
/// is counted as a hit: reading the cache through is not a request.
pub async fn cache_scan(
    db: &SqlitePool,
    indexer_id: i64,
    now: i64,
    before: i64,
    limit: i64,
) -> Result<Vec<CacheScanRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.rowid AS rowid, c.key, c.terms, b.body FROM cache_entry c JOIN cache_body b ON b.key = c.key
         WHERE c.indexer_id = ? AND c.kind IN ('search', 'rss') AND c.empty = 0 AND c.stale_until > ? AND c.rowid < ?
         ORDER BY c.rowid DESC LIMIT ?",
    )
    .bind(indexer_id)
    .bind(now)
    .bind(before)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Record served hits in one transaction: `(key, how many, when last)`. Reads never write; the
/// service batches these (a write per hit would make the single writer the bottleneck).
pub async fn cache_touch_many(db: &SqlitePool, hits: &[([u8; 32], i64, i64)]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for (key, n, last) in hits {
        sqlx::query("UPDATE cache_entry SET hits = hits + ?, last_hit_at = MAX(last_hit_at, ?) WHERE key = ?")
            .bind(n)
            .bind(last)
            .bind(key.as_slice())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// Add to the informational counters of several (indexer, hour, column) at once: the day's row,
/// and for cache hits and stale answers the hour's.
pub async fn bump_many(db: &SqlitePool, adds: &[(i64, i64, &'static str, i64)]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for (id, hour, column, n) in adds {
        let col = match *column {
            "cache_hits" | "stale_served" | "errors" | "grab_checks" | "grab_incomplete" | "grab_unchecked"
            | "grab_elsewhere" => *column,
            _ => continue,
        };
        let day = hour.div_euclid(24);
        sqlx::query("INSERT OR IGNORE INTO indexer_usage (indexer_id, day) VALUES (?, ?)")
            .bind(id)
            .bind(day)
            .execute(&mut *tx)
            .await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE indexer_usage SET {col} = {col} + ? WHERE indexer_id = ? AND day = ?"
        )))
        .bind(n)
        .bind(id)
        .bind(day)
        .execute(&mut *tx)
        .await?;
        if matches!(col, "cache_hits" | "stale_served") {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO indexer_usage_hour (indexer_id, hour, {col}) VALUES (?, ?, ?)
                 ON CONFLICT (indexer_id, hour) DO UPDATE SET {col} = {col} + excluded.{col}"
            )))
            .bind(id)
            .bind(hour)
            .bind(n)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await
}

pub struct CachePut<'a> {
    pub key: &'a [u8],
    pub indexer_id: i64,
    pub kind: &'a str,
    pub body: &'a [u8],
    pub empty: bool,
    pub fresh_until: i64,
    pub stale_until: i64,
    pub terms: &'a str,
}

/// The entry and its body in one transaction, so a reader never finds one without the other.
pub async fn cache_put(db: &SqlitePool, p: &CachePut<'_>, now: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query(
        "INSERT INTO cache_entry (key, indexer_id, kind, bytes, empty, created_at, fresh_until, stale_until,
            last_hit_at, hits, terms)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)
         ON CONFLICT (key) DO UPDATE SET bytes = excluded.bytes, empty = excluded.empty,
           created_at = excluded.created_at, fresh_until = excluded.fresh_until, stale_until = excluded.stale_until,
           last_hit_at = excluded.last_hit_at, terms = excluded.terms",
    )
    .bind(p.key)
    .bind(p.indexer_id)
    .bind(p.kind)
    .bind(p.body.len() as i64)
    .bind(p.empty)
    .bind(now)
    .bind(p.fresh_until)
    .bind(p.stale_until)
    .bind(now)
    .bind(p.terms)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO cache_body (key, body) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET body = excluded.body",
    )
    .bind(p.key)
    .bind(p.body)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct CacheStats {
    pub entries: i64,
    pub bytes: i64,
    pub hits: i64,
}

pub async fn cache_stats(db: &SqlitePool) -> Result<CacheStats, sqlx::Error> {
    sqlx::query_as(
        "SELECT COUNT(*) AS entries, COALESCE(SUM(bytes), 0) AS bytes, COALESCE(SUM(hits), 0) AS hits FROM cache_entry",
    )
    .fetch_one(db)
    .await
}

/// Delete the entries matching the filters (all `None` = everything), in batches. Returns how many.
pub async fn cache_purge(db: &SqlitePool, indexer_id: Option<i64>, kind: Option<&str>) -> Result<u64, sqlx::Error> {
    let n = super::delete_batched(
        db,
        "DELETE FROM cache_entry WHERE key IN (SELECT key FROM cache_entry
           WHERE (?1 IS NULL OR indexer_id = ?1) AND (?2 IS NULL OR kind = ?2) LIMIT ?3)",
        |q| q.bind(indexer_id).bind(kind),
    )
    .await?;
    crate::indexers::service::cache_changed();
    Ok(n)
}

/// Search entries (not RSS, not caps) on `indexer_ids` whose request names one of `terms`.
pub async fn cache_purge_terms(db: &SqlitePool, indexer_ids: &[i64], terms: &[String]) -> Result<u64, sqlx::Error> {
    let mut n = 0;
    for id in indexer_ids {
        for t in terms {
            // Terms are space-separated tokens; bind a LIKE pattern with the token fenced by spaces.
            let pattern = format!("% {} %", t.replace(['%', '_'], ""));
            n += sqlx::query(
                "DELETE FROM cache_entry WHERE indexer_id = ? AND kind = 'search' AND (' ' || terms || ' ') LIKE ?",
            )
            .bind(id)
            .bind(pattern)
            .execute(db)
            .await?
            .rows_affected();
        }
    }
    crate::indexers::service::cache_changed();
    Ok(n)
}

/// Housekeeping: drop expired entries, then least recently hit ones until under `max_bytes`.
/// Both steps delete in batches through `Bulk`, so the other writers keep getting the lock.
pub async fn cache_trim(db: &SqlitePool, max_bytes: i64, now: i64) -> Result<u64, sqlx::Error> {
    let mut removed = cache_expire(db, now).await?;
    let stats = cache_stats(db).await?;
    if stats.bytes > max_bytes {
        let target = max_bytes / 10 * 9;
        let mut excess = stats.bytes - target;
        let victims: Vec<(Vec<u8>, i64)> =
            sqlx::query_as("SELECT key, bytes FROM cache_entry ORDER BY last_hit_at").fetch_all(db).await?;
        let mut bulk = super::Bulk::new(db);
        for (key, bytes) in victims {
            if excess <= 0 {
                break;
            }
            sqlx::query("DELETE FROM cache_entry WHERE key = ?").bind(key).execute(bulk.conn().await?).await?;
            excess -= bytes;
            removed += 1;
        }
        bulk.commit().await?;
    }
    Ok(removed)
}

/// Drop the entries past their stale-if-error window, in batches.
pub async fn cache_expire(db: &SqlitePool, now: i64) -> Result<u64, sqlx::Error> {
    super::delete_batched(
        db,
        "DELETE FROM cache_entry WHERE key IN (SELECT key FROM cache_entry WHERE stale_until <= ? LIMIT ?)",
        |q| q.bind(now),
    )
    .await
}

/// The longest a cached answer is kept, in seconds; `None` = only each kind's own freshness.
pub async fn cache_max_age(db: &SqlitePool) -> Result<Option<i64>, sqlx::Error> {
    let v: Option<Option<i64>> =
        sqlx::query_scalar("SELECT max_age_secs FROM cache_settings WHERE id = 1").fetch_optional(db).await?;
    Ok(v.flatten())
}

/// Store the maximum age and cut the existing entries down to it, so entries older than it are
/// gone at once (the count is only those, not entries already past their own window) and the others expire when they reach it. Raising it later does not lengthen the
/// entries already cut; they are fetched again when they expire.
pub async fn set_cache_max_age(db: &SqlitePool, max_age: Option<i64>, now: i64) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "INSERT INTO cache_settings (id, max_age_secs) VALUES (1, ?)
         ON CONFLICT (id) DO UPDATE SET max_age_secs = excluded.max_age_secs",
    )
    .bind(max_age)
    .execute(db)
    .await?;
    let Some(age) = max_age else {
        return Ok(0);
    };
    // Entries past their own window were going to be swept anyway: drop them first, uncounted, so
    // the number returned is only what the new maximum age removed.
    cache_expire(db, now).await?;
    sqlx::query(
        "UPDATE cache_entry SET fresh_until = MIN(fresh_until, created_at + ?1),
           stale_until = MIN(stale_until, created_at + ?1)
         WHERE stale_until > created_at + ?1",
    )
    .bind(age)
    .execute(db)
    .await?;
    let removed = cache_expire(db, now).await?;
    crate::indexers::service::cache_changed();
    Ok(removed)
}

/// Give the cached search and RSS answers of one indexer the window of its cache age: each is
/// served until `created_at` plus the age (cut to the global maximum), longer or shorter than it
/// was stored for. `None` leaves them as they are; they are fetched again when they expire.
pub async fn retime_cache(
    db: &SqlitePool,
    indexer_id: i64,
    minutes: Option<i64>,
    global_max_secs: Option<i64>,
    now: i64,
) -> Result<u64, sqlx::Error> {
    let Some(minutes) = minutes else {
        return Ok(0);
    };
    let age = global_max_secs.map_or(minutes * 60, |g| (minutes * 60).min(g));
    sqlx::query(
        "UPDATE cache_entry SET fresh_until = created_at + ?1, stale_until = created_at + ?1
         WHERE indexer_id = ?2 AND kind IN ('search', 'rss')",
    )
    .bind(age)
    .bind(indexer_id)
    .execute(db)
    .await?;
    let removed = cache_expire(db, now).await?;
    crate::indexers::service::cache_changed();
    Ok(removed)
}

// ---- sync settings ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SyncRow {
    pub instance_id: i64,
    pub level: String,
    pub proxy_url: Option<String>,
    pub drift_check_hours: i64,
    pub purge_before_hunt: bool,
    pub last_run_at: Option<i64>,
    pub last_result_json: Option<String>,
}

const SYNC_COLS: &str =
    "instance_id, level, proxy_url, drift_check_hours, purge_before_hunt, last_run_at, last_result_json";

pub async fn get_sync(db: impl SqliteExecutor<'_>, instance_id: i64) -> Result<Option<SyncRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {SYNC_COLS} FROM indexer_sync WHERE instance_id = ?")))
        .bind(instance_id)
        .fetch_optional(db)
        .await
}

pub async fn list_sync(db: &SqlitePool) -> Result<Vec<SyncRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {SYNC_COLS} FROM indexer_sync ORDER BY instance_id")))
        .fetch_all(db)
        .await
}

pub async fn put_sync(
    db: impl SqliteExecutor<'_>,
    instance_id: i64,
    level: &str,
    proxy_url: Option<&str>,
    drift_check_hours: i64,
    purge_before_hunt: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO indexer_sync (instance_id, level, proxy_url, drift_check_hours, purge_before_hunt, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET level = excluded.level, proxy_url = excluded.proxy_url,
           drift_check_hours = excluded.drift_check_hours, purge_before_hunt = excluded.purge_before_hunt,
           updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(level)
    .bind(proxy_url)
    .bind(drift_check_hours)
    .bind(purge_before_hunt)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn record_sync_run(
    db: &SqlitePool,
    instance_id: i64,
    result_json: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE indexer_sync SET last_run_at = ?, last_result_json = ? WHERE instance_id = ?")
        .bind(now)
        .bind(result_json)
        .bind(instance_id)
        .execute(db)
        .await?;
    Ok(())
}

// ---- outbound proxy --------------------------------------------------------------------------

pub async fn set_outbound_proxy(db: impl SqliteExecutor<'_>, id: i64, proxy: Option<i64>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE indexer SET proxy_id = ? WHERE id = ?").bind(proxy).bind(id).execute(db).await?;
    Ok(())
}

// ---- usage and budgets -----------------------------------------------------------------------

/// UTC day number of a Unix time.
pub fn day_of(now: i64) -> i64 {
    now.div_euclid(86_400)
}

/// Unix hour of a Unix time; its day is `hour.div_euclid(24)`.
pub fn hour_of(now: i64) -> i64 {
    now.div_euclid(3_600)
}

/// Hourly statistics are kept this many hours (31 days).
pub const HOURLY_KEEP: i64 = 31 * 24;

/// Seconds until the next UTC midnight.
pub fn secs_to_midnight(now: i64) -> u64 {
    (86_400 - now.rem_euclid(86_400)) as u64
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct UsageRow {
    pub day: i64,
    pub queries: i64,
    pub cache_hits: i64,
    pub stale_served: i64,
    pub grabs: i64,
    pub errors: i64,
    pub grab_checks: i64,
    pub grab_incomplete: i64,
    pub grab_unchecked: i64,
    pub grab_elsewhere: i64,
}

/// Count one `column` (`queries` or `grabs`) for the day, unless it has reached `limit`. One
/// upsert: a separate `INSERT OR IGNORE` of the day row took the write lock a second time on
/// every upstream call. `false` = no budget left.
async fn take(db: &SqlitePool, id: i64, day: i64, column: &str, limit: Option<i64>) -> Result<bool, sqlx::Error> {
    let col = match column {
        "queries" | "grabs" => column,
        _ => return Ok(false),
    };
    let r = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO indexer_usage (indexer_id, day, {col}) SELECT ?1, ?2, 1 WHERE ?3 IS NULL OR ?3 > 0
         ON CONFLICT (indexer_id, day) DO UPDATE SET {col} = {col} + 1 WHERE ?3 IS NULL OR {col} < ?3"
    )))
    .bind(id)
    .bind(day)
    .bind(limit)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Count one upstream query, unless the day's limit is spent. `false` = no budget left.
pub async fn take_query(db: &SqlitePool, id: i64, day: i64, limit: Option<i64>) -> Result<bool, sqlx::Error> {
    take(db, id, day, "queries", limit).await
}

/// What a limit counts over (spec §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LimitUnit {
    /// The UTC calendar day: resets at midnight.
    #[default]
    Day,
    /// The last 24 hours, counted in whole UTC hours (the 24 including the current one).
    Rolling,
    /// The current UTC hour.
    Hour,
}

impl LimitUnit {
    pub fn parse(s: &str) -> Option<LimitUnit> {
        match s {
            "day" => Some(LimitUnit::Day),
            "rolling" => Some(LimitUnit::Rolling),
            "hour" => Some(LimitUnit::Hour),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LimitUnit::Day => "day",
            LimitUnit::Rolling => "rolling",
            LimitUnit::Hour => "hour",
        }
    }

    /// How many whole hours the window holds; `None` for the calendar day.
    pub fn window_hours(self) -> Option<i64> {
        match self {
            LimitUnit::Day => None,
            LimitUnit::Rolling => Some(24),
            LimitUnit::Hour => Some(1),
        }
    }

    /// Seconds until a limit of this unit has room again at the soonest: midnight for a day, the next
    /// hour for the others (a rolling window frees its oldest hour then).
    pub fn retry_secs(self, now: i64) -> u64 {
        match self {
            LimitUnit::Day => secs_to_midnight(now),
            _ => u64::try_from(3_600 - now.rem_euclid(3_600)).unwrap_or(1),
        }
    }

    /// A day's worth of this unit's limit, for forecasts that think in days.
    pub fn per_day(self, limit: i64) -> i64 {
        match self {
            LimitUnit::Hour => limit.saturating_mul(24),
            _ => limit,
        }
    }
}

/// Count one `column` (`queries` or `grabs`) against a limit of `unit`, unless it is spent. A calendar
/// day is the day row of `indexer_usage` (one upsert); a rolling or hourly limit adds to the hour
/// row of `indexer_take_hour` only while the sum of the window's rows (at most 24, a primary-key
/// range) is below `limit`, in the one statement, so two calls cannot both take the last place; the
/// day row is counted too, as the statistics read it. Without a limit only the day row counts.
pub async fn take_in(
    db: &SqlitePool,
    id: i64,
    now: i64,
    column: &str,
    limit: Option<i64>,
    unit: LimitUnit,
) -> Result<bool, sqlx::Error> {
    let col = match column {
        "queries" | "grabs" => column,
        _ => return Ok(false),
    };
    let (Some(window), Some(limit)) = (unit.window_hours(), limit) else {
        return take(db, id, day_of(now), col, limit).await;
    };
    let sum = format!(
        "(SELECT COALESCE(SUM({col}), 0) FROM indexer_take_hour WHERE indexer_id = ?1 AND hour > ?2 - ?4 AND hour <= ?2)"
    );
    let r = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO indexer_take_hour (indexer_id, hour, {col}) SELECT ?1, ?2, 1 WHERE {sum} < ?3
         ON CONFLICT (indexer_id, hour) DO UPDATE SET {col} = {col} + 1 WHERE {sum} < ?3"
    )))
    .bind(id)
    .bind(hour_of(now))
    .bind(limit)
    .bind(window)
    .execute(db)
    .await?;
    if r.rows_affected() == 0 {
        return Ok(false);
    }
    take(db, id, day_of(now), col, None).await?;
    Ok(true)
}

/// What a limit of `unit` has counted so far: the day row, or the window's hour rows.
pub async fn used_in(db: &SqlitePool, id: i64, now: i64, column: &str, unit: LimitUnit) -> Result<i64, sqlx::Error> {
    let col = match column {
        "queries" | "grabs" => column,
        _ => return Ok(0),
    };
    match unit.window_hours() {
        None => {
            let u = usage_day(db, id, day_of(now)).await?;
            Ok(if col == "queries" { u.queries } else { u.grabs })
        }
        Some(window) => {
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT COALESCE(SUM({col}), 0) FROM indexer_take_hour WHERE indexer_id = ? AND hour > ? AND hour <= ?"
            )))
            .bind(id)
            .bind(hour_of(now) - window)
            .bind(hour_of(now))
            .fetch_one(db)
            .await
        }
    }
}

/// Count one grab (a release file fetched from the indexer), unless the day's limit is spent.
pub async fn take_grab(db: &SqlitePool, id: i64, day: i64, limit: Option<i64>) -> Result<bool, sqlx::Error> {
    take(db, id, day, "grabs", limit).await
}

/// Add to one of the informational counters (`cache_hits`, `stale_served`, `errors`).
pub async fn bump(db: &SqlitePool, id: i64, day: i64, column: &str) -> Result<(), sqlx::Error> {
    let col = match column {
        "cache_hits" | "stale_served" | "errors" => column,
        _ => return Ok(()),
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO indexer_usage (indexer_id, day, {col}) VALUES (?, ?, 1)
         ON CONFLICT (indexer_id, day) DO UPDATE SET {col} = {col} + 1"
    )))
    .bind(id)
    .bind(day)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn usage_since(db: &SqlitePool, id: i64, from_day: i64) -> Result<Vec<UsageRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT day, queries, cache_hits, stale_served, grabs, errors, grab_checks, grab_incomplete, grab_unchecked,
         grab_elsewhere FROM indexer_usage
         WHERE indexer_id = ? AND day >= ? ORDER BY day",
    )
    .bind(id)
    .bind(from_day)
    .fetch_all(db)
    .await
}

pub async fn usage_day(db: &SqlitePool, id: i64, day: i64) -> Result<UsageRow, sqlx::Error> {
    Ok(sqlx::query_as(
        "SELECT day, queries, cache_hits, stale_served, grabs, errors, grab_checks, grab_incomplete, grab_unchecked,
         grab_elsewhere FROM indexer_usage WHERE indexer_id = ? AND day = ?",
    )
    .bind(id)
    .bind(day)
    .fetch_optional(db)
    .await?
    .unwrap_or(UsageRow { day, ..UsageRow::default() }))
}

/// True if the instance has linked, enabled indexers and none of them can take a search now: each
/// has spent the part of its day's query limit a search may use (all but a fifth, kept for RSS:
/// [`IndexerRow::search_limit`]), is backing off, or had its credentials refused. The *arr never
/// learns this (the proxy answers it with empty pages), so the hunt must not search into it.
pub async fn all_linked_unavailable(db: &SqlitePool, instance_id: i64, now: i64) -> Result<bool, sqlx::Error> {
    let (total, out): (i64, i64) = sqlx::query_as(
        // What the limit counted: the day's row, or the window's hour rows (a primary-key range).
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN (i.queries_per_day IS NOT NULL
                AND COALESCE(CASE i.queries_unit WHEN 'day' THEN u.queries ELSE
                  (SELECT SUM(h.queries) FROM indexer_take_hour h WHERE h.indexer_id = i.id
                     AND h.hour > ? - CASE i.queries_unit WHEN 'hour' THEN 1 ELSE 24 END AND h.hour <= ?) END, 0)
                    >= i.queries_per_day - i.queries_per_day / 5)
                OR COALESCE(i.backoff_until, 0) > ? THEN 1 ELSE 0 END), 0)
         FROM indexer_link l JOIN indexer i ON i.id = l.indexer_id
         LEFT JOIN indexer_usage u ON u.indexer_id = i.id AND u.day = ?
         WHERE l.instance_id = ? AND l.enabled = 1 AND i.enabled = 1",
    )
    .bind(hour_of(now))
    .bind(hour_of(now))
    .bind(now)
    .bind(day_of(now))
    .bind(instance_id)
    .fetch_one(db)
    .await?;
    Ok(total > 0 && out == total)
}

// ---- release files ---------------------------------------------------------------------------

pub async fn file_get(db: &SqlitePool, key: &[u8], now: i64) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as("SELECT content_type, body FROM file_cache WHERE key = ? AND expires_at > ?")
        .bind(key)
        .bind(now)
        .fetch_optional(db)
        .await
}

pub async fn file_put(
    db: &SqlitePool,
    key: &[u8],
    indexer_id: i64,
    content_type: &str,
    body: &[u8],
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO file_cache (key, indexer_id, content_type, body, expires_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (key) DO UPDATE SET content_type = excluded.content_type, body = excluded.body,
           expires_at = excluded.expires_at",
    )
    .bind(key)
    .bind(indexer_id)
    .bind(content_type)
    .bind(body)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn file_trim(db: &SqlitePool, now: i64) -> Result<u64, sqlx::Error> {
    super::delete_batched(
        db,
        "DELETE FROM file_cache WHERE key IN (SELECT key FROM file_cache WHERE expires_at <= ? LIMIT ?)",
        |q| q.bind(now),
    )
    .await
}

/// Forget usage older than `before_day` (a year is plenty for the charts).
pub async fn usage_trim(db: &SqlitePool, before_day: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM indexer_usage WHERE day < ?").bind(before_day).execute(db).await?.rows_affected())
}

// ---- call statistics -------------------------------------------------------------------------

/// What to add to one `indexer_call` row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallAdd {
    pub calls: i64,
    pub ms_sum: i64,
    pub ms_max: i64,
    pub results: i64,
    pub empty: i64,
}

/// `(indexer, hour, kind, outcome, bucket)`: the key of an `indexer_call_hour` row, and with the
/// hour's day of an `indexer_call` row.
pub type CallKey = (i64, i64, &'static str, &'static str, i64);

/// Add counted calls to the daily and the hourly table in one transaction (the service batches
/// them like the usage counters).
pub async fn calls_add_many(db: &SqlitePool, adds: &[(CallKey, CallAdd)]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for ((id, hour, kind, outcome, bucket), a) in adds {
        for (table, period, at) in [("indexer_call", "day", hour.div_euclid(24)), ("indexer_call_hour", "hour", *hour)]
        {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {table} (indexer_id, {period}, kind, outcome, bucket, calls, ms_sum, ms_max, results, empty)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (indexer_id, {period}, kind, outcome, bucket) DO UPDATE SET calls = calls + excluded.calls,
                   ms_sum = ms_sum + excluded.ms_sum, ms_max = MAX(ms_max, excluded.ms_max),
                   results = results + excluded.results, empty = empty + excluded.empty"
            )))
            .bind(id)
            .bind(at)
            .bind(kind)
            .bind(outcome)
            .bind(bucket)
            .bind(a.calls)
            .bind(a.ms_sum)
            .bind(a.ms_max)
            .bind(a.results)
            .bind(a.empty)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CallRow {
    pub indexer_id: i64,
    /// The UTC day, or the unix hour for hourly rows.
    pub period: i64,
    pub kind: String,
    pub outcome: String,
    pub bucket: i64,
    pub calls: i64,
    pub ms_sum: i64,
    pub ms_max: i64,
    pub results: i64,
    pub empty: i64,
}

/// Every indexer's call rows from `from_day` on.
pub async fn calls_since(db: &SqlitePool, from_day: i64) -> Result<Vec<CallRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer_id, day AS period, kind, outcome, bucket, calls, ms_sum, ms_max, results, empty
         FROM indexer_call WHERE day >= ? ORDER BY indexer_id, day",
    )
    .bind(from_day)
    .fetch_all(db)
    .await
}

/// Every indexer's hourly call rows from `from_hour` on.
pub async fn calls_since_hour(db: &SqlitePool, from_hour: i64) -> Result<Vec<CallRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer_id, hour AS period, kind, outcome, bucket, calls, ms_sum, ms_max, results, empty
         FROM indexer_call_hour WHERE hour >= ? ORDER BY indexer_id, hour",
    )
    .bind(from_hour)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct IndexerUsageRow {
    pub indexer_id: i64,
    pub day: i64,
    pub queries: i64,
    pub cache_hits: i64,
    pub stale_served: i64,
    pub grabs: i64,
    pub errors: i64,
}

/// Every indexer's completeness checks of `/dl` (spec §5.8) from `from_day` on: indexer →
/// (checked, incomplete, unchecked, served elsewhere). One range read of the day rows.
pub async fn grab_checks_since(
    db: &SqlitePool,
    from_day: i64,
) -> Result<std::collections::HashMap<i64, (i64, i64, i64, i64)>, sqlx::Error> {
    let rows: Vec<(i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT indexer_id, SUM(grab_checks), SUM(grab_incomplete), SUM(grab_unchecked), SUM(grab_elsewhere)
         FROM indexer_usage
         WHERE day >= ? GROUP BY indexer_id",
    )
    .bind(from_day)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(id, a, b, c, d)| (id, (a, b, c, d))).collect())
}

/// Every indexer's usage counters from `from_day` on.
pub async fn usage_all_since(db: &SqlitePool, from_day: i64) -> Result<Vec<IndexerUsageRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer_id, day, queries, cache_hits, stale_served, grabs, errors FROM indexer_usage
         WHERE day >= ? ORDER BY indexer_id, day",
    )
    .bind(from_day)
    .fetch_all(db)
    .await
}

/// Every indexer's hourly cache counters from `from_hour` on, as usage rows (`day` holds the hour;
/// queries and grabs per hour are counted from the calls instead).
pub async fn usage_all_since_hour(db: &SqlitePool, from_hour: i64) -> Result<Vec<IndexerUsageRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer_id, hour AS day, 0 AS queries, cache_hits, stale_served, 0 AS grabs, 0 AS errors
         FROM indexer_usage_hour WHERE hour >= ? ORDER BY indexer_id, hour",
    )
    .bind(from_hour)
    .fetch_all(db)
    .await
}

/// Forget call statistics older than `before_day`.
pub async fn calls_trim(db: &SqlitePool, before_day: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM indexer_call WHERE day < ?").bind(before_day).execute(db).await?.rows_affected())
}

/// Forget hourly statistics (calls and cache counters) older than `before_hour`.
pub async fn hourly_trim(db: &SqlitePool, before_hour: i64) -> Result<u64, sqlx::Error> {
    let calls = sqlx::query("DELETE FROM indexer_call_hour WHERE hour < ?").bind(before_hour).execute(db).await?;
    let usage = sqlx::query("DELETE FROM indexer_usage_hour WHERE hour < ?").bind(before_hour).execute(db).await?;
    let take = sqlx::query("DELETE FROM indexer_take_hour WHERE hour < ?").bind(before_hour).execute(db).await?;
    Ok(calls.rows_affected() + usage.rows_affected() + take.rows_affected())
}

// ---- answer statistics -----------------------------------------------------------------------

/// What to add to one `proxy_answer` row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnswerAdd {
    pub answers: i64,
    pub ms_sum: i64,
    pub ms_max: i64,
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
}

/// `(hour, instance, indexer, kind, origin, bucket)`, the key of a `proxy_answer` row.
pub type AnswerKey = (i64, i64, i64, &'static str, &'static str, i64);

/// Add counted answers in one transaction (batched like the call statistics). An answer for an
/// instance or indexer deleted since is dropped by the foreign keys rather than failing the batch.
pub async fn answers_add_many(db: &SqlitePool, adds: &[(AnswerKey, AnswerAdd)]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for ((hour, instance, indexer, kind, origin, bucket), a) in adds {
        sqlx::query(
            "INSERT INTO proxy_answer (hour, instance_id, indexer_id, kind, origin, bucket, answers, ms_sum, ms_max,
               releases, filtered, extras)
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
             WHERE EXISTS (SELECT 1 FROM instance WHERE id = ?) AND EXISTS (SELECT 1 FROM indexer WHERE id = ?)
             ON CONFLICT (hour, instance_id, indexer_id, kind, origin, bucket) DO UPDATE SET
               answers = answers + excluded.answers, ms_sum = ms_sum + excluded.ms_sum,
               ms_max = MAX(ms_max, excluded.ms_max), releases = releases + excluded.releases,
               filtered = filtered + excluded.filtered, extras = extras + excluded.extras",
        )
        .bind(hour)
        .bind(instance)
        .bind(indexer)
        .bind(kind)
        .bind(origin)
        .bind(bucket)
        .bind(a.answers)
        .bind(a.ms_sum)
        .bind(a.ms_max)
        .bind(a.releases)
        .bind(a.filtered)
        .bind(a.extras)
        .bind(instance)
        .bind(indexer)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AnswerRow {
    pub hour: i64,
    pub instance_id: i64,
    pub indexer_id: i64,
    pub kind: String,
    pub origin: String,
    pub bucket: i64,
    pub answers: i64,
    pub ms_sum: i64,
    pub ms_max: i64,
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
}

/// Answer rows from `from_hour` on, optionally for one instance and one indexer.
pub async fn answers_since(
    db: &SqlitePool,
    from_hour: i64,
    instance: Option<i64>,
    indexer: Option<i64>,
) -> Result<Vec<AnswerRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT hour, instance_id, indexer_id, kind, origin, bucket, answers, ms_sum, ms_max, releases, filtered,
           extras FROM proxy_answer
         WHERE hour >= ? AND (? IS NULL OR instance_id = ?) AND (? IS NULL OR indexer_id = ?)
         ORDER BY hour",
    )
    .bind(from_hour)
    .bind(instance)
    .bind(instance)
    .bind(indexer)
    .bind(indexer)
    .fetch_all(db)
    .await
}

/// Forget answer statistics older than `before_hour`.
pub async fn answers_trim(db: &SqlitePool, before_hour: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM proxy_answer WHERE hour < ?").bind(before_hour).execute(db).await?.rows_affected())
}

// ---- RSS prefetch (spec §7.6) ----------------------------------------------------------------

/// Note that the *arr polled these feeds: `(indexer, cache key, canonical query, when)`. A feed of an
/// indexer deleted since is dropped by the foreign key check rather than failing the batch.
pub async fn feeds_note_many(db: &SqlitePool, feeds: &[(i64, [u8; 32], String, i64)]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for (indexer, key, query, at) in feeds {
        sqlx::query(
            "INSERT INTO rss_feed (indexer_id, key, query, polled_at) SELECT ?, ?, ?, ?
             WHERE EXISTS (SELECT 1 FROM indexer WHERE id = ?)
             ON CONFLICT (indexer_id, key) DO UPDATE SET query = excluded.query,
               polled_at = MAX(polled_at, excluded.polled_at)",
        )
        .bind(indexer)
        .bind(&key[..])
        .bind(query)
        .bind(at)
        .bind(indexer)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FeedRow {
    pub key: Vec<u8>,
    pub query: String,
    pub polled_at: i64,
    /// When the cached answer for the feed was fetched, if one is cached.
    pub fetched_at: Option<i64>,
}

/// The feeds of `indexer_id` an *arr polled since `since`, most recently polled first.
pub async fn feeds_active(
    db: &SqlitePool,
    indexer_id: i64,
    since: i64,
    limit: i64,
) -> Result<Vec<FeedRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT f.key, f.query, f.polled_at, c.created_at AS fetched_at FROM rss_feed f
         LEFT JOIN cache_entry c ON c.key = f.key
         WHERE f.indexer_id = ? AND f.polled_at >= ? ORDER BY f.polled_at DESC LIMIT ?",
    )
    .bind(indexer_id)
    .bind(since)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// How many feeds of each indexer an *arr polled since `since`.
pub async fn feeds_count(db: &SqlitePool, indexer_id: i64, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM rss_feed WHERE indexer_id = ? AND polled_at >= ?")
        .bind(indexer_id)
        .bind(since)
        .fetch_one(db)
        .await
}

/// Forget feeds nobody polled since `before`.
pub async fn feeds_trim(db: &SqlitePool, before: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM rss_feed WHERE polled_at < ?").bind(before).execute(db).await?.rows_affected())
}

// ---- request log (spec §8.5) ------------------------------------------------------------------

/// One logged request, as `requests_add_many` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestAdd {
    pub at: i64,
    pub instance_id: Option<i64>,
    pub indexer_id: i64,
    pub kind: &'static str,
    pub source: &'static str,
    pub query: Option<String>,
    pub title: Option<String>,
    pub origin: &'static str,
    pub error: Option<&'static str>,
    pub ms: i64,
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
}

/// Write logged requests in one transaction. A request for an instance or indexer deleted since is
/// dropped rather than failing the batch.
pub async fn requests_add_many(db: &SqlitePool, rows: &[RequestAdd]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for r in rows {
        insert_request(&mut tx, r, None, None).await?;
    }
    tx.commit().await
}

async fn insert_request(
    conn: &mut sqlx::SqliteConnection,
    r: &RequestAdd,
    arr_request: Option<i64>,
    client: Option<i64>,
) -> Result<(), sqlx::Error> {
    // A manual search stays anonymous whoever logs it: what was asked and taken is never stored.
    let manual = r.source == "manual";
    sqlx::query(
        "INSERT INTO indexer_request (at, instance_id, indexer_id, kind, source, query, title, origin, error, ms,
           releases, filtered, extras, arr_request_id, client_id)
         SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
         WHERE EXISTS (SELECT 1 FROM indexer WHERE id = ?)
           AND (? IS NULL OR EXISTS (SELECT 1 FROM instance WHERE id = ?))",
    )
    .bind(r.at)
    .bind(r.instance_id)
    .bind(r.indexer_id)
    .bind(r.kind)
    .bind(r.source)
    .bind(r.query.as_ref().filter(|_| !manual))
    .bind(r.title.as_ref().filter(|_| !manual))
    .bind(r.origin)
    .bind(r.error)
    .bind(r.ms)
    .bind(r.releases)
    .bind(r.filtered)
    .bind(r.extras)
    .bind(arr_request)
    .bind(client)
    .bind(r.indexer_id)
    .bind(r.instance_id)
    .bind(r.instance_id)
    .execute(conn)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RequestRow {
    pub id: i64,
    pub at: i64,
    pub instance_id: Option<i64>,
    pub instance_name: Option<String>,
    pub indexer_id: i64,
    pub indexer_name: String,
    pub kind: String,
    pub source: String,
    pub query: Option<String>,
    pub title: Option<String>,
    pub origin: String,
    pub error: Option<String>,
    pub ms: i64,
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
    /// The *arr request this answer was part of (§8.6), while it is kept.
    pub arr_request_id: Option<i64>,
    /// The client key that asked, for source `client`.
    pub client_name: Option<String>,
}

/// Which logged requests to list; every field narrows.
#[derive(Debug, Clone, Default)]
pub struct RequestFilter<'a> {
    pub indexer: Option<i64>,
    pub instance: Option<i64>,
    pub kind: Option<&'a str>,
    pub source: Option<&'a str>,
    pub origin: Option<&'a str>,
    /// Only answers whose *arr request brought a release with this text in its title (§8.6).
    pub release: Option<&'a str>,
    /// Only failed requests with one of these error codes (empty: no constraint).
    pub errors: Vec<&'a str>,
    /// Leaves out failed requests with one of these error codes; the rest stay.
    pub skip_errors: Vec<&'a str>,
    /// Only rows from this Unix second on.
    pub since: Option<i64>,
    /// Only rows with a smaller id (the page before).
    pub before: Option<i64>,
}

/// A code list as the JSON array `json_each` reads; `None` when empty (no constraint).
fn code_list(codes: &[&str]) -> Option<String> {
    (!codes.is_empty()).then(|| serde_json::Value::from(codes.to_vec()).to_string())
}

/// `%text%` for `LIKE … ESCAPE '\'`.
fn contains_pattern(text: &str) -> String {
    format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// The request log's listing. The release subquery names no column of `r`: correlated
/// (`WHERE indexer_id = r.indexer_id`) it was run again for every logged request, each time over
/// every kept release, and `?release=` on a large log never
/// answered in the 30 s allowed. Uncorrelated, SQLite runs it once into a temporary index.
const REQUESTS_LIST: &str = "SELECT r.id, r.at, r.instance_id, i.name AS instance_name, r.indexer_id,
       x.name AS indexer_name, r.kind, r.source, r.query, r.title, r.origin, r.error, r.ms, r.releases, r.filtered,
       r.extras, r.arr_request_id, c.name AS client_name
     FROM indexer_request r JOIN indexer x ON x.id = r.indexer_id LEFT JOIN instance i ON i.id = r.instance_id
       LEFT JOIN client_key c ON c.id = r.client_id
     WHERE (? IS NULL OR r.indexer_id = ?) AND (? IS NULL OR r.instance_id = ?) AND (? IS NULL OR r.kind = ?)
       AND (? IS NULL OR r.source = ?) AND (? IS NULL OR r.origin = ?) AND (? IS NULL OR r.id < ?)
       AND (? IS NULL OR r.error IN (SELECT value FROM json_each(?)))
       AND (? IS NULL OR r.error IS NULL OR r.error NOT IN (SELECT value FROM json_each(?)))
       AND (? IS NULL OR r.at >= ?)
       AND (? IS NULL OR (r.arr_request_id, r.indexer_id) IN (SELECT request_id, indexer_id FROM arr_request_release
              WHERE title LIKE ? ESCAPE '\\' OR sent_title LIKE ? ESCAPE '\\'))
     ORDER BY r.id DESC LIMIT ?";

/// Logged requests, newest first.
pub async fn requests_list(db: &SqlitePool, f: &RequestFilter<'_>, limit: i64) -> Result<Vec<RequestRow>, sqlx::Error> {
    let (errors, skip_errors) = (code_list(&f.errors), code_list(&f.skip_errors));
    sqlx::query_as(REQUESTS_LIST)
        .bind(f.indexer)
        .bind(f.indexer)
        .bind(f.instance)
        .bind(f.instance)
        .bind(f.kind)
        .bind(f.kind)
        .bind(f.source)
        .bind(f.source)
        .bind(f.origin)
        .bind(f.origin)
        .bind(f.before)
        .bind(f.before)
        .bind(errors.as_deref())
        .bind(errors.as_deref())
        .bind(skip_errors.as_deref())
        .bind(skip_errors.as_deref())
        .bind(f.since)
        .bind(f.since)
        .bind(f.release)
        .bind(f.release.map(contains_pattern))
        .bind(f.release.map(contains_pattern))
        .bind(limit)
        .fetch_all(db)
        .await
}

/// Keep the request log to its newest `keep` rows and to rows from `since` on.
pub async fn requests_trim(db: &SqlitePool, keep: i64, since: i64) -> Result<u64, sqlx::Error> {
    ring_trim(db, "indexer_request", 200, keep, since).await
}

/// Delete the rows of `table` (an `id` key and an indexed `at`) older than `since`, and all but the
/// newest `keep`, `batch` rows per statement through [`super::delete_batched_by`]. One statement
/// each held the write lock for seconds once a few thousand rows (with their cascades) were due.
async fn ring_trim(
    db: &SqlitePool,
    table: &'static str,
    batch: i64,
    keep: i64,
    since: i64,
) -> Result<u64, sqlx::Error> {
    let newest_gone: Option<i64> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT id FROM {table} ORDER BY id DESC LIMIT 1 OFFSET ?")))
            .bind(keep)
            .fetch_optional(db)
            .await?;
    let old = format!("DELETE FROM {table} WHERE id IN (SELECT id FROM {table} WHERE at < ? ORDER BY id LIMIT ?)");
    let mut n = super::delete_batched_by(db, &old, batch, |q| q.bind(since)).await?;
    if let Some(last) = newest_gone {
        let over =
            format!("DELETE FROM {table} WHERE id IN (SELECT id FROM {table} WHERE id <= ? ORDER BY id LIMIT ?)");
        n += super::delete_batched_by(db, &over, batch, |q| q.bind(last)).await?;
    }
    Ok(n)
}

// ---- what each *arr request got (spec §8.6) ------------------------------------------------------

/// One release of an *arr request and what predatarr did with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAdd {
    pub indexer_id: i64,
    pub title: String,
    pub sent_title: Option<String>,
    pub would_title: Option<String>,
    pub title_ambiguous: bool,
    pub size: i64,
    pub seeders: Option<i64>,
    pub decision: &'static str,
    pub rule: Option<&'static str>,
    pub profile_id: Option<i64>,
    pub note: Option<&'static str>,
}

/// An *arr request with its indexers' answers (the request log rows, §8.5) and its releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrRequestAdd {
    pub at: i64,
    pub instance_id: i64,
    pub entry: String,
    pub kind: &'static str,
    pub query: String,
    pub ms: i64,
    pub note: Option<&'static str>,
    /// Indexers behind the entry that were not asked, and why.
    pub skipped: Vec<(i64, &'static str)>,
    pub legs: Vec<RequestAdd>,
    pub releases: Vec<ReleaseAdd>,
}

/// Most releases kept per *arr request; the counts still cover every release.
pub const ARR_REQUEST_RELEASES_MAX: usize = 500;

/// A log row on its own (a grab, a prefetch) or an *arr request with its rows, in arrival order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Logged {
    Request(RequestAdd),
    Arr(ArrRequestAdd),
    /// A call of a client key (spec §5.11) and the client.
    Client(RequestAdd, i64),
    /// A release the *arr downloaded, for who else offered it (spec §8.3.1).
    Offer(super::grab_offers::OfferAdd),
}

/// Write what was logged, in order, so ids follow arrival. A row for an instance
/// or indexer deleted since is dropped.
pub async fn log_add_many(db: &SqlitePool, rows: &[Logged]) -> Result<(), sqlx::Error> {
    // Through Bulk, each logged row (an *arr request with its legs and releases) whole in one
    // transaction: after a stall the backlog can be 20 000 requests and 200 000 releases, and one
    // transaction over all of them held the write lock for seconds, which made the next backlog
    // larger still.
    let mut bulk = super::Bulk::new(db);
    for row in rows {
        let conn = bulk.conn().await?;
        match row {
            Logged::Request(r) => insert_request(conn, r, None, None).await?,
            Logged::Client(r, client) => insert_request(conn, r, None, Some(*client)).await?,
            Logged::Arr(a) => insert_arr_request(conn, a).await?,
            Logged::Offer(o) => super::grab_offers::insert(conn, o).await?,
        }
    }
    bulk.commit().await
}

/// An *arr request, its log rows and its releases.
async fn insert_arr_request(conn: &mut sqlx::SqliteConnection, r: &ArrRequestAdd) -> Result<(), sqlx::Error> {
    {
        let count = |d: &str| r.releases.iter().filter(|x| x.decision == d).count() as i64;
        let skipped = serde_json::to_string(
            &r.skipped
                .iter()
                .map(|(ix, why)| serde_json::json!({ "indexer_id": ix, "reason": why }))
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".to_owned());
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO arr_request (at, instance_id, entry, kind, query, ms, note, received, sent, filtered, renamed,
               dropped, skipped, truncated)
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM instance WHERE id = ?)
             RETURNING id",
        )
        .bind(r.at)
        .bind(r.instance_id)
        .bind(&r.entry)
        .bind(r.kind)
        .bind(&r.query)
        .bind(r.ms)
        .bind(r.note)
        .bind(r.releases.len() as i64)
        .bind(count("sent"))
        .bind(count("filtered"))
        .bind(r.releases.iter().filter(|x| x.sent_title.is_some()).count() as i64)
        .bind(count("min_seeders") + count("no_link"))
        .bind(skipped)
        .bind(r.releases.len() > ARR_REQUEST_RELEASES_MAX)
        .bind(r.instance_id)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(id) = id else { return Ok(()) };
        for l in &r.legs {
            insert_request(&mut *conn, l, Some(id), None).await?;
        }
        // Several rows per statement: a search can bring hundreds.
        let kept = &r.releases[..r.releases.len().min(ARR_REQUEST_RELEASES_MAX)];
        for (chunk_no, chunk) in kept.chunks(50).enumerate() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO arr_request_release (request_id, pos, indexer_id, title, sent_title, would_title,
                   title_ambiguous, size, seeders, decision, rule, profile_id, note) ",
            );
            qb.push_values(chunk.iter().enumerate(), |mut b, (i, x)| {
                b.push_bind(id)
                    .push_bind((chunk_no * 50 + i) as i64)
                    .push_bind(x.indexer_id)
                    .push_bind(&x.title)
                    .push_bind(&x.sent_title)
                    .push_bind(&x.would_title)
                    .push_bind(x.title_ambiguous)
                    .push_bind(x.size)
                    .push_bind(x.seeders)
                    .push_bind(x.decision)
                    .push_bind(x.rule)
                    .push_bind(x.profile_id)
                    .push_bind(x.note);
            });
            qb.build().execute(&mut *conn).await?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ArrRequestRow {
    pub id: i64,
    pub at: i64,
    pub instance_id: i64,
    pub instance_name: String,
    pub entry: String,
    pub kind: String,
    pub query: String,
    pub ms: i64,
    pub note: Option<String>,
    pub received: i64,
    pub sent: i64,
    pub filtered: i64,
    pub renamed: i64,
    pub dropped: i64,
    pub skipped: String,
    pub truncated: bool,
}

pub async fn arr_request_get(db: &SqlitePool, id: i64) -> Result<Option<ArrRequestRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.id, a.at, a.instance_id, i.name AS instance_name, a.entry, a.kind, a.query, a.ms, a.note, a.received,
           a.sent, a.filtered, a.renamed, a.dropped, a.skipped, a.truncated
         FROM arr_request a JOIN instance i ON i.id = a.instance_id WHERE a.id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

/// The request log rows of an *arr request, in the order they were written.
pub async fn arr_request_legs(db: &SqlitePool, id: i64) -> Result<Vec<RequestRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.id, r.at, r.instance_id, i.name AS instance_name, r.indexer_id, x.name AS indexer_name, r.kind,
           r.source, r.query, r.title, r.origin, r.error, r.ms, r.releases, r.filtered, r.extras, r.arr_request_id,
           c.name AS client_name
         FROM indexer_request r JOIN indexer x ON x.id = r.indexer_id LEFT JOIN instance i ON i.id = r.instance_id
           LEFT JOIN client_key c ON c.id = r.client_id
         WHERE r.arr_request_id = ? ORDER BY r.id",
    )
    .bind(id)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ReleaseRow {
    pub pos: i64,
    pub indexer_id: i64,
    pub indexer_name: Option<String>,
    pub title: String,
    pub sent_title: Option<String>,
    pub would_title: Option<String>,
    pub title_ambiguous: bool,
    pub size: i64,
    pub seeders: Option<i64>,
    pub decision: String,
    pub rule: Option<String>,
    pub profile_id: Option<i64>,
    pub note: Option<String>,
}

pub async fn arr_request_releases(db: &SqlitePool, id: i64) -> Result<Vec<ReleaseRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.pos, r.indexer_id, x.name AS indexer_name, r.title, r.sent_title, r.would_title, r.title_ambiguous,
           r.size, r.seeders, r.decision, r.rule, r.profile_id, r.note
         FROM arr_request_release r LEFT JOIN indexer x ON x.id = r.indexer_id
         WHERE r.request_id = ? ORDER BY r.pos",
    )
    .bind(id)
    .fetch_all(db)
    .await
}

/// The releases of the kept *arr request details from `since` on (of one instance, or all), counted
/// by what happened to them: `(decision, rule, note, releases)`, most first.
pub async fn arr_release_decisions(
    db: &SqlitePool,
    instance: Option<i64>,
    since: i64,
) -> Result<Vec<(String, Option<String>, Option<String>, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.decision, r.rule, r.note, COUNT(*) AS n
         FROM arr_request a JOIN arr_request_release r ON r.request_id = a.id
         WHERE a.at >= ?1 AND (?2 IS NULL OR a.instance_id = ?2)
         GROUP BY r.decision, r.rule, r.note ORDER BY n DESC, r.decision, r.rule, r.note",
    )
    .bind(since)
    .bind(instance)
    .fetch_all(db)
    .await
}

/// The newest releases one rule decided in those request details:
/// `(request id, at, instance id, indexer id, title)`.
pub async fn arr_release_samples(
    db: &SqlitePool,
    instance: Option<i64>,
    since: i64,
    rule: &str,
    limit: i64,
) -> Result<Vec<(i64, i64, i64, i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.id, a.at, a.instance_id, r.indexer_id, r.title
         FROM arr_request a JOIN arr_request_release r ON r.request_id = a.id
         WHERE a.at >= ?1 AND (?2 IS NULL OR a.instance_id = ?2) AND r.rule = ?3
         ORDER BY a.id DESC, r.pos LIMIT ?4",
    )
    .bind(since)
    .bind(instance)
    .bind(rule)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Keep the newest `keep` *arr requests from `since` on; their releases go with them, and log rows
/// that pointed at them stay without the link.
pub async fn arr_requests_trim(db: &SqlitePool, keep: i64, since: i64) -> Result<u64, sqlx::Error> {
    // Each request takes up to ARR_REQUEST_RELEASES_MAX release rows and unlinks its log rows with
    // it: a few per statement.
    ring_trim(db, "arr_request", 10, keep, since).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SQLite's plan for the request log listing with a release text: the release subquery runs
    /// once, not once per logged request.
    #[tokio::test]
    async fn the_release_search_reads_the_releases_once() {
        let db = crate::db::open_memory().await.unwrap();
        let sql = format!("EXPLAIN QUERY PLAN {REQUESTS_LIST}");
        let mut q = sqlx::query_as::<_, (i64, i64, i64, String)>(sqlx::AssertSqlSafe(sql));
        for _ in 0..12 {
            q = q.bind(None::<i64>);
        }
        let plan = q.bind("GRP").bind("%GRP%").bind("%GRP%").bind(50).fetch_all(&db).await.unwrap();
        let steps: Vec<&str> = plan.iter().map(|r| r.3.as_str()).collect();
        assert!(steps.iter().any(|s| s.contains("SUBQUERY")), "{steps:?}");
        assert!(!steps.iter().any(|s| s.contains("CORRELATED")), "{steps:?}");
    }
}
