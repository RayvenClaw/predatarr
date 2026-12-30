//! Hunts and per-item hunt state (SPEC §5.3, §5.4).

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Item hunt states. `cooldown` and `stalled` items become eligible again
/// once `cooldown_until` passes; `exhausted` and `looping` ones after their retry setting.
pub mod state {
    pub const IDLE: &str = "idle";
    pub const QUEUED: &str = "queued";
    pub const DISPATCHED: &str = "dispatched";
    pub const SEARCHED: &str = "searched";
    pub const GRABBED: &str = "grabbed";
    pub const RESOLVED: &str = "resolved";
    pub const COOLDOWN: &str = "cooldown";
    pub const STALLED: &str = "stalled";
    pub const EXHAUSTED: &str = "exhausted";
    /// Imported again and again without a fix (an upgrade loop): not hunted until retried.
    pub const LOOPING: &str = "looping";
}

/// Hunt (command) states.
pub mod hunt_state {
    pub const DISPATCHING: &str = "dispatching";
    pub const DISPATCHED: &str = "dispatched";
    pub const COMPLETED: &str = "completed";
    pub const FAILED: &str = "failed";
    pub const ABORTED: &str = "aborted";
    pub const DISPATCH_FAILED: &str = "dispatch_failed";
    pub const DISPATCH_UNKNOWN: &str = "dispatch_unknown";
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct HuntRow {
    pub id: i64,
    pub instance_id: i64,
    pub command: String,
    pub trigger: String,
    pub arr_command_id: Option<i64>,
    pub item_ids_json: String,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub search_units: i64,
    pub state: String,
    pub created_at: i64,
    pub dispatched_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub outcome_json: String,
}

impl HuntRow {
    pub fn item_ids(&self) -> Vec<i64> {
        serde_json::from_str(&self.item_ids_json).unwrap_or_default()
    }

    pub fn is_search(&self) -> bool {
        self.command.ends_with("Search")
    }

    /// The outcome recorded when the hunt ended (or what was noted at dispatch).
    pub fn outcome(&self) -> serde_json::Value {
        serde_json::from_str(&self.outcome_json).unwrap_or(serde_json::Value::Null)
    }
}

const HUNT_COLS: &str = "id, instance_id, command, trigger, arr_command_id, item_ids_json, series_arr_id, season, \
                         search_units, state, created_at, dispatched_at, finished_at, outcome_json";

pub struct NewHunt<'a> {
    pub instance_id: i64,
    pub command: &'a str,
    pub trigger: &'a str,
    pub item_ids: &'a [i64],
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub search_units: i64,
    /// Automatically picked upgrade items searched (the History chart; the
    /// daily_upgrade_cap counts real upgrades, see `outcomes::upgrades_since`).
    pub upgrade_items: i64,
    /// Search units among `search_units` spent on long shots (SPEC §5.2.1).
    pub long_shots: i64,
}

/// Step 1 of a crash-safe dispatch: record the hunt as `dispatching` and mark
/// its items, before anything is sent.
pub async fn begin_hunt(db: &SqlitePool, h: &NewHunt<'_>, now: i64) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id = sqlx::query(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, series_arr_id, season, search_units, state,
                           created_at, upgrade_items, long_shots)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'dispatching', ?, ?, ?)",
    )
    .bind(h.instance_id)
    .bind(h.command)
    .bind(h.trigger)
    .bind(serde_json::to_string(h.item_ids).unwrap_or_else(|_| "[]".into()))
    .bind(h.series_arr_id)
    .bind(h.season)
    .bind(h.search_units)
    .bind(now)
    .bind(h.upgrade_items)
    .bind(h.long_shots)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    let search = h.command.ends_with("Search");
    for item in h.item_ids {
        if search {
            sqlx::query(
                "INSERT INTO item_hunt (item_id, state, hunt_id, dispatched_at, last_searched_at, grabbed_at, updated_at)
                 VALUES (?, 'dispatched', ?, ?, ?, NULL, ?)
                 ON CONFLICT (item_id) DO UPDATE SET state = 'dispatched', hunt_id = excluded.hunt_id,
                   dispatched_at = excluded.dispatched_at, last_searched_at = excluded.last_searched_at,
                   grabbed_at = NULL, note = NULL, updated_at = excluded.updated_at",
            )
            .bind(item)
            .bind(id)
            .bind(now)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            super::outcomes::count_search(&mut tx, *item).await?;
        } else {
            sqlx::query(
                "INSERT INTO item_hunt (item_id, last_rescan_at, rescan_requested, updated_at) VALUES (?, ?, 0, ?)
                 ON CONFLICT (item_id) DO UPDATE SET last_rescan_at = excluded.last_rescan_at, rescan_requested = 0,
                   updated_at = excluded.updated_at",
            )
            .bind(item)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
    }
    // The scan reads every file of the series: its other episodes are not due on a date of their own.
    if h.command == "RescanSeries" {
        sqlx::query(
            "UPDATE item_hunt SET last_rescan_at = ?, updated_at = ?
             WHERE last_rescan_at < ?
               AND item_id IN (SELECT id FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ?)",
        )
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(h.instance_id)
        .bind(h.series_arr_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Step 3: the *arr accepted the command.
pub async fn mark_dispatched(db: &SqlitePool, hunt_id: i64, arr_command_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE hunt SET state = 'dispatched', arr_command_id = ?, dispatched_at = ? WHERE id = ?")
        .bind(arr_command_id)
        .bind(now)
        .bind(hunt_id)
        .execute(db)
        .await?;
    Ok(())
}

/// The *arr refused the POST: nothing ran, so the items go back to idle.
pub async fn mark_dispatch_failed(db: &SqlitePool, hunt_id: i64, now: i64, error: &str) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("UPDATE hunt SET state = 'dispatch_failed', finished_at = ?, outcome_json = ? WHERE id = ?")
        .bind(now)
        .bind(serde_json::json!({ "error": error }).to_string())
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE item_hunt SET state = 'idle', hunt_id = NULL, updated_at = ? WHERE hunt_id = ? AND state = 'dispatched'")
        .bind(now)
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// A crash between steps 1 and 3 with no matching command found: never
/// resend blindly; the items wait out a cooldown instead.
pub async fn mark_dispatch_unknown(
    db: &SqlitePool,
    hunt_id: i64,
    now: i64,
    cooldown_until: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("UPDATE hunt SET state = 'dispatch_unknown', finished_at = ? WHERE id = ?")
        .bind(now)
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE item_hunt SET state = 'cooldown', cooldown_until = ?, updated_at = ? WHERE hunt_id = ? AND state = 'dispatched'",
    )
    .bind(cooldown_until)
    .bind(now)
    .bind(hunt_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// The command finished in the *arr. Search items move from dispatched to searched.
pub async fn finish_hunt(db: &SqlitePool, hunt_id: i64, state: &str, now: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("UPDATE hunt SET state = ?, finished_at = ? WHERE id = ?")
        .bind(state)
        .bind(now)
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE item_hunt SET state = 'searched', updated_at = ? WHERE hunt_id = ? AND state = 'dispatched'")
        .bind(now)
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

pub async fn set_outcome(db: &SqlitePool, hunt_id: i64, outcome: &serde_json::Value) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE hunt SET outcome_json = ? WHERE id = ?")
        .bind(outcome.to_string())
        .bind(hunt_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Hunts not yet finished (`dispatching` or `dispatched`), oldest first.
pub async fn open_hunts(db: &SqlitePool, instance_id: i64) -> Result<Vec<HuntRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {HUNT_COLS} FROM hunt WHERE instance_id = ? AND state IN ('dispatching', 'dispatched') ORDER BY id"
    )))
    .bind(instance_id)
    .fetch_all(db)
    .await
}

#[cfg(test)]
#[tokio::test]
async fn open_hunts_read_the_partial_index() {
    let db = crate::db::open_memory().await.unwrap();
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN SELECT id FROM hunt
         WHERE instance_id = 1 AND state IN ('dispatching', 'dispatched') ORDER BY id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(plan.iter().any(|r| r.3.contains("hunt_open")), "{plan:?}");
}

pub async fn get_hunt(db: &SqlitePool, id: i64) -> Result<Option<HuntRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {HUNT_COLS} FROM hunt WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// What [`list_hunts`] returns; every field narrows it, the default lists all.
#[derive(Debug, Default)]
pub struct HuntFilter<'a> {
    pub instance: Option<i64>,
    /// Hunts that covered this item.
    pub item: Option<i64>,
    pub states: &'a [&'a str],
    /// An exclusive id cursor.
    pub before: Option<i64>,
    /// `auto` or `manual`.
    pub trigger: Option<&'a str>,
    /// *arr command names (`SeasonSearch`, …).
    pub commands: &'a [&'a str],
    /// Created at or after this Unix time.
    pub since: Option<i64>,
    /// Some(true): it grabbed at least one release; Some(false): it recorded grabbing none.
    pub grabbed: Option<bool>,
}

