//! The in-memory log ring buffer behind the Logs page (SPEC §7.1: 10 000
//! entries). A `tracing` layer copies every event that passes the log filter,
//! together with the fields of the spans it happened in (a request's
//! `request_id`, `method` and `path`), except the access lines of requests that
//! succeeded. predatarr never logs secrets, so nothing here needs scrubbing.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;
use utoipa::ToSchema;

pub const CAPACITY: usize = 10_000;
const MESSAGE_MAX: usize = 2000;
const FIELDS_MAX: usize = 32;

/// Target of the one line logged per HTTP request. stderr gets them all; the
/// ring only those with a status of 400 or more, since the GUI's own calls
/// and the *arrs' polls would crowd out everything else.
pub const ACCESS_TARGET: &str = "predatarr::access";

#[derive(Debug, Clone, Serialize, ToSchema)]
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
        let _ = self.tx.send(entry);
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
        self.query_window_as(min_level, q, after, before, limit, |s| std::borrow::Cow::Borrowed(s))
    }

    /// [`Self::query_window`], with `q` matched against `view` of each entry's text rather than
    /// the text itself. A reader that only sees scrubbed entries must search scrubbed text too:
    /// matched against the raw text, `q` would tell a redacted value apart one guess at a time.
    pub fn query_window_as(
        &self,
        min_level: Level,
        q: Option<&str>,
        after: Option<u64>,
        before: Option<u64>,
        limit: usize,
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

#[derive(Default)]
struct Collect {
    message: String,
    fields: serde_json::Map<String, serde_json::Value>,
}

impl Collect {
    fn put(&mut self, field: &Field, value: serde_json::Value) {
        if field.name() == "message" {
            let s = match value {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            };
            self.message = s.chars().take(MESSAGE_MAX).collect();
        } else if self.fields.len() < FIELDS_MAX {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Collect {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, serde_json::Value::String(value.chars().take(MESSAGE_MAX).collect()));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let mut s = String::new();
        let _ = write!(s, "{value:?}");
        self.put(field, serde_json::Value::String(s.chars().take(MESSAGE_MAX).collect()));
    }
}

/// Copies events into [`LogBuffer::global`].
pub struct BufferLayer;

/// A span's own fields, kept for the events logged inside it.
struct SpanFields(serde_json::Map<String, serde_json::Value>);

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for BufferLayer {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut c = Collect::default();
        attrs.record(&mut c);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(SpanFields(c.fields));
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut c = Collect::default();
        event.record(&mut c);
        if meta.target() == ACCESS_TARGET && c.fields.get("status").and_then(|s| s.as_u64()).is_some_and(|s| s < 400) {
            return;
        }
        // The event's own fields win, then the innermost span's.
        for span in ctx.event_scope(event).into_iter().flatten() {
            if let Some(SpanFields(fields)) = span.extensions().get::<SpanFields>() {
                for (k, v) in fields {
                    if c.fields.len() >= FIELDS_MAX {
                        break;
                    }
                    c.fields.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        LogBuffer::global().push(LogEntry {
            seq: 0,
            ts,
            level: meta.level().as_str().to_ascii_lowercase(),
            target: meta.target().to_owned(),
            message: c.message,
            fields: c.fields,
        });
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
        use tracing_subscriber::layer::SubscriberExt;
        tracing::subscriber::with_default(tracing_subscriber::registry().with(BufferLayer), || {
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
