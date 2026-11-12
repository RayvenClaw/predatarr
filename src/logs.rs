//! The in-memory log ring buffer behind the Logs page (SPEC §7.1: 10 000
//! entries). `crate::logger` hands it every event that passes the log filter,
//! together with the fields of the spans it happened in (a request's
//! `request_id`, `method` and `path`), except the access lines of requests that
//! succeeded. predatarr never logs secrets, so nothing here needs scrubbing.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use tokio::sync::broadcast;
use tracing::Level;
use utoipa::ToSchema;

use crate::logger::Span;

pub const CAPACITY: usize = 10_000;
/// Entries waiting to be written to the database.
const STORE_QUEUE: usize = 1024;
/// Rows per insert.
const STORE_BATCH: usize = 200;
static STORE: OnceLock<tokio::sync::mpsc::Sender<LogEntry>> = OnceLock::new();

/// Which entries are kept across restarts: warnings and errors, but not this module's own, nor the
/// database layer's about the stored log itself (a slow statement while writing a log row would
/// log, and so write, another one). Its other slow statements are kept: after a restart they are
/// the only sign of what held the database when a request met "database is locked".
fn persisted(entry: &LogEntry) -> bool {
    if !matches!(entry.level.as_str(), "error" | "warn") || entry.target == STORE_TARGET {
        return false;
    }
    let about_the_store = || {
        ["summary", "db.statement"]
            .iter()
            .filter_map(|k| entry.fields.get(*k).and_then(|v| v.as_str()))
            .any(|sql| sql.contains(crate::db::logs::TABLE))
    };
    !(entry.target.starts_with("sqlx") && about_the_store())
}

/// The target of this module's own lines, which are never stored.
const STORE_TARGET: &str = "predatarr::logs";

/// Start keeping warnings and errors in the database (once per process). Text is scrubbed of
/// credentials first, like the AI API's.
pub fn start_store(db: sqlx::SqlitePool) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<LogEntry>(STORE_QUEUE);
    if STORE.set(tx).is_err() {
        return;
    }
    tokio::spawn(async move {
        let mut batch = Vec::with_capacity(STORE_BATCH);
        while let Some(first) = rx.recv().await {
            batch.push(first);
            // Let a burst gather into one insert.
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            while batch.len() < STORE_BATCH
                && let Ok(next) = rx.try_recv()
            {
                batch.push(next);
            }
            for e in &mut batch {
                *e = crate::http::routes::ai::scrub_entry(e);
            }
            if let Err(e) = crate::db::logs::insert_batch(&db, &batch).await {
                tracing::warn!(target: STORE_TARGET, error = %e, "storing log entries failed");
            }
            batch.clear();
        }
    });
}
const MESSAGE_MAX: usize = 2000;
const FIELDS_MAX: usize = 32;

/// Target of the one line logged per HTTP request. stderr gets them all; the
/// ring only those with a status of 400 or more, since the GUI's own calls
/// and the *arrs' polls would crowd out everything else.
pub const ACCESS_TARGET: &str = "predatarr::access";

#[derive(Debug, Clone, Serialize, serde::Deserialize, ToSchema)]
pub struct LogEntry {
    /// Increasing sequence number; pass as `after` to get newer entries.
    pub seq: u64,
    /// Unix milliseconds.
    pub ts: i64,
    /// `error`, `warn`, `info`, `debug` or `trace`.
    pub level: String,
    pub target: String,
    pub message: String,
    #[schema(value_type = Object)]
    pub fields: serde_json::Map<String, serde_json::Value>,
}

pub struct LogBuffer {
    entries: Mutex<VecDeque<LogEntry>>,
    seq: AtomicU64,
    tx: broadcast::Sender<LogEntry>,
}

