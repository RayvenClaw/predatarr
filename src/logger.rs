//! The process's `tracing` subscriber: the `PREDATARR_LOG` filter, one line per event on an output,
//! and a copy for the log ring (`crate::logs`). Records of the `log` crate, which some dependencies
//! still use, take the same path.
//!
//! Nothing is locked while a field is formatted, so a slow or logging `Debug` impl blocks nobody. Spans live in shards of a
//! map, entered spans in a stack per thread; an async task's span is entered at each poll.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::io::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::{Interest, SetGlobalDefaultError};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_core::span::Current;

use crate::date::DateTime;
use crate::logs::LogBuffer;

const SHARDS: usize = 16;

/// Which levels each target logs: the directive with the longest matching target decides, and a
/// target no directive matches logs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Longest target first; an empty target matches all.
    directives: Vec<(String, LevelFilter)>,
    max: LevelFilter,
}

fn level_filter(s: &str) -> Option<LevelFilter> {
    match s.to_ascii_lowercase().as_str() {
        "off" | "0" => Some(LevelFilter::OFF),
        "error" | "1" => Some(LevelFilter::ERROR),
        "warn" | "2" => Some(LevelFilter::WARN),
        "info" | "3" => Some(LevelFilter::INFO),
        "debug" | "4" => Some(LevelFilter::DEBUG),
        "trace" | "5" => Some(LevelFilter::TRACE),
        _ => None,
    }
}

impl Filter {
    /// A comma-separated list of `level`, `target` (all its levels) and `target=level`. `None` when an
    /// entry is none of these; an empty list logs nothing.
    pub fn parse(text: &str) -> Option<Self> {
        let mut directives = Vec::new();
        for entry in text.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            directives.push(match entry.split_once('=') {
                Some((target, level)) => {
                    let level = if level.is_empty() { LevelFilter::TRACE } else { level_filter(level)? };
                    (valid_target(target)?.to_owned(), level)
                }
                None => match level_filter(entry) {
                    Some(level) => (String::new(), level),
                    None => (valid_target(entry)?.to_owned(), LevelFilter::TRACE),
                },
            });
        }
        if directives.is_empty() {
            directives.push((String::new(), LevelFilter::OFF));
        }
        Some(Self::of(directives))
    }

    /// Everything at every level.
    pub fn everything() -> Self {
        Self::of(vec![(String::new(), LevelFilter::TRACE)])
    }

    fn of(mut directives: Vec<(String, LevelFilter)>) -> Self {
        // A stable sort: of two equal targets the later wins, so it goes first.
        directives.reverse();
        directives.sort_by_key(|(target, _)| std::cmp::Reverse(target.len()));
        let max = directives.iter().map(|(_, level)| *level).max().unwrap_or(LevelFilter::OFF);
        Self { directives, max }
    }

    pub fn allows(&self, target: &str, level: Level) -> bool {
        self.directives.iter().find(|(prefix, _)| target.starts_with(prefix.as_str())).is_some_and(|(_, l)| level <= *l)
    }
}

fn valid_target(target: &str) -> Option<&str> {
    let first = target.chars().next()?;
    let valid = (first.is_alphanumeric() || "-:_".contains(first)) && !target.contains(['[', ']', '{', '}']);
    valid.then_some(target)
}

/// What a line on the output looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// One JSON object per line.
    Json,
    /// For a person at a terminal.
    Pretty,
}

/// Where lines go, and how they look.
pub struct Output {
    format: Format,
    writer: Mutex<Box<dyn Write + Send>>,
}

impl Output {
    pub fn new(format: Format, writer: impl Write + Send + 'static) -> Self {
        Self { format, writer: Mutex::new(Box::new(writer)) }
    }

    pub fn stderr(format: Format) -> Self {
        Self::new(format, std::io::stderr())
    }

    /// One write per line, so threads do not mix theirs. A full disk or a closed pipe stops the
    /// output, never the server.
    fn write(&self, line: &str) {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writer.write_all(line.as_bytes());
    }
}

/// Field values in the order they were recorded.
#[derive(Default)]
pub struct Fields(pub Vec<(&'static str, Value)>);

impl Fields {
    fn put(&mut self, field: &Field, value: Value) {
        self.0.push((field.name(), value));
    }
}

impl Visit for Fields {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, value.into());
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

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let mut text = String::new();
        let _ = write!(text, "{value:?}");
        self.put(field, Value::String(text));
    }
}

