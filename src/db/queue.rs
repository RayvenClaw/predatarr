//! Queue automation storage: what was seen in the *arr queue, and the
//! imports and removals proposed or run (docs/specs/queue-automation.md §6).

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

pub mod state {
    pub const PROPOSED: &str = "proposed";
    pub const APPROVED: &str = "approved";
    pub const EXECUTING: &str = "executing";
    pub const DONE: &str = "done";
    pub const FAILED: &str = "failed";
    pub const DISMISSED: &str = "dismissed";
    pub const EXPIRED: &str = "expired";
    pub const ALL: &[&str] = &[PROPOSED, APPROVED, EXECUTING, DONE, FAILED, DISMISSED, EXPIRED];
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SeenRow {
    pub queue_id: i64,
    pub group_key: String,
    pub title: String,
    pub status: String,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub last_progress_at: i64,
    pub sizeleft: Option<i64>,
    pub blocked_since: Option<i64>,
    /// Since when its client works on it (`queue::classify::Seen`).
    pub active_since: Option<i64>,
    pub class: String,
    pub note: Option<String>,
    pub arr_block: Option<String>,
    pub arr_message: Option<String>,
    /// When the finished download was last judged.
    pub judged_at: Option<i64>,
}

pub async fn load_seen(db: &SqlitePool, instance_id: i64) -> Result<Vec<SeenRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT queue_id, group_key, title, status, first_seen_at, last_seen_at, last_progress_at, sizeleft,
                blocked_since, active_since, class, note, arr_block, arr_message, judged_at
         FROM queue_seen WHERE instance_id = ? ORDER BY queue_id",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// Store exactly these entries: rows for entries that left the queue go.
pub async fn replace_seen(db: &SqlitePool, instance_id: i64, rows: &[SeenRow]) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM queue_seen WHERE instance_id = ?").bind(instance_id).execute(&mut *tx).await?;
    for r in rows {
        sqlx::query(
            "INSERT INTO queue_seen (instance_id, queue_id, group_key, title, status, first_seen_at, last_seen_at,
                                     last_progress_at, sizeleft, blocked_since, active_since, class, note,
                                     arr_block, arr_message, judged_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(instance_id)
        .bind(r.queue_id)
        .bind(&r.group_key)
        .bind(&r.title)
        .bind(&r.status)
        .bind(r.first_seen_at)
        .bind(r.last_seen_at)
        .bind(r.last_progress_at)
        .bind(r.sizeleft)
        .bind(r.blocked_since)
        .bind(r.active_since)
        .bind(&r.class)
        .bind(&r.note)
        .bind(&r.arr_block)
        .bind(&r.arr_message)
        .bind(r.judged_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ActionRow {
    pub id: i64,
    pub instance_id: i64,
    pub group_key: String,
    pub queue_ids_json: String,
    pub title: String,
    pub action: String,
    pub reason: String,
    pub item_ids_json: String,
    pub detail_json: String,
    pub state: String,
    pub trigger: String,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub finished_at: Option<i64>,
    /// Tries the *arr could not take at the moment.
    pub attempts: i64,
    /// When an approved or running action is looked at again; `None`: at the next scan.
    pub retry_at: Option<i64>,
    /// What was sent to the *arr, while its outcome is not known.
    pub sent_json: Option<String>,
}

const ACTION_COLS: &str = "id, instance_id, group_key, queue_ids_json, title, action, reason, item_ids_json, \
                           detail_json, state, trigger, error, created_at, updated_at, finished_at, attempts, \
                           retry_at, sent_json";

pub struct NewAction<'a> {
    pub instance_id: i64,
    pub group_key: &'a str,
    pub queue_ids: &'a [i64],
    pub title: &'a str,
    pub action: &'a str,
    pub reason: &'a str,
    pub item_ids: &'a [i64],
    pub detail: &'a serde_json::Value,
    /// `proposed` or `approved`.
    pub state: &'a str,
    pub trigger: &'a str,
}

/// `None` if an action of this kind is already open for the download.
pub async fn insert_action(db: &SqlitePool, a: &NewAction<'_>, now: i64) -> Result<Option<i64>, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO queue_action (instance_id, group_key, queue_ids_json, title, action, reason, item_ids_json,
                                   detail_json, state, trigger, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(a.instance_id)
    .bind(a.group_key)
    .bind(serde_json::to_string(a.queue_ids).unwrap_or_else(|_| "[]".into()))
    .bind(a.title)
    .bind(a.action)
    .bind(a.reason)
    .bind(serde_json::to_string(a.item_ids).unwrap_or_else(|_| "[]".into()))
    .bind(a.detail.to_string())
    .bind(a.state)
    .bind(a.trigger)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

pub async fn get_action(db: &SqlitePool, id: i64) -> Result<Option<ActionRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {ACTION_COLS} FROM queue_action WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Proposed, approved and executing actions of an instance, oldest first.
pub async fn open_actions(db: &SqlitePool, instance_id: i64) -> Result<Vec<ActionRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM queue_action
         WHERE instance_id = ? AND state IN ('proposed', 'approved', 'executing') ORDER BY id"
    )))
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// Which actions [`list_actions`] returns; an empty list or `None` is no filter.
#[derive(Default)]
pub struct ActionFilter<'a> {
    pub instance: Option<i64>,
    pub states: &'a [&'a str],
    pub action: Option<&'a str>,
    pub reasons: &'a [&'a str],
}

