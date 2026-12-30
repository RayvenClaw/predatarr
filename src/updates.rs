//! New versions of predatarr (docs/specs/updates.md): the optional daily check on GitHub, and what
//! the installed version changed, from the changelog built into the binary.
//!
//! The check is off until someone switches it on. It asks GitHub for the list of releases and sends
//! nothing but the request itself: the address it comes from, and the version as User-Agent.

use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::arr::HttpClient;
use crate::discover::net::{self, SourceError};

/// Where releases, documents and the changelog are read by people.
const REPOSITORY: &str = "https://github.com/RayvenClaw/predatarr";
const RELEASES: &str = "https://api.github.com/repos/RayvenClaw/predatarr/releases?per_page=30";
const CHANGELOG: &str = include_str!("../CHANGELOG.md");

/// Seconds between two checks.
pub const EVERY: i64 = 86_400;
/// Seconds until a failed check is tried again.
const RETRY: i64 = 3_600;
/// How often the worker looks whether a check is due.
const TICK: Duration = Duration::from_secs(600);
const RESPONSE_CAP: usize = 4 * 1024 * 1024;
/// Longer notes are cut; the release's page has them whole.
const NOTES_CAP: usize = 20_000;
const MAX_RELEASES: usize = 20;

/// `major.minor.patch`, with or without a leading `v`. A pre-release (`7.1.0-rc.1`) comes before its
/// release; two pre-releases of one version count as equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    numbers: [u32; 3],
    finished: bool,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, finished) = match text.split_once('-') {
            Some((n, pre)) if !pre.is_empty() => (n, false),
            Some(_) => return None,
            None => (text, true),
        };
        let mut parts = numbers.split('.').map(|p| {
            (!p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten()
        });
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self { numbers, finished })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.numbers;
        write!(f, "{a}.{b}.{c}")
    }
}

/// One version and what it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VersionNotes {
    /// Without the tag's `v`, e.g. `7.1.0`.
    pub version: String,
    /// The day it came out (`YYYY-MM-DD`), when known.
    pub date: Option<String>,
    /// Its page on GitHub.
    pub url: String,
    /// What it changed, as Markdown. Links without a host belong to the repository.
    pub notes: String,
}

fn release(version: Version, date: Option<&str>, notes: &str) -> VersionNotes {
    VersionNotes {
        version: version.to_string(),
        date: date.and_then(|d| d.get(..10)).filter(|d| crate::date::parse_ymd(d).is_some()).map(str::to_owned),
        // Made from the numbers alone, so nothing an answer says can point elsewhere.
        url: format!("{REPOSITORY}/releases/tag/v{version}"),
        notes: cut(notes.trim()),
    }
}

fn cut(notes: &str) -> String {
    let notes = notes.replace("\r\n", "\n");
    if notes.len() <= NOTES_CAP {
        return notes;
    }
    // At a line's end, so no link or list item is left half.
    let head = &notes[..notes.floor_char_boundary(NOTES_CAP)];
    format!("{}\n\n…", head.rsplit_once('\n').map_or(head, |(h, _)| h).trim_end())
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// The finished releases in GitHub's answer, newest version first.
fn listed(body: &[u8]) -> Result<Vec<(Version, VersionNotes)>, SourceError> {
    let all: Vec<Listed> = serde_json::from_slice(body).map_err(|e| SourceError::Invalid(e.to_string()))?;
    let mut out: Vec<_> = all
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let v = Version::parse(&r.tag_name).filter(|v| v.finished)?;
            Some((v, release(v, r.published_at.as_deref(), r.body.as_deref().unwrap_or_default())))
        })
        .collect();
    out.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    out.dedup_by_key(|(v, _)| *v);
    Ok(out)
}