impl LogBuffer {
    /// The process-wide buffer.
    pub fn global() -> &'static LogBuffer {
        static BUF: OnceLock<LogBuffer> = OnceLock::new();
        BUF.get_or_init(|| LogBuffer {
            entries: Mutex::new(VecDeque::with_capacity(1024)),
            seq: AtomicU64::new(1),
            tx: broadcast::channel(512).0,
        })
    }

    pub fn push(&self, mut entry: LogEntry) {
        // Numbered, stored and sent under one lock: readers ask only for seqs
        // above the last they saw, so a lower one arriving late would be lost.
        // Sending never blocks.
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entry.seq = self.seq.fetch_add(1, Ordering::Relaxed);
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back(entry.clone());
        if persisted(&entry)
            && let Some(tx) = STORE.get()
        {
            // Never blocks; a burst past the queue is lost to the stored copy, not to the ring.
            let _ = tx.try_send(entry.clone());
        }
        let _ = self.tx.send(entry);
    }

    /// Files an event: its message and own fields first, then the fields of the spans it happened
    /// in, innermost first. The access line of a request that succeeded stays out.
    pub fn record(
        &self,
        ts: i64,
        level: Level,
        target: &str,
        fields: &[(&'static str, serde_json::Value)],
        scope: Option<&Arc<Span>>,
    ) {
        let mut message = String::new();
        let mut kept = serde_json::Map::new();
        for (name, value) in fields {
            if *name == "message" {
                message = match value {
                    serde_json::Value::String(s) => clip(s),
                    other => clip(&other.to_string()),
                };
            } else if kept.len() < FIELDS_MAX {
                kept.insert((*name).to_owned(), clipped(value));
            }
        }
        if target == ACCESS_TARGET && kept.get("status").and_then(|s| s.as_u64()).is_some_and(|s| s < 400) {
            return;
        }
        let mut span = scope;
        while let Some(current) = span {
            for (name, value) in current.fields().iter().filter(|(name, _)| *name != "message") {
                if kept.len() >= FIELDS_MAX {
                    break;
                }
                kept.entry((*name).to_owned()).or_insert_with(|| clipped(value));
            }
            span = current.parent();
        }
        self.push(LogEntry {
            seq: 0,
            ts,
            level: level.as_str().to_ascii_lowercase(),
            target: target.to_owned(),
            message,
            fields: kept,
        });
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.tx.subscribe()
    }

    /// Newest last. `min_level` filters by severity, `q` by substring
    /// (message, target or fields), `after` returns only newer entries.
    pub fn query(&self, min_level: Level, q: Option<&str>, after: Option<u64>, limit: usize) -> Vec<LogEntry> {
        self.query_window(min_level, q, after, None, limit)
    }

    /// [`Self::query`] that also leaves out entries from `before` on: the `limit` newest older ones,
    /// to read what led up to an entry.
    pub fn query_window(
        &self,
        min_level: Level,
        q: Option<&str>,
        after: Option<u64>,
        before: Option<u64>,
        limit: usize,
    ) -> Vec<LogEntry> {
        self.query_window_as(min_level, q, after, before, limit, &Targets::default(), TimeWindow::ALL, |s| {
            std::borrow::Cow::Borrowed(s)
        })
    }

    /// [`Self::query_window`], with `q` matched against `view` of each entry's text rather than
    /// the text itself. A reader that only sees scrubbed entries must search scrubbed text too:
    /// matched against the raw text, `q` would tell a redacted value apart one guess at a time.
    /// `targets` keeps only the entries of some modules, or leaves some out; `span` only those of a
    /// time window.
    #[allow(clippy::too_many_arguments)]
    pub fn query_window_as(
        &self,
        min_level: Level,
        q: Option<&str>,
        after: Option<u64>,
        before: Option<u64>,
        limit: usize,
        targets: &Targets,
        span: TimeWindow,
        view: impl for<'a> Fn(&'a str) -> std::borrow::Cow<'a, str>,
    ) -> Vec<LogEntry> {
        let q = q.map(str::to_lowercase);
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<LogEntry> = entries
            .iter()
            .rev()
            .skip_while(|e| before.is_some_and(|b| e.seq >= b))
            .take_while(|e| after.is_none_or(|a| e.seq > a))
            .filter(|e| level_of(&e.level) <= min_level)
            .filter(|e| targets.keeps(&e.target) && span.contains(e.ts))
            .filter(|e| {
                q.as_deref().is_none_or(|q| {
                    let fields = serde_json::Value::Object(e.fields.clone()).to_string();
                    [e.message.as_str(), e.target.as_str(), fields.as_str()]
                        .into_iter()
                        .any(|text| view(text).to_lowercase().contains(q))
                })
            })
            .take(limit)
            .cloned()
            .collect();
        out.reverse();
        out
    }
}

/// Which modules a log reader wants, by target prefix: `predatarr::usenet` covers itself and
/// `predatarr::usenet::pool`, not `predatarr::usenet_x`. `only` empty = every module; `skip` wins.
#[derive(Debug, Default, Clone)]
pub struct Targets {
    pub only: Vec<String>,
    pub skip: Vec<String>,
}