/// Where a page of [`list_actions`] goes on: after the action `id`, as the previous page showed it.
#[derive(Debug, Clone, Copy)]
pub struct ActionCursor {
    pub id: i64,
    /// Its `updated_at` on the previous page. Without it the action's current one is read, so a
    /// cursor that changed since (approved, then done) starts the list over, and one that
    /// retention removed ends it.
    pub updated_at: Option<i64>,
}

/// Latest change first (an old proposal approved now leads, not its proposal date); `before` is the
/// last action of the previous page, and the page goes on after it.
pub async fn list_actions(
    db: &SqlitePool,
    f: &ActionFilter<'_>,
    before: Option<ActionCursor>,
    limit: i64,
) -> Result<Vec<ActionRow>, sqlx::Error> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {ACTION_COLS} FROM queue_action WHERE "));
    match before {
        Some(ActionCursor { id, updated_at: Some(at) }) => {
            q.push("(updated_at, id) < (").push_bind(at).push(", ").push_bind(id).push(")");
        }
        Some(ActionCursor { id, updated_at: None }) => {
            q.push("(updated_at, id) < (SELECT updated_at, id FROM queue_action WHERE id = ").push_bind(id).push(")");
        }
        None => {
            q.push("1");
        }
    }
    if let Some(i) = f.instance {
        q.push(" AND instance_id = ").push_bind(i);
    }
    if let Some(a) = f.action {
        q.push(" AND action = ").push_bind(a);
    }
    for (col, values) in [(" AND state IN (", f.states), (" AND reason IN (", f.reasons)] {
        if values.is_empty() {
            continue;
        }
        q.push(col);
        let mut sep = q.separated(", ");
        for v in values {
            sep.push_bind(*v);
        }
        sep.push_unseparated(")");
    }
    q.push(" ORDER BY updated_at DESC, id DESC LIMIT ").push_bind(limit);
    q.build_query_as().fetch_all(db).await
}

/// Move an action to `to` if it is currently in one of `from`. False if it was not.
pub async fn transition(
    db: &SqlitePool,
    id: i64,
    from: &[&str],
    to: &str,
    error: Option<&str>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE queue_action SET state = ");
    q.push_bind(to).push(", error = ").push_bind(error).push(", updated_at = ").push_bind(now);
    let finished = matches!(to, "done" | "failed" | "dismissed" | "expired");
    q.push(", finished_at = ").push_bind(finished.then_some(now)).push(", retry_at = NULL");
    if finished {
        q.push(", sent_json = NULL");
    }
    q.push(" WHERE id = ").push_bind(id).push(" AND state IN (");
    let mut sep = q.separated(", ");
    for s in from {
        sep.push_bind(*s);
    }
    sep.push_unseparated(")");
    Ok(q.build().execute(db).await?.rows_affected() == 1)
}

