//! `/api/v1/ai`: a read-only view of the whole installation for an AI agent that debugs it
//! (docs/specs/ai-api.md).
//!
//! Keys come from the admin (`/api-keys` sibling `/ai-keys`) and open nothing else: this router
//! has its own authentication (`require_ai_key`), answers GET and HEAD only, and every JSON answer
//! goes through [`scrub`] on the way out, so a key or password that slipped into a log line or an
//! upstream error text still never leaves. The handlers are the GUI's own read handlers, so the
//! agent sees exactly what the admin sees, minus every stored credential (those are never returned
//! by any handler: only `api_key_set`-style flags).

use std::borrow::Cow;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;
use serde_json::{Value, json};

use super::hunts::LogQuery;
use super::{discover, history, hunts, indexers, instances, items, keys, outcomes, queue, system, targets, titles};
use crate::config::{AuthMode, Config, LogFormat, SecretSource, TlsMode};
use crate::http::auth::{Principal, require_ai_key};
use crate::http::{ApiError, AppState};
use crate::logs::{LogBuffer, parse_level};

const BASE: &str = "/api/v1/ai";
const REDACTED: &str = "[redacted]";
/// The largest answer that is rewritten; the handlers' own limits keep real ones far below.
const SCRUB_MAX_BYTES: usize = 32 * 1024 * 1024;
const RECENT_PROBLEM_LOGS: usize = 50;

/// Every endpoint, for `GET /api/v1/ai`. The tests fetch each one, so this list can't rot.
const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("/overview", "", "Start here: health summary, detected problems, config, instances, indexers, recent warnings."),
    ("/config", "", "Runtime configuration (environment) with every secret left out."),
    ("/database", "", "SQLite size, row count per table, applied migrations."),
    (
        "/logs",
        "level=error|warn|info|debug|trace, q=<text>, after=<seq>, limit=1-1000",
        "In-memory log ring (10 000 newest entries since the last restart). Secrets scrubbed.",
    ),
    ("/audit", "before=<id>, limit=1-500", "Audit log: logins, key, instance, target and settings changes."),
    ("/system/status", "", "Version, uptime, database size."),
    ("/instances", "", "Radarr/Sonarr connections: settings, sync and hunt state, schedule, Bazarr link."),
    ("/instances/{id}", "", "One instance."),
    (
        "/instances/{id}/preflight",
        "",
        "Live check of the instance's quality profiles and custom formats against the targets.",
    ),
    ("/instances/{id}/tags", "", "Tags in the instance (live read from the *arr)."),
    ("/instances/{id}/assignments", "", "Which language target applies to which tag."),
    ("/instances/{id}/bazarr", "", "The Bazarr connection of the instance."),
    ("/instances/{id}/indexers", "", "Indexer links of the instance: sync state and errors."),
    ("/instances/{id}/indexer-sync", "", "Indexer sync settings and the last sync result."),
    ("/instances/{id}/webhook", "", "The *arr webhook: level, entry state, last call (never the secret)."),
    ("/instances/{id}/formats", "", "Language custom formats: the plan, read live from the *arr; nothing is written."),
    (
        "/instances/{id}/health",
        "",
        "The *arr's own health checks, what each breaks for predatarr, and the search gate.",
    ),
    ("/instances/{id}/proxy-key", "", "Whether the instance has a proxy key, when it was rotated and last used."),
    (
        "/instances/{id}/release-filter",
        "days=1-90",
        "Release filter: removed and unsure counts per day, recent removals, conditions it cannot judge, broken formats.",
    ),
    ("/targets", "", "Language targets (what a good release means)."),
    ("/targets/{id}", "", "One target."),
    ("/indexers", "", "Indexers behind the proxy: state, errors, budgets, capabilities, links."),
    ("/indexers/{id}", "", "One indexer."),
    ("/indexers/{id}/usage", "days=<n>", "Queries and grabs per day."),
    (
        "/indexers/stats",
        "days=1-365 | hours=1-168",
        "Latency, error and call statistics per indexer, and its estimated 24-hour limits.",
    ),
    (
        "/indexers/answers",
        "hours=1-720, instance=<id>, indexer=<id>",
        "predatarr's answers to the *arr per hour: cache hits, indexer answers, stale, errors, answer times.",
    ),
    (
        "/indexers/requests",
        "indexer, instance, kind, source, origin, release=<title text>, before, limit=1-500",
        "The request log: each query, grab and RSS prefetch, newest first, with its answer's origin and time; arr_request_id links to what the *arr got.",
    ),
    (
        "/indexers/requests/arr/{id}",
        "",
        "What one *arr request got: each indexer's answer, indexers left out and why, every release (sent, renamed, filtered out by which rule and profile).",
    ),
    ("/cache", "", "Search cache statistics."),
    (
        "/items",
        "instance, status, kind, media, quality, audio_has, ..., limit, cursor (see /api/v1/openapi.json)",
        "Library items with their findings.",
    ),
    ("/items/facets", "same filters as /items", "Counts per filter value."),
    ("/items/{id}", "", "One item with files, findings and hunt history."),
    ("/stats", "", "Findings per instance."),
    ("/stats/history", "days=1-365 | hours=1-168, instance", "Findings, hunts and imports over time."),
    ("/stats/outcomes", "see /api/v1/openapi.json", "What hunts achieved."),
    ("/hunts", "instance, item, state, before, limit=1-200", "Search and rescan commands predatarr sent."),
    ("/queue/actions", "see /api/v1/openapi.json", "What queue automation proposed or did."),
    ("/queue/entries", "see /api/v1/openapi.json", "The *arr download queues as predatarr classified them."),
    ("/discovery/settings", "", "Upcoming-anime discovery settings."),
    ("/discovery/status", "", "Discovery run state, source health, counters."),
    ("/discovery/rules", "", "Discovery rules."),
    ("/discovery/rules/{id}", "", "One rule."),
    ("/discovery/candidates", "see /api/v1/openapi.json", "Discovered candidates and decisions."),
    ("/discovery/candidates/{id}", "", "One candidate."),
    ("/titles", "see /api/v1/openapi.json", "Local language titles (aliases)."),
    ("/titles/{id}", "", "One title with its aliases."),
    ("/titles/sources", "", "Title sources and their state."),
    ("/titles/stats", "see /api/v1/openapi.json", "Release-title matching statistics."),
    ("/titles/renames", "see /api/v1/openapi.json", "Release renames the proxy did or would do."),
    ("/api-keys", "", "API keys (names and use only)."),
    ("/ai-keys", "", "AI keys (names and use only)."),
    ("/sessions", "", "Signed-in browser sessions (no tokens)."),
];

