//! Trend data for the History page: daily finding snapshots, and per-day
//! rollups of hunts and queue actions (SPEC §7.9).

use std::collections::BTreeMap;

use sqlx::SqlitePool;

use super::items;
use crate::rules::kinds;

pub const DAY_SECS: i64 = 86_400;
pub const HOUR_SECS: i64 = 3_600;

/// The last `days` whole UTC days up to `now`, today included, as (first, last) day numbers. The
/// history charts draw these days and the outcomes beside them count them, so both agree.
pub fn last_days(now: i64, days: i64) -> (i64, i64) {
    let last = now.div_euclid(DAY_SECS);
    (last - days + 1, last)
}

/// The last `hours` whole UTC hours up to `now`, the current one included, as (first, last) hour
/// numbers.
pub fn last_hours(now: i64, hours: i64) -> (i64, i64) {
    let last = now.div_euclid(HOUR_SECS);
    (last - hours + 1, last)
}
/// Hourly snapshots older than this many hours are dropped.
const KEEP_HOURS: i64 = 14 * 24;

#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct Counts {
    pub total: i64,
    pub violation: i64,
    pub missing: i64,
    pub unknown: i64,
    pub ok: i64,
    pub ignored: i64,
    pub excluded: i64,
    pub audio: i64,
    pub subtitle: i64,
    pub quality: i64,
    pub blocked: i64,
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.total += o.total;
        self.violation += o.violation;
        self.missing += o.missing;
        self.unknown += o.unknown;
        self.ok += o.ok;
        self.ignored += o.ignored;
        self.excluded += o.excluded;
        self.audio += o.audio;
        self.subtitle += o.subtitle;
        self.quality += o.quality;
        self.blocked += o.blocked;
    }
}

/// The instance's counts now, in the shape of the dashboard.
pub async fn current_counts(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Counts, sqlx::Error> {
    let rows = items::stats_of(db, now, Some(instance_id)).await?;
    Ok(counts_of(rows.iter().map(|(_, status, k, blocked, n)| (status.as_str(), *k, *blocked, *n))))
}

/// Counts from `(status, kinds, blocked, items)` rows.
fn counts_of<'a>(rows: impl Iterator<Item = (&'a str, i64, i64, i64)>) -> Counts {
    let mut c = Counts::default();
    for (status, k, blocked, n) in rows {
        c.total += n;
        match status {
            "violation" => c.violation += n,
            "missing" => c.missing += n,
            "unknown" => c.unknown += n,
            "ok" => c.ok += n,
            "ignored" => c.ignored += n,
            "excluded" => c.excluded += n,
            _ => {}
        }
        if status == "violation" || status == "missing" {
            for name in kinds::names(k as u8) {
                match name {
                    "audio" => c.audio += n,
                    "subtitle" => c.subtitle += n,
                    "quality" => c.quality += n,
                    _ => {}
                }
            }
            if blocked != 0 && status == "violation" {
                c.blocked += n;
            }
        }
    }
    c
}

/// Record the instance's counts for today and this hour (the last one of each wins) and drop
/// hourly snapshots past `KEEP_HOURS` (daily ones: `retention`).
pub async fn snapshot(db: &SqlitePool, instance_id: i64, now: i64) -> Result<(), sqlx::Error> {
    // One scan of the library gives both the counts and the counts per target.
    let rows = items::stats_with_target(db, now, instance_id).await?;
    let c = counts_of(rows.iter().map(|(status, k, blocked, _, n)| (status.as_str(), *k, *blocked, *n)));
    let day = now / DAY_SECS;
    write_snapshot(db, DAILY, instance_id, day, now, &c).await?;
    write_target_snapshot(db, instance_id, day, now, &rows).await?;
    let hour = now / HOUR_SECS;
    write_snapshot(db, HOURLY, instance_id, hour, now, &c).await?;
    // Each instance keeps its newest hour, however old: the hourly view carries it forward, as the
    // daily one does. An instance left without new snapshots (paused, its *arr unreachable) lost
    // its counts from the hourly view while another instance's snapshots pruned them.
    sqlx::query(
        "DELETE FROM stats_snapshot_hour WHERE hour < ?
           AND hour < (SELECT MAX(h.hour) FROM stats_snapshot_hour h WHERE h.instance_id = stats_snapshot_hour.instance_id)",
    )
    .bind(hour - KEEP_HOURS)
    .execute(db)
    .await?;
    Ok(())
}