/// Put a running action off until `retry_at`: back to `approved` after a try in vain (`error` says
/// why), or left `executing` while the *arr works on what it was sent (no error, no try spent).
pub async fn put_off(
    db: &SqlitePool,
    id: i64,
    error: Option<&str>,
    retry_at: i64,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE queue_action SET state = CASE WHEN ?2 IS NULL THEN 'executing' ELSE 'approved' END,
                attempts = attempts + (?2 IS NOT NULL), error = ?2, retry_at = ?3, updated_at = ?4
         WHERE id = ?1 AND state = 'executing'",
    )
    .bind(id)
    .bind(error)
    .bind(retry_at)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// An approved action waits for others: not before `at`. No try is spent.
pub async fn wait_until(db: &SqlitePool, id: i64, at: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE queue_action SET retry_at = ? WHERE id = ? AND state = 'approved'")
        .bind(at)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Record what is being sent to the *arr for this action, or that nothing is under way (`None`).
pub async fn set_sent(db: &SqlitePool, id: i64, sent: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE queue_action SET sent_json = ? WHERE id = ?").bind(sent).bind(id).execute(db).await?;
    Ok(())
}

/// When the instance's next approved or running action wants to be looked at. One left running by
/// a crash with nothing sent is freed after `stuck` seconds.
pub async fn next_run(db: &SqlitePool, instance_id: i64, stuck: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT MIN(COALESCE(retry_at, updated_at + CASE WHEN state = 'executing' AND sent_json IS NULL
                                                         THEN ?2 ELSE 0 END))
         FROM queue_action WHERE instance_id = ?1 AND state IN ('approved', 'executing')",
    )
    .bind(instance_id)
    .bind(stuck)
    .fetch_one(db)
    .await
}

pub async fn set_detail(
    db: &SqlitePool,
    id: i64,
    detail: &serde_json::Value,
    items: &[i64],
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE queue_action SET detail_json = ?, item_ids_json = ? WHERE id = ?")
        .bind(detail.to_string())
        .bind(serde_json::to_string(items).unwrap_or_else(|_| "[]".into()))
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// The user turned this download down; predatarr doesn't propose it again.
pub async fn dismissed(db: &SqlitePool, instance_id: i64, group_key: &str, action: &str) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM queue_action
         WHERE instance_id = ? AND group_key = ? AND action = ? AND state = 'dismissed'",
    )
    .bind(instance_id)
    .bind(group_key)
    .bind(action)
    .fetch_one(db)
    .await?;
    Ok(n > 0)
}

/// Expire the group's open (proposed or approved) actions for `reason`; how many there were.
pub async fn withdraw(
    db: &SqlitePool,
    instance_id: i64,
    group_key: &str,
    reason: &str,
    error: &str,
    now: i64,
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE queue_action SET state = 'expired', error = ?, updated_at = ?, finished_at = ?
         WHERE instance_id = ? AND group_key = ? AND reason = ? AND state IN ('proposed', 'approved')
           AND sent_json IS NULL",
    )
    .bind(error)
    .bind(now)
    .bind(now)
    .bind(instance_id)
    .bind(group_key)
    .bind(reason)
    .execute(db)
    .await?;
    Ok(res.rows_affected())
}

/// Automatic actions started since `since`, and those approved that still wait for their turn: what
/// the daily limit counts.
pub async fn auto_actions_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM queue_action
         WHERE instance_id = ? AND trigger = 'auto'
           AND (state = 'approved' OR (updated_at > ? AND state IN ('executing', 'done', 'failed')))",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// Downloads removed since `since` because they were judged no upgrade, finished (`not_upgrade`)