pub fn router(state: AppState) -> Router<AppState> {
    let r = Router::new()
        .route(BASE, get(index))
        .route(&format!("{BASE}/"), get(index))
        .route(&format!("{BASE}/overview"), get(overview))
        .route(&format!("{BASE}/config"), get(config_view))
        .route(&format!("{BASE}/database"), get(database))
        .route(&format!("{BASE}/logs"), get(logs))
        .route(&format!("{BASE}/audit"), get(keys::list_audit))
        .route(&format!("{BASE}/system/status"), get(system::status))
        .route(&format!("{BASE}/instances"), get(instances::list_instances))
        .route(&format!("{BASE}/instances/{{id}}"), get(instances::get_instance))
        .route(&format!("{BASE}/instances/{{id}}/preflight"), get(instances::instance_preflight))
        .route(&format!("{BASE}/instances/{{id}}/tags"), get(instances::instance_tags))
        .route(&format!("{BASE}/instances/{{id}}/assignments"), get(instances::get_assignments))
        .route(&format!("{BASE}/instances/{{id}}/bazarr"), get(super::bazarr::get_bazarr))
        .route(&format!("{BASE}/instances/{{id}}/indexers"), get(indexers::list_links))
        .route(&format!("{BASE}/instances/{{id}}/indexer-sync"), get(indexers::get_sync_settings))
        .route(&format!("{BASE}/instances/{{id}}/webhook"), get(super::webhook::get_webhook))
        .route(&format!("{BASE}/instances/{{id}}/formats"), get(super::formats::get_formats))
        .route(&format!("{BASE}/instances/{{id}}/health"), get(super::health::instance_health))
        .route(&format!("{BASE}/instances/{{id}}/proxy-key"), get(indexers::proxy_key_status))
        .route(&format!("{BASE}/instances/{{id}}/release-filter"), get(super::filter::filter_report))
        .route(&format!("{BASE}/targets"), get(targets::list_targets))
        .route(&format!("{BASE}/targets/{{id}}"), get(targets::get_target))
        .route(&format!("{BASE}/indexers"), get(indexers::list_indexers))
        .route(&format!("{BASE}/indexers/stats"), get(indexers::indexer_stats))
        .route(&format!("{BASE}/indexers/answers"), get(indexers::indexer_answers))
        .route(&format!("{BASE}/indexers/requests"), get(indexers::indexer_requests))
        .route(&format!("{BASE}/indexers/requests/arr/{{id}}"), get(indexers::arr_request))
        .route(&format!("{BASE}/indexers/{{id}}"), get(indexers::get_indexer))
        .route(&format!("{BASE}/indexers/{{id}}/usage"), get(indexers::indexer_usage))
        .route(&format!("{BASE}/cache"), get(indexers::cache_stats))
        .route(&format!("{BASE}/items"), get(items::list_items))
        .route(&format!("{BASE}/items/facets"), get(items::item_facets))
        .route(&format!("{BASE}/items/{{id}}"), get(items::get_item))
        .route(&format!("{BASE}/stats"), get(items::stats))
        .route(&format!("{BASE}/stats/history"), get(history::history))
        .route(&format!("{BASE}/stats/outcomes"), get(outcomes::outcomes))
        .route(&format!("{BASE}/hunts"), get(hunts::list_hunts))
        .route(&format!("{BASE}/queue/actions"), get(queue::list_actions))
        .route(&format!("{BASE}/queue/entries"), get(queue::list_entries))
        .route(&format!("{BASE}/discovery/settings"), get(discover::get_settings))
        .route(&format!("{BASE}/discovery/status"), get(discover::status))
        .route(&format!("{BASE}/discovery/rules"), get(discover::list_rules))
        .route(&format!("{BASE}/discovery/rules/{{id}}"), get(discover::get_rule))
        .route(&format!("{BASE}/discovery/candidates"), get(discover::list_candidates))
        .route(&format!("{BASE}/discovery/candidates/{{id}}"), get(discover::get_candidate))
        .route(&format!("{BASE}/titles"), get(titles::list_titles))
        .route(&format!("{BASE}/titles/sources"), get(titles::title_sources))
        .route(&format!("{BASE}/titles/stats"), get(titles::title_stats))
        .route(&format!("{BASE}/titles/renames"), get(titles::title_renames))
        .route(&format!("{BASE}/titles/{{id}}"), get(titles::get_title))
        .route(&format!("{BASE}/api-keys"), get(keys::list_api_keys))
        .route(&format!("{BASE}/ai-keys"), get(keys::list_ai_keys))
        .route(&format!("{BASE}/sessions"), get(keys::list_sessions))
        // Unknown paths answer 404 to a valid key (and 401 to anyone else, via the layer).
        .route(&format!("{BASE}/{{*rest}}"), get(|| async { ApiError::NOT_FOUND }));
    // Outermost layer runs first: authenticate, then scrub what the handler answers.
    r.layer(from_fn(scrub_json)).layer(from_fn_with_state(state, require_ai_key))
}