/// A live span. It holds its parent, so what an event sees stays while the event is written.
pub struct Span {
    id: u64,
    meta: &'static Metadata<'static>,
    parent: Option<Arc<Span>>,
    fields: Mutex<Vec<(&'static str, Value)>>,
    /// Handles to this span in `tracing`.
    refs: AtomicUsize,
}

impl Span {
    pub fn fields(&self) -> MutexGuard<'_, Vec<(&'static str, Value)>> {
        self.fields.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn parent(&self) -> Option<&Arc<Span>> {
        self.parent.as_ref()
    }
}

/// Span ids are unique across every [`Logger`] of the process and never 0.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ENTERED: RefCell<Vec<Arc<Span>>> = const { RefCell::new(Vec::new()) };
}

fn current() -> Option<Arc<Span>> {
    ENTERED.try_with(|stack| stack.borrow().last().cloned()).ok().flatten()
}

struct Inner {
    /// Replaced at run time by [`set_filter`]; read once per callsite while interest is cached.
    filter: RwLock<Filter>,
    output: Option<Output>,
    spans: [Mutex<HashMap<u64, Arc<Span>>>; SHARDS],
}

impl Inner {
    fn filter(&self) -> std::sync::RwLockReadGuard<'_, Filter> {
        self.filter.read().unwrap_or_else(|e| e.into_inner())
    }

    fn shard(&self, id: u64) -> MutexGuard<'_, HashMap<u64, Arc<Span>>> {
        self.spans[id as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner())
    }

    fn span(&self, id: &Id) -> Option<Arc<Span>> {
        self.shard(id.into_u64()).get(&id.into_u64()).cloned()
    }

    fn write(&self, level: Level, target: &str, fields: &[(&'static str, Value)], scope: Option<&Arc<Span>>) {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        if let Some(output) = &self.output {
            let stamp = timestamp(ts.as_secs() as i64, ts.subsec_micros());
            output.write(&match output.format {
                Format::Json => json_line(&stamp, level, target, fields, scope),
                Format::Pretty => pretty_line(&stamp, level, target, fields, scope),
            });
        }
        LogBuffer::global().record(ts.as_millis() as i64, level, target, fields, scope);
    }
}

static HANDLE: OnceLock<Logger> = OnceLock::new();
static ACTIVE: Mutex<Option<String>> = Mutex::new(None);

/// The filter text set at run time, if one was (the one from the environment otherwise).
pub fn active_filter() -> Option<String> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Why [`reload`] refused.
#[derive(Debug, PartialEq, Eq)]
pub enum ReloadError {
    /// The text is not a filter.
    Unreadable,
    /// The process has no global logger (a test binary).
    NoLogger,
}

/// Replace the filter of the process's logger, as `PREDATARR_LOG` would have set it, without a
/// restart. Callsites cache whether they are enabled, so the cache is rebuilt, and the `log`
/// crate's own maximum level follows.
pub fn reload(text: &str) -> Result<(), ReloadError> {
    let filter = Filter::parse(text).ok_or(ReloadError::Unreadable)?;
    let logger = HANDLE.get().ok_or(ReloadError::NoLogger)?;
    let max = filter.max;
    *logger.0.filter.write().unwrap_or_else(|e| e.into_inner()) = filter;
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.to_owned());
    log::set_max_level(log_level(max));
    tracing_core::callsite::rebuild_interest_cache();
    Ok(())
}