/// A snapshot table and its bucket column. Only the two constants below are used, never input.
#[derive(Clone, Copy)]
struct Snap {
    table: &'static str,
    col: &'static str,
}
const DAILY: Snap = Snap { table: "stats_snapshot", col: "day" };
const HOURLY: Snap = Snap { table: "stats_snapshot_hour", col: "hour" };

async fn write_snapshot(
    db: &SqlitePool,
    snap: Snap,
    instance_id: i64,
    bucket: i64,
    now: i64,
    c: &Counts,
) -> Result<(), sqlx::Error> {
    let Snap { table, col } = snap;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {table} (instance_id, {col}, taken_at, total, violation, missing, unknown, ok, ignored,
                              excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, {col}) DO UPDATE SET
           taken_at = excluded.taken_at, total = excluded.total, violation = excluded.violation,
           missing = excluded.missing, unknown = excluded.unknown, ok = excluded.ok, ignored = excluded.ignored,
           excluded = excluded.excluded, audio = excluded.audio, subtitle = excluded.subtitle,
           quality = excluded.quality, blocked = excluded.blocked"
    )))
    .bind(instance_id)
    .bind(bucket)
    .bind(now)
    .bind(c.total)
    .bind(c.violation)
    .bind(c.missing)
    .bind(c.unknown)
    .bind(c.ok)
    .bind(c.ignored)
    .bind(c.excluded)
    .bind(c.audio)
    .bind(c.subtitle)
    .bind(c.quality)
    .bind(c.blocked)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct SnapRow {
    instance_id: i64,
    bucket: i64,
    #[sqlx(flatten)]
    counts: Counts,
}

const SNAP_COLS: &str = "s.instance_id, s.bucket, s.total, s.violation, s.missing, s.unknown, s.ok, s.ignored, \
                         s.excluded, s.audio, s.subtitle, s.quality, s.blocked";

/// Counts per unix day in `first..=last`, summed over the instances. Each
/// instance carries its last known snapshot forward, so a day without one
/// repeats the day before; days before an instance's first snapshot have no
/// count (None when no instance has one yet).
pub async fn daily_counts(
    db: &SqlitePool,
    first: i64,
    last: i64,
    instance: Option<i64>,
) -> Result<BTreeMap<i64, Counts>, sqlx::Error> {
    bucket_counts(db, DAILY, first, last, instance).await
}

/// The same per unix hour in `first..=last`.
pub async fn hourly_counts(
    db: &SqlitePool,
    first: i64,
    last: i64,
    instance: Option<i64>,
) -> Result<BTreeMap<i64, Counts>, sqlx::Error> {
    bucket_counts(db, HOURLY, first, last, instance).await
}

async fn bucket_counts(
    db: &SqlitePool,
    snap: Snap,
    first: i64,
    last: i64,
    instance: Option<i64>,
) -> Result<BTreeMap<i64, Counts>, sqlx::Error> {
    let Snap { table, col } = snap;
    let before: Vec<SnapRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SNAP_COLS} FROM (SELECT instance_id, {col} AS bucket, total, violation, missing, unknown, ok, ignored,
                                 excluded, audio, subtitle, quality, blocked FROM {table}) s
         JOIN (SELECT instance_id, MAX({col}) AS d FROM {table}
               WHERE {col} < ?1 AND (?2 IS NULL OR instance_id = ?2) GROUP BY instance_id) m
           ON m.instance_id = s.instance_id AND m.d = s.bucket"
    )))
    .bind(first)
    .bind(instance)
    .fetch_all(db)
    .await?;
    let within: Vec<SnapRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SNAP_COLS} FROM (SELECT instance_id, {col} AS bucket, total, violation, missing, unknown, ok, ignored,
                                 excluded, audio, subtitle, quality, blocked FROM {table}) s
         WHERE s.bucket BETWEEN ?1 AND ?2 AND (?3 IS NULL OR s.instance_id = ?3) ORDER BY s.bucket"
    )))
    .bind(first)
    .bind(last)
    .bind(instance)
    .fetch_all(db)
    .await?;

    let mut latest: BTreeMap<i64, Counts> = before.into_iter().map(|r| (r.instance_id, r.counts)).collect();
    let mut by_day: BTreeMap<i64, Vec<SnapRow>> = BTreeMap::new();
    for r in within {
        by_day.entry(r.bucket).or_default().push(r);
    }
    let mut out = BTreeMap::new();
    for day in first..=last {
        for r in by_day.remove(&day).unwrap_or_default() {
            latest.insert(r.instance_id, r.counts);
        }
        if latest.is_empty() {
            continue;
        }
        let mut sum = Counts::default();
        for c in latest.values() {
            sum.add(c);
        }
        out.insert(day, sum);
    }
    Ok(out)
}