// ---- scrubbing ------------------------------------------------------------------------------

/// Names whose value is a credential, wherever they appear in text (`name=value`, `name: value`,
/// `"name":"value"`). `key` only counts inside a query string.
const SECRET_NAMES: &[&str] = &[
    "x-api-key",
    "api_key",
    "api-key",
    "apikey",
    "access_token",
    "token",
    "password",
    "passwd",
    "secret",
    "authorization",
];

/// Object keys whose string value is always replaced.
fn secret_field(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["api_key", "apikey", "password", "passwd", "secret", "token", "authorization"].iter().any(|s| n.contains(s))
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn value_end(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'&' | b',' | b';' | b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b'}')
}

/// Length of a predatarr key (`pdt_…`, `pdai_…`) or a bare 32-character hex string (an *arr key)
/// starting at `i`, if one does.
fn key_token_len(s: &str, i: usize) -> Option<usize> {
    let b = s.as_bytes();
    if i > 0 && is_word(b[i - 1]) {
        return None;
    }
    let rest = &s[i..];
    let run = rest.bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_').count();
    if (rest.starts_with("pdt_") || rest.starts_with("pdai_")) && run > 8 {
        return Some(run);
    }
    (run == 32 && rest.as_bytes()[..32].iter().all(u8::is_ascii_hexdigit)).then_some(run)
}

