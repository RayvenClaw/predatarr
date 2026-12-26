//! Database snapshots: the scrubbed copy `/backup/database` downloads, and the ones predatarr
//! writes on a schedule into `<data dir>/backups` and rotates (one global setting,
//! `backup_schedule`).
//!
//! A stored snapshot is written under a hidden temporary name, synced, then renamed, so a file
//! with a snapshot's name is always complete. Rotation only ever deletes files with that name
//! pattern, and never the newest one. The newest holds everything; older ones go without the NZBs a
//! manual search kept.

pub mod cron;

use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, SqlitePool};
use utoipa::ToSchema;

use crate::date::{Date, DateTime};

use self::cron::Cron;
use crate::secrets::random_token;
use crate::time_zone::Zone;

const DAY: i64 = 86_400;
/// How often the scheduler looks at the clock.
const EVERY: Duration = Duration::from_secs(30);
/// The directory under the data directory.
pub const DIR: &str = "backups";
const PREFIX: &str = "predatarr-";
const SUFFIX: &str = ".db";
const PARTIAL: &str = ".partial-";

/// One snapshot at a time, downloaded or stored: each is a full copy of the database on disk.
pub static SNAPSHOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// A stored snapshot is being written (one at a time; a download does not count).
static RUNNING: AtomicBool = AtomicBool::new(false);
/// When this process started its scheduler: the schedule counts from here until the first run.
static STARTED: OnceLock<i64> = OnceLock::new();

/// When snapshots are written and how many are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Schedule {
    /// Write snapshots on the schedule.
    pub enabled: bool,
    /// When, in local time: five cron fields (minute hour day-of-month month day-of-week) or
    /// `@daily`, `@weekly`, `@monthly`, `@yearly`, `@hourly`. At most once an hour.
    pub cron: String,
    /// The time zone `cron` is in, as an IANA name (`Europe/Berlin`); it follows daylight saving
    /// time. Empty: `utc_offset` counts instead.
    pub time_zone: String,
    /// Local time as minutes from UTC (-720 – 840), e.g. 120 for UTC+02:00, used without a
    /// `time_zone`. A fixed offset: it does not follow daylight saving time.
    pub utc_offset: i32,
    /// Keep at most this many snapshots (1–1000); `null` sets no count.
    pub keep_count: Option<i64>,
    /// Delete snapshots older than this many days (1–3650); `null` sets no age. The newest
    /// snapshot is always kept.
    pub keep_days: Option<i64>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            enabled: true,
            cron: "17 3 * * *".into(),
            time_zone: String::new(),
            utc_offset: 0,
            keep_count: Some(7),
            keep_days: None,
        }
    }
}

impl Schedule {
    pub fn validate(&self) -> Result<Cron, &'static str> {
        let cron = Cron::parse(&self.cron)?;
        if !self.time_zone.is_empty() && Zone::named(&self.time_zone).is_none() {
            return Err("time_zone must be an IANA time zone name such as Europe/Berlin, or empty.");
        }
        if !(-720..=840).contains(&self.utc_offset) {
            return Err("utc_offset must be -720 – 840 minutes.");
        }
        if self.keep_count.is_some_and(|n| !(1..=1000).contains(&n)) {
            return Err("keep_count must be 1 to 1000 snapshots, or null.");
        }
        if self.keep_days.is_some_and(|d| !(1..=3650).contains(&d)) {
            return Err("keep_days must be 1 to 3650 days, or null.");
        }
        if self.keep_count.is_none() && self.keep_days.is_none() {
            return Err("Set how many snapshots to keep, how long, or both.");
        }
        Ok(cron)
    }
}

/// The stored row: the settings and what the last stored snapshot did.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub schedule: Schedule,
    /// When the settings were last saved.
    pub updated_at: i64,
    pub last_run_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub last_bytes: Option<i64>,
}

type Row = (Option<String>, i64, Option<i64>, Option<i64>, Option<String>, Option<i64>);