/// Newest first.
pub async fn list_hunts(db: &SqlitePool, f: &HuntFilter<'_>, limit: i64) -> Result<Vec<HuntRow>, sqlx::Error> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {HUNT_COLS} FROM hunt WHERE id < "));
    q.push_bind(f.before.unwrap_or(i64::MAX));
    if let Some(i) = f.instance {
        q.push(" AND instance_id = ").push_bind(i);
    }
    if let Some(t) = f.trigger {
        q.push(" AND trigger = ").push_bind(t.to_owned());
    }
    if let Some(s) = f.since {
        q.push(" AND created_at >= ").push_bind(s);
    }
    match f.grabbed {
        Some(true) => q.push(" AND json_extract(outcome_json, '$.grabbed') > 0"),
        Some(false) => q.push(" AND json_extract(outcome_json, '$.grabbed') = 0"),
        None => &mut q,
    };
    if !f.commands.is_empty() {
        q.push(" AND command IN (");
        let mut sep = q.separated(", ");
        for c in f.commands {
            sep.push_bind(c.to_string());
        }
        sep.push_unseparated(")");
    }
    if let Some(item) = f.item {
        // The text search only skips most rows without parsing their JSON; EXISTS decides.
        q.push(" AND instr(item_ids_json, ").push_bind(item.to_string()).push(") > 0");
        q.push(" AND EXISTS (SELECT 1 FROM json_each(item_ids_json) WHERE value = ").push_bind(item).push(")");
    }
    if !f.states.is_empty() {
        q.push(" AND state IN (");
        let mut sep = q.separated(", ");
        for s in f.states {
            sep.push_bind(*s);
        }
        sep.push_unseparated(")");
    }
    q.push(" ORDER BY id DESC LIMIT ").push_bind(limit);
    q.build_query_as().fetch_all(db).await
}

/// Search units spent since `since` (sliding windows survive restarts; SPEC §5.3).
pub async fn units_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(search_units), 0) FROM hunt
         WHERE instance_id = ? AND created_at > ? AND state <> 'dispatch_failed'",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// The automatic search units since `since`, and how many of them went to long shots.
pub async fn long_shots_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COALESCE(SUM(search_units), 0), COALESCE(SUM(long_shots), 0) FROM hunt
         WHERE instance_id = ? AND created_at > ? AND trigger = 'auto' AND state <> 'dispatch_failed'",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// What past searches for upgrades brought, per season or movie: outcomes still open, and those
/// that ended since `since` (one a rule change ended says nothing about its searches' luck, but
/// they were made and brought nothing).
pub async fn chance_rows(
    db: &SqlitePool,
    instance_id: i64,
    since: i64,
) -> Result<Vec<crate::hunt::chance::ChanceRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.series_arr_id, i.season, CASE WHEN i.kind = 'movie' THEN i.id END AS item_id, o.target_id,
                i.original_lang, COUNT(*) AS items, SUM(o.searches) AS searches,
                SUM(o.fixed_by IS 'hunt') AS fixes
         FROM item_outcome o JOIN item i ON i.id = o.item_id
         WHERE o.instance_id = ?1 AND (o.closed_at IS NULL OR o.closed_at >= ?2) AND (o.kinds & ?3) = 0
           AND o.searches > 0
         GROUP BY 1, 2, 3, 4, 5",
    )
    .bind(instance_id)
    .bind(since)
    .bind(i64::from(crate::rules::kinds::MISSING))
    .fetch_all(db)
    .await
}

