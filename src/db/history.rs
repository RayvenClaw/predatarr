//! Trend data for the History page: daily finding snapshots, and per-day
//! rollups of hunts and queue actions (SPEC §7.9).

use std::collections::BTreeMap;

use sqlx::SqlitePool;

use super::items;
use crate::rules::kinds;

pub const DAY_SECS: i64 = 86_400;

/// The last `days` whole UTC days up to `now`, today included, as (first, last) day numbers. The
/// history charts draw these days and the outcomes beside them count them, so both agree.
pub fn last_days(now: i64, days: i64) -> (i64, i64) {
    let last = now.div_euclid(DAY_SECS);
    (last - days + 1, last)
}
/// Snapshots older than this many days are dropped.
const KEEP_DAYS: i64 = 730;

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
    let mut c = Counts::default();
    for (_, status, k, blocked, n) in items::stats_of(db, now, Some(instance_id)).await? {
        c.total += n;
        match status.as_str() {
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
    Ok(c)
}

/// Record the instance's counts for today (the last one of a day wins) and
/// drop snapshots past the retention.
pub async fn snapshot(db: &SqlitePool, instance_id: i64, now: i64) -> Result<(), sqlx::Error> {
    let c = current_counts(db, instance_id, now).await?;
    let day = now / DAY_SECS;
    sqlx::query(
        "INSERT INTO stats_snapshot (instance_id, day, taken_at, total, violation, missing, unknown, ok, ignored,
                                     excluded, audio, subtitle, quality, blocked)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, day) DO UPDATE SET
           taken_at = excluded.taken_at, total = excluded.total, violation = excluded.violation,
           missing = excluded.missing, unknown = excluded.unknown, ok = excluded.ok, ignored = excluded.ignored,
           excluded = excluded.excluded, audio = excluded.audio, subtitle = excluded.subtitle,
           quality = excluded.quality, blocked = excluded.blocked",
    )
    .bind(instance_id)
    .bind(day)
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
    sqlx::query("DELETE FROM stats_snapshot WHERE day < ?").bind(day - KEEP_DAYS).execute(db).await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct SnapRow {
    instance_id: i64,
    day: i64,
    #[sqlx(flatten)]
    counts: Counts,
}

const SNAP_COLS: &str = "s.instance_id, s.day, s.total, s.violation, s.missing, s.unknown, s.ok, s.ignored, \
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
    let before: Vec<SnapRow> = sqlx::query_as(&format!(
        "SELECT {SNAP_COLS} FROM stats_snapshot s
         JOIN (SELECT instance_id, MAX(day) AS d FROM stats_snapshot
               WHERE day < ?1 AND (?2 IS NULL OR instance_id = ?2) GROUP BY instance_id) m
           ON m.instance_id = s.instance_id AND m.d = s.day"
    ))
    .bind(first)
    .bind(instance)
    .fetch_all(db)
    .await?;
    let within: Vec<SnapRow> = sqlx::query_as(&format!(
        "SELECT {SNAP_COLS} FROM stats_snapshot s
         WHERE s.day BETWEEN ?1 AND ?2 AND (?3 IS NULL OR s.instance_id = ?3) ORDER BY s.day"
    ))
    .bind(first)
    .bind(last)
    .bind(instance)
    .fetch_all(db)
    .await?;

    let mut latest: BTreeMap<i64, Counts> = before.into_iter().map(|r| (r.instance_id, r.counts)).collect();
    let mut by_day: BTreeMap<i64, Vec<SnapRow>> = BTreeMap::new();
    for r in within {
        by_day.entry(r.day).or_default().push(r);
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

/// Hunts by the day they started. Rescans cost no search units and say nothing
/// about fixes, so they only count as hunts.
pub async fn hunt_days(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<HuntDay>, sqlx::Error> {
    sqlx::query_as(
        "SELECT created_at / 86400 AS day,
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
    .fetch_all(db)
    .await
}

#[derive(Debug, Default, Clone, sqlx::FromRow)]
pub struct QueueDay {
    pub day: i64,
    pub imports: i64,
    pub removals: i64,
}

/// Completed queue actions by the day they finished.
pub async fn queue_days(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<QueueDay>, sqlx::Error> {
    sqlx::query_as(
        "SELECT finished_at / 86400 AS day,
                COALESCE(SUM(action = 'import'), 0) AS imports,
                COALESCE(SUM(action = 'remove'), 0) AS removals
         FROM queue_action
         WHERE state = 'done' AND finished_at >= ?1 AND finished_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         GROUP BY day ORDER BY day",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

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