impl State {
    /// The stored state; the default settings when none were saved or they no longer validate.
    pub async fn load(db: &SqlitePool) -> Result<Self, sqlx::Error> {
        let row: Option<Row> = sqlx::query_as(
            "SELECT settings_json, updated_at, last_run_at, last_ok_at, last_error, last_bytes
             FROM backup_schedule WHERE id = 1",
        )
        .fetch_optional(db)
        .await?;
        let Some((json, updated_at, last_run_at, last_ok_at, last_error, last_bytes)) = row else {
            return Ok(Self::default());
        };
        let schedule = json
            .and_then(|j| serde_json::from_str::<Schedule>(&j).ok())
            .filter(|s| s.validate().is_ok())
            .unwrap_or_default();
        Ok(Self { schedule, updated_at, last_run_at, last_ok_at, last_error, last_bytes })
    }

    /// The next scheduled run: the first after the last run or settings change (or this process's
    /// start, before any run), which may already be due. `None` when the schedule is off.
    pub fn next_run(&self, now: i64) -> Option<i64> {
        if !self.schedule.enabled {
            return None;
        }
        let cron = self.schedule.validate().ok()?;
        let started = *STARTED.get().unwrap_or(&now);
        let since = self.last_run_at.unwrap_or(started).max(self.updated_at);
        cron.next_after(since, Zone::of(&self.schedule.time_zone, self.schedule.utc_offset))
    }
}

pub async fn save(db: &SqlitePool, schedule: &Schedule, now: i64) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(schedule).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    sqlx::query(
        "INSERT INTO backup_schedule (id, settings_json, updated_at) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET settings_json = excluded.settings_json, updated_at = excluded.updated_at",
    )
    .bind(json)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Copy the live database into `dest` (absent or empty) and strip what must not leave the host
/// (sessions and predatarr API and AI key hashes) and what is worthless in a backup: the indexer
/// cache, which refills on its own and can be most of the file. The deleted rows must not linger in
/// free pages: the copy keeps the live file's `auto_vacuum = INCREMENTAL` (`db::open`), so
/// `incremental_vacuum` gives them all back without the temporary files a `VACUUM` writes (the root
/// filesystem is read-only). A file still in the old mode falls back to `VACUUM`.
pub async fn snapshot_to(db: &SqlitePool, dest: &Path) -> Result<(), sqlx::Error> {
    let dest_str = dest.to_str().ok_or_else(|| sqlx::Error::Protocol("the snapshot path is not UTF-8".into()))?;
    sqlx::query("VACUUM INTO ?").bind(dest_str).execute(db).await?;
    let mut conn = SqliteConnectOptions::new().filename(dest).connect().await?;
    sqlx::query("DELETE FROM session").execute(&mut conn).await?;
    sqlx::query("DELETE FROM login_challenge").execute(&mut conn).await?;
    sqlx::query("DELETE FROM passkey_challenge_used").execute(&mut conn).await?;
    sqlx::query("DELETE FROM api_key").execute(&mut conn).await?;
    sqlx::query("DELETE FROM ai_key").execute(&mut conn).await?;
    sqlx::query("DELETE FROM cache_body").execute(&mut conn).await?;
    sqlx::query("DELETE FROM cache_entry").execute(&mut conn).await?;
    sqlx::query("DELETE FROM file_cache").execute(&mut conn).await?;
    // The release pictures' files stay on this host: a snapshot that listed them would point at
    // nothing once restored elsewhere. The kept NZBs stay in it.
    sqlx::query("DELETE FROM search_image").execute(&mut conn).await?;
    sqlx::query("DELETE FROM search_image_set").execute(&mut conn).await?;
    let mode: i64 = sqlx::query_scalar("PRAGMA auto_vacuum").fetch_one(&mut conn).await?;
    let vacuum = if mode == 2 { "PRAGMA incremental_vacuum" } else { "VACUUM" };
    sqlx::query(vacuum).execute(&mut conn).await?;
    sqlx::Connection::close(conn).await?;
    Ok(())
}