/// An item the hunt engine may search for. Read by position ([`CANDIDATE_FIELDS`]).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Candidate {
    pub item_id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub kinds: i64,
    pub added_at: Option<i64>,
    pub last_searched_at: Option<i64>,
    pub hunt_state: String,
    pub quality_profile_id: Option<i64>,
    /// What ranking needs of the item's file, `None` without one: its id at the *arr, its lines of
    /// resolution and its custom-format score. A cycle weighs every open finding of the library, and
    /// to hand over and read each one's whole file evidence took most of its time.
    pub file_id: Option<i64>,
    pub file_resolution: Option<i64>,
    pub file_score: Option<i64>,
    /// The target the finding was judged against (its hunt policy applies, SPEC §5.7).
    pub target_id: Option<i64>,
    /// `season` on a queued item: its season is searched as a whole (Findings group hunt).
    pub queued_scope: Option<String>,
    pub original_lang: Option<String>,
}

/// The candidates as one JSON list, each an array in the order of `Candidate`'s fields. sqlx copies
/// every value of every row between two threads: for the 100 000 open findings of a large library
/// that took ten times as long as the query.
const CANDIDATE_FIELDS: &str = "json_array(i.id, i.kind, i.arr_id, i.series_arr_id, i.season, \
    f.kinds, i.added_at, h.last_searched_at, COALESCE(h.state, 'idle'), i.quality_profile_id, \
    json_extract(i.file_json, '$.file_id'), json_extract(i.file_json, '$.quality.resolution'), \
    json_extract(i.file_json, '$.cf_score'), f.target_id, h.queued_scope, i.original_lang)";

/// The start of a query for an instance's candidates, listed in `order` (an ORDER BY clause or "").
fn candidate_query(instance_id: i64, order: &str) -> QueryBuilder<Sqlite> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
        "SELECT json_group_array({CANDIDATE_FIELDS} {order}) FROM item i JOIN finding f ON f.item_id = i.id \
         LEFT JOIN item_hunt h ON h.item_id = i.id WHERE i.instance_id = "
    ));
    q.push_bind(instance_id);
    q
}

async fn read_candidates(db: &SqlitePool, mut q: QueryBuilder<Sqlite>) -> Result<Vec<Candidate>, sqlx::Error> {
    let list: String = q.build_query_scalar().fetch_one(db).await?;
    serde_json::from_str(&list).map_err(|e| sqlx::Error::Decode(e.into()))
}