#[derive(Debug, Default, Clone, sqlx::FromRow)]
pub struct HuntDay {
    pub day: i64,
    pub hunts: i64,
    pub searches: i64,
    pub upgrades: i64,
    pub failed: i64,
    pub checked: i64,
    pub fixed: i64,
}

/// Hunts by the day (or other `bucket_secs` span) they started. Rescans cost no search units and say nothing
/// about fixes, so they only count as hunts.
pub async fn hunt_days(
    db: &SqlitePool,
    from: i64,
    to: i64,
    bucket_secs: i64,
    instance: Option<i64>,
) -> Result<Vec<HuntDay>, sqlx::Error> {
    sqlx::query_as(
        "SELECT created_at / ?4 AS day,
                COUNT(*) AS hunts,
                COALESCE(SUM(CASE WHEN command NOT LIKE 'Rescan%' AND state != 'dispatch_failed'
                                  THEN search_units ELSE 0 END), 0) AS searches,
                COALESCE(SUM(upgrade_items), 0) AS upgrades,
                COALESCE(SUM(CASE WHEN state IN ('failed', 'aborted', 'dispatch_failed', 'dispatch_unknown')
                                  THEN 1 ELSE 0 END), 0) AS failed,
                COALESCE(SUM(CASE WHEN command NOT LIKE 'Rescan%'
                                   AND json_extract(outcome_json, '$.still_violating') IS NOT NULL
                                  THEN COALESCE(json_extract(outcome_json, '$.items'), 0) ELSE 0 END), 0) AS checked,
                COALESCE(SUM(CASE WHEN command NOT LIKE 'Rescan%'
                                   AND json_extract(outcome_json, '$.still_violating') IS NOT NULL
                                  THEN MAX(COALESCE(json_extract(outcome_json, '$.items'), 0)
                                           - json_extract(outcome_json, '$.still_violating'), 0)
                                  ELSE 0 END), 0) AS fixed
         FROM hunt
         WHERE created_at >= ?1 AND created_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         GROUP BY day ORDER BY day",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(bucket_secs)
    .fetch_all(db)
    .await
}

#[derive(Debug, Default, Clone, sqlx::FromRow)]
pub struct QueueDay {
    pub day: i64,
    pub imports: i64,
    pub removals: i64,
}

/// Completed queue actions by the day (or other `bucket_secs` span) they finished.
pub async fn queue_days(
    db: &SqlitePool,
    from: i64,
    to: i64,
    bucket_secs: i64,
    instance: Option<i64>,
) -> Result<Vec<QueueDay>, sqlx::Error> {
    sqlx::query_as(
        "SELECT finished_at / ?4 AS day,
                COALESCE(SUM(action = 'import'), 0) AS imports,
                COALESCE(SUM(action = 'remove'), 0) AS removals
         FROM queue_action
         WHERE state = 'done' AND finished_at >= ?1 AND finished_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         GROUP BY day ORDER BY day",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(bucket_secs)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_hours_are_whole_utc_hours_ending_now() {
        let now = 1_792_519_200 + 59; // 2026-10-20 18:00:59 UTC
        let (first, last) = last_hours(now, 24);
        assert_eq!(last * HOUR_SECS, 1_792_519_200);
        assert_eq!(last - first, 23);
        assert_eq!(last_hours(last * HOUR_SECS - 1, 1).1, last - 1);
    }

    #[test]
    fn last_days_are_whole_utc_days_ending_today() {
        // 2026-10-20 18:00 UTC.
        let now = 1_792_519_200;
        let (first, last) = last_days(now, 7);
        assert_eq!(last * DAY_SECS, 1_792_454_400); // 2026-10-20 00:00
        assert_eq!(last - first, 6);
        assert_eq!(last_days(now, 1), (last, last));
        // Midnight belongs to the new day.
        assert_eq!(last_days(last * DAY_SECS, 1).1, last);
        assert_eq!(last_days(last * DAY_SECS - 1, 1).1, last - 1);
    }
}

/// Today's counts per target of the instance (the last write of the day wins). A target the
/// instance no longer uses loses today's row, so it stops showing as if it still counted.
async fn write_target_snapshot(
    db: &SqlitePool,
    instance_id: i64,
    day: i64,
    now: i64,
    rows: &[items::SnapshotRow],
) -> Result<(), sqlx::Error> {
    let mut per: BTreeMap<i64, (i64, i64, i64)> = BTreeMap::new();
    for (status, _, _, target, n) in rows {
        let Some(target) = target else { continue };
        match status.as_str() {
            "ok" => per.entry(*target).or_default().0 += n,
            "violation" => per.entry(*target).or_default().1 += n,
            "missing" => per.entry(*target).or_default().2 += n,
            _ => {}
        }
    }
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM stats_snapshot_target WHERE instance_id = ? AND day = ?")
        .bind(instance_id)
        .bind(day)
        .execute(&mut *tx)
        .await?;
    for (target, (ok, violation, missing)) in per {
        sqlx::query(
            "INSERT INTO stats_snapshot_target (instance_id, target_id, day, taken_at, ok, violation, missing)
             SELECT ?, id, ?, ?, ?, ?, ? FROM target WHERE id = ?",
        )
        .bind(instance_id)
        .bind(day)
        .bind(now)
        .bind(ok)
        .bind(violation)
        .bind(missing)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// How many days a target's last snapshot is carried forward over days without one (an instance
/// that was paused or unreachable). Longer, and the target shows a gap rather than a stale share.
pub const TARGET_CARRY_DAYS: i64 = 3;

/// What a day of one series counts: files meeting their target, below it, and without a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Share {
    pub ok: i64,
    pub violation: i64,
    pub missing: i64,
}

/// Per target and day in `first..=last`, summed over the instances (or one), each (instance,
/// target) carried forward at most [`TARGET_CARRY_DAYS`] days. Days where nothing is known have no
/// entry.
pub async fn target_days(
    db: &SqlitePool,
    first: i64,
    last: i64,
    instance: Option<i64>,
) -> Result<BTreeMap<i64, BTreeMap<i64, Share>>, sqlx::Error> {
    let rows: Vec<(i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT instance_id, target_id, day, ok, violation, missing FROM stats_snapshot_target
         WHERE day BETWEEN ?1 - ?3 AND ?2 AND (?4 IS NULL OR instance_id = ?4) ORDER BY day",
    )
    .bind(first)
    .bind(last)
    .bind(TARGET_CARRY_DAYS)
    .bind(instance)
    .fetch_all(db)
    .await?;
    // (instance, target) to its rows by day.
    let mut by_series: BTreeMap<(i64, i64), BTreeMap<i64, Share>> = BTreeMap::new();
    for (i, t, day, ok, violation, missing) in rows {
        by_series.entry((i, t)).or_default().insert(day, Share { ok, violation, missing });
    }
    let mut out: BTreeMap<i64, BTreeMap<i64, Share>> = BTreeMap::new();
    for ((_, target), days) in by_series {
        for day in first..=last {
            let known = days.range(day - TARGET_CARRY_DAYS..=day).next_back().map(|(_, s)| *s);
            if let Some(s) = known {
                let sum = out.entry(target).or_default().entry(day).or_default();
                sum.ok += s.ok;
                sum.violation += s.violation;
                sum.missing += s.missing;
            }
        }
    }
    Ok(out)
}

/// Records the running version when it differs from the newest one seen, so the trend can mark
/// the day a release took over. Called once at start.
pub async fn note_version(db: &SqlitePool, version: &str, commit: Option<&str>, now: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let last: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT version, commit_id FROM version_seen ORDER BY first_seen_at DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?;
    if last.as_ref().is_none_or(|(v, c)| v != version || c.as_deref() != commit) {
        sqlx::query("INSERT OR REPLACE INTO version_seen (first_seen_at, version, commit_id) VALUES (?, ?, ?)")
            .bind(now)
            .bind(version)
            .bind(commit)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// The versions that took over within `from..=to` (Unix seconds), oldest first.
pub async fn versions_between(
    db: &SqlitePool,
    from: i64,
    to: i64,
) -> Result<Vec<(i64, String, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT first_seen_at, version, commit_id FROM version_seen WHERE first_seen_at BETWEEN ? AND ?
         ORDER BY first_seen_at",
    )
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

/// Rule changes in `from..=to` (Unix seconds), oldest first: `(at, action, target name)` from the
/// audit trail. A name comes from what the entry recorded then, so a deleted or renamed target
/// keeps the name it had.
pub async fn rule_changes(
    db: &SqlitePool,
    from: i64,
    to: i64,
) -> Result<Vec<(i64, String, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT at, action, json_extract(detail_json, '$.name') FROM audit
         WHERE at BETWEEN ? AND ?
           AND action IN ('target_created', 'target_updated', 'target_deleted', 'target_imported', 'assignments_updated')
         ORDER BY at, id LIMIT 500",
    )
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}