/// `(length of "name" plus separator, length of the value)` for a secret `name=value` at `i`.
fn param_len(s: &str, i: usize) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let prev = i.checked_sub(1).map(|p| b[p]);
    if prev.is_some_and(is_word) {
        return None;
    }
    let rest = &s[i..];
    let lower: String = rest.chars().take(16).collect::<String>().to_ascii_lowercase();
    let name_len = if prev.is_some_and(|p| p == b'?' || p == b'&') && lower.starts_with("key") {
        3
    } else if lower.starts_with("bearer ") {
        7
    } else {
        SECRET_NAMES.iter().find(|n| lower.starts_with(**n)).map(|n| n.len())?
    };
    let rb = rest.as_bytes();
    let mut at = name_len;
    // A bare `Bearer <token>` has its value right after the space.
    if !lower.starts_with("bearer ") {
        if rb.get(at) == Some(&b'"') {
            at += 1;
        }
        if !matches!(rb.get(at), Some(b'=') | Some(b':')) {
            return None;
        }
        at += 1;
        while matches!(rb.get(at), Some(b' ') | Some(b'"') | Some(b'\'')) {
            at += 1;
        }
        // `Authorization: Bearer <token>`: the token is the value, not the scheme.
        if rest.get(at..at + 7).is_some_and(|w| w.eq_ignore_ascii_case("bearer ")) {
            at += 7;
        }
    }
    let value = rb[at..].iter().take_while(|c| !value_end(**c)).count();
    (value > 0).then_some((at, value))
}

/// `s` with credentials replaced by `[redacted]`: predatarr keys, *arr-style 32-hex keys, secret
/// query parameters and header values, bearer tokens and `user:pass@` in URLs.
pub(crate) fn scrub(s: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i < s.len() {
        let hit = if let Some(n) = key_token_len(s, i) {
            Some((i, i + n))
        } else if let Some((name, value)) = param_len(s, i) {
            Some((i + name, i + name + value))
        } else if s[i..].starts_with("://") {
            let auth = &s[i + 3..];
            let end = auth.find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace()).unwrap_or(auth.len());
            auth[..end].rfind('@').map(|at| (i + 3, i + 3 + at))
        } else {
            None
        };
        match hit {
            Some((from, to)) => {
                out.push_str(&s[copied..from]);
                out.push_str(REDACTED);
                copied = to;
                i = to;
            }
            None => i += s[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    Cow::Owned(out)
}

fn scrub_value(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Cow::Owned(clean) = scrub(s) {
                *s = clean;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(scrub_value),
        Value::Object(o) => {
            for (k, v) in o.iter_mut() {
                match v {
                    Value::String(_) if secret_field(k) => *v = Value::String(REDACTED.to_owned()),
                    _ => scrub_value(v),
                }
            }
        }
        _ => {}
    }
}

async fn scrub_json(req: Request, next: Next) -> Result<Response, ApiError> {
    let resp = next.run(req).await;
    let json = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|m| m.starts_with("application/json"));
    if !json {
        return Ok(resp);
    }
    let (mut parts, body) = resp.into_parts();
    let bytes = axum::body::to_bytes(body, SCRUB_MAX_BYTES).await.map_err(ApiError::internal)?;
    // Fail closed: an answer that is not valid JSON is not passed on unscrubbed.
    let mut value: Value = serde_json::from_slice(&bytes).map_err(ApiError::internal)?;
    scrub_value(&mut value);
    let body = serde_json::to_vec(&value).map_err(ApiError::internal)?;
    parts.headers.remove(CONTENT_LENGTH);
    Ok(Response::from_parts(parts, Body::from(body)))
}

// ---- endpoints of its own -------------------------------------------------------------------

async fn index(principal: Principal) -> Json<Value> {
    let endpoints: Vec<Value> = ENDPOINTS
        .iter()
        .map(|(path, query, what)| json!({ "path": format!("{BASE}{path}"), "query": query, "description": what }))
        .collect();
    let key = match principal {
        Principal::Ai { id, name } => json!({ "id": id, "name": name }),
        _ => Value::Null,
    };
    Json(json!({
        "name": "predatarr AI API",
        "version": env!("CARGO_PKG_VERSION"),
        "read_only": true,
        "key": key,
        "auth": "Authorization: Bearer <ai key>  (or X-Api-Key: <ai key>). Create keys in Settings, AI keys.",
        "notes": [
            "Every endpoint is GET. Nothing here changes state, except that /instances/{id}/preflight and /tags read live from the *arr.",
            "Stored credentials (*arr, Bazarr and indexer API keys, outbound proxy URLs, passwords, session tokens) are never returned; only `*_set` flags. Anything that looks like a credential in a log line or error text is replaced by [redacted].",
            "Timestamps are Unix seconds, except log `ts` (Unix milliseconds).",
            "Logs live in memory (10 000 entries, lost on restart); successful requests are not logged.",
            "Full schemas of the shared endpoints: GET /api/v1/openapi.json with a regular credential, or the GUI's types.",
        ],
        "endpoints": endpoints,
    }))
}

#[derive(Serialize)]
struct Problem {
    /// `error` (something is broken) or `warn` (degraded or paused).
    severity: &'static str,
    scope: String,
    message: String,
    /// Where to look next.
    see: String,
}

fn problem(severity: &'static str, scope: String, message: String, see: String) -> Problem {
    Problem { severity, scope, message, see }
}

fn as_json<T: Serialize>(v: &T) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(ApiError::internal)
}