/// Automatic candidates (SPEC §5.2): violation or missing, not blocked, not
/// ignored, not in cooldown, not exhausted or looping, not already being hunted.
/// Kind toggles are applied by the caller.
pub async fn candidates(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Vec<Candidate>, sqlx::Error> {
    candidates_with(db, instance_id, now, false).await
}

/// Like `candidates`; with `include_blocked`, findings the *arr profile blocks too (a subtitle
/// fetched by Bazarr does not depend on the *arr profile).
pub async fn candidates_with(
    db: &SqlitePool,
    instance_id: i64,
    now: i64,
    include_blocked: bool,
) -> Result<Vec<Candidate>, sqlx::Error> {
    let mut q = candidate_query(instance_id, "");
    q.push(" AND f.status IN ('violation', 'missing')");
    if !include_blocked {
        q.push(" AND f.blocked_reason IS NULL");
    }
    q.push(" AND (h.ignored_until IS NULL OR h.ignored_until <= ").push_bind(now).push(")");
    q.push(" AND (h.cooldown_until IS NULL OR h.cooldown_until <= ").push_bind(now).push(")");
    q.push(
        " AND COALESCE(h.state, 'idle') NOT IN ('dispatched', 'searched', 'grabbed', 'exhausted', 'looping', 'queued')",
    );
    if !include_blocked {
        // The *arr is downloading it already: a search would only cost a unit (a recent read only).
        q.push(
            " AND NOT EXISTS (SELECT 1 FROM queue_item d WHERE d.instance_id = i.instance_id AND d.kind = i.kind \
             AND d.arr_id = i.arr_id AND d.seen_at >= ",
        )
        .push_bind(now - DOWNLOADING_FRESH)
        .push(")");
    }
    read_candidates(db, q).await
}

/// A read of the *arr's queue older than this no longer keeps its items out of a search.
pub const DOWNLOADING_FRESH: i64 = 3600;

/// Store the movies / episodes (`kind`, *arr id) the *arr's queue is downloading: exactly these.
pub async fn replace_downloading(
    db: &SqlitePool,
    instance_id: i64,
    rows: &[(&'static str, i64)],
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM queue_item WHERE instance_id = ?").bind(instance_id).execute(&mut *tx).await?;
    for (kind, arr_id) in rows {
        sqlx::query("INSERT OR IGNORE INTO queue_item (instance_id, kind, arr_id, seen_at) VALUES (?, ?, ?, ?)")
            .bind(instance_id)
            .bind(kind)
            .bind(arr_id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Items a user asked to hunt (`queued`), in request order. An ignored item is
/// never hunted, even when it was asked for.
pub async fn queued(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Vec<Candidate>, sqlx::Error> {
    let mut q = candidate_query(instance_id, "ORDER BY h.updated_at, i.id");
    q.push(" AND (h.ignored_until IS NULL OR h.ignored_until <= ").push_bind(now).push(")");
    q.push(" AND h.state = 'queued'");
    read_candidates(db, q).await
}

/// `(item id, *arr id)` of those of a planned search's items it may still cover:
/// not ignored and, for a manual request, still waiting (`queued`).
pub async fn still_wanted(
    db: &SqlitePool,
    item_ids: &[i64],
    manual: bool,
    now: i64,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id, i.arr_id FROM item i LEFT JOIN item_hunt h ON h.item_id = i.id
         WHERE i.id IN (SELECT value FROM json_each(?))
           AND (h.ignored_until IS NULL OR h.ignored_until <= ?)
           AND (? = 0 OR h.state = 'queued')",
    )
    .bind(serde_json::to_string(item_ids).unwrap_or_else(|_| "[]".into()))
    .bind(now)
    .bind(manual)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RescanCandidate {
    pub item_id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    /// A user asked for it (vs. missing mediaInfo).
    pub requested: bool,
}

/// Items to rescan: requested by a user, or `unknown` for lack of mediaInfo and
/// not rescanned in `interval` seconds (SPEC §5.3: one rescan per 7 days).
pub async fn rescan_candidates(
    db: &SqlitePool,
    instance_id: i64,
    now: i64,
    interval: i64,
) -> Result<Vec<RescanCandidate>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id AS item_id, i.kind, i.arr_id, i.series_arr_id, COALESCE(h.rescan_requested, 0) = 1 AS requested
         FROM item i LEFT JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id
         WHERE i.instance_id = ? AND (
           COALESCE(h.rescan_requested, 0) = 1
           OR (f.media_info_missing = 1 AND (h.last_rescan_at IS NULL OR h.last_rescan_at <= ?)
               AND (h.ignored_until IS NULL OR h.ignored_until <= ?))
         )
         ORDER BY COALESCE(h.rescan_requested, 0) DESC, h.last_rescan_at, i.id",
    )
    .bind(instance_id)
    .bind(now - interval)
    .bind(now)
    .fetch_all(db)
    .await
}

/// An item with a hunt in flight.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Tracked {
    pub item_id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub state: String,
    pub hunt_id: Option<i64>,
    pub dispatched_at: Option<i64>,
    pub grabbed_at: Option<i64>,
    pub attempts: i64,
    /// Searches in a row that brought nothing before this one.
    pub empty_searches: i64,
    /// There is no file yet.
    pub missing: bool,
}

pub async fn tracked(db: &SqlitePool, instance_id: i64) -> Result<Vec<Tracked>, sqlx::Error> {
    sqlx::query_as(
        "SELECT h.item_id, i.kind, i.arr_id, i.series_arr_id, h.state, h.hunt_id, h.dispatched_at, h.grabbed_at,
                h.attempts, h.empty_searches, COALESCE(f.status = 'missing', 0) AS missing
         FROM item_hunt h JOIN item i ON i.id = h.item_id LEFT JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND h.state IN ('dispatched', 'searched', 'grabbed')",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

pub async fn set_grabbed(db: &SqlitePool, item_id: i64, at: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE item_hunt SET state = 'grabbed', grabbed_at = ?, empty_searches = 0, updated_at = ? WHERE item_id = ?",
    )
    .bind(at)
    .bind(now)
    .bind(item_id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_resolved(db: &SqlitePool, item_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE item_hunt SET state = 'resolved', attempts = 0, cooldown_until = NULL, note = NULL, updated_at = ?
         WHERE item_id = ?",
    )
    .bind(now)
    .bind(item_id)
    .execute(db)
    .await?;
    Ok(())
}

/// End an attempt: cooldown (or stalled), counting the attempt if `failed`;
/// `exhausted` once attempts reach `max_attempts`.
pub async fn end_attempt(
    db: &SqlitePool,
    item_id: i64,
    failed: bool,
    stalled: bool,
    cooldown_until: i64,
    max_attempts: i64,
    now: i64,
) -> Result<(), sqlx::Error> {
    let inc = i64::from(failed);
    let next = if stalled { state::STALLED } else { state::COOLDOWN };
    // The instance, when this failed attempt was the one that used the last try up.
    let exhausted: Option<Option<i64>> = sqlx::query_scalar(
        "UPDATE item_hunt SET attempts = attempts + ?,
           state = CASE WHEN attempts + ? >= ? THEN 'exhausted' ELSE ? END,
           exhausted_at = CASE WHEN attempts + ? >= ? THEN ? ELSE NULL END,
           cooldown_until = ?, updated_at = ?
         WHERE item_id = ?
         RETURNING CASE WHEN ? = 1 AND state = 'exhausted'
             THEN (SELECT instance_id FROM item WHERE item.id = item_hunt.item_id) END",
    )
    .bind(inc)
    .bind(inc)
    .bind(max_attempts)
    .bind(next)
    .bind(inc)
    .bind(max_attempts)
    .bind(now)
    .bind(cooldown_until)
    .bind(now)
    .bind(item_id)
    .bind(inc)
    .fetch_optional(db)
    .await?;
    if let Some(Some(instance)) = exhausted {
        crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::ItemsExhausted).instance(instance));
    }
    Ok(())
}

/// One more search in a row that brought nothing for the item: the next one waits longer (SPEC §5.4).
pub async fn count_empty_search(db: &SqlitePool, item_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE item_hunt SET empty_searches = empty_searches + 1 WHERE item_id = ?")
        .bind(item_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Something changed for these items (a grab, an import, a file or target change, a person's hunt,
/// a new release): searches that brought nothing count afresh, so the next wait is the base one.
pub async fn reset_empty_searches(db: &SqlitePool, item_ids: &[i64]) -> Result<u64, sqlx::Error> {
    let mut n = 0;
    for chunk in item_ids.chunks(500) {
        n += sqlx::query(
            "UPDATE item_hunt SET empty_searches = 0
             WHERE empty_searches > 0 AND item_id IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into()))
        .execute(db)
        .await?
        .rows_affected();
    }
    Ok(n)
}

/// Releases of library titles published lately, as the indexer proxy passed them: (media id, season,
/// episode) → the newest publication time. Each sets the empty searches of the items it is for back
/// to 0, if it came out after the item was last searched (SPEC §5.4): a movie's release counts for
/// the movie, a series release for the episode it names, or its whole season (a pack), by the numbers
/// Sonarr searches the episode by, which are the scene's where the series has them. A series
/// release that names no season (an absolute anime number, a series pack) counts for nothing: it
/// cannot be placed, and an ongoing show would keep every old episode from waiting longer.
pub async fn fresh_releases(
    db: &SqlitePool,
    fresh: &std::collections::HashMap<(i64, i64, i64), i64>,
) -> Result<u64, sqlx::Error> {
    let mut bulk = super::Bulk::new(db);
    let mut n = 0;
    for (&(media_id, season, episode), &published) in fresh {
        n += sqlx::query(
            "UPDATE item_hunt SET empty_searches = 0
             WHERE empty_searches > 0 AND COALESCE(last_searched_at, 0) < ?1
               AND item_id IN (
                 SELECT i.id FROM media_title m JOIN item i ON i.instance_id = m.instance_id
                 WHERE m.id = ?2
                   AND ((m.kind = 'movie' AND i.kind = 'movie' AND i.arr_id = m.arr_id)
                     OR (m.kind = 'series' AND ?3 >= 0 AND i.kind = 'episode' AND i.series_arr_id = m.arr_id
                         AND CASE WHEN i.search_numbers IS NULL
                             THEN i.season = ?3 AND (?4 < 0 OR i.episode = ?4)
                             ELSE EXISTS (SELECT 1 FROM json_each(i.search_numbers) n
                                          WHERE json_extract(n.value, '$[0]') = ?3
                                            AND (?4 < 0 OR json_extract(n.value, '$[1]') = ?4)) END)))",
        )
        .bind(published)
        .bind(media_id)
        .bind(season)
        .bind(episode)
        .execute(bulk.conn().await?)
        .await?
        .rows_affected();
    }
    bulk.commit().await?;
    Ok(n)
}

/// The item's searches in a row that brought nothing (0 without a hunt row).
pub async fn empty_searches(db: &SqlitePool, item_id: i64) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query_scalar("SELECT empty_searches FROM item_hunt WHERE item_id = ?")
        .bind(item_id)
        .fetch_optional(db)
        .await?
        .unwrap_or(0))
}

/// Exhausted items get another chance after `retry_after` seconds (0 = never).
pub async fn revive_exhausted(
    db: &SqlitePool,
    instance_id: i64,
    retry_after: i64,
    now: i64,
) -> Result<u64, sqlx::Error> {
    if retry_after <= 0 {
        return Ok(0);
    }
    let res = sqlx::query(
        "UPDATE item_hunt SET state = 'idle', attempts = 0, exhausted_at = NULL, cooldown_until = NULL, updated_at = ?
         WHERE state = 'exhausted' AND exhausted_at <= ?
           AND item_id IN (SELECT id FROM item WHERE instance_id = ?)",
    )
    .bind(now)
    .bind(now - retry_after)
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected())
}

/// Items of the instance the hunt has given up on: exhausted, or looping (what a re-arm covers).
pub async fn given_up(db: &SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM item_hunt h JOIN item i ON i.id = h.item_id
         WHERE h.state IN ('exhausted', 'looping') AND i.instance_id = ?",
    )
    .bind(instance_id)
    .fetch_one(db)
    .await
}

/// Rows one statement of [`reset_exhausted`] updates.
const RESET_BATCH: i64 = 1000;

/// Give every exhausted item of the instance another chance now, whatever its age: attempts count
/// afresh. In batches through [`super::Bulk`], so a whole library never holds the write lock long.
pub async fn reset_exhausted(db: &SqlitePool, instance_id: i64, now: i64) -> Result<u64, sqlx::Error> {
    let mut bulk = super::Bulk::new(db);
    let mut n = 0;
    loop {
        // Upgrade loops too: they are given up on in the same way, and a fixed cause (a custom
        // format that now scores the language) is as good a reason to try again. Imports count afresh.
        let batch = sqlx::query(
            "UPDATE item_hunt SET state = 'idle', attempts = 0, exhausted_at = NULL, cooldown_until = NULL,
               looped_at = NULL, loop_since = CASE WHEN state = 'looping' THEN ? ELSE loop_since END, updated_at = ?
             WHERE item_id IN (SELECT h.item_id FROM item_hunt h JOIN item i ON i.id = h.item_id
                               WHERE h.state IN ('exhausted', 'looping') AND i.instance_id = ? LIMIT ?)",
        )
        .bind(now)
        .bind(now)
        .bind(instance_id)
        .bind(RESET_BATCH)
        .execute(bulk.conn().await?)
        .await?
        .rows_affected();
        n += batch;
        if batch < RESET_BATCH as u64 {
            break;
        }
    }
    // The setup changed: what searches could not find before may be found now (SPEC §5.4).
    sqlx::query(
        "UPDATE item_hunt SET empty_searches = 0
         WHERE empty_searches > 0 AND item_id IN (SELECT id FROM item WHERE instance_id = ?)",
    )
    .bind(instance_id)
    .execute(bulk.conn().await?)
    .await?;
    bulk.commit().await?;
    Ok(n)
}

/// Take the item out of the hunt as an upgrade loop.
pub async fn set_looping(db: &SqlitePool, item_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE item_hunt SET state = 'looping', looped_at = ?, cooldown_until = NULL, exhausted_at = NULL,
           updated_at = ? WHERE item_id = ?",
    )
    .bind(now)
    .bind(now)
    .bind(item_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Looping items get another chance after `retry_after` seconds (0 = never). Imports count towards
/// a loop afresh from then on.
pub async fn revive_looping(db: &SqlitePool, instance_id: i64, retry_after: i64, now: i64) -> Result<u64, sqlx::Error> {
    if retry_after <= 0 {
        return Ok(0);
    }
    let res = sqlx::query(
        "UPDATE item_hunt SET state = 'idle', attempts = 0, looped_at = NULL, loop_since = ?, cooldown_until = NULL,
           updated_at = ?
         WHERE state = 'looping' AND looped_at <= ?
           AND item_id IN (SELECT id FROM item WHERE instance_id = ?)",
    )
    .bind(now)
    .bind(now)
    .bind(now - retry_after)
    .bind(instance_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected())
}

fn in_list(q: &mut QueryBuilder<Sqlite>, ids: &[i64]) {
    q.push(" item_id IN (");
    let mut sep = q.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
}

/// Manual hunt: queue the items (picked up ahead of automatic candidates). Items being searched or
/// ignored are skipped (not counted). Like `request_rescan`, written through `Bulk`: a commit per
/// item, back to back, left other writers no gap to get in.
pub async fn queue_items(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<u64, sqlx::Error> {
    queue_items_scoped(db, item_ids, now, None).await
}

/// [`queue_items`] with a `scope`: `Some("season")` asks for each item's season as a whole.
pub async fn queue_items_scoped(
    db: &SqlitePool,
    item_ids: &[i64],
    now: i64,
    scope: Option<&str>,
) -> Result<u64, sqlx::Error> {
    let mut bulk = super::Bulk::new(db);
    let mut n = 0;
    for id in item_ids {
        n += sqlx::query(
            "INSERT INTO item_hunt (item_id, state, updated_at, queued_scope)
             SELECT ?, 'queued', ?, ? WHERE EXISTS (SELECT 1 FROM item WHERE id = ?)
             ON CONFLICT (item_id) DO UPDATE SET state = 'queued', looped_at = NULL, updated_at = excluded.updated_at,
                                                 queued_scope = ?, empty_searches = 0
             WHERE item_hunt.state NOT IN ('dispatched', 'searched', 'grabbed')
               AND (item_hunt.ignored_until IS NULL OR item_hunt.ignored_until <= ?)",
        )
        .bind(id)
        .bind(now)
        .bind(scope)
        .bind(id)
        .bind(scope)
        .bind(now)
        .execute(bulk.conn().await?)
        .await?
        .rows_affected();
    }
    bulk.commit().await?;
    Ok(n)
}

/// The episodes of a series (one season, or all) a group hunt would search for: findings that
/// are violating or missing, not ignored and not being searched already. `(item id, season)`.
pub async fn group_items(
    db: &SqlitePool,
    instance_id: i64,
    series_arr_id: i64,
    season: Option<i64>,
    now: i64,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id, COALESCE(i.season, -1) FROM item i JOIN finding f ON f.item_id = i.id
         LEFT JOIN item_hunt h ON h.item_id = i.id
         WHERE i.instance_id = ?1 AND i.kind = 'episode' AND i.series_arr_id = ?2
           AND (?3 IS NULL OR i.season = ?3)
           AND f.status IN ('violation', 'missing')
           AND (h.ignored_until IS NULL OR h.ignored_until <= ?4)
           AND COALESCE(h.state, 'idle') NOT IN ('dispatched', 'searched', 'grabbed')
         ORDER BY i.season, i.episode, i.id",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .bind(season)
    .bind(now)
    .fetch_all(db)
    .await
}

/// `item_ids` plus the other episodes that share an episode file with one of them (a multi-episode
/// file lists several episodes): ignoring one of them ignores the file, so the others are not
/// searched for. Sorted, each id once.
pub async fn with_file_mates(db: &SqlitePool, item_ids: &[i64]) -> Result<Vec<i64>, sqlx::Error> {
    let mut all: std::collections::BTreeSet<i64> = item_ids.iter().copied().collect();
    for chunk in item_ids.chunks(500) {
        let mates: Vec<i64> = sqlx::query_scalar(
            "SELECT o.id FROM item i
             JOIN item o ON o.instance_id = i.instance_id AND o.series_arr_id = i.series_arr_id
                        AND o.season = i.season AND o.kind = 'episode'
                        AND json_extract(o.file_json, '$.file_id') = json_extract(i.file_json, '$.file_id')
             WHERE i.id IN (SELECT value FROM json_each(?)) AND i.kind = 'episode'
               AND COALESCE(json_extract(i.file_json, '$.file_id'), 0) > 0",
        )
        .bind(serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into()))
        .fetch_all(db)
        .await?;
        all.extend(mates);
    }
    Ok(all.into_iter().collect())
}

/// Clear attempts, cooldown, exhaustion, an upgrade loop (imports count afresh) and the empty searches.
pub async fn reset_items(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<u64, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(0);
    }
    let mut q: QueryBuilder<Sqlite> =
        QueryBuilder::new("UPDATE item_hunt SET state = 'idle', attempts = 0, empty_searches = 0, ");
    q.push("cooldown_until = NULL, exhausted_at = NULL, grabbed_at = NULL, looped_at = NULL, loop_since = ")
        .push_bind(now);
    q.push(", updated_at = ").push_bind(now);
    q.push(" WHERE state NOT IN ('dispatched', 'searched', 'grabbed') AND");
    in_list(&mut q, item_ids);
    Ok(q.build().execute(db).await?.rows_affected())
}

/// Whether an ignore of one of the instance's items ran out in `(after, now]`, and when the next
/// one runs out. A status computed with the time (`ignored`) changes then with no write at all.
pub async fn ignore_ends(
    db: &SqlitePool,
    instance_id: i64,
    after: i64,
    now: i64,
) -> Result<(bool, Option<i64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM item_hunt h JOIN item i ON i.id = h.item_id
                        WHERE i.instance_id = ?1 AND h.ignored_until > ?2 AND h.ignored_until <= ?3),
                (SELECT MIN(h.ignored_until) FROM item_hunt h JOIN item i ON i.id = h.item_id
                 WHERE i.instance_id = ?1 AND h.ignored_until > ?3)",
    )
    .bind(instance_id)
    .bind(after)
    .bind(now)
    .fetch_one(db)
    .await
}