/// or still on their way (`pending_not_upgrade`): `(instance id, reason, release title)`, each
/// once (indexer-proxy §5.12).
pub async fn removed_no_upgrade(db: &SqlitePool, since: i64) -> Result<Vec<(i64, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT instance_id, reason, title FROM queue_action
         WHERE finished_at >= ? AND action = 'remove' AND state = 'done'
           AND reason IN ('not_upgrade', 'pending_not_upgrade')",
    )
    .bind(since)
    .fetch_all(db)
    .await
}

/// The titles of the downloads removed since `since` as unimportable because the *arr found no file
/// to import in them, one row per removal: `(instance id, release title)` (indexer-proxy §5.12).
pub async fn removed_without_files(db: &SqlitePool, since: i64) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, title FROM queue_action
         WHERE finished_at >= ? AND action = 'remove' AND state = 'done' AND reason = 'unimportable'
           AND json_valid(detail_json)
           AND EXISTS (SELECT 1 FROM json_each(detail_json, '$.messages') m
                       WHERE m.value LIKE '%no files found are eligible for import%')",
    )
    .bind(since)
    .fetch_all(db)
    .await
}

#[cfg(test)]
#[tokio::test]
async fn proposals_are_counted_from_an_index() {
    let db = crate::db::open_memory().await.unwrap();
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN SELECT instance_id, COUNT(*) FROM queue_action WHERE state = 'proposed' GROUP BY instance_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(plan.iter().any(|r| r.3.contains("queue_action_state")), "{plan:?}");
}

/// Open proposals per instance (for badges).
pub async fn pending_counts(db: &SqlitePool) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT instance_id, COUNT(*) FROM queue_action WHERE state = 'proposed' GROUP BY instance_id")
        .fetch_all(db)
        .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ItemFacts {
    pub id: i64,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub tags_json: String,
    pub series_type: Option<String>,
    pub file_json: Option<String>,
    pub original_lang: Option<String>,
    pub quality_profile_id: Option<i64>,
}

pub async fn item_facts(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    arr_id: i64,
) -> Result<Option<ItemFacts>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, title, season, episode, tags_json, series_type, file_json, original_lang, quality_profile_id
         FROM item WHERE instance_id = ? AND kind = ? AND arr_id = ?",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(arr_id)
    .fetch_optional(db)
    .await
}

/// How a series' names number its episodes: the name's season (-1: none given), the *arr's season,
/// and the name's episode number minus the *arr's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Numbering {
    pub series_arr_id: i64,
    pub name_season: i64,
    pub season: i64,
    pub shift: i64,
}

/// Most numberings kept per instance.
pub const MAX_NUMBERINGS: i64 = 2000;

/// The numberings a person confirmed for the instance's series.
pub async fn numberings(
    db: &SqlitePool,
    instance_id: i64,
) -> Result<std::collections::HashSet<Numbering>, sqlx::Error> {
    let rows: Vec<(i64, i64, i64, i64)> =
        sqlx::query_as("SELECT series_arr_id, name_season, season, shift FROM episode_offset WHERE instance_id = ?")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(series_arr_id, name_season, season, shift)| Numbering { series_arr_id, name_season, season, shift })
        .collect())
}

/// Remember a numbering; a known one, or one past [`MAX_NUMBERINGS`], changes nothing.
pub async fn remember_numbering(
    db: &SqlitePool,
    instance_id: i64,
    n: Numbering,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO episode_offset (instance_id, series_arr_id, name_season, season, shift, created_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6
         WHERE (SELECT COUNT(*) FROM episode_offset WHERE instance_id = ?1) < ?7
         ON CONFLICT DO NOTHING",
    )
    .bind(instance_id)
    .bind(n.series_arr_id)
    .bind(n.name_season)
    .bind(n.season)
    .bind(n.shift)
    .bind(now)
    .bind(MAX_NUMBERINGS)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct NumberingRow {
    pub id: i64,
    pub instance_id: i64,
    pub series_arr_id: i64,
    /// The series' title; `None` once it left the library.
    pub title: Option<String>,
    pub name_season: i64,
    pub season: i64,
    pub shift: i64,
    pub created_at: i64,
}

/// Every confirmed numbering, newest first.
pub async fn list_numberings(db: &SqlitePool) -> Result<Vec<NumberingRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT o.id, o.instance_id, o.series_arr_id, o.name_season, o.season, o.shift, o.created_at,
                (SELECT i.title FROM item i WHERE i.instance_id = o.instance_id AND i.kind = 'episode'
                   AND i.series_arr_id = o.series_arr_id LIMIT 1) AS title
         FROM episode_offset o ORDER BY o.id DESC",
    )
    .fetch_all(db)
    .await
}

