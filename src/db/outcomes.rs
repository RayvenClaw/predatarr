//! Outcomes: how long findings take to fix, what searching them costs, and
//! which indexers' grabs fix them (SPEC §7.10).

use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqlitePool};

use crate::rules::kinds;

/// An import or a Bazarr download is attributed to predatarr when the finding
/// closed no longer than this many seconds before the attribution.
const LABEL_WINDOW: i64 = 900;
/// Rows read to compute the time-to-fix figures; more are ignored (newest kept).
const TTF_ROWS: i64 = 200_000;

/// Why an instance's findings were evaluated again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The library was read again: a finding that is ok now was fixed.
    Library,
    /// Only the rules changed (a target, an assignment, a setting, the *arr's profiles, a
    /// restore): a finding that is ok now was not fixed, the rule that flagged it went away.
    Policy,
}

/// `fixed_by` of an outcome a rule change closed. Counted apart from fixes.
pub const POLICY: &str = "policy";

/// Open and close outcomes to match the findings just written for `instance_id`.
pub async fn sync_outcomes(
    tx: &mut SqliteConnection,
    instance_id: i64,
    now: i64,
    cause: Cause,
) -> Result<(), sqlx::Error> {
    // Fixed (or, after a rule change, no longer flagged): the finding is ok now.
    sqlx::query(
        "UPDATE item_outcome SET closed_at = ?1, fixed_by = ?3
         WHERE instance_id = ?2 AND closed_at IS NULL
           AND EXISTS (SELECT 1 FROM finding f WHERE f.item_id = item_outcome.item_id AND f.status = 'ok')",
    )
    .bind(now)
    .bind(instance_id)
    .bind((cause == Cause::Policy).then_some(POLICY))
    .execute(&mut *tx)
    .await?;
    // Still open: follow the target and kinds the finding has now.
    sqlx::query(
        "UPDATE item_outcome SET
           target_id = (SELECT f.target_id FROM finding f WHERE f.item_id = item_outcome.item_id),
           kinds = (SELECT f.kinds FROM finding f WHERE f.item_id = item_outcome.item_id)
         WHERE instance_id = ?1 AND closed_at IS NULL
           AND EXISTS (SELECT 1 FROM finding f WHERE f.item_id = item_outcome.item_id
                       AND f.status IN ('violation', 'missing'))",
    )
    .bind(instance_id)
    .execute(&mut *tx)
    .await?;
    // New violations.
    sqlx::query(
        "INSERT INTO item_outcome (item_id, instance_id, target_id, kinds, opened_at)
         SELECT f.item_id, i.instance_id, f.target_id, f.kinds, ?1
         FROM finding f JOIN item i ON i.id = f.item_id
         WHERE i.instance_id = ?2 AND f.status IN ('violation', 'missing')
           AND NOT EXISTS (SELECT 1 FROM item_outcome o WHERE o.item_id = f.item_id AND o.closed_at IS NULL)",
    )
    .bind(now)
    .bind(instance_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// A search covered these items: count it on their open outcomes.
pub async fn count_search(db: &mut SqliteConnection, item_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE item_outcome SET searches = searches + 1 WHERE item_id = ? AND closed_at IS NULL")
        .bind(item_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Credit predatarr (`hunt`, `queue`, `subtitle`) with the fix that just closed
/// these items' outcomes. Outcomes closed longer ago, or already credited, stay as they are.
pub async fn label_fix(db: &SqlitePool, item_ids: &[i64], by: &str, now: i64) -> Result<(), sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(());
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE item_outcome SET fixed_by = ");
    q.push_bind(by.to_owned());
    q.push(" WHERE fixed_by IS NULL AND closed_at IS NOT NULL AND closed_at >= ").push_bind(now - LABEL_WINDOW);
    q.push(" AND item_id IN (");
    let mut sep = q.separated(", ");
    for id in item_ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    q.build().execute(db).await?;
    Ok(())
}

/// The *arr grabbed a release for a hunted item. A second grab replaces a
/// pending one (the first never led anywhere). It counts as an automatic
/// upgrade (SPEC §5.2) when the cycle searched it and the item has a file.
pub async fn record_grab(
    db: &SqlitePool,
    instance_id: i64,
    item_id: i64,
    hunt_id: Option<i64>,
    indexer: &str,
    download_id: Option<&str>,
    at: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, hunt_id, indexer, grabbed_at, upgrade, download_id)
         VALUES (?1, ?2, ?3, ?4, ?5,
                 EXISTS (SELECT 1 FROM hunt WHERE id = ?3 AND trigger = 'auto')
                 AND EXISTS (SELECT 1 FROM finding WHERE item_id = ?2 AND (kinds & ?6) = 0), ?7)
         ON CONFLICT (item_id) WHERE result IS NULL DO UPDATE SET hunt_id = excluded.hunt_id,
           indexer = excluded.indexer, grabbed_at = excluded.grabbed_at, upgrade = excluded.upgrade,
           download_id = excluded.download_id",
    )
    .bind(instance_id)
    .bind(item_id)
    .bind(hunt_id)
    .bind(indexer)
    .bind(at)
    .bind(i64::from(kinds::MISSING))
    .bind(download_id)
    .execute(db)
    .await?;
    Ok(())
}

/// The download each item's pending grab started, by item id. `None` for a grab recorded before
/// downloads were told apart, or one the *arr's history gave no id for.
pub async fn pending_downloads(
    db: &SqlitePool,
    instance_id: i64,
) -> Result<std::collections::HashMap<i64, Option<String>>, sqlx::Error> {
    let rows: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT item_id, download_id FROM grab WHERE instance_id = ? AND result IS NULL")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// How many of a hunt's grabs there were, and how many of those were imported.
pub async fn hunt_grabs(db: &SqlitePool, hunt_id: i64) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(result IN ('fixed', 'no_fix')), 0) FROM grab WHERE hunt_id = ?")
        .bind(hunt_id)
        .fetch_one(db)
        .await
}