/// A stored snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Stored {
    /// The file name in the backups directory, e.g. `predatarr-20261029-031700Z.db`.
    pub name: String,
    pub bytes: u64,
    /// When it was written (Unix seconds), from its name.
    pub created_at: i64,
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// When the snapshot named `name` was written, if `name` is one: `predatarr-YYYYMMDD-HHMMSSZ.db`,
/// with `-N` (2–99) before `.db` for a second one in the same second. Anything else is not a
/// snapshot, so it is never listed, served or deleted.
pub fn created_at(name: &str) -> Option<i64> {
    let stem = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (stamp, n) = match stem.split_once('Z') {
        Some((stamp, "")) => (stamp, None),
        Some((stamp, rest)) => (stamp, Some(rest.strip_prefix('-')?)),
        None => return None,
    };
    if let Some(n) = n
        && !(n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()) && (2..=99).contains(&n.parse::<u32>().ok()?))
    {
        return None;
    }
    let b = stamp.as_bytes();
    if b.len() != 15 || b[8] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) {
        return None;
    }
    let num = |r: std::ops::Range<usize>| stamp[r].parse::<u32>().ok();
    let date = Date::new(num(0..4)? as i32, num(4..6)? as u8, num(6..8)? as u8)?;
    let (hour, minute, second) = (num(9..11)?, num(11..13)?, num(13..15)?);
    (hour <= 23 && minute <= 59 && second <= 59).then(|| date.at(hour as u8, minute as u8, second as u8))
}

fn name_for(at: i64, n: u32) -> Option<String> {
    let t = DateTime::from_unix(at)?;
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}Z",
        t.date.year(),
        t.date.month(),
        t.date.day(),
        t.hour,
        t.minute,
        t.second
    );
    Some(if n < 2 { format!("{PREFIX}{stamp}{SUFFIX}") } else { format!("{PREFIX}{stamp}-{n}{SUFFIX}") })
}

/// The stored snapshots, newest first. A missing directory holds none.
pub fn list(data_dir: &Path) -> std::io::Result<Vec<Stored>> {
    let entries = match std::fs::read_dir(dir(data_dir)) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        let Some(created_at) = created_at(&name) else { continue };
        // Not followed: a link is not a snapshot predatarr wrote.
        let meta = entry.metadata()?;
        if meta.is_file() {
            out.push(Stored { name, bytes: meta.len(), created_at });
        }
    }
    // Of two in the same second the one with the higher `-N` is newer: a longer name, or the same
    // length and a higher number.
    out.sort_by(|a, b| (b.created_at, b.name.len(), &b.name).cmp(&(a.created_at, a.name.len(), &a.name)));
    Ok(out)
}

/// The snapshot file called `name`, if it is a stored snapshot (never a path elsewhere).
pub fn path_of(data_dir: &Path, name: &str) -> Option<PathBuf> {
    created_at(name)?;
    let path = dir(data_dir).join(name);
    std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file()).map(|_| path)
}

/// Of `list` (newest first), the names the settings no longer keep. The newest always stays, so a
/// schedule that stopped working never rotates the last snapshot away.
pub fn expired<'a>(list: &'a [Stored], s: &Schedule, now: i64) -> Vec<&'a str> {
    list.iter()
        .enumerate()
        .skip(1)
        .filter(|(i, f)| {
            s.keep_count.is_some_and(|n| *i as i64 >= n) || s.keep_days.is_some_and(|d| f.created_at < now - d * DAY)
        })
        .map(|(_, f)| f.name.as_str())
        .collect()
}

/// Delete the snapshots the settings no longer keep. Returns how many went.
pub fn rotate(data_dir: &Path, s: &Schedule, now: i64) -> std::io::Result<usize> {
    let all = list(data_dir)?;
    let doomed = expired(&all, s, now);
    for name in &doomed {
        std::fs::remove_file(dir(data_dir).join(name))?;
    }
    Ok(doomed.len())
}

/// Only the newest snapshot, and the newest copy made before a migration, hold what predatarr can
/// fetch again; the older ones give that space back (`db::snapshot::thin`).
async fn thin_older(data_dir: &Path) {
    let stored = list(data_dir).map(|l| l.into_iter().skip(1).map(|f| dir(data_dir).join(f.name)).collect::<Vec<_>>());
    for copies in [stored, crate::db::snapshot::older(data_dir)] {
        match copies {
            Ok(copies) => crate::db::snapshot::thin_all(&copies).await,
            Err(e) => tracing::warn!(error = %e, "listing the older database copies failed"),
        }
    }
}

/// Held while a stored snapshot is written; `None` from `begin` when one already is.
pub struct Running(());

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// Lazily built: a guard made for a refused call would clear the flag on drop.
pub fn begin() -> Option<Running> {
    RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok().then(|| Running(()))
}