pub async fn request_rescan(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<u64, sqlx::Error> {
    let mut bulk = super::Bulk::new(db);
    let mut n = 0;
    for id in item_ids {
        n += sqlx::query(
            "INSERT INTO item_hunt (item_id, rescan_requested, updated_at) SELECT ?, 1, ? WHERE EXISTS (SELECT 1 FROM item WHERE id = ?)
             ON CONFLICT (item_id) DO UPDATE SET rescan_requested = 1, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(now)
        .bind(id)
        .execute(bulk.conn().await?)
        .await?
        .rows_affected();
    }
    bulk.commit().await?;
    Ok(n)
}

/// Make the item's automatic rescan (SPEC §5.3) due now, if it lacks mediaInfo: a file just
/// imported is judged as soon as the *arr has analysed it, not a week later.
pub async fn rescan_due(db: &SqlitePool, item_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE item_hunt SET last_rescan_at = NULL
         WHERE item_id = ? AND EXISTS (SELECT 1 FROM finding f WHERE f.item_id = ? AND f.media_info_missing = 1)",
    )
    .bind(item_id)
    .bind(item_id)
    .execute(db)
    .await?;
    Ok(())
}

/// `(item id, status)` of the given items' findings.
pub async fn statuses(db: &SqlitePool, item_ids: &[i64]) -> Result<Vec<(i64, String)>, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT item_id, status FROM finding WHERE");
    in_list(&mut q, item_ids);
    q.build_query_as().fetch_all(db).await
}