/// The cycle's upgrades in a sliding window (SPEC §5.2, `daily_upgrade_cap`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Upgrades {
    /// Upgrade grabs the *arr has imported.
    pub imported: i64,
    /// Upgrade grabs still on their way (neither imported nor failed yet).
    pub downloading: i64,
    /// Upgrade items an automatic search is looking for right now: each may still grab.
    pub searching: i64,
}

impl Upgrades {
    /// Real upgrades: imported or downloading.
    pub fn done(&self) -> i64 {
        self.imported + self.downloading
    }

    /// What the cap has to allow for before searching more.
    pub fn reserved(&self) -> i64 {
        self.done() + self.searching
    }
}

/// Upgrades grabbed since `since`; failed and stalled downloads don't count.
pub async fn upgrades_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<Upgrades, sqlx::Error> {
    let (imported, downloading): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(result IN ('fixed', 'no_fix')), 0), COALESCE(SUM(result IS NULL), 0)
         FROM grab WHERE instance_id = ? AND upgrade = 1 AND grabbed_at > ?",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await?;
    let searching: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM item_hunt ih
         JOIN item i ON i.id = ih.item_id
         JOIN hunt h ON h.id = ih.hunt_id
         JOIN finding f ON f.item_id = ih.item_id
         WHERE i.instance_id = ? AND ih.state IN ('dispatched', 'searched') AND h.trigger = 'auto'
           AND (f.kinds & ?) = 0",
    )
    .bind(instance_id)
    .bind(i64::from(kinds::MISSING))
    .fetch_one(db)
    .await?;
    Ok(Upgrades { imported, downloading, searching })
}

/// Close the item's pending grab with `result` (fixed, no_fix, failed, stalled). Returns the hunt
/// the grab belonged to, whose outcome may now be told differently.
pub async fn finish_grab(db: &SqlitePool, item_id: i64, result: &str, now: i64) -> Result<Option<i64>, sqlx::Error> {
    let hunt: Option<Option<i64>> = sqlx::query_scalar(
        "UPDATE grab SET result = ?, finished_at = ? WHERE item_id = ? AND result IS NULL RETURNING hunt_id",
    )
    .bind(result)
    .bind(now)
    .bind(item_id)
    .fetch_optional(db)
    .await?;
    Ok(hunt.flatten())
}

/// Seconds → (median, 90th percentile) by nearest rank. `None` when empty.
pub fn percentiles(mut secs: Vec<i64>) -> Option<(i64, i64)> {
    if secs.is_empty() {
        return None;
    }
    secs.sort_unstable();
    let rank = |p: f64| secs[(((secs.len() as f64) * p).ceil() as usize).clamp(1, secs.len()) - 1];
    Some((rank(0.5), rank(0.9)))
}

#[derive(Debug, Clone, Default, PartialEq, sqlx::FromRow)]
pub struct Summary {
    /// Stretches that began in the range.
    pub opened: i64,
    /// Stretches that ended in the range because the item was fixed.
    pub fixed: i64,
    pub fixed_by_hunt: i64,
    pub fixed_by_queue: i64,
    pub fixed_by_subtitle: i64,
    /// Stretches a rule change ended in the range (not fixes).
    pub reassessed: i64,
    /// Violating now (whatever the range).
    pub open_now: i64,
}

pub async fn summary(db: &SqlitePool, from: i64, to: i64, instance: Option<i64>) -> Result<Summary, sqlx::Error> {
    sqlx::query_as(
        "SELECT
           COALESCE(SUM(opened_at >= ?1 AND opened_at < ?2), 0) AS opened,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by IS NOT 'policy'), 0) AS fixed,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'hunt'), 0) AS fixed_by_hunt,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'queue'), 0) AS fixed_by_queue,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'subtitle'), 0) AS fixed_by_subtitle,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'policy'), 0) AS reassessed,
           COALESCE(SUM(closed_at IS NULL), 0) AS open_now
         FROM item_outcome WHERE (?3 IS NULL OR instance_id = ?3)",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_one(db)
    .await
}

