//! What is going on inside predatarr, in one place (docs/SPEC.md §7.13): background jobs and
//! their last runs, free space on the data volume, the database integrity check, and the problems
//! that used to show only on separate pages.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::notify::{self, Event, Kind};

/// Free space below this is a problem, whatever the database size.
pub const LOW_FREE_BYTES: u64 = 512 << 20;
/// A weekly check, looked at hourly.
const INTEGRITY_EVERY: i64 = 7 * 86_400;
const INTEGRITY_TICK: Duration = Duration::from_secs(3600);
const DISK_TICK: Duration = Duration::from_secs(300);
/// Longest message kept from SQLite, and most messages.
const MESSAGE_MAX: usize = 200;
const MESSAGES_MAX: usize = 10;
/// Disk-low messages repeat at most this often while the disk stays low.
const DISK_RENOTIFY: i64 = 86_400;

// ---- disk ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct Disk {
    pub total_bytes: u64,
    /// Free to this user (not the root-only reserve).
    pub free_bytes: u64,
    /// Free space is under [`LOW_FREE_BYTES`] or under the database's own size (a snapshot or a
    /// `VACUUM` writes a second copy).
    pub low: bool,
}

/// Space of the filesystem `path` is on. `None` when the system will not say.
pub fn disk(path: &Path, db_bytes: i64) -> Option<Disk> {
    let s = nix::sys::statvfs::statvfs(path).ok()?;
    let unit = s.fragment_size() as u64;
    let total_bytes = (s.blocks() as u64).saturating_mul(unit);
    let free_bytes = (s.blocks_available() as u64).saturating_mul(unit);
    Some(Disk { total_bytes, free_bytes, low: is_low(free_bytes, db_bytes) })
}

pub fn is_low(free: u64, db_bytes: i64) -> bool {
    free < LOW_FREE_BYTES || free < db_bytes.max(0) as u64
}

pub async fn db_bytes(db: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()").fetch_one(db).await
}

// ---- integrity ----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Integrity {
    pub ran_at: i64,
    pub ok: bool,
    pub took_ms: i64,
    /// What SQLite reported, at most 10 lines; empty when `ok`.
    pub messages: Vec<String>,
}

static INTEGRITY_RUNNING: AtomicBool = AtomicBool::new(false);

pub fn integrity_running() -> bool {
    INTEGRITY_RUNNING.load(Ordering::Acquire)
}

pub async fn last_integrity(db: &SqlitePool) -> Result<Option<Integrity>, sqlx::Error> {
    let row: Option<(i64, bool, i64, String)> =
        sqlx::query_as("SELECT ran_at, ok, took_ms, messages_json FROM integrity_check WHERE id = 1")
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(ran_at, ok, took_ms, json)| Integrity {
        ran_at,
        ok,
        took_ms,
        messages: serde_json::from_str(&json).unwrap_or_default(),
    }))
}

/// `PRAGMA quick_check`: structure and index consistency without comparing every index entry
/// to its row, fast enough for a weekly run on a large file. Stores the result and, when it
/// found damage, raises a notification. `None` when a check already runs.
pub async fn run_integrity(db: &SqlitePool) -> Result<Option<Integrity>, sqlx::Error> {
    if INTEGRITY_RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return Ok(None);
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            INTEGRITY_RUNNING.store(false, Ordering::Release);
        }
    }
    let _release = Release;
    let started = Instant::now();
    let lines: Result<Vec<String>, _> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("PRAGMA quick_check({MESSAGES_MAX})"))).fetch_all(db).await;
    let took_ms = started.elapsed().as_millis() as i64;
    let result = match lines {
        Ok(lines) => {
            let ok = lines == ["ok"];
            let messages = if ok { Vec::new() } else { lines.into_iter().take(MESSAGES_MAX).map(clip).collect() };
            Integrity { ran_at: crate::now(), ok, took_ms, messages }
        }
        // A file too damaged to check is the worst result, not an error to retry quietly.
        Err(e) => {
            tracing::error!(error = %e, "the database integrity check could not run");
            Integrity { ran_at: crate::now(), ok: false, took_ms, messages: vec!["The check could not run.".into()] }
        }
    };
    let json = serde_json::to_string(&result.messages).unwrap_or_else(|_| "[]".into());
    sqlx::query(
        "INSERT INTO integrity_check (id, ran_at, ok, took_ms, messages_json) VALUES (1, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET ran_at = excluded.ran_at, ok = excluded.ok,
           took_ms = excluded.took_ms, messages_json = excluded.messages_json",
    )
    .bind(result.ran_at)
    .bind(result.ok)
    .bind(result.took_ms)
    .bind(json)
    .execute(db)
    .await?;
    if result.ok {
        tracing::info!(took_ms, "database integrity check passed");
    } else {
        tracing::error!(took_ms, problems = result.messages.len(), "database integrity check found damage");
        notify::raise(Event::new(Kind::IntegrityFailed));
    }
    Ok(Some(result))
}