/// Forget a numbering; the instance it was for, or `None` when there is none by this id.
pub async fn forget_numbering(db: &SqlitePool, id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("DELETE FROM episode_offset WHERE id = ? RETURNING instance_id")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// A user approves a proposal: it becomes a manual action ready to run.
pub async fn approve(db: &SqlitePool, id: i64, now: i64) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE queue_action SET state = 'approved', trigger = 'manual', error = NULL, updated_at = ?
         WHERE id = ? AND state = 'proposed'",
    )
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

// ---- quality claims (queue-automation spec §10) ------------------------------

/// Store a listed file's quality claim; a file seen again only moves `last_seen_at`, its count and
/// what may have changed (the verdict's inputs, the rejections).
pub async fn upsert_claim(
    db: &SqlitePool,
    instance_id: i64,
    c: &crate::queue::claims::NewClaim,
    now: i64,
) -> Result<(), sqlx::Error> {
    let rejections = serde_json::to_string(&c.rejections).unwrap_or_else(|_| "[]".into());
    sqlx::query(
        "INSERT INTO quality_claim (instance_id, download_id, file_name, release_title, indexer, protocol,
                                    release_group, item_kind, arr_item_id, claimed_quality, claimed_source,
                                    claimed_resolution, parsed_quality, file_quality, file_source, file_resolution,
                                    verdict, rejections_json, arr_block, first_seen_at, last_seen_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, download_id, file_name) DO UPDATE SET
           indexer = COALESCE(excluded.indexer, indexer), release_group = excluded.release_group,
           arr_item_id = excluded.arr_item_id, claimed_quality = excluded.claimed_quality,
           claimed_source = excluded.claimed_source, claimed_resolution = excluded.claimed_resolution,
           parsed_quality = excluded.parsed_quality, file_quality = excluded.file_quality,
           file_source = excluded.file_source, file_resolution = excluded.file_resolution,
           verdict = excluded.verdict, rejections_json = excluded.rejections_json, arr_block = excluded.arr_block,
           last_seen_at = excluded.last_seen_at, seen_count = seen_count + 1",
    )
    .bind(instance_id)
    .bind(&c.download_id)
    .bind(&c.file_name)
    .bind(&c.release_title)
    .bind(&c.indexer)
    .bind(&c.protocol)
    .bind(&c.release_group)
    .bind(c.item_kind)
    .bind(c.arr_item_id)
    .bind(&c.claimed.name)
    .bind(&c.claimed.source)
    .bind(c.claimed.resolution)
    .bind(c.parsed_quality)
    .bind(&c.file.name)
    .bind(&c.file.source)
    .bind(c.file.resolution)
    .bind(c.verdict)
    .bind(rejections)
    .bind(c.arr_block)
    .bind(now)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ClaimRow {
    pub id: i64,
    pub instance_id: i64,
    pub download_id: String,
    pub file_name: String,
    pub release_title: String,
    pub indexer: Option<String>,
    pub protocol: Option<String>,
    pub release_group: Option<String>,
    pub item_kind: String,
    pub arr_item_id: Option<i64>,
    pub claimed_quality: String,
    pub claimed_source: String,
    pub claimed_resolution: i64,
    pub parsed_quality: Option<String>,
    pub file_quality: String,
    pub file_source: String,
    pub file_resolution: i64,
    pub verdict: String,
    pub rejections_json: String,
    pub arr_block: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub seen_count: i64,
}