/// [`reload`] with the filter from the environment, `text`: afterwards nothing counts as set at run
/// time, so [`active_filter`] is `None` again.
pub fn restore(text: &str) -> Result<(), ReloadError> {
    reload(text)?;
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

fn log_level(max: LevelFilter) -> log::LevelFilter {
    match max {
        LevelFilter::OFF => log::LevelFilter::Off,
        LevelFilter::ERROR => log::LevelFilter::Error,
        LevelFilter::WARN => log::LevelFilter::Warn,
        LevelFilter::INFO => log::LevelFilter::Info,
        LevelFilter::DEBUG => log::LevelFilter::Debug,
        _ => log::LevelFilter::Trace,
    }
}

/// A `tracing` subscriber. Clones share one state.
#[derive(Clone)]
pub struct Logger(Arc<Inner>);

impl Logger {
    pub fn new(filter: Filter, output: Option<Output>) -> Self {
        let spans = std::array::from_fn(|_| Mutex::new(HashMap::new()));
        Self(Arc::new(Inner { filter: RwLock::new(filter), output, spans }))
    }

    /// Everything into the log ring and nowhere else.
    pub fn ring() -> Self {
        Self::new(Filter::everything(), None)
    }

    /// Makes this the process's logger, for `log` records too. Fails when one is already set.
    pub fn init(self) -> Result<(), SetGlobalDefaultError> {
        let max = self.0.filter().max;
        tracing::subscriber::set_global_default(self.clone())?;
        let _ = HANDLE.set(self.clone());
        // The `log` crate may have a logger already; a test binary can start with one.
        if log::set_logger(Box::leak(Box::new(self))).is_ok() {
            log::set_max_level(log_level(max));
        }
        Ok(())
    }
}

impl Subscriber for Logger {
    fn register_callsite(&self, meta: &'static Metadata<'static>) -> Interest {
        if self.enabled(meta) { Interest::always() } else { Interest::never() }
    }

    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        self.0.filter().allows(meta.target(), *meta.level())
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(self.0.filter().max)
    }

    fn new_span(&self, attrs: &Attributes<'_>) -> Id {
        let parent = match attrs.parent() {
            Some(id) => self.0.span(id),
            None if attrs.is_contextual() => current(),
            None => None,
        };
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let span = Span { id, meta: attrs.metadata(), parent, fields: Mutex::new(fields.0), refs: AtomicUsize::new(1) };
        self.0.shard(id).insert(id, Arc::new(span));
        Id::from_u64(id)
    }

    fn record(&self, id: &Id, values: &Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(span) = self.0.span(id) {
            span.fields().extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let scope = match event.parent() {
            Some(id) => self.0.span(id),
            None if event.is_contextual() => current(),
            None => None,
        };
        let mut fields = Fields::default();
        event.record(&mut fields);
        let meta = event.metadata();
        self.0.write(*meta.level(), meta.target(), &fields.0, scope.as_ref());
    }

    fn enter(&self, id: &Id) {
        if let Some(span) = self.0.span(id) {
            let _ = ENTERED.try_with(|stack| stack.borrow_mut().push(span));
        }
    }

    fn exit(&self, id: &Id) {
        let id = id.into_u64();
        let _ = ENTERED.try_with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(at) = stack.iter().rposition(|s| s.id == id) {
                stack.remove(at);
            }
        });
    }

    fn clone_span(&self, id: &Id) -> Id {
        if let Some(span) = self.0.span(id) {
            span.refs.fetch_add(1, Ordering::Relaxed);
        }
        id.clone()
    }

    fn try_close(&self, id: Id) -> bool {
        let key = id.into_u64();
        let mut shard = self.0.shard(key);
        let closed = shard.get(&key).is_some_and(|span| span.refs.fetch_sub(1, Ordering::AcqRel) == 1);
        if closed {
            shard.remove(&key);
        }
        closed
    }

    fn current_span(&self) -> Current {
        current().map_or_else(Current::none, |span| Current::new(Id::from_u64(span.id), span.meta))
    }
}

impl log::Log for Logger {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        self.0.filter().allows(meta.target(), tracing_level(meta.level()))
    }

    fn log(&self, record: &log::Record<'_>) {
        if log::Log::enabled(self, record.metadata()) {
            let message = vec![("message", Value::String(record.args().to_string()))];
            self.0.write(tracing_level(record.level()), record.target(), &message, current().as_ref());
        }
    }

    fn flush(&self) {}
}

fn tracing_level(level: log::Level) -> Level {
    match level {
        log::Level::Error => Level::ERROR,
        log::Level::Warn => Level::WARN,
        log::Level::Info => Level::INFO,
        log::Level::Debug => Level::DEBUG,
        log::Level::Trace => Level::TRACE,
    }
}

/// RFC 3339 in UTC with microseconds.
fn timestamp(secs: i64, micros: u32) -> String {
    DateTime::from_unix(secs)
        .map_or_else(String::new, |t| format!("{}T{:02}:{:02}:{:02}.{micros:06}Z", t.date, t.hour, t.minute, t.second))
}