pub fn running() -> bool {
    RUNNING.load(Ordering::Acquire)
}

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("file system: {0}")]
    Io(#[from] std::io::Error),
}

impl Failure {
    /// What the GUI shows; the cause goes to the log.
    pub fn code(&self) -> &'static str {
        let full = match self {
            Self::Io(e) => e.kind() == std::io::ErrorKind::StorageFull,
            Self::Db(sqlx::Error::Database(e)) => e.code().as_deref() == Some("13"),
            Self::Db(sqlx::Error::Io(e)) => e.kind() == std::io::ErrorKind::StorageFull,
            Self::Db(_) => false,
        };
        if full { "disk_full" } else { "failed" }
    }
}

/// Write a stored snapshot now, then delete what the settings no longer keep. Records the run and
/// its result.
pub async fn run(db: &SqlitePool, data_dir: &Path, _running: Running) -> Result<Stored, Failure> {
    let _one_at_a_time = SNAPSHOT.lock().await;
    let started = crate::now();
    sqlx::query(
        "INSERT INTO backup_schedule (id, last_run_at) VALUES (1, ?)
         ON CONFLICT (id) DO UPDATE SET last_run_at = excluded.last_run_at",
    )
    .bind(started)
    .execute(db)
    .await?;
    let result = write(db, data_dir, started).await;
    let now = crate::now();
    match &result {
        Ok(s) => {
            sqlx::query("UPDATE backup_schedule SET last_ok_at = ?, last_bytes = ?, last_error = NULL WHERE id = 1")
                .bind(now)
                .bind(s.bytes as i64)
                .execute(db)
                .await?;
            let schedule = State::load(db).await?.schedule;
            match rotate(data_dir, &schedule, now) {
                Ok(0) => {}
                Ok(n) => tracing::info!(removed = n, "deleted database snapshots past their retention"),
                Err(e) => tracing::warn!(error = %e, "deleting old database snapshots failed"),
            }
            thin_older(data_dir).await;
            tracing::info!(name = %s.name, bytes = s.bytes, "wrote a database snapshot");
        }
        Err(e) => {
            tracing::error!(error = %e, "writing a database snapshot failed");
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::BackupFailed).detail(e.code()));
            sqlx::query("UPDATE backup_schedule SET last_error = ? WHERE id = 1").bind(e.code()).execute(db).await?;
        }
    }
    result
}

async fn write(db: &SqlitePool, data_dir: &Path, at: i64) -> Result<Stored, Failure> {
    let dir = dir(data_dir);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    // Leftovers of a crash part way through a snapshot.
    for entry in std::fs::read_dir(&dir)?.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.starts_with(PARTIAL)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let partial = dir.join(format!("{PARTIAL}{}{SUFFIX}", random_token()));
    // Created empty and private first: `VACUUM INTO` fills an empty file and keeps its mode.
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&partial)?;
    let done = async {
        snapshot_to(db, &partial).await?;
        std::fs::File::open(&partial)?.sync_all()?;
        let name = (1..=99)
            .filter_map(|n| name_for(at, n))
            .find(|n| std::fs::symlink_metadata(dir.join(n)).is_err())
            .ok_or_else(|| std::io::Error::other("no free snapshot name"))?;
        std::fs::rename(&partial, dir.join(&name))?;
        // The rename itself reaches the disk.
        std::fs::File::open(&dir)?.sync_all()?;
        let bytes = std::fs::metadata(dir.join(&name))?.len();
        Ok::<_, Failure>(Stored { name, bytes, created_at: at })
    }
    .await;
    if done.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    done
}