#[derive(Debug, Default)]
pub struct ClaimFilter {
    pub instance_id: Option<i64>,
    pub verdict: Option<String>,
    /// Substring of the release title (LIKE wildcards literal).
    pub q: Option<String>,
    /// Seen at or after.
    pub since: Option<i64>,
    /// Older than this id (paging, newest first).
    pub before: Option<i64>,
    pub limit: i64,
}

/// Claims, newest id first.
pub async fn list_claims(db: &SqlitePool, f: &ClaimFilter) -> Result<Vec<ClaimRow>, sqlx::Error> {
    let mut q = QueryBuilder::<Sqlite>::new(
        "SELECT id, instance_id, download_id, file_name, release_title, indexer, protocol, release_group, item_kind,
                arr_item_id, claimed_quality, claimed_source, claimed_resolution, parsed_quality, file_quality,
                file_source, file_resolution, verdict, rejections_json, arr_block, first_seen_at, last_seen_at,
                seen_count
         FROM quality_claim WHERE 1 = 1",
    );
    if let Some(i) = f.instance_id {
        q.push(" AND instance_id = ").push_bind(i);
    }
    if let Some(v) = &f.verdict {
        q.push(" AND verdict = ").push_bind(v.clone());
    }
    if let Some(text) = &f.q {
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        q.push(" AND release_title LIKE ").push_bind(format!("%{escaped}%")).push(" ESCAPE '\\'");
    }
    if let Some(s) = f.since {
        q.push(" AND last_seen_at >= ").push_bind(s);
    }
    if let Some(b) = f.before {
        q.push(" AND id < ").push_bind(b);
    }
    q.push(" ORDER BY id DESC LIMIT ").push_bind(f.limit);
    q.build_query_as().fetch_all(db).await
}

/// Keep the newest `keep` claims seen since `since`; older ones go.
pub async fn trim_claims(db: &SqlitePool, keep: i64, since: i64) -> Result<u64, sqlx::Error> {
    let cut: Option<i64> = sqlx::query_scalar("SELECT id FROM quality_claim ORDER BY id DESC LIMIT 1 OFFSET ?")
        .bind(keep)
        .fetch_optional(db)
        .await?;
    let below = cut.map_or(0, |id| id + 1);
    super::delete_batched(
        db,
        "DELETE FROM quality_claim WHERE id IN (SELECT id FROM quality_claim WHERE id < ? OR last_seen_at < ? LIMIT ?)",
        move |q| q.bind(below).bind(since),
    )
    .await
}

/// What the claim summary groups, for claims seen since `since` (newest first, at most `limit`).
pub async fn claim_facts(
    db: &SqlitePool,
    instance_id: Option<i64>,
    since: i64,
    limit: i64,
) -> Result<Vec<crate::queue::claims::ClaimFacts>, sqlx::Error> {
    type Row = (String, String, Option<String>, Option<String>, String, String, Option<String>, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT download_id, release_title, release_group, indexer, claimed_quality, file_quality, parsed_quality,
                verdict
         FROM quality_claim WHERE last_seen_at >= ? AND (? IS NULL OR instance_id = ?) ORDER BY id DESC LIMIT ?",
    )
    .bind(since)
    .bind(instance_id)
    .bind(instance_id)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(
                download_id,
                release_title,
                release_group,
                indexer,
                claimed_quality,
                file_quality,
                parsed_quality,
                verdict,
            )| {
                crate::queue::claims::ClaimFacts {
                    download_id,
                    release_title,
                    release_group,
                    indexer,
                    claimed_quality,
                    file_quality,
                    parsed_quality,
                    verdict,
                }
            },
        )
        .collect())
}

/// Claims of `instance_id` with `verdict` seen since `since`.
pub async fn count_claims(db: &SqlitePool, instance_id: i64, verdict: &str, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM quality_claim WHERE instance_id = ? AND verdict = ? AND last_seen_at >= ?")
        .bind(instance_id)
        .bind(verdict)
        .bind(since)
        .fetch_one(db)
        .await
}

// ---- downloads a person left alone (queue-automation spec §5.7) ------------