/// `"key":value,` of one JSON member.
fn push_member(line: &mut String, key: &str, value: &Value) {
    let _ = write!(line, "{}:{value},", Value::from(key));
}

/// `{"timestamp":…,"level":…,<fields>,"target":…,"span":{…}}`, with `span` the innermost one.
fn json_line(
    stamp: &str,
    level: Level,
    target: &str,
    fields: &[(&'static str, Value)],
    scope: Option<&Arc<Span>>,
) -> String {
    let mut line = String::with_capacity(160);
    line.push('{');
    push_member(&mut line, "timestamp", &stamp.into());
    push_member(&mut line, "level", &level.as_str().into());
    for (key, value) in fields {
        push_member(&mut line, key, value);
    }
    push_member(&mut line, "target", &target.into());
    if let Some(span) = scope {
        line.push_str("\"span\":{");
        // Sorted, and a later value of a field replaces an earlier one, as `span.record` means.
        let fields: BTreeMap<_, _> = span.fields().iter().cloned().collect();
        for (key, value) in &fields {
            push_member(&mut line, key, value);
        }
        push_member(&mut line, "name", &span.meta.name().into());
        line.pop();
        line.push_str("},");
    }
    line.pop();
    line.push_str("}\n");
    line
}

/// Text from a field, with control characters written out: a value cannot start a forged line or
/// steer the terminal.
fn push_escaped(line: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_control() {
            let _ = write!(line, "{}", c.escape_default());
        } else {
            line.push(c);
        }
    }
}

fn push_value(line: &mut String, value: &Value) {
    match value {
        Value::String(text) => push_escaped(line, text),
        other => {
            let _ = write!(line, "{other}");
        }
    }
}

fn push_fields(line: &mut String, fields: &[(&'static str, Value)]) {
    for (at, (key, value)) in fields.iter().filter(|(key, _)| *key != "message").enumerate() {
        if at > 0 {
            line.push(' ');
        }
        line.push_str(key);
        line.push('=');
        push_value(line, value);
    }
}

fn push_scope(line: &mut String, span: &Span) {
    if let Some(parent) = &span.parent {
        push_scope(line, parent);
        line.push(':');
    }
    line.push_str(span.meta.name());
    let fields = span.fields();
    if !fields.is_empty() {
        line.push('{');
        push_fields(line, &fields);
        line.push('}');
    }
}

/// `<time> <level> <spans>: <target>: <message> <fields>`.
fn pretty_line(
    stamp: &str,
    level: Level,
    target: &str,
    fields: &[(&'static str, Value)],
    scope: Option<&Arc<Span>>,
) -> String {
    let mut line = String::with_capacity(120);
    let _ = write!(line, "{stamp} {:>5} ", level.as_str());
    if let Some(span) = scope {
        push_scope(&mut line, span);
        line.push_str(": ");
    }
    line.push_str(target);
    line.push_str(": ");
    let message = fields.iter().find(|(key, _)| *key == "message");
    if let Some((_, value)) = message {
        push_value(&mut line, value);
    }
    if fields.len() > usize::from(message.is_some()) {
        if message.is_some() {
            line.push(' ');
        }
        push_fields(&mut line, fields);
    }
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Capture {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    fn logger(format: Format, filter: &str) -> (Logger, Capture) {
        let capture = Capture::default();
        (Logger::new(Filter::parse(filter).unwrap(), Some(Output::new(format, capture.clone()))), capture)
    }

    #[test]
    fn a_filter_reads_levels_and_targets() {
        let f = Filter::parse("warn,predatarr=debug, predatarr::http=off ,sqlx").unwrap();
        assert!(f.allows("hyper", Level::WARN));
        assert!(!f.allows("hyper", Level::INFO));
        assert!(f.allows("predatarr::hunt", Level::DEBUG));
        assert!(!f.allows("predatarr::hunt", Level::TRACE));
        assert!(!f.allows("predatarr::http::mod", Level::ERROR), "the longest target decides");
        assert!(f.allows("sqlx::query", Level::TRACE), "a target alone means all its levels");
        assert_eq!(f.max, LevelFilter::TRACE);
    }

    #[test]
    fn a_target_no_directive_matches_logs_nothing() {
        let f = Filter::parse("predatarr=info").unwrap();
        assert!(!f.allows("hyper", Level::ERROR));
    }

    #[test]
    fn filter_edge_cases() {
        assert_eq!(Filter::parse("").unwrap(), Filter::parse("off").unwrap());
        assert_eq!(Filter::parse(" , ").unwrap(), Filter::parse("off").unwrap());
        assert_eq!(Filter::parse(" info ").unwrap(), Filter::parse("info").unwrap());
        assert_eq!(Filter::parse("INFO").unwrap(), Filter::parse("info").unwrap());
        assert_eq!(Filter::parse("3").unwrap(), Filter::parse("info").unwrap());
        assert_eq!(Filter::parse("a=").unwrap(), Filter::parse("a=trace").unwrap());
        assert!(Filter::parse("info,warn").unwrap().allows("x", Level::WARN));
        assert!(!Filter::parse("info,warn").unwrap().allows("x", Level::INFO), "the later of two equal targets wins");
        for bad in ["a=loud", "[span]=info", "a[b]=info", "a{b=1}=info", "=info", "!x"] {
            assert!(Filter::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn json_lines_keep_their_shape() {
        let (logger, out) = logger(Format::Json, "trace");
        tracing::subscriber::with_default(logger, || {
            let span = tracing::info_span!("request", method = "GET", path = %"/x");
            let _in = span.enter();
            tracing::warn!(status = 503u16, ok = false, error = %"down", "went \"wrong\"");
        });
        let text = out.text();
        assert_eq!(text.lines().count(), 1);
        let line: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(line["level"], "WARN");
        assert_eq!(line["message"], "went \"wrong\"");
        assert_eq!(line["status"], 503);
        assert_eq!(line["ok"], false);
        assert_eq!(line["error"], "down");
        assert_eq!(line["target"], "predatarr::logger::tests");
        assert_eq!(line["span"], serde_json::json!({ "method": "GET", "path": "/x", "name": "request" }));
        let stamp = line["timestamp"].as_str().unwrap();
        assert!(stamp.ends_with('Z') && stamp.len() == 27, "{stamp}");
        assert!(crate::date::parse_rfc3339(stamp).is_some());
        assert!(text.starts_with("{\"timestamp\":"), "{text}");
    }

    #[test]
    fn a_line_breaks_only_at_its_end() {
        for format in [Format::Json, Format::Pretty] {
            let (logger, out) = logger(format, "trace");
            tracing::subscriber::with_default(logger, || {
                tracing::error!(field = "a\nb\x1b[31m", "one\r\ntwo");
            });
            let text = out.text();
            assert_eq!(text.lines().count(), 1, "{text}");
            assert!(!text.contains('\x1b'), "{text}");
        }
    }

    #[test]
    fn pretty_lines_read_like_a_log() {
        let (logger, out) = logger(Format::Pretty, "trace");
        tracing::subscriber::with_default(logger, || {
            let outer = tracing::info_span!("hunt", id = 7);
            let _outer = outer.enter();
            let inner = tracing::info_span!("sync");
            let _inner = inner.enter();
            tracing::info!(count = 3, "done");
        });
        let text = out.text();
        assert!(text.ends_with(" INFO hunt{id=7}:sync: predatarr::logger::tests: done count=3\n"), "{text}");
    }

    #[test]
    fn events_see_only_the_spans_they_are_in() {
        let (logger, out) = logger(Format::Json, "trace");
        tracing::subscriber::with_default(logger, || {
            let span = tracing::info_span!("a", n = 1);
            let id = span.id();
            tracing::info!("outside");
            span.in_scope(|| tracing::info!("inside"));
            tracing::info!(parent: id, "explicit");
            tracing::info!(parent: None, "root");
            let _in = span.enter();
            tracing::info!(parent: None, "still root");
        });
        let lines: Vec<Value> = out.text().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let spanned: Vec<_> = lines.iter().map(|l| l.get("span").is_some()).collect();
        assert_eq!(spanned, [false, true, true, false, false]);
    }

    #[test]
    fn a_field_recorded_later_replaces_the_empty_one() {
        let (logger, out) = logger(Format::Json, "trace");
        tracing::subscriber::with_default(logger, || {
            let span = tracing::info_span!("a", state = tracing::field::Empty, n = 1);
            span.record("state", "ready");
            span.record("n", 2);
            span.in_scope(|| tracing::info!("x"));
        });
        let line: Value = serde_json::from_str(out.text().trim_end()).unwrap();
        assert_eq!(line["span"], serde_json::json!({ "state": "ready", "n": 2, "name": "a" }));
    }

    #[test]
    fn a_closed_span_leaves_nothing_behind() {
        let logger = Logger::ring();
        let inner = logger.0.clone();
        tracing::subscriber::with_default(logger, || {
            for _ in 0..1000 {
                let span = tracing::info_span!("a");
                let copy = span.clone();
                let _in = span.enter();
                drop(copy);
            }
        });
        assert!(inner.spans.iter().all(|shard| shard.lock().unwrap().is_empty()));
        assert!(current().is_none(), "the stack is empty again");
    }

    #[test]
    fn a_span_outlives_its_handles_while_a_child_needs_it() {
        let (logger, out) = logger(Format::Pretty, "trace");
        tracing::subscriber::with_default(logger, || {
            let parent = tracing::info_span!("parent");
            let child = tracing::info_span!(parent: &parent, "child");
            drop(parent);
            child.in_scope(|| tracing::info!("x"));
        });
        assert!(out.text().contains("parent:child: "), "{}", out.text());
    }

    #[test]
    fn an_exit_out_of_order_takes_the_right_span() {
        let (logger, out) = logger(Format::Pretty, "trace");
        tracing::subscriber::with_default(logger, || {
            let (a, b) = (tracing::info_span!("a"), tracing::info_span!("b"));
            let in_a = a.enter();
            let in_b = b.enter();
            drop(in_a);
            tracing::info!("x");
            drop(in_b);
        });
        assert!(out.text().contains(" b: "), "{}", out.text());
    }

    #[tokio::test]
    async fn an_async_span_follows_its_task_across_threads() {
        use tracing::Instrument;
        let (logger, out) = logger(Format::Json, "trace");
        let _default = tracing::subscriber::set_default(logger);
        let span = tracing::info_span!("task", n = 1);
        async {
            tokio::task::yield_now().await;
            tracing::info!("resumed");
        }
        .instrument(span)
        .await;
        tracing::info!("after");
        let lines: Vec<Value> = out.text().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["span"]["n"], 1);
        assert!(lines[1].get("span").is_none());
    }

    #[test]
    fn a_debug_impl_that_logs_does_not_hang() {
        struct Noisy;
        impl fmt::Debug for Noisy {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                tracing::warn!("from inside");
                f.write_str("noisy")
            }
        }
        let (logger, out) = logger(Format::Json, "trace");
        tracing::subscriber::with_default(logger, || {
            let span = tracing::info_span!("a", v = ?Noisy);
            span.in_scope(|| tracing::error!(v = ?Noisy, "outer"));
        });
        // `tracing` drops an event raised inside a subscriber call; what matters is that nothing hangs.
        assert_eq!(out.text().lines().count(), 1);
    }

    #[test]
    fn a_failing_output_stops_nothing() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("closed"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let logger = Logger::new(Filter::everything(), Some(Output::new(Format::Json, Broken)));
        tracing::subscriber::with_default(logger, || tracing::error!("into the void"));
    }

    #[test]
    fn a_filtered_event_is_not_written() {
        let (logger, out) = logger(Format::Json, "predatarr=warn");
        tracing::subscriber::with_default(logger, || {
            tracing::info!("no");
            tracing::warn!("yes");
            tracing::error!(target: "other", "no");
        });
        assert_eq!(out.text().lines().count(), 1);
    }

    #[test]
    fn log_records_become_lines_with_the_current_span() {
        let (logger, out) = logger(Format::Json, "info");
        let record = |level, text: &str| {
            log::Log::log(
                &logger,
                &log::Record::builder().level(level).target("dep").args(format_args!("{text}")).build(),
            );
        };
        record(log::Level::Warn, "kept");
        record(log::Level::Debug, "dropped");
        let line: Value = serde_json::from_str(out.text().trim_end()).unwrap();
        assert_eq!((line["level"].as_str(), line["message"].as_str()), (Some("WARN"), Some("kept")));
        assert_eq!(line["target"], "dep");
    }
}