impl Targets {
    /// At most this many prefixes per list.
    pub const MAX: usize = 8;

    /// Comma-separated prefixes of `[A-Za-z0-9_:]`, each at most 100 characters; `None` when one
    /// is not, or a list is longer than [`Self::MAX`].
    pub fn parse(only: Option<&str>, skip: Option<&str>) -> Option<Self> {
        fn list(s: Option<&str>) -> Option<Vec<String>> {
            let Some(s) = s.map(str::trim).filter(|s| !s.is_empty()) else { return Some(vec![]) };
            let v: Vec<String> = s.split(',').map(|p| p.trim().trim_end_matches(':').to_owned()).collect();
            let ok = v.len() <= Targets::MAX
                && v.iter().all(|p| {
                    (1..=100).contains(&p.len())
                        && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
                });
            ok.then_some(v)
        }
        Some(Self { only: list(only)?, skip: list(skip)? })
    }

    pub fn keeps(&self, target: &str) -> bool {
        let covers = |p: &String| target == p || target.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with("::"));
        (self.only.is_empty() || self.only.iter().any(covers)) && !self.skip.iter().any(covers)
    }
}

/// A time window of log entries, in Unix milliseconds: `since` included, `until` left out.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TimeWindow {
    pub since: Option<i64>,
    pub until: Option<i64>,
}

impl TimeWindow {
    pub const ALL: Self = Self { since: None, until: None };

    /// From the Unix seconds a reader passes; `None` when one is negative or past the year 9999,
    /// or the window is empty.
    pub fn from_secs(since: Option<i64>, until: Option<i64>) -> Option<Self> {
        const MAX: i64 = 253_402_300_799;
        let ok = |s: Option<i64>| s.is_none_or(|s| (0..=MAX).contains(&s));
        if !ok(since) || !ok(until) || since.zip(until).is_some_and(|(a, b)| a >= b) {
            return None;
        }
        Some(Self { since: since.map(|s| s * 1000), until: until.map(|s| s * 1000) })
    }

    pub fn contains(self, ts: i64) -> bool {
        self.since.is_none_or(|s| ts >= s) && self.until.is_none_or(|u| ts < u)
    }
}

/// tracing orders levels with TRACE as the greatest.
fn level_of(name: &str) -> Level {
    match name {
        "error" => Level::ERROR,
        "warn" => Level::WARN,
        "info" => Level::INFO,
        "debug" => Level::DEBUG,
        _ => Level::TRACE,
    }
}

pub fn parse_level(name: &str) -> Option<Level> {
    matches!(name, "error" | "warn" | "info" | "debug" | "trace").then(|| level_of(name))
}

fn clip(text: &str) -> String {
    text.chars().take(MESSAGE_MAX).collect()
}