/// The versions the changelog describes, newest first; what is not released yet is left out.
fn changelog(text: &str) -> Vec<(Version, VersionNotes)> {
    text.split("\n## [")
        .skip(1)
        .filter_map(|section| {
            let (head, notes) = section.split_once('\n')?;
            let (version, date) = head.split_once(']')?;
            let v = Version::parse(version)?;
            Some((v, release(v, date.trim_start_matches([' ', '-']).trim().into(), notes)))
        })
        .collect()
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct State {
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    releases_json: Option<String>,
}

impl State {
    pub async fn load(db: &SqlitePool) -> Result<Self, sqlx::Error> {
        let row = sqlx::query_as(
            "SELECT enabled, last_run_at, last_ok_at, last_error, releases_json FROM update_check WHERE id = 1",
        )
        .fetch_optional(db)
        .await?;
        Ok(row.unwrap_or_default())
    }

    /// When the next check is due (it may be already); `None` while the check is off.
    pub fn next_run(&self, now: i64) -> Option<i64> {
        let wait = if self.last_error.is_some() { RETRY } else { EVERY };
        self.enabled.then(|| self.last_run_at.map_or(now, |t| t + wait))
    }

    /// What the last check found that is still newer than `current`: the row outlives an update.
    fn newer(&self, current: Version) -> Vec<VersionNotes> {
        let stored: Vec<VersionNotes> =
            self.releases_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        stored.into_iter().filter(|r| Version::parse(&r.version).is_some_and(|v| v > current)).collect()
    }
}

/// Switches the check on or off. Off, what it found goes too, so nothing keeps pointing at it.
pub async fn set_enabled(db: &SqlitePool, on: bool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO update_check (id, enabled) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET enabled = ?1,
             releases_json = CASE WHEN ?1 THEN releases_json END, last_error = CASE WHEN ?1 THEN last_error END",
    )
    .bind(on)
    .execute(db)
    .await?;
    Ok(())
}

/// What runs here, and where releases are listed.
#[derive(Clone)]
struct Source {
    url: Url,
    version: String,
    /// A build of a release; any other has no place among them.
    released: bool,
}

pub struct Updates {
    db: SqlitePool,
    http: HttpClient,
    source: RwLock<Source>,
    /// One check at a time.
    busy: tokio::sync::Mutex<()>,
}

/// The version that runs, as [`Updates::current`] tells it.
pub struct Current {
    pub version: String,
    /// `None` for a build that is no release: nothing is newer or older than it.
    pub number: Option<Version>,
}

impl Updates {
    pub fn new(db: SqlitePool, http: HttpClient) -> Arc<Self> {
        let source = Source {
            url: Url::parse(RELEASES).expect("a valid built-in URL"),
            version: crate::version::VERSION.to_owned(),
            released: crate::version::RELEASED,
        };
        Arc::new(Self { db, http, source: RwLock::new(source), busy: tokio::sync::Mutex::default() })
    }

    /// Pretend to be release `version` and ask `url` (tests).
    pub fn pretend(&self, version: &str, url: &str) {
        let url = Url::parse(url).expect("a valid URL");
        *self.source.write().unwrap_or_else(|e| e.into_inner()) =
            Source { url, version: version.to_owned(), released: true };
    }