/// Everything at a glance, plus what looks wrong.
async fn overview(State(st): State<AppState>, principal: Principal) -> Result<Json<Value>, ApiError> {
    let now = crate::now();
    let status = system::status(State(st.clone()), principal.clone()).await?.0;
    let insts = instances::list_instances(State(st.clone()), principal.clone()).await?.0;
    let ixs = indexers::list_indexers(State(st.clone()), principal.clone()).await?.0;
    let stats = items::stats(State(st.clone()), principal.clone()).await?.0;
    let discovery = discover::status(State(st.clone()), principal.clone()).await?.0;
    let discovery_settings = discover::get_settings(State(st.clone()), principal).await?.0;

    let mut problems = Vec::new();
    for i in &insts {
        let scope = format!("instance {} ({})", i.name, i.id);
        let see = format!("{BASE}/instances/{}", i.id);
        if let Some(reason) = &i.paused_reason {
            problems.push(problem("warn", scope.clone(), format!("Paused: {reason}"), see.clone()));
        }
        if i.enabled && i.last_sync.ok == Some(false) {
            let why = i.last_sync.error.as_deref().unwrap_or("unknown error");
            problems.push(problem("error", scope.clone(), format!("The last sync failed: {why}"), see.clone()));
        }
        if i.enabled && i.last_sync.at.is_none() {
            problems.push(problem("warn", scope.clone(), "Never synced.".into(), see.clone()));
        }
        if i.hunt.consecutive_failures > 0 {
            let err = i.hunt.last_cycle_error.as_deref().unwrap_or("unknown error");
            let n = i.hunt.consecutive_failures;
            problems.push(problem(
                "error",
                scope.clone(),
                format!("{n} hunt cycle(s) failed in a row: {err}"),
                see.clone(),
            ));
        }
        if i.settings.hunting_enabled && !i.hunt.schedule_open {
            problems.push(problem(
                "warn",
                scope.clone(),
                "Hunting is on but the schedule window is closed.".into(),
                see.clone(),
            ));
        }
        if let Some(hook) = crate::db::webhook::get(&st.db, i.id).await?.filter(|h| h.level == "on") {
            let hook_see = format!("{BASE}/instances/{}/webhook", i.id);
            if let Some(err) = &hook.last_sync_error {
                problems.push(problem("error", scope.clone(), format!("The webhook sync failed: {err}"), hook_see));
            } else if st.webhooks.address(i.id).await?.is_none() {
                problems.push(problem(
                    "warn",
                    scope.clone(),
                    "The webhook is on but has no address to call.".into(),
                    hook_see,
                ));
            }
        }
        let (checks, _) = crate::arrcfg::stored_health(st.hunt.deps(), i.id).await.map_err(|_| ApiError::INTERNAL)?;
        for c in checks.iter().filter(|c| c.kind != "notice") {
            let sev = if c.kind == "error" { "error" } else { "warn" };
            let app = if i.kind == crate::arr::ArrKind::Radarr { "Radarr" } else { "Sonarr" };
            problems.push(problem(
                sev,
                scope.clone(),
                format!("{app} health: {}: {}", c.source, c.message),
                format!("{BASE}/instances/{}/health", i.id),
            ));
        }
        if let Some(hunt) = &i.hunt.outstanding
            && let Some(at) = hunt.dispatched_at
            && now - at > i64::from(i.settings.import_timeout)
        {
            problems.push(problem(
                "warn",
                scope.clone(),
                format!("Hunt {} has waited over the import timeout.", hunt.id),
                see,
            ));
        }
    }
    for x in &ixs {
        let scope = format!("indexer {} ({})", x.name, x.id);
        let see = format!("{BASE}/indexers/{}", x.id);
        if x.enabled && x.state != "ok" {
            let why = x.last_error.as_deref().unwrap_or("no error recorded");
            let sev = if x.state == "disabled" { "error" } else { "warn" };
            problems.push(problem(
                sev,
                scope.clone(),
                format!("State {}: {why} ({} failures)", x.state, x.failures),
                see.clone(),
            ));
        }
        if x.queries_per_day.is_some_and(|q| x.queries_today >= q) {
            problems.push(problem("warn", scope.clone(), "Daily query budget used up.".into(), see.clone()));
        }
        if x.grabs_per_day.is_some_and(|g| x.grabs_today >= g) {
            problems.push(problem("warn", scope.clone(), "Daily grab budget used up.".into(), see.clone()));
        }
        for l in &x.links {
            if let Some(err) = &l.last_sync_error {
                problems.push(problem(
                    "error",
                    format!("{scope}, instance {}", l.instance_id),
                    format!("Sync to the *arr failed: {err}"),
                    format!("{BASE}/instances/{}/indexers", l.instance_id),
                ));
            }
        }
    }
    let warnings = LogBuffer::global().query(tracing::Level::WARN, None, None, RECENT_PROBLEM_LOGS);
    Ok(Json(json!({
        "generated_at": now,
        "version": status.version,
        "uptime_seconds": status.uptime_seconds,
        "db_size_bytes": status.db_size_bytes,
        "problems": as_json(&problems)?,
        "config": as_json(&ConfigView::of(&st.cfg))?,
        "instances": as_json(&insts)?,
        "stats": as_json(&stats)?,
        "indexers": as_json(&ixs)?,
        "discovery": { "settings": as_json(&discovery_settings)?, "status": as_json(&discovery)? },
        "recent_warnings": as_json(&warnings)?,
    })))
}