fn clipped(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(clip(s)),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(level: &str, message: &str) -> LogEntry {
        LogEntry {
            seq: 0,
            ts: 0,
            level: level.into(),
            target: "predatarr".into(),
            message: message.into(),
            fields: serde_json::Map::new(),
        }
    }

    #[test]
    fn ring_buffer_filters_and_caps() {
        let buf = LogBuffer { entries: Mutex::default(), seq: AtomicU64::new(1), tx: broadcast::channel(4).0 };
        for i in 0..(CAPACITY + 5) {
            buf.push(entry(if i % 2 == 0 { "info" } else { "warn" }, &format!("line {i}")));
        }
        assert_eq!(buf.entries.lock().unwrap().len(), CAPACITY);
        let warns = buf.query(Level::WARN, None, None, 3);
        assert_eq!(warns.len(), 3);
        assert!(warns.iter().all(|e| e.level == "warn"));
        assert!(warns[0].seq < warns[2].seq, "oldest first within the page");
        let last = buf.query(Level::TRACE, None, None, 1)[0].seq;
        assert!(buf.query(Level::TRACE, None, Some(last), 10).is_empty());
        assert_eq!(buf.query(Level::TRACE, Some("LINE 10004"), None, 10).len(), 1);
        assert!(parse_level("loud").is_none());
    }

    #[test]
    fn a_window_before_an_entry_holds_what_led_up_to_it() {
        let buf = LogBuffer { entries: Mutex::default(), seq: AtomicU64::new(1), tx: broadcast::channel(4).0 };
        for i in 0..50 {
            buf.push(entry(if i % 2 == 0 { "info" } else { "warn" }, &format!("line {i}")));
        }
        let seqs = |v: Vec<LogEntry>| v.iter().map(|e| e.seq).collect::<Vec<_>>();
        assert_eq!(seqs(buf.query_window(Level::TRACE, None, None, Some(20), 3)), [17, 18, 19]);
        assert_eq!(seqs(buf.query_window(Level::TRACE, None, Some(16), Some(20), 10)), [17, 18, 19]);
        // Seqs 2, 4, … are the warnings.
        assert_eq!(seqs(buf.query_window(Level::WARN, None, None, Some(20), 2)), [16, 18]);
        assert!(buf.query_window(Level::TRACE, None, Some(19), Some(20), 10).is_empty());
        assert!(buf.query_window(Level::TRACE, None, None, Some(1), 10).is_empty());
    }

    #[test]
    fn a_span_keeps_a_time_window() {
        let buf = LogBuffer { entries: Mutex::default(), seq: AtomicU64::new(1), tx: broadcast::channel(4).0 };
        for i in 0..10 {
            buf.push(LogEntry { ts: i * 1000, ..entry("warn", &format!("line {i}")) });
        }
        let seqs = |span| {
            buf.query_window_as(Level::TRACE, None, None, None, 100, &Targets::default(), span, |s| {
                std::borrow::Cow::Borrowed(s)
            })
            .iter()
            .map(|e| e.seq)
            .collect::<Vec<_>>()
        };
        // `since` included, `until` left out.
        assert_eq!(seqs(TimeWindow::from_secs(Some(3), Some(6)).unwrap()), [4, 5, 6]);
        assert_eq!(seqs(TimeWindow::from_secs(Some(8), None).unwrap()), [9, 10]);
        assert_eq!(seqs(TimeWindow::from_secs(None, Some(1)).unwrap()), [1]);
        assert_eq!(seqs(TimeWindow::ALL).len(), 10);
        for (since, until) in [(Some(5), Some(5)), (Some(6), Some(5)), (Some(-1), None), (None, Some(i64::MAX))] {
            assert!(TimeWindow::from_secs(since, until).is_none(), "{since:?} {until:?}");
        }
    }

    #[test]
    fn concurrent_pushes_are_stored_and_sent_in_seq_order() {
        let buf = LogBuffer { entries: Mutex::default(), seq: AtomicU64::new(1), tx: broadcast::channel(16_384).0 };
        let mut rx = buf.subscribe();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..1000 {
                        buf.push(entry("info", "line"));
                    }
                });
            }
        });
        let sent: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok()).map(|e| e.seq).collect();
        assert_eq!(sent.len(), 8000);
        assert!(sent.windows(2).all(|w| w[0] < w[1]), "sent out of order");
        let stored: Vec<u64> = buf.entries.lock().unwrap().iter().map(|e| e.seq).collect();
        assert!(stored.windows(2).all(|w| w[0] < w[1]), "stored out of order");
    }

    #[test]
    fn events_carry_their_spans_fields_and_successful_requests_stay_out() {
        tracing::subscriber::with_default(crate::logger::Logger::ring(), || {
            let span = tracing::info_span!("request", request_id = "rid-span-test", method = "GET", path = "/x");
            let _in = span.enter();
            tracing::error!(error = "boom", "internal error");
            tracing::warn!(path = "/own", "own path");
            tracing::info!(target: ACCESS_TARGET, status = 200u16, latency_ms = 1u64, "request");
            tracing::info!(target: ACCESS_TARGET, status = 404u16, latency_ms = 1u64, "request");
        });
        let got = LogBuffer::global().query(Level::TRACE, Some("rid-span-test"), None, 10);
        let shown: Vec<_> = got
            .iter()
            .map(|e| {
                (e.message.as_str(), e.fields["method"].as_str(), e.fields["path"].as_str(), e.fields.get("status"))
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("internal error", Some("GET"), Some("/x"), None),
                ("own path", Some("GET"), Some("/own"), None),
                ("request", Some("GET"), Some("/x"), Some(&serde_json::json!(404))),
            ]
        );
        assert_eq!(got[0].fields["error"], "boom");
        assert_eq!(got[2].target, ACCESS_TARGET);
    }
}