fn clip(mut s: String) -> String {
    if s.len() > MESSAGE_MAX {
        let mut end = MESSAGE_MAX;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s.retain(|c| !c.is_control());
    s
}

/// When the next scheduled check is due.
pub fn next_integrity(last: Option<&Integrity>, started: i64) -> i64 {
    last.map_or(started + 300, |l| l.ran_at + INTEGRITY_EVERY)
}

// ---- jobs without a table of their own -----------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct JobRun {
    pub at: i64,
    pub ok: bool,
    pub error: Option<&'static str>,
    pub ms: u64,
}

static RUNS: Mutex<Option<HashMap<&'static str, JobRun>>> = Mutex::new(None);

/// Note that job `id` ran; for jobs whose results are in no table.
pub fn record(id: &'static str, result: Result<(), &'static str>, started: Instant) {
    let run =
        JobRun { at: crate::now(), ok: result.is_ok(), error: result.err(), ms: started.elapsed().as_millis() as u64 };
    RUNS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id, run);
}

pub fn last_run(id: &'static str) -> Option<JobRun> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(id).copied())
}

// ---- background monitor -------------------------------------------------------------------------

static STARTED_AT: AtomicI64 = AtomicI64::new(0);
pub fn started_at() -> i64 {
    STARTED_AT.load(Ordering::Relaxed)
}

/// Run the weekly integrity check and watch free disk space, for as long as the process runs.
pub fn start(db: SqlitePool, data_dir: std::path::PathBuf) {
    STARTED_AT.store(crate::now(), Ordering::Relaxed);
    let integrity_db = db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(INTEGRITY_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Let the start settle before reading the whole file.
        tokio::time::sleep(Duration::from_secs(300)).await;
        loop {
            tick.tick().await;
            let due = match last_integrity(&integrity_db).await {
                Ok(last) => next_integrity(last.as_ref(), started_at()) <= crate::now(),
                Err(_) => false,
            };
            if due && let Err(e) = run_integrity(&integrity_db).await {
                tracing::warn!(error = %e, "storing the integrity check failed");
            }
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(DISK_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut told = 0i64;
        loop {
            tick.tick().await;
            let Ok(size) = db_bytes(&db).await else { continue };
            let Some(d) = disk(&data_dir, size) else { continue };
            let now = crate::now();
            if d.low {
                if now - told >= DISK_RENOTIFY {
                    told = now;
                    tracing::warn!(free_bytes = d.free_bytes, "free disk space on the data volume is low");
                    notify::raise(Event::new(Kind::DiskLow));
                }
            } else {
                told = 0;
            }
        }
    });
}

// ---- problems -----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Problem {
    /// `error` needs a hand; `warning` may pass.
    pub severity: &'static str,
    /// Stable code: `instance_paused`, `instance_sync_failed`, `indexer_failing`, `indexer_disabled`, `indexer_limited`,
    /// `usenet_provider_paused`, `disk_low`, `integrity_failed`, `backup_failed`, `arr_health_gate`, `library_held`,
    /// `certificate_expiring`, `download_client_held`, `unclean_stop`, `account_expiring`.
    pub kind: &'static str,
    /// The instance, indexer or provider concerned (a name the user gave it).
    pub subject: Option<String>,
    /// A fixed code or short reason, never an upstream error text.
    pub detail: Option<String>,
    /// The GUI page that deals with it, relative to the base path.
    pub page: &'static str,
}