/// The item ids behind these `(kind, arr id)` pairs of an instance; pairs it has no item for are
/// left out. For a pass that has a few history events to place, not the whole library to read.
pub async fn item_ids_for(
    db: &SqlitePool,
    instance_id: i64,
    keys: &[(String, i64)],
) -> Result<std::collections::HashMap<(String, i64), i64>, sqlx::Error> {
    let mut out = std::collections::HashMap::new();
    for chunk in keys.chunks(300) {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT kind, arr_id, id FROM item WHERE instance_id = ");
        q.push_bind(instance_id).push(" AND (");
        for (n, (kind, arr_id)) in chunk.iter().enumerate() {
            if n > 0 {
                q.push(" OR ");
            }
            q.push("(kind = ").push_bind(kind.clone()).push(" AND arr_id = ").push_bind(*arr_id).push(")");
        }
        q.push(")");
        let rows: Vec<(String, i64, i64)> = q.build_query_as().fetch_all(db).await?;
        out.extend(rows.into_iter().map(|(k, a, id)| ((k, a), id)));
    }
    Ok(out)
}

/// The *arr ids of these items.
pub async fn arr_ids_of(db: &SqlitePool, item_ids: &[i64]) -> Result<std::collections::HashMap<i64, i64>, sqlx::Error> {
    let mut out = std::collections::HashMap::new();
    for chunk in item_ids.chunks(500) {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT id, arr_id FROM item WHERE id IN (");
        let mut sep = q.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        let rows: Vec<(i64, i64)> = q.build_query_as().fetch_all(db).await?;
        out.extend(rows);
    }
    Ok(out)
}

/// Ids of the movies and of every episode of the series among these *arr ids.
pub async fn item_ids_of_arr(
    db: &SqlitePool,
    instance_id: i64,
    movies: &[i64],
    series: &[i64],
) -> Result<Vec<i64>, sqlx::Error> {
    let mut out = Vec::new();
    for chunk in movies.chunks(500) {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT id FROM item WHERE instance_id = ");
        q.push_bind(instance_id).push(" AND kind = 'movie' AND arr_id IN (");
        let mut sep = q.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        out.extend(q.build_query_scalar::<i64>().fetch_all(db).await?);
    }
    for chunk in series.chunks(500) {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT id FROM item WHERE instance_id = ");
        q.push_bind(instance_id).push(" AND kind = 'episode' AND series_arr_id IN (");
        let mut sep = q.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        out.extend(q.build_query_scalar::<i64>().fetch_all(db).await?);
    }
    Ok(out)
}

/// Aired, monitored episodes per season of a series (for season packs).
pub async fn season_sizes(db: &SqlitePool, instance_id: i64) -> Result<Vec<(i64, i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT series_arr_id, season, COUNT(*) FROM item
         WHERE instance_id = ? AND kind = 'episode' AND monitored = 1 AND available = 1
         GROUP BY series_arr_id, season",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// `(series id, episodes that meet their target, episodes judged)` per series: an episode with
/// a file counts once its finding is `ok` or `violation`. Missing, unknown and excluded episodes
/// say nothing about how far a series is from its target.
pub async fn series_progress(db: &SqlitePool, instance_id: i64) -> Result<Vec<(i64, i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.series_arr_id, SUM(f.status = 'ok'), COUNT(*) FROM item i JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND i.kind = 'episode' AND i.series_arr_id IS NOT NULL
           AND f.status IN ('ok', 'violation')
         GROUP BY i.series_arr_id",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

pub async fn record_queue(db: &SqlitePool, instance_id: i64, total: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, queue_total, queue_checked_at) VALUES (?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET queue_total = excluded.queue_total,
           queue_checked_at = excluded.queue_checked_at",
    )
    .bind(instance_id)
    .bind(total)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Remember the bytes still to download in the instance's queue (queue-automation spec §5.9).
pub async fn record_queue_bytes(db: &SqlitePool, instance_id: i64, bytes: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, queue_bytes) VALUES (?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET queue_bytes = excluded.queue_bytes",
    )
    .bind(instance_id)
    .bind(bytes)
    .execute(db)
    .await?;
    Ok(())
}

/// Record a cycle; `error` is the error code of a failed one.
pub async fn record_cycle(db: &SqlitePool, instance_id: i64, now: i64, error: Option<&str>) -> Result<(), sqlx::Error> {
    let ok = error.is_none();
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, last_cycle_at, consecutive_failures, last_cycle_error) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET last_cycle_at = excluded.last_cycle_at,
           last_cycle_error = excluded.last_cycle_error,
           consecutive_failures = CASE WHEN ? THEN 0 ELSE checkpoint.consecutive_failures + 1 END",
    )
    .bind(instance_id)
    .bind(now)
    .bind(if ok { 0 } else { 1 })
    .bind(error)
    .bind(ok)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_history_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO checkpoint (instance_id, history_since) VALUES (?, ?)
         ON CONFLICT (instance_id) DO UPDATE SET history_since = excluded.history_since",
    )
    .bind(instance_id)
    .bind(since)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct HuntCheckpoint {
    pub history_since: Option<i64>,
    pub queue_total: Option<i64>,
    pub queue_checked_at: Option<i64>,
    pub queue_bytes: Option<i64>,
    pub last_cycle_at: Option<i64>,
    pub consecutive_failures: i64,
    pub last_cycle_error: Option<String>,
}

