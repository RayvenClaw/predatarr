//! The in-memory log ring buffer behind the Logs page (SPEC §7.1: 10 000
//! entries). A `tracing` layer copies every event that passes the log filter.
//! predatarr never logs secrets, so nothing here needs scrubbing.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use utoipa::ToSchema;

pub const CAPACITY: usize = 10_000;
const MESSAGE_MAX: usize = 2000;
const FIELDS_MAX: usize = 32;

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
        entry.seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back(entry.clone());
        drop(entries);
        let _ = self.tx.send(entry);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.tx.subscribe()
    }

    /// Newest last. `min_level` filters by severity, `q` by substring
    /// (message, target or fields), `after` returns only newer entries.
    pub fn query(&self, min_level: Level, q: Option<&str>, after: Option<u64>, limit: usize) -> Vec<LogEntry> {
        let q = q.map(str::to_lowercase);
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<LogEntry> = entries
            .iter()
            .rev()
            .filter(|e| after.is_none_or(|a| e.seq > a))
            .filter(|e| level_of(&e.level) <= min_level)
            .filter(|e| {
                q.as_deref().is_none_or(|q| {
                    e.message.to_lowercase().contains(q)
                        || e.target.to_lowercase().contains(q)
                        || serde_json::Value::Object(e.fields.clone()).to_string().to_lowercase().contains(q)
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

impl<S: Subscriber> Layer<S> for BufferLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut c = Collect::default();
        event.record(&mut c);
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
}