    fn source(&self) -> Source {
        self.source.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn current(&self) -> Current {
        let s = self.source();
        Current { number: s.released.then(|| Version::parse(&s.version)).flatten(), version: s.version }
    }

    /// The releases newer than the one that runs, as of the last check, newest first.
    pub fn available(&self, state: &State) -> Vec<VersionNotes> {
        self.current().number.map(|v| state.newer(v)).unwrap_or_default()
    }

    /// Asks GitHub now and stores the answer. A failure is stored as a code, not returned.
    pub async fn check(&self) -> Result<(), sqlx::Error> {
        let _one = self.busy.lock().await;
        let source = self.source();
        let answer =
            net::send(&self.http, Method::GET, source.url, None, None, RESPONSE_CAP, net::REQUEST_TIMEOUT).await;
        let now = crate::now();
        match answer.and_then(|r| listed(&r.body)) {
            Ok(all) => {
                // A build that is no release keeps none: it cannot tell what is newer.
                let current = source.released.then(|| Version::parse(&source.version)).flatten();
                let newer: Vec<VersionNotes> = all
                    .into_iter()
                    .filter(|(v, _)| current.is_some_and(|c| *v > c))
                    .map(|(_, r)| r)
                    .take(MAX_RELEASES)
                    .collect();
                if let Some(r) = newer.first() {
                    tracing::info!(version = %r.version, "a new version of predatarr is out");
                }
                let json = serde_json::to_string(&newer).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
                sqlx::query(
                    "INSERT INTO update_check (id, last_run_at, last_ok_at, releases_json) VALUES (1, ?1, ?1, ?2)
                     ON CONFLICT (id) DO UPDATE SET last_run_at = ?1, last_ok_at = ?1, last_error = NULL,
                         releases_json = ?2",
                )
                .bind(now)
                .bind(json)
                .execute(&self.db)
                .await?;
            }
            Err(e) => {
                tracing::warn!(error = %e, "the check for new versions failed");
                let code = match e {
                    // GitHub answers 403 as well as 429 once an address asked too often.
                    SourceError::RateLimited(_) | SourceError::Status(403) => "rate_limited",
                    SourceError::Unreachable(_) | SourceError::Timeout => "unreachable",
                    _ => "unexpected_answer",
                };
                sqlx::query(
                    "INSERT INTO update_check (id, last_run_at, last_error) VALUES (1, ?1, ?2)
                     ON CONFLICT (id) DO UPDATE SET last_run_at = ?1, last_error = ?2",
                )
                .bind(now)
                .bind(code)
                .execute(&self.db)
                .await?;
            }
        }
        Ok(())
    }

    pub fn checking(&self) -> bool {
        self.busy.try_lock().is_err()
    }

    /// Checks once a day while the check is on, for as long as the process runs.
    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let now = crate::now();
                let done = match State::load(&this.db).await {
                    Ok(s) if s.next_run(now).is_some_and(|t| t <= now) => this.check().await,
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                };
                if let Err(e) = done {
                    tracing::warn!(error = %e, "the check for new versions could not use the database");
                }
            }
        });
    }

    /// What changed here since `user` last looked, newest first; empty when they have seen it all.
    /// Someone who never looked sees what came with the last update, if they were here before it.
    pub async fn unseen(&self, user: i64) -> Result<Vec<VersionNotes>, sqlx::Error> {
        let Some(current) = self.current().number else { return Ok(Vec::new()) };
        let row: Option<(i64, Option<String>)> =
            sqlx::query_as(r#"SELECT created_at, news_seen FROM "user" WHERE id = ?"#)
                .bind(user)
                .fetch_optional(&self.db)
                .await?;
        let Some((created_at, seen)) = row else { return Ok(Vec::new()) };
        let since = match seen.as_deref().and_then(Version::parse) {
            Some(v) => Some(v),
            None => self.version_before(current, created_at).await?,
        };
        let Some(since) = since else { return Ok(Vec::new()) };
        Ok(changelog(CHANGELOG).into_iter().filter(|(v, _)| *v > since && *v <= current).map(|(_, r)| r).collect())
    }

    /// The version that ran before `current` took over, if that was after `created_at`.
    async fn version_before(&self, current: Version, created_at: i64) -> Result<Option<Version>, sqlx::Error> {
        let ran: Vec<(i64, String)> =
            sqlx::query_as("SELECT first_seen_at, version FROM version_seen ORDER BY first_seen_at DESC LIMIT 100")
                .fetch_all(&self.db)
                .await?;
        // Another build of the same version is a row of its own.
        let took_over = ran.iter().take_while(|(_, v)| Version::parse(v) == Some(current)).last();
        let before = ran.iter().map(|(_, v)| Version::parse(v)).find(|v| *v != Some(current));
        Ok(took_over.filter(|(at, _)| created_at < *at).and(before.flatten()))
    }

    /// What the running version changed. For a build that is no release, the newest one described.
    pub fn installed(&self) -> Option<VersionNotes> {
        let all = changelog(CHANGELOG);
        match self.current().number {
            Some(c) => all.into_iter().find(|(v, _)| *v <= c),
            None => all.into_iter().next(),
        }
        .map(|(_, r)| r)
    }

    /// `user` has seen what is new up to the running version.
    pub async fn mark_seen(&self, user: i64) -> Result<(), sqlx::Error> {
        let current = self.current();
        if current.number.is_none() {
            return Ok(());
        }
        sqlx::query(r#"UPDATE "user" SET news_seen = ? WHERE id = ?"#)
            .bind(current.version)
            .bind(user)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn versions_compare_by_number_and_a_pre_release_comes_first() {
        assert!(v("7.10.0") > v("v7.9.9"));
        assert!(v("7.0.0") > v("7.0.0-rc.1"));
        assert!(v("7.0.0-rc.1") > v("6.9.9"));
        assert_eq!(v("v7.0.0"), v("7.0.0"));
        for bad in ["", "v", "7", "7.0", "7.0.0.0", "7.0.x", "7..0", "7.0.0-", "latest", "+7.0.0", "9999999.0.0"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_answer_keeps_finished_releases_newest_first() {
        let body = serde_json::json!([
            { "tag_name": "v7.0.1", "body": "One\r\ntwo", "published_at": "2027-01-02T03:04:05Z", "html_url": "https://evil.example/" },
            { "tag_name": "v7.2.0", "body": null, "published_at": null },
            { "tag_name": "v7.3.0", "draft": true },
            { "tag_name": "v7.4.0", "prerelease": true },
            { "tag_name": "v7.5.0-rc.1" },
            { "tag_name": "nightly" },
        ]);
        let got: Vec<VersionNotes> = listed(body.to_string().as_bytes()).unwrap().into_iter().map(|(_, r)| r).collect();
        assert_eq!(got.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["7.2.0", "7.0.1"]);
        assert_eq!((got[1].date.as_deref(), got[1].notes.as_str()), (Some("2027-01-02"), "One\ntwo"));
        assert_eq!(got[1].url, "https://github.com/RayvenClaw/predatarr/releases/tag/v7.0.1");
        assert!(listed(b"{\"message\":\"no\"}").is_err());
    }

    #[test]
    fn long_notes_are_cut_at_a_line() {
        let long = "- ä line of notes\n".repeat(5_000);
        let short = cut(&long);
        assert!(short.len() <= NOTES_CAP + 8 && short.ends_with("- ä line of notes\n\n…"), "{}", short.len());
        assert_eq!(cut("short"), "short");
    }

    #[test]
    fn the_changelog_gives_each_version_its_notes() {
        let text = "# Changelog\n\n## [Unreleased]\n\n- soon\n\n## [1.1.0] - 2026-02-03\n\n### Added\n\n- b\n\n## [1.0.0] - 2026-01-02\n\n- a\n";
        let got = changelog(text);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].0, got[0].1.date.as_deref()), (v("1.1.0"), Some("2026-02-03")));
        assert_eq!(got[0].1.notes, "### Added\n\n- b");
        assert_eq!(got[1].1.notes, "- a");
    }

    /// The window shows this file, so its headings have to stay readable to it.
    #[test]
    fn the_changelog_of_this_build_reads() {
        let all = changelog(CHANGELOG);
        let headings = CHANGELOG.lines().filter(|l| l.starts_with("## ") && !l.contains("[Unreleased]")).count();
        assert_eq!(all.len(), headings);
        assert!(all.is_sorted_by(|a, b| a.0 > b.0), "newest first");
        for (v, r) in &all {
            assert!(r.date.is_some() && !r.notes.is_empty() && !r.notes.ends_with('…'), "{v}");
        }
    }

    #[test]
    fn a_check_is_due_daily_and_sooner_after_a_failure() {
        let mut s = State::default();
        assert_eq!(s.next_run(50), None);
        s.enabled = true;
        assert_eq!(s.next_run(50), Some(50));
        s.last_run_at = Some(100);
        assert_eq!(s.next_run(150), Some(100 + EVERY));
        s.last_error = Some("unreachable".into());
        assert_eq!(s.next_run(150), Some(100 + RETRY));
    }
}