pub async fn hunt_checkpoint(db: &SqlitePool, instance_id: i64) -> Result<HuntCheckpoint, sqlx::Error> {
    Ok(sqlx::query_as(
        "SELECT history_since, queue_total, queue_checked_at, queue_bytes, last_cycle_at, consecutive_failures, last_cycle_error
         FROM checkpoint WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

/// `(item id, title, season, episode)` for display.
pub async fn titles(
    db: &SqlitePool,
    item_ids: &[i64],
) -> Result<Vec<(i64, String, Option<i64>, Option<i64>)>, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT id, title, season, episode FROM item WHERE id IN (");
    let mut sep = q.separated(", ");
    for id in item_ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    q.build_query_as().fetch_all(db).await
}

/// Subtitle hunts through Bazarr (docs/specs/bazarr.md): the command name of
/// their hunt rows. They send nothing to the *arr and cost no search units.
pub const BAZARR_COMMAND: &str = "BazarrSearch";

/// Items Bazarr was asked about since `since`, for the daily limit.
pub async fn bazarr_items_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(json_array_length(item_ids_json)), 0) FROM hunt
         WHERE instance_id = ? AND command = ? AND created_at > ? AND state <> 'dispatch_failed'",
    )
    .bind(instance_id)
    .bind(BAZARR_COMMAND)
    .bind(since)
    .fetch_one(db)
    .await
}