/// Run the schedule: every half minute, write a snapshot when one is due. A run missed while
/// predatarr was down happens once, right after the start.
pub fn start(db: SqlitePool, data_dir: PathBuf) {
    let _ = STARTED.set(crate::now());
    tokio::spawn(async move {
        // Copies from before this was done, and the one an upgrade just made second newest.
        if let Some(_running) = begin() {
            let _one_at_a_time = SNAPSHOT.lock().await;
            thin_older(&data_dir).await;
        }
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let due = match State::load(&db).await {
                Ok(state) => state.next_run(crate::now()).is_some_and(|at| at <= crate::now()),
                Err(e) => {
                    tracing::warn!(error = %e, "reading the snapshot schedule failed");
                    false
                }
            };
            // A snapshot someone started by hand is running: it is this run.
            if let Some(running) = due.then(begin).flatten() {
                let _ = run(&db, &data_dir, running).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_nothing_else_counts() {
        let at = 1_793_250_620; // 2026-10-29 05:10:20 UTC
        assert_eq!(name_for(at, 1).unwrap(), "predatarr-20261029-051020Z.db");
        assert_eq!(name_for(at, 3).unwrap(), "predatarr-20261029-051020Z-3.db");
        assert_eq!(created_at("predatarr-20261029-051020Z.db"), Some(at));
        assert_eq!(created_at("predatarr-20261029-051020Z-3.db"), Some(at));
        for bad in [
            "predatarr-20261029-051020.db",
            "predatarr-20261029-051020Z-1.db",
            "predatarr-20261029-051020Z-100.db",
            "predatarr-20261029-051020Z-.db",
            "predatarr-20261329-051020Z.db",
            "predatarr-20261029-251020Z.db",
            "predatarr-2026102-0510200Z.db",
            "predatarr-20261029-051020Z.db-wal",
            "../predatarr-20261029-051020Z.db",
            "predatarr-20261029-051020Z.db/",
            ".partial-x.db",
            "predatarr.db",
        ] {
            assert_eq!(created_at(bad), None, "{bad}");
        }
    }

    fn stored(ages_days: &[i64], now: i64) -> Vec<Stored> {
        ages_days
            .iter()
            .enumerate()
            .map(|(i, d)| Stored { name: format!("s{i}"), bytes: 1, created_at: now - d * DAY - 1 })
            .collect()
    }

    #[test]
    fn rotation_keeps_by_count_and_age_but_always_the_newest() {
        let now = 1_000 * DAY;
        let list = stored(&[0, 1, 2, 3, 4], now);
        let s = |keep_count, keep_days| Schedule { keep_count, keep_days, ..Schedule::default() };
        assert_eq!(expired(&list, &s(Some(3), None), now), ["s3", "s4"]);
        assert_eq!(expired(&list, &s(None, Some(2)), now), ["s2", "s3", "s4"]);
        assert_eq!(expired(&list, &s(Some(4), Some(2)), now), ["s2", "s3", "s4"]);
        assert!(expired(&list, &s(Some(10), Some(10)), now).is_empty());
        // Every snapshot is old (the schedule broke a month ago): the newest still stays.
        let old = stored(&[30, 31], now);
        assert_eq!(expired(&old, &s(Some(1), Some(7)), now), ["s1"]);
        assert!(expired(&old[..1], &s(Some(1), Some(7)), now).is_empty());
    }

    #[test]
    fn settings_are_validated() {
        assert!(Schedule::default().validate().is_ok());
        let bad = [
            Schedule { cron: "* * * * *".into(), ..Schedule::default() },
            Schedule { utc_offset: 841, ..Schedule::default() },
            Schedule { time_zone: "Europe/Nowhere".into(), ..Schedule::default() },
            Schedule { keep_count: Some(0), ..Schedule::default() },
            Schedule { keep_days: Some(3651), ..Schedule::default() },
            Schedule { keep_count: None, keep_days: None, ..Schedule::default() },
        ];
        for s in bad {
            assert!(s.validate().is_err(), "{s:?}");
        }
    }

    #[test]
    fn the_next_run_counts_from_the_last_run_or_settings_change() {
        let day = 1_793_232_000; // 2026-10-29 00:00 UTC
        let mut st = State { updated_at: day, ..State::default() };
        assert_eq!(st.next_run(day), Some(day + 3 * 3600 + 17 * 60));
        // Ran at 03:17: tomorrow, even after a restart.
        st.last_run_at = Some(day + 3 * 3600 + 17 * 60);
        assert_eq!(st.next_run(day + 5 * 3600), Some(day + DAY + 3 * 3600 + 17 * 60));
        // Down for two days: the missed run is due at once (and only once).
        assert!(st.next_run(day + 3 * DAY).unwrap() < day + 3 * DAY);
        st.schedule.enabled = false;
        assert_eq!(st.next_run(day), None);
    }
}