/// Leave the download alone: it stops counting toward the hunt's queue gate. True if it was not yet.
pub async fn leave(db: &SqlitePool, instance_id: i64, group_key: &str, now: i64) -> Result<bool, sqlx::Error> {
    let res =
        sqlx::query("INSERT INTO queue_left (instance_id, group_key, left_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING")
            .bind(instance_id)
            .bind(group_key)
            .bind(now)
            .execute(db)
            .await?;
    Ok(res.rows_affected() == 1)
}

/// Count the download toward the queue gate again. True if it was left.
pub async fn unleave(db: &SqlitePool, instance_id: i64, group_key: &str) -> Result<bool, sqlx::Error> {
    let res = sqlx::query("DELETE FROM queue_left WHERE instance_id = ? AND group_key = ?")
        .bind(instance_id)
        .bind(group_key)
        .execute(db)
        .await?;
    Ok(res.rows_affected() == 1)
}

/// The downloads of an instance a person left alone.
pub async fn left(db: &SqlitePool, instance_id: i64) -> Result<std::collections::HashSet<String>, sqlx::Error> {
    let keys: Vec<String> = sqlx::query_scalar("SELECT group_key FROM queue_left WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_all(db)
        .await?;
    Ok(keys.into_iter().collect())
}

/// Forget the left downloads that are no longer in the queue (`present` is what it holds now).
pub async fn forget_left(
    db: &SqlitePool,
    instance_id: i64,
    present: &std::collections::HashSet<String>,
) -> Result<(), sqlx::Error> {
    for key in left(db, instance_id).await?.difference(present) {
        sqlx::query("DELETE FROM queue_left WHERE instance_id = ? AND group_key = ?")
            .bind(instance_id)
            .bind(key)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// The group a queue entry belonged to in the last scan.
pub async fn seen_group(db: &SqlitePool, instance_id: i64, queue_id: i64) -> Result<Option<SeenRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT queue_id, group_key, title, status, first_seen_at, last_seen_at, last_progress_at, sizeleft,
                blocked_since, active_since, class, note, arr_block, arr_message, judged_at
         FROM queue_seen WHERE instance_id = ? AND queue_id = ?",
    )
    .bind(instance_id)
    .bind(queue_id)
    .fetch_optional(db)
    .await
}

/// Undo the dismissals of `a`'s download and kind: they end as expired, so the download may be
/// proposed again. False if `a` was not dismissed.
pub async fn undismiss(db: &SqlitePool, a: &ActionRow, now: i64) -> Result<bool, sqlx::Error> {
    if a.state != state::DISMISSED {
        return Ok(false);
    }
    let res = sqlx::query(
        "UPDATE queue_action SET state = 'expired', error = 'dismissal_undone', updated_at = ?
         WHERE instance_id = ? AND group_key = ? AND action = ? AND state = 'dismissed'",
    )
    .bind(now)
    .bind(a.instance_id)
    .bind(&a.group_key)
    .bind(&a.action)
    .execute(db)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Queue entries of the instance whose download a person left alone, as of the last scan.
pub async fn left_entries(db: &SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM queue_seen s
         WHERE s.instance_id = ? AND EXISTS
           (SELECT 1 FROM queue_left l WHERE l.instance_id = s.instance_id AND l.group_key = s.group_key)",
    )
    .bind(instance_id)
    .fetch_one(db)
    .await
}

/// Downloads of the instance that should be moving and made no progress since `cutoff`
/// (`queue::classify::no_progress`, spec §5.8).
pub async fn no_progress_groups(db: &SqlitePool, instance_id: i64, cutoff: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(DISTINCT group_key) FROM queue_seen s
         WHERE instance_id = ? AND class = 'healthy' AND status IN ('downloading', 'warning', 'queued')
           AND sizeleft > 0 AND last_progress_at <= ?
           AND NOT EXISTS
           (SELECT 1 FROM queue_left l WHERE l.instance_id = s.instance_id AND l.group_key = s.group_key)",
    )
    .bind(instance_id)
    .bind(cutoff)
    .fetch_one(db)
    .await
}