#[derive(Serialize)]
struct ConfigView {
    bind: String,
    data_dir: String,
    auth_mode: &'static str,
    admin_user: String,
    admin_password_set: bool,
    /// Where the encryption key comes from; the key itself is never shown.
    encryption_key_source: &'static str,
    trusted_proxies: Vec<String>,
    proxy_user_header: String,
    public_origin: Option<String>,
    base_path: String,
    tls: &'static str,
    tls_hosts: Vec<String>,
    plain_http_enabled: bool,
    plain_http_nets: Vec<String>,
    extra_ca_file: Option<String>,
    log_filter: String,
    log_format: &'static str,
    contact_set: bool,
}

impl ConfigView {
    fn of(c: &Config) -> Self {
        Self {
            bind: c.bind.to_string(),
            data_dir: c.data_dir.display().to_string(),
            auth_mode: match c.auth_mode {
                AuthMode::Local => "local",
                AuthMode::Proxy => "proxy",
            },
            admin_user: c.admin_user.clone(),
            admin_password_set: c.admin_password.is_some(),
            encryption_key_source: match c.secret_key {
                SecretSource::File(_) => "file",
                SecretSource::Inline(_) => "inline",
            },
            trusted_proxies: c.trusted_proxies.iter().map(ToString::to_string).collect(),
            proxy_user_header: c.proxy_user_header.to_string(),
            public_origin: c.public_origin.clone(),
            base_path: c.base_path.clone(),
            tls: match c.tls {
                TlsMode::Off => "off",
                TlsMode::Auto { .. } => "auto",
                TlsMode::Files(_) => "files",
            },
            tls_hosts: match &c.tls {
                TlsMode::Auto { hosts } => hosts.clone(),
                _ => vec![],
            },
            plain_http_enabled: c.plain_http.enabled,
            plain_http_nets: c.plain_http.nets.iter().map(ToString::to_string).collect(),
            extra_ca_file: c.extra_ca_file.as_ref().map(|p| p.display().to_string()),
            log_filter: c.log_filter.clone(),
            log_format: match c.log_format {
                LogFormat::Json => "json",
                LogFormat::Pretty => "pretty",
            },
            contact_set: c.contact.is_some(),
        }
    }
}

async fn config_view(State(st): State<AppState>) -> Json<ConfigView> {
    Json(ConfigView::of(&st.cfg))
}

#[derive(Serialize)]
struct TableCount {
    table: String,
    rows: i64,
}