/// Time to fix over the outcomes that were fixed in the range.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeToFix {
    pub count: i64,
    pub median_secs: Option<i64>,
    pub p90_secs: Option<i64>,
    /// Per violation kind (an item with several counts in each).
    pub by_kind: Vec<KindTime>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KindTime {
    pub kind: &'static str,
    pub count: i64,
    pub median_secs: i64,
}

pub async fn time_to_fix(db: &SqlitePool, from: i64, to: i64, instance: Option<i64>) -> Result<TimeToFix, sqlx::Error> {
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT kinds, opened_at, closed_at FROM item_outcome
         WHERE closed_at >= ?1 AND closed_at < ?2 AND fixed_by IS NOT 'policy' AND (?3 IS NULL OR instance_id = ?3)
         ORDER BY closed_at DESC LIMIT ?4",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(TTF_ROWS)
    .fetch_all(db)
    .await?;
    let secs = |opened: i64, closed: i64| (closed - opened).max(0);
    let all: Vec<i64> = rows.iter().map(|&(_, o, c)| secs(o, c)).collect();
    let mut out = TimeToFix { count: all.len() as i64, ..TimeToFix::default() };
    if let Some((median, p90)) = percentiles(all) {
        out.median_secs = Some(median);
        out.p90_secs = Some(p90);
    }
    let mut per_kind: HashMap<&'static str, Vec<i64>> = HashMap::new();
    for &(mask, opened, closed) in &rows {
        for name in kinds::names(mask as u8) {
            per_kind.entry(name).or_default().push(secs(opened, closed));
        }
    }
    for kind in ["missing", "audio", "subtitle", "quality"] {
        if let Some(v) = per_kind.remove(kind) {
            let count = v.len() as i64;
            if let Some((median, _)) = percentiles(v) {
                out.by_kind.push(KindTime { kind, count, median_secs: median });
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct IndexerRow {
    pub indexer: String,
    pub grabs: i64,
    pub fixed: i64,
    pub no_fix: i64,
    pub failed: i64,
    pub stalled: i64,
    pub pending: i64,
}

/// Grabs per indexer in the range, busiest first.
pub async fn indexers(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<IndexerRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer, COUNT(*) AS grabs,
                COALESCE(SUM(result = 'fixed'), 0) AS fixed,
                COALESCE(SUM(result = 'no_fix'), 0) AS no_fix,
                COALESCE(SUM(result = 'failed'), 0) AS failed,
                COALESCE(SUM(result = 'stalled'), 0) AS stalled,
                COALESCE(SUM(result IS NULL), 0) AS pending
         FROM grab WHERE grabbed_at >= ?1 AND grabbed_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         GROUP BY indexer ORDER BY grabs DESC, indexer LIMIT 50",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TargetRow {
    pub target_id: Option<i64>,
    pub name: Option<String>,
    /// Outcomes still open.
    pub open: i64,
    /// Outcomes that closed because the item was fixed.
    pub fixed: i64,
    /// Searches over all these outcomes.
    pub searches: i64,
    /// Searches spent on outcomes that are still open.
    pub unresolved_searches: i64,
    /// Items of this target the hunt has given up on.
    pub exhausted: i64,
}

/// Targets ranked by searches spent on findings that are still open. Counts the
/// outcomes that were open at some point in the range.
pub async fn targets(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<TargetRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT o.target_id, t.name AS name,
                COALESCE(SUM(o.closed_at IS NULL), 0) AS open,
                COALESCE(SUM(o.closed_at IS NOT NULL AND o.fixed_by IS NOT 'policy'), 0) AS fixed,
                COALESCE(SUM(o.searches), 0) AS searches,
                COALESCE(SUM(CASE WHEN o.closed_at IS NULL THEN o.searches ELSE 0 END), 0) AS unresolved_searches,
                COALESCE(SUM(o.closed_at IS NULL AND h.state = 'exhausted'), 0) AS exhausted
         FROM item_outcome o
         LEFT JOIN target t ON t.id = o.target_id
         LEFT JOIN item_hunt h ON h.item_id = o.item_id
         WHERE o.opened_at < ?2 AND (o.closed_at IS NULL OR o.closed_at >= ?1) AND (?3 IS NULL OR o.instance_id = ?3)
         GROUP BY o.target_id
         ORDER BY unresolved_searches DESC, searches DESC, o.target_id
         LIMIT 20",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_all(db)
    .await
}

/// When the oldest outcome still on record began.
pub async fn recorded_since(db: &SqlitePool, instance: Option<i64>) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT MIN(opened_at) FROM item_outcome WHERE (?1 IS NULL OR instance_id = ?1)")
        .bind(instance)
        .fetch_one(db)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles() {
        assert_eq!(percentiles(vec![]), None);
        assert_eq!(percentiles(vec![7]), Some((7, 7)));
        assert_eq!(percentiles(vec![40, 10, 30, 20]), Some((20, 40)));
        let ten: Vec<i64> = (1..=10).collect();
        assert_eq!(percentiles(ten), Some((5, 9)));
    }
}