fn problem(
    severity: &'static str,
    kind: &'static str,
    subject: Option<String>,
    detail: Option<String>,
    page: &'static str,
) -> Problem {
    Problem { severity, kind, subject, detail, page }
}

/// Everything wrong right now, errors first.
pub async fn problems(
    db: &SqlitePool,
    data_dir: &Path,
    providers: Option<Vec<crate::usenet::fetch::ProviderSnapshot>>,
) -> Result<Vec<Problem>, sqlx::Error> {
    let mut out = Vec::new();

    type InstanceProblemRow =
        (String, Option<String>, bool, Option<String>, String, Option<String>, Option<i64>, Option<i64>);
    let instances: Vec<InstanceProblemRow> = sqlx::query_as(
        "SELECT i.name, i.paused_reason, COALESCE(c.last_sync_ok, 1), c.last_sync_error, i.settings_json, h.items_json,
                c.held_items, c.held_lost
         FROM instance i LEFT JOIN checkpoint c ON c.instance_id = i.id
         LEFT JOIN arr_health h ON h.instance_id = i.id
         WHERE i.enabled = 1 ORDER BY i.id",
    )
    .fetch_all(db)
    .await?;
    for (name, paused, sync_ok, sync_error, settings_json, health, held, held_lost) in instances {
        if let Some(reason) = paused {
            out.push(problem("error", "instance_paused", Some(name), Some(reason), "/instances"));
            continue;
        }
        if !sync_ok {
            out.push(problem("warning", "instance_sync_failed", Some(name.clone()), sync_error, "/instances"));
        }
        // A full sync held back by the shrink or file-loss guard (SPEC §5.1).
        if held.is_some() {
            let what = if held_lost.is_some() { "files" } else { "items" };
            out.push(problem("warning", "library_held", Some(name.clone()), Some(what.to_owned()), "/instances"));
        }
        // The *arr's own health list holds automatic searches back (docs/specs/arr-health.md §4).
        let items: Vec<crate::arrcfg::health::HealthItem> =
            health.and_then(|h| serde_json::from_str(&h).ok()).unwrap_or_default();
        let settings = crate::settings::InstanceSettings::from_db(&settings_json);
        if let Some(reason) = crate::arrcfg::health::gate(&items, &settings) {
            out.push(problem("warning", "arr_health_gate", Some(name), Some(reason.as_str().to_owned()), "/instances"));
        }
    }

    // The download client linked to an instance is paused or out of space (its last fresh reading).
    let now = crate::now();
    let linked: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM instance WHERE enabled = 1 AND queue_client_id IS NOT NULL ORDER BY id")
            .fetch_all(db)
            .await?;
    for (id, name) in linked {
        if let Some(why) = crate::sendto::queue::holding(id, now) {
            out.push(problem("warning", "download_client_held", Some(name), Some(why.to_owned()), "/downloads"));
        }
    }

    let indexers: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT name, state, last_error FROM indexer WHERE enabled = 1 AND state <> 'ok' ORDER BY id")
            .fetch_all(db)
            .await?;
    for (name, state, error) in indexers {
        // `disabled` is how an indexer that refused the credentials waits for a retry.
        let (severity, kind) =
            if state == "disabled" { ("error", "indexer_disabled") } else { ("warning", "indexer_failing") };
        out.push(problem(severity, kind, Some(name), error.or(Some(state)), "/indexers"));
    }
    // Healthy, but its queries are spent: searches get only cached answers until the limit has room
    // again. Whatever the limit counts over: only the calendar day was looked at once, and an
    // indexer out of its rolling 24 hours answered nothing for hours with no problem listed.
    let mut rows = crate::db::indexers::list(db).await?;
    rows.sort_by_key(|r| r.id);
    for ix in rows.into_iter().filter(|r| r.enabled && r.state == "ok") {
        let (limit, unit) = ix.query_limit();
        if limit.is_none() {
            continue;
        }
        let used = crate::db::indexers::used_in(db, ix.id, now, "queries", unit).await?;
        if let Some(detail) = ix.spent(used) {
            out.push(problem("warning", "indexer_limited", Some(ix.name), Some(detail.to_owned()), "/indexers"));
        }
    }

    for p in providers.into_iter().flatten() {
        if p.pool.breaker != "closed" {
            out.push(problem(
                "error",
                "usenet_provider_paused",
                Some(p.name),
                Some(p.pool.breaker.to_owned()),
                "/streams",
            ));
        }
    }

    // A paid account nears the end date typed for it, or is past it (docs/specs/notifications.md §8).
    for (account, name, state) in crate::accounts::ending(db, crate::accounts::today()).await? {
        let page = match account {
            crate::accounts::Account::Indexer => "/indexers",
            crate::accounts::Account::Usenet => "/settings/connections",
        };
        out.push(problem("warning", "account_expiring", Some(name), Some(state.to_owned()), page));
    }

    // The served certificate needs renewing (tls::watch reads its end).
    if let Some(state) = crate::tls::served_cert_not_after().and_then(|t| crate::tls::expiry_state(t, crate::now())) {
        let severity = if state == "expired" { "error" } else { "warning" };
        out.push(problem(severity, "certificate_expiring", None, Some(state.to_owned()), "/settings/system"));
    }

    // The run before this one did not end by itself (crate::runs): shown for a day after the start,
    // with how it ended (`failed`, `panic` or `lost`).
    if let Some(ending) = crate::runs::unclean(now).and_then(|run| run.ending) {
        out.push(problem("warning", "unclean_stop", None, Some(ending.as_str().to_owned()), "/settings/system"));
    }

    let size = db_bytes(db).await.unwrap_or(0);
    if disk(data_dir, size).is_some_and(|d| d.low) {
        out.push(problem("error", "disk_low", None, None, "/settings/system"));
    }
    if last_integrity(db).await?.is_some_and(|i| !i.ok) {
        out.push(problem("error", "integrity_failed", None, None, "/settings/system"));
    }
    let backup: Option<Option<String>> =
        sqlx::query_scalar("SELECT last_error FROM backup_schedule WHERE id = 1").fetch_optional(db).await?;
    if let Some(Some(code)) = backup {
        out.push(problem("warning", "backup_failed", None, Some(code), "/settings/data"));
    }
    out.sort_by_key(|p| p.severity != "error");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_means_under_the_floor_or_under_the_database_size() {
        assert!(is_low(LOW_FREE_BYTES - 1, 0));
        assert!(!is_low(LOW_FREE_BYTES, 0));
        assert!(is_low(LOW_FREE_BYTES + 1, (LOW_FREE_BYTES as i64) * 4));
        assert!(!is_low(LOW_FREE_BYTES * 8, (LOW_FREE_BYTES as i64) * 4));
        assert!(!is_low(LOW_FREE_BYTES, -5), "a negative size counts as none");
    }

    #[test]
    fn the_real_filesystem_answers() {
        let d = disk(Path::new("."), 0).expect("statvfs on the working directory");
        assert!(d.total_bytes >= d.free_bytes && d.total_bytes > 0);
        assert!(disk(Path::new("/nonexistent/dir"), 0).is_none());
    }

    #[test]
    fn messages_are_clipped_and_stripped() {
        let long = format!("{}\u{1b}[31m{}", "é".repeat(150), "x".repeat(10));
        let c = clip(long);
        assert!(c.len() <= MESSAGE_MAX && !c.contains('\u{1b}'));
        assert_eq!(clip("row 1 missing\nfrom index".into()), "row 1 missingfrom index");
    }

    #[test]
    fn the_schedule_is_weekly_after_the_last_run_and_soon_after_the_first_start() {
        assert_eq!(next_integrity(None, 1000), 1300);
        let last = Integrity { ran_at: 5000, ok: true, took_ms: 1, messages: vec![] };
        assert_eq!(next_integrity(Some(&last), 1000), 5000 + 7 * 86_400);
    }

    #[test]
    fn a_job_run_is_remembered() {
        assert!(last_run("test-job").is_none());
        record("test-job", Err("boom"), Instant::now());
        let r = last_run("test-job").unwrap();
        assert!(!r.ok && r.error == Some("boom"));
        record("test-job", Ok(()), Instant::now());
        assert!(last_run("test-job").unwrap().ok);
    }
}