#[derive(Serialize)]
struct MigrationInfo {
    version: i64,
    description: String,
    success: bool,
    installed_on: String,
}

async fn database(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let (pages, page_size, free, journal): (i64, i64, i64, String) = sqlx::query_as(
        "SELECT page_count, page_size, freelist_count, journal_mode
         FROM pragma_page_count(), pragma_page_size(), pragma_freelist_count(), pragma_journal_mode()",
    )
    .fetch_one(&st.db)
    .await?;
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(&st.db)
    .await?;
    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        // An identifier can't be a bound parameter; this one comes from the schema, not from the
        // request, and is quoted.
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", name.replace('"', "\"\""));
        let rows: i64 = sqlx::query_scalar(&sql).fetch_one(&st.db).await?;
        tables.push(TableCount { table: name, rows });
    }
    let migrations: Vec<(i64, String, bool, String)> = sqlx::query_as(
        "SELECT version, description, success, CAST(installed_on AS TEXT) FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(&st.db)
    .await?;
    let migrations: Vec<MigrationInfo> = migrations
        .into_iter()
        .map(|(version, description, success, installed_on)| MigrationInfo {
            version,
            description,
            success,
            installed_on,
        })
        .collect();
    Ok(Json(json!({
        "size_bytes": pages * page_size,
        "page_size": page_size,
        "free_pages": free,
        "journal_mode": journal,
        "tables": as_json(&tables)?,
        "migrations": as_json(&migrations)?,
    })))
}

/// The log ring like `/api/v1/logs`; the scrubbing layer cleans the entries on the way out.
async fn logs(Query(q): Query<LogQuery>) -> Result<Json<Value>, ApiError> {
    let level = parse_level(q.level.as_deref().unwrap_or("info")).ok_or(ApiError::invalid("Unknown log level."))?;
    let limit = q.limit.unwrap_or(200);
    if !(1..=1000).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–1000."));
    }
    let search = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if search.is_some_and(|s| s.chars().count() > 200) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    as_json(&LogBuffer::global().query(level, search, q.after, limit)).map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_credentials_and_keeps_the_rest() {
        let hex = "0123456789abcdef0123456789abcdef";
        let long = format!("pdt_7_{}", "a".repeat(64));
        for (input, expect) in [
            ("GET /api?apikey=abc123&t=movie failed", "GET /api?apikey=[redacted]&t=movie failed"),
            ("https://user:pw@host/path", "https://[redacted]@host/path"),
            ("X-Api-Key: abc", "X-Api-Key: [redacted]"),
            ("Authorization: Bearer abc.def", "Authorization: Bearer [redacted]"),
            ("url?foo=1&key=zzz", "url?foo=1&key=[redacted]"),
            ("password=hunter2 next", "password=[redacted] next"),
            (r#"{"token":"abc"}"#, r#"{"token":"[redacted]"}"#),
        ] {
            assert_eq!(scrub(input), expect, "{input}");
        }
        assert_eq!(scrub(&format!("key {hex} used")), "key [redacted] used");
        assert_eq!(scrub(&format!("sent {long}.")), "sent [redacted].");
        assert_eq!(scrub(&format!("pdai_3_{}", "b".repeat(64))), REDACTED);
        for same in [
            "no secrets here: 40 hex infohash 0123456789abcdef0123456789abcdef01234567",
            "monkey=banana and keyword: nothing",
            "https://host/path?x=1",
            "tokenizer: fine",
            "naïve ünïcode ✓ text",
        ] {
            assert_eq!(scrub(same), same);
        }
    }

    #[test]
    fn scrub_value_replaces_secret_fields_and_walks_nested_values() {
        let mut v = json!({ "api_key_set": true, "api_key": "x", "n": [{ "msg": "see ?apikey=zz" }], "name": "ok" });
        scrub_value(&mut v);
        assert_eq!(v["api_key_set"], true);
        assert_eq!(v["api_key"], REDACTED);
        assert_eq!(v["n"][0]["msg"], "see ?apikey=[redacted]");
        assert_eq!(v["name"], "ok");
    }

    #[test]
    fn every_listed_endpoint_has_a_route() {
        // The route table above and ENDPOINTS list the same paths; a typo shows in the HTTP test
        // (tests/ai_api.rs), which fetches every entry.
        let mut seen = std::collections::HashSet::new();
        assert!(ENDPOINTS.iter().all(|(p, _, _)| p.starts_with('/') && seen.insert(*p)));
    }
}