/// The command is with Bazarr, which has no command id to follow.
pub async fn mark_dispatched_local(db: &SqlitePool, hunt_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE hunt SET state = 'dispatched', dispatched_at = ? WHERE id = ?")
        .bind(now)
        .bind(hunt_id)
        .execute(db)
        .await?;
    Ok(())
}

/// The hunt a person starts by taking the release a check found (SPEC §6.4).
pub const TAKE_COMMAND: &str = "ReleaseGrab";

/// Is the item being searched, or a download for it on its way?
pub async fn is_tracked(db: &SqlitePool, item_id: i64) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM item_hunt WHERE item_id = ? AND state IN ('dispatched', 'searched', 'grabbed'))",
    )
    .bind(item_id)
    .fetch_one(db)
    .await
}

/// The *arr grabbed the release a person took for the item, asked for at `asked_at`. A hunt of its own
/// kind that costs no search unit; the item waits for the grab in the *arr's history like after a search.
pub async fn record_taken(
    db: &SqlitePool,
    instance_id: i64,
    item_id: i64,
    asked_at: i64,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let id = sqlx::query(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at,
                           dispatched_at, finished_at, outcome_json)
         VALUES (?, ?, 'manual', ?, 0, 'completed', ?, ?, ?, ?)",
    )
    .bind(instance_id)
    .bind(TAKE_COMMAND)
    .bind(serde_json::to_string(&[item_id]).unwrap_or_else(|_| "[]".into()))
    .bind(asked_at)
    .bind(asked_at)
    .bind(now)
    .bind(serde_json::json!({ "items": 1, "still_violating": 1, "grabbed": 1, "imported": 0 }).to_string())
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, hunt_id, dispatched_at, grabbed_at, updated_at)
         VALUES (?, 'searched', ?, ?, NULL, ?)
         ON CONFLICT (item_id) DO UPDATE SET state = 'searched', hunt_id = excluded.hunt_id,
           dispatched_at = excluded.dispatched_at, grabbed_at = NULL, note = NULL, updated_at = excluded.updated_at",
    )
    .bind(item_id)
    .bind(id)
    .bind(asked_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// Shrink a hunt to the items that were really sent; the rest go back to idle.
pub async fn trim_hunt(db: &SqlitePool, hunt_id: i64, keep: &[i64], now: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let Some(all) = sqlx::query_scalar::<_, String>("SELECT item_ids_json FROM hunt WHERE id = ?")
        .bind(hunt_id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(());
    };
    let all: Vec<i64> = serde_json::from_str(&all).unwrap_or_default();
    for item in all.iter().filter(|i| !keep.contains(i)) {
        sqlx::query(
            "UPDATE item_hunt SET state = 'idle', hunt_id = NULL, updated_at = ? WHERE item_id = ? AND hunt_id = ?",
        )
        .bind(now)
        .bind(item)
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE hunt SET item_ids_json = ? WHERE id = ?")
        .bind(serde_json::to_string(keep).unwrap_or_else(|_| "[]".into()))
        .bind(hunt_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Why the last attempt on the item ended without a fix; `None` clears it.
pub async fn set_note(db: &SqlitePool, item_id: i64, note: Option<&str>, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO item_hunt (item_id, note, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (item_id) DO UPDATE SET note = excluded.note, updated_at = excluded.updated_at",
    )
    .bind(item_id)
    .bind(note)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// What the Bazarr step needs to know about an item.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BazarrItem {
    pub id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub tags_json: String,
    pub series_type: Option<String>,
    pub original_lang: Option<String>,
}

pub async fn bazarr_items(db: &SqlitePool, item_ids: &[i64]) -> Result<Vec<BazarrItem>, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT id, kind, arr_id, series_arr_id, tags_json, series_type, original_lang FROM item WHERE id IN (",
    );
    let mut sep = q.separated(", ");
    for id in item_ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    q.build_query_as().fetch_all(db).await
}

/// Take a person's manual hunt requests back out of the queue (the items go idle).
pub async fn drop_queued(db: &SqlitePool, item_ids: &[i64], now: i64) -> Result<(), sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(());
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE item_hunt SET state = 'idle', updated_at = ");
    q.push_bind(now).push(" WHERE state = 'queued' AND");
    in_list(&mut q, item_ids);
    q.build().execute(db).await?;
    Ok(())
}

/// Make sure the item has a hunt row, so state changes have something to update.
pub async fn ensure_row(db: &SqlitePool, item_id: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO item_hunt (item_id, updated_at) VALUES (?, ?) ON CONFLICT (item_id) DO NOTHING")
        .bind(item_id)
        .bind(now)
        .execute(db)
        .await?;
    Ok(())
}
