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
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::hunts::LogQuery;
use super::{
    backup, discover, dubs, forecast, history, hunts, indexers, instances, items, keys, library, outcomes, queue,
    retention, system, targets, titles,
};
use crate::config::{AuthMode, Config, LogFormat, SecretSource, TlsMode};
use crate::http::auth::{Principal, require_ai_key};
use crate::http::{ApiError, ApiJson, AppState};
use crate::logs::{LogBuffer, parse_level};

const BASE: &str = "/api/v1/ai";
const REDACTED: &str = "[redacted]";
/// The largest answer that is rewritten; the handlers' own limits keep real ones far below.
const SCRUB_MAX_BYTES: usize = 32 * 1024 * 1024;
const RECENT_PROBLEM_LOGS: usize = 50;
/// Free pages worth a problem: over this, and over half the file.
const DB_FREE_WARN_BYTES: i64 = 256 << 20;

/// Every endpoint, for `GET /api/v1/ai`. The tests fetch each one, so this list can't rot.
const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("/overview", "", "Start here: health summary, detected problems, config, instances, indexers, recent warnings."),
    ("/config", "", "Runtime configuration (environment) with every secret left out."),
    ("/openapi.json", "", "The OpenAPI document: the full schema of every shared endpoint's answer."),
    ("/database", "", "SQLite size and free space, rows and bytes (table, indexes) per table, applied migrations."),
    (
        "/logs",
        "level=error|warn|info|debug|trace, q=<text>, after=<seq>, before=<seq>, limit=1-1000 (the newest that match)",
        "In-memory log ring (10 000 newest entries since the last restart). Secrets scrubbed.",
    ),
    ("/audit", "before=<id>, limit=1-500", "Audit log: logins, key, instance, target and settings changes."),
    (
        "/streams",
        "",
        "Native NZB streaming, live: the registry (built or not, its providers, limits, the fetcher's counters) and every running session with owner, indexer, phase, failure code, message and internal detail, phase timeline, NZB / release / health summaries and counters.",
    ),
    (
        "/streams/{id}",
        "",
        "One stream in full (running, or from the history): every NZB file with parts and size, what each was recognised as, the size and parts of the posted files behind the media, health reasons, gap counters, the segment plan, tracks. Anonymous: nothing names the release. 404 when unknown.",
    ),
    (
        "/streams/history",
        "",
        "The last 100 streams that ended (failed, stopped, idle, settings_changed, retried), newest first, with the same detail. In memory: only since the last start.",
    ),
    (
        "/nzb-library",
        "",
        "The NZB Library: every saved entry's id, indexer, sizes and when it was saved and last played, plus counts of what the name suggestions would find (series, movies, would_rename). Release names, the NZBs and their keys are never returned.",
    ),
    (
        "/download-clients",
        "",
        "Download clients releases can be sent to (SABnzbd, NZBGet): kind, whether on, whether a proxy and a category are set, https or http, the last send and its failure code, and how many instances have the release push on. No names, addresses, keys or categories.",
    ),
    ("/usenet/providers", "", "Usenet provider settings (password and CA never returned)."),
    (
        "/usenet/guide",
        "mbps=<0.1-50>",
        "The connection guide: connections needed for each quality and how many streams the settings allow.",
    ),
    (
        "/usenet/runtime",
        "",
        "Live state of each provider's connection pool: connections in use, idle and allowed, the circuit breaker, dials ok and failed, the last error, reuse, broken and cancelled returns; the fetcher's counters and article cache; configured providers next to the ones the registry was built from; whether XviD/DivX video is converted.",
    ),
    (
        "/system/status",
        "",
        "Version, uptime, database and disk size, schema version, the last integrity check, every background job with its last and next run, the pre-migration snapshots.",
    ),
    (
        "/system/problems",
        "",
        "Everything wrong now in one list: paused instances, failing or disabled indexers, paused Usenet providers, low disk, a failed integrity check or snapshot.",
    ),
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
    (
        "/instances/{id}/release-filter/rules",
        "",
        "The quality profiles and custom formats (with specifications) the release filter judges with.",
    ),
    (
        "/instances/{id}/release-filter/explain",
        "title=<release>, size=<bytes>, indexer=<id>, query=<the *arr's Torznab query, urlencoded; absent: RSS>",
        "How the filter judges one release: parsed quality, languages, each profile's score interval and format answers.",
    ),
    (
        "/instances/{id}/release-filter/diagnostics",
        "samples=<key prefix, e.g. format:12, quality:, route:score>, recent=0-50",
        "Why releases were kept unsure since the start: counts by rule that could not decide, quality-parser reason, unknown format and condition, language reason, scope; examples per key.",
    ),
    (
        "/instances/{id}/delay",
        "",
        "Delay profiles: the plan, read live from the *arr (tags covered, changes it would make); nothing is written.",
    ),
    (
        "/instances/{id}/extra-files",
        "",
        "Radarr's extra-file import settings, read live, and the fix predatarr proposes.",
    ),
    (
        "/instances/{id}/indexer-sync/preview",
        "",
        "What an indexer sync would create, update or delete in the *arr (live read; nothing is written).",
    ),
    (
        "/instances/{id}/webhook/preview",
        "",
        "What a webhook sync would do to the *arr's connections (live read; nothing is written).",
    ),
    ("/targets", "", "Language targets (what a good release means)."),
    ("/targets/{id}", "", "One target."),
    (
        "/targets/{id}/preview",
        "instance=<id>",
        "What the stored target finds in the library: counts per outcome and sample items.",
    ),
    ("/languages", "", "Languages a target can ask for."),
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
        "/backup/schedule",
        "",
        "Database snapshot schedule, the last snapshot's time, size and error, and the snapshots kept.",
    ),
    ("/retention", "", "How many days each kind of record (logs, statistics, history) is kept; null = forever."),
    (
        "/items",
        "instance, status, kind, media, quality, audio_has, ..., subs_unclear, limit, cursor (see /api/v1/openapi.json)",
        "Library items with their findings.",
    ),
    ("/items/facets", "same filters as /items", "Counts per filter value."),
    (
        "/items/{id}",
        "",
        "One item with files, findings and hunt history, what a person waived (`waiver`), its original language override and its series' ignore.",
    ),
    ("/series-ignores", "", "Series ignored as a whole, future episodes included, with when each ends."),
    (
        "/library",
        "instance, media=movie|series, q, monitored, status, genre, files=complete|missing|none, profile, sort, offset, limit=1-500",
        "Every movie and series as the Library page lists it: monitored, status, size, files on disk vs wanted.",
    ),
    (
        "/library/formats",
        "instance",
        "File counts per video codec, HDR type, resolution, audio codec and container, per instance and in total.",
    ),
    (
        "/library/facets",
        "",
        "Library counts: movies, series, monitored, missing, per instance, status, genre, profile.",
    ),
    (
        "/library/{id}",
        "",
        "One library title: metadata, ids, path, profile, tags, seasons, episodes with file and quality, files, linked item.",
    ),
    (
        "/library/{id}/dubs",
        "",
        "Which audio languages the title can be had in, per season: on disk, seen in a release, none found by searches, marked by a person.",
    ),
    ("/stats", "", "Findings per instance."),
    ("/stats/history", "days=1-365 | hours=1-168, instance", "Findings, hunts and imports over time."),
    ("/stats/outcomes", "days=1-365, instance", "What hunts achieved."),
    ("/stats/forecast", "instance", "How long the backlog takes, what holds it, what a change would do."),
    ("/hunts", "instance, item, state, before, limit=1-200", "Search and rescan commands predatarr sent."),
    (
        "/queue/actions",
        "instance, state=proposed,approved,…, before=<id>, limit=1-200",
        "What queue automation proposed or did.",
    ),
    ("/queue/entries", "instance", "The *arr download queues as predatarr classified them."),
    (
        "/queue/quality-claims",
        "instance, verdict=agrees|lower|higher|differs, q=<release title text>, days=1-365, before=<id>, limit=1-500",
        "Each listed file of a finished download: the quality its release name made the *arr expect at grab time, \
         predatarr's own parse of the name, and what the *arr read from the file (lower = the file is below the \
         claimed resolution, e.g. HR.WS.PDTV grabbed as HDTV-720p, refused as SDTV). Evidence for release-filter \
         rules; nothing filters on it.",
    ),
    (
        "/queue/quality-claims/summary",
        "instance, days=1-365 (90), limit=1-200 (50)",
        "The claims by claimed → file quality, release-name marker, release group, indexer, and where predatarr's \
         parser disagrees with the *arr's: files and downloads per verdict. A marker suits a filter rule only if \
         nearly all of its files are lower.",
    ),
    ("/discovery/settings", "", "Upcoming-anime discovery settings."),
    ("/discovery/status", "", "Discovery run state, source health, counters."),
    ("/discovery/rules", "", "Discovery rules."),
    ("/discovery/rules/{id}", "", "One rule."),
    (
        "/discovery/rules/{id}/preview",
        "",
        "What the stored rule matches among current candidates: counts per result and samples.",
    ),
    (
        "/discovery/candidates",
        "state, rule, format, mapped, q, from, to=YYYYMMDD, cursor, limit=1-500",
        "Discovered candidates and decisions.",
    ),
    ("/discovery/candidates/{id}", "", "One candidate."),
    (
        "/discovery/candidates/{id}/tvdb-suggestions",
        "instance_id=<Sonarr instance id> (required)",
        "TVDB series the Sonarr lookup suggests for a candidate (live read, one lookup per second).",
    ),
    (
        "/discovery/candidates/{id}/tmdb-suggestions",
        "instance_id=<Radarr instance id> (required)",
        "TMDB movies the Radarr lookup suggests for a movie candidate (live read, one lookup per second).",
    ),
    ("/discovery/sonarr/{id}/options", "", "A Sonarr instance's root folders, quality profiles and tags (live read)."),
    ("/discovery/radarr/{id}/options", "", "A Radarr instance's root folders, quality profiles and tags (live read)."),
    ("/titles", "instance_id, q, status=resolved|gap, limit, offset", "Local language titles (aliases)."),
    ("/titles/{id}", "", "One title with its aliases."),
    (
        "/titles/match",
        "instance=<id> (required), release=<release title> (required), media_id=<item>",
        "Dry run of the proxy's title matching for one release title: own, rename (to what), skipped (why) or none.",
    ),
    ("/titles/languages", "", "Languages titles can be kept in."),
    ("/titles/sources", "", "Title sources and their state."),
    ("/titles/stats", "instance_id, days=1-365", "Release-title matching statistics."),
    ("/client-keys", "", "Keys of other tools (names, settings and use only; never the keys)."),
    (
        "/instances/{id}/group-blocks",
        "",
        "Release groups left out for a title after an upgrade loop, with the title, the imports and when each ends.",
    ),
    (
        "/titles/yield",
        "instance_id, days=1-90",
        "What the extra searches of language titles brought, per link and title source: searches, new releases, sent, grabbed.",
    ),
    ("/titles/renames", "instance_id", "Release renames the proxy did or would do."),
    ("/api-keys", "", "API keys (names and use only)."),
    ("/ai-keys", "", "AI keys (names and use only)."),
    ("/sessions", "", "Signed-in browser sessions (no tokens)."),
];

pub fn router(state: AppState) -> Router<AppState> {
    // The same document as `/api/v1/openapi.json`, which an AI key cannot open.
    let doc: Arc<str> = crate::http::openapi().to_json().expect("the OpenAPI document serializes").into();
    let r = Router::new()
        .route(BASE, get(index))
        .route(&format!("{BASE}/"), get(index))
        .route(&format!("{BASE}/overview"), get(overview))
        .route(&format!("{BASE}/config"), get(config_view))
        .route(
            &format!("{BASE}/openapi.json"),
            get(move || async move { ([(CONTENT_TYPE, "application/json")], doc.to_string()) }),
        )
        .route(&format!("{BASE}/database"), get(database))
        .route(&format!("{BASE}/logs"), get(logs))
        .route(&format!("{BASE}/audit"), get(keys::list_audit))
        .route(&format!("{BASE}/streams"), get(super::ai_streams::streams))
        .route(&format!("{BASE}/streams/history"), get(super::ai_streams::streams_history))
        .route(&format!("{BASE}/streams/{{id}}"), get(super::ai_streams::stream_one))
        .route(&format!("{BASE}/nzb-library"), get(super::ai_streams::nzb_library))
        .route(&format!("{BASE}/download-clients"), get(super::ai_streams::download_clients))
        .route(&format!("{BASE}/usenet/providers"), get(super::ai_streams::providers))
        .route(&format!("{BASE}/usenet/guide"), get(super::usenet::guide))
        .route(&format!("{BASE}/usenet/runtime"), get(super::ai_streams::usenet_runtime))
        .route(&format!("{BASE}/system/status"), get(system::status))
        .route(&format!("{BASE}/system/problems"), get(system::problems))
        .route(&format!("{BASE}/users"), get(super::users::list_users))
        .route(&format!("{BASE}/logs/stored"), get(super::logs::stored))
        .route(&format!("{BASE}/logs/level"), get(super::logs::get_level))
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
        .route(&format!("{BASE}/instances/{{id}}/release-filter/rules"), get(super::filter::filter_rules))
        .route(&format!("{BASE}/instances/{{id}}/release-filter/explain"), get(super::filter::filter_explain))
        .route(&format!("{BASE}/instances/{{id}}/release-filter/diagnostics"), get(super::filter::filter_diagnostics))
        .route(&format!("{BASE}/instances/{{id}}/delay"), get(super::delay::get_delay))
        .route(&format!("{BASE}/instances/{{id}}/extra-files"), get(super::extra_files::get_extra_files))
        .route(&format!("{BASE}/instances/{{id}}/indexer-sync/preview"), get(indexers::sync_preview))
        .route(&format!("{BASE}/instances/{{id}}/webhook/preview"), get(super::webhook::webhook_preview))
        .route(&format!("{BASE}/targets"), get(targets::list_targets))
        .route(&format!("{BASE}/targets/{{id}}"), get(targets::get_target))
        .route(&format!("{BASE}/targets/{{id}}/preview"), get(target_preview))
        .route(&format!("{BASE}/languages"), get(targets::languages))
        .route(&format!("{BASE}/indexers"), get(indexers::list_indexers))
        .route(&format!("{BASE}/indexers/stats"), get(indexers::indexer_stats))
        .route(&format!("{BASE}/indexers/answers"), get(indexers::indexer_answers))
        .route(&format!("{BASE}/indexers/requests"), get(indexers::indexer_requests))
        .route(&format!("{BASE}/indexers/requests/arr/{{id}}"), get(indexers::arr_request))
        .route(&format!("{BASE}/indexers/{{id}}"), get(indexers::get_indexer))
        .route(&format!("{BASE}/indexers/{{id}}/usage"), get(indexers::indexer_usage))
        .route(&format!("{BASE}/cache"), get(indexers::cache_stats))
        .route(&format!("{BASE}/retention"), get(retention::get_retention))
        .route(&format!("{BASE}/backup/schedule"), get(backup::get_schedule))
        .route(&format!("{BASE}/library"), get(library::list_library))
        .route(&format!("{BASE}/library/facets"), get(library::library_facets))
        .route(&format!("{BASE}/library/formats"), get(library::library_formats))
        .route(&format!("{BASE}/library/{{id}}"), get(library::get_library_title))
        .route(&format!("{BASE}/library/{{id}}/dubs"), get(dubs::get_dubs))
        .route(&format!("{BASE}/items"), get(items::list_items))
        .route(&format!("{BASE}/items/facets"), get(items::item_facets))
        .route(&format!("{BASE}/items/{{id}}"), get(items::get_item))
        .route(&format!("{BASE}/series-ignores"), get(super::overrides::list_series_ignores))
        .route(&format!("{BASE}/stats"), get(items::stats))
        .route(&format!("{BASE}/stats/history"), get(history::history))
        .route(&format!("{BASE}/stats/outcomes"), get(outcomes::outcomes))
        .route(&format!("{BASE}/stats/forecast"), get(forecast::forecast))
        .route(&format!("{BASE}/hunts"), get(hunts::list_hunts))
        .route(&format!("{BASE}/queue/actions"), get(queue::list_actions))
        .route(&format!("{BASE}/queue/entries"), get(queue::list_entries))
        .route(&format!("{BASE}/queue/quality-claims"), get(queue::list_quality_claims))
        .route(&format!("{BASE}/queue/quality-claims/summary"), get(queue::quality_claims_summary))
        .route(&format!("{BASE}/discovery/settings"), get(discover::get_settings))
        .route(&format!("{BASE}/discovery/status"), get(discover::status))
        .route(&format!("{BASE}/discovery/rules"), get(discover::list_rules))
        .route(&format!("{BASE}/discovery/rules/{{id}}"), get(discover::get_rule))
        .route(&format!("{BASE}/discovery/rules/{{id}}/preview"), get(rule_preview))
        .route(&format!("{BASE}/discovery/candidates"), get(discover::list_candidates))
        .route(&format!("{BASE}/discovery/candidates/{{id}}"), get(discover::get_candidate))
        .route(&format!("{BASE}/discovery/candidates/{{id}}/tvdb-suggestions"), get(discover::tvdb_suggestions))
        .route(&format!("{BASE}/discovery/candidates/{{id}}/tmdb-suggestions"), get(discover::tmdb_suggestions))
        .route(&format!("{BASE}/discovery/sonarr/{{id}}/options"), get(discover::sonarr_options))
        .route(&format!("{BASE}/discovery/radarr/{{id}}/options"), get(discover::radarr_options))
        .route(&format!("{BASE}/titles"), get(titles::list_titles))
        .route(&format!("{BASE}/titles/match"), get(title_match))
        .route(&format!("{BASE}/titles/languages"), get(titles::title_languages))
        .route(&format!("{BASE}/titles/sources"), get(titles::title_sources))
        .route(&format!("{BASE}/titles/stats"), get(titles::title_stats))
        .route(&format!("{BASE}/client-keys"), get(super::clients::list_clients))
        .route(&format!("{BASE}/instances/{{id}}/group-blocks"), get(super::group_blocks::list_group_blocks))
        .route(&format!("{BASE}/titles/yield"), get(titles::title_yield))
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

/// A log entry with credentials replaced, for the copies that leave memory (stored, downloaded).
pub(crate) fn scrub_entry(e: &crate::logs::LogEntry) -> crate::logs::LogEntry {
    let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
    scrub_value(&mut v);
    serde_json::from_value(v).unwrap_or_else(|_| crate::logs::LogEntry {
        seq: e.seq,
        ts: e.ts,
        level: e.level.clone(),
        target: e.target.clone(),
        message: REDACTED.to_owned(),
        fields: Default::default(),
    })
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
                    // A plan hash (`plan_hash`) is 32 hex digits like an *arr key, and the GUI
                    // needs it as it is to apply the plan it describes.
                    Value::String(s)
                        if k.ends_with("_hash") && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {}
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
        "version": crate::version::VERSION,
        "read_only": true,
        "key": key,
        "auth": "Authorization: Bearer <ai key>  (or X-Api-Key: <ai key>). Create keys in Settings, AI keys.",
        "notes": [
            "Every endpoint is GET and nothing here changes state. These read live from the *arr with its stored key (and answer 502 when it can't be reached): /instances/{id}/preflight, /tags, /formats, /health, /delay, /extra-files, /indexer-sync/preview, /webhook/preview, /discovery/sonarr/{id}/options, /discovery/radarr/{id}/options, /discovery/candidates/{id}/tvdb-suggestions and /discovery/candidates/{id}/tmdb-suggestions.",
            "Previews (/targets/{id}/preview, /discovery/rules/{id}/preview, /titles/match) run the GUI's dry runs against stored definitions; they never apply anything.",
            "Stored credentials (*arr, Bazarr and indexer API keys, outbound proxy URLs, passwords, session tokens) are never returned; only `*_set` flags. Anything that looks like a credential in a log line or error text is replaced by [redacted].",
            "Streaming: /streams* show the native NZB streaming flow (the internal failure detail, the phase timeline, what the NZB and the release contained) and /usenet/runtime the provider pools; none of them plays or changes anything.",
            "Timestamps are Unix seconds, except log `ts` (Unix milliseconds).",
            "Logs live in memory (10 000 entries, lost on restart); successful requests are not logged.",
            "Full schemas of the shared endpoints: GET /api/v1/ai/openapi.json (the same document as /api/v1/openapi.json).",
        ],
        "endpoints": endpoints,
    }))
}

#[derive(Serialize)]
struct Problem {
    /// `error` (something is broken), `warn` (degraded or paused) or `info` (evidence worth a
    /// look; nothing is broken).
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
    let discovery_settings = discover::get_settings(State(st.clone()), principal.clone()).await?.0;
    let snapshots = backup::get_schedule(State(st.clone()), principal.clone()).await?.0;
    let principal_for_titles = principal;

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
        if let Some(h) = i.last_sync.report.as_ref().and_then(|r| r.held) {
            problems.push(problem(
                "warn",
                scope.clone(),
                format!(
                    "The *arr returned {} items, was {}; not applied until it repeats or is accepted.",
                    h.returned, h.stored
                ),
                see.clone(),
            ));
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
        if i.bazarr.configured
            && let Some(err) = &i.bazarr.last_error
        {
            problems.push(problem(
                "error",
                scope.clone(),
                format!("Bazarr: {err}"),
                format!("{BASE}/instances/{}/bazarr", i.id),
            ));
        }
        problems.extend(queue_problems(&st, i, &scope, now).await?);
        let (looping, group) = crate::db::outcomes::looping_summary(&st.db, i.id).await?;
        if looping > 0 {
            let common =
                group.map_or_else(String::new, |(g, n)| format!(" {n} of their imports came from the group {g}."));
            problems.push(problem(
                "warn",
                scope.clone(),
                format!(
                    "{looping} item(s) were imported again and again without a fix and are no longer hunted \
                     (upgrade loops).{common} Each item's upgrade_loop says what the imports lacked."
                ),
                format!("{BASE}/items?instance={}&hunt_state=looping", i.id),
            ));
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
        if let Some(c) = i.setup_change.as_ref().filter(|c| c.pending && c.given_up > 0) {
            problems.push(problem(
                "info",
                scope.clone(),
                format!(
                    "The *arr's setup changed {}s ago and {} given-up item(s) wait to be armed again (the instance page has \
                     a Re-arm button; rearm_on_config_change does it by itself).",
                    now - c.at,
                    c.given_up
                ),
                see.clone(),
            ));
        }
        if let Some(reason) = &i.health.gate_reason {
            let why = if reason == "download_client" { "no download client works" } else { "no indexer can search" };
            problems.push(problem(
                "warn",
                scope.clone(),
                format!("Automatic searches are held back: the *arr says {why}. Hunts a person starts still go out."),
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
    let discovery_json = as_json(&discovery)?;
    if discovery_settings.discovery_enabled
        && let Some(run) = discovery_json.get("last_run").filter(|r| !r.is_null())
    {
        let errors: Vec<&str> =
            run["report"]["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let see = format!("{BASE}/discovery/status");
        if run["outcome"] == "failed" {
            let why = if errors.is_empty() { "no error recorded".to_owned() } else { errors.join(", ") };
            problems.push(problem("error", "discovery".into(), format!("The last run failed: {why}"), see));
        } else if !errors.is_empty() {
            problems.push(problem(
                "warn",
                "discovery".into(),
                format!("The last run met errors: {}", errors.join(", ")),
                see,
            ));
        }
    }
    let titles = titles::title_sources(State(st.clone()), principal_for_titles).await?.0;
    for s in titles.sources.iter().filter(|s| s.status == "error") {
        let why = s.last_error.as_deref().unwrap_or("no error recorded");
        problems.push(problem(
            "warn",
            format!("title source {}", s.source),
            format!("The last pass failed: {why}"),
            format!("{BASE}/titles/sources"),
        ));
    }
    // A failure is only stored when the last snapshot failed; one that worked clears it.
    if let Some(why) = &snapshots.last_error {
        problems.push(problem(
            "warn",
            "backup".into(),
            format!("The last database snapshot failed: {why} (details are in the log)."),
            format!("{BASE}/backup/schedule"),
        ));
    }
    let (pages, page_size, free): (i64, i64, i64) = sqlx::query_as(
        "SELECT page_count, page_size, freelist_count FROM pragma_page_count(), pragma_page_size(), pragma_freelist_count()",
    )
            .fetch_one(&st.db)
            .await?;
    let free_bytes = free * page_size;
    if free_bytes > DB_FREE_WARN_BYTES && free * 2 > pages {
        problems.push(problem(
            "warn",
            "database".into(),
            format!(
                "{} MB of the {} MB database file is free pages. predatarr gives them back on its own once \
                 the file is in incremental auto-vacuum mode, which a start rewrites it to: see the log \
                 for why that failed (it needs free disk space for a copy of the file).",
                free_bytes >> 20,
                status.db_size_bytes >> 20
            ),
            format!("{BASE}/database"),
        ));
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
        "discovery": { "settings": as_json(&discovery_settings)?, "status": discovery_json },
        "recent_warnings": as_json(&warnings)?,
    })))
}

/// Downloads that need a look, and queue actions that wait for the admin's approval.
async fn queue_problems(
    st: &AppState,
    i: &instances::InstanceOut,
    scope: &str,
    now: i64,
) -> Result<Vec<Problem>, ApiError> {
    let mut out = Vec::new();
    let (mut failed, mut stalled, mut blocked) = (0, 0, 0);
    for r in crate::db::queue::load_seen(&st.db, i.id).await? {
        match r.class.as_str() {
            "failed" => failed += 1,
            "stalled" => stalled += 1,
            "import_wait" if r.blocked_since.is_some_and(|t| now - t > i64::from(i.settings.queue_blocked_after)) => {
                blocked += 1;
            }
            _ => {}
        }
    }
    let after = i64::from(i.settings.queue_no_progress_after);
    let idle = if after > 0 { crate::db::queue::no_progress_groups(&st.db, i.id, now - after).await? } else { 0 };
    let parts: Vec<String> = [
        (failed, "failed"),
        (stalled, "stalled"),
        (idle, "without progress (queue_no_progress_after)"),
        (blocked, "waiting for an import too long"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    if !parts.is_empty() {
        out.push(problem(
            "warn",
            scope.to_owned(),
            format!("Downloads: {}.", parts.join(", ")),
            format!("{BASE}/queue/entries?instance={}", i.id),
        ));
    }
    let proposed = crate::db::queue::list_actions(&st.db, Some(i.id), &[crate::db::queue::state::PROPOSED], None, 1000)
        .await?
        .len();
    if proposed > 0 {
        out.push(problem(
            "warn",
            scope.to_owned(),
            format!("{proposed} queue action(s) wait for approval."),
            format!("{BASE}/queue/actions?instance={}&state=proposed", i.id),
        ));
    }
    let lower = crate::db::queue::count_claims(&st.db, i.id, "lower", now - 7 * 86_400).await?;
    if lower > 0 {
        out.push(problem(
            "info",
            scope.to_owned(),
            format!("{lower} downloaded file(s) in 7 days were below the quality their release name claimed."),
            format!("{BASE}/queue/quality-claims/summary?instance={}&days=7", i.id),
        ));
    }
    Ok(out)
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
    /// Bytes of the table's own pages, and of its indexes'.
    bytes: i64,
    index_bytes: i64,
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
    // Every b-tree's size in one pass (`dbstat` aggregated per b-tree), summed per table.
    let sizes: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT m.tbl_name, COALESCE(SUM(CASE WHEN s.name = m.tbl_name THEN s.pgsize END), 0),
           COALESCE(SUM(CASE WHEN s.name <> m.tbl_name THEN s.pgsize END), 0)
         FROM dbstat('main', 1) s JOIN sqlite_schema m ON m.name = s.name GROUP BY m.tbl_name",
    )
    .fetch_all(&st.db)
    .await?;
    let sizes: std::collections::HashMap<String, (i64, i64)> =
        sizes.into_iter().map(|(t, bytes, index)| (t, (bytes, index))).collect();
    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        // An identifier can't be a bound parameter; this one comes from the schema, not from the
        // request, and is quoted.
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", name.replace('"', "\"\""));
        let rows: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(&st.db).await?;
        let (bytes, index_bytes) = sizes.get(&name).copied().unwrap_or_default();
        tables.push(TableCount { table: name, rows, bytes, index_bytes });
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
    let auto_vacuum: i64 = sqlx::query_scalar("SELECT auto_vacuum FROM pragma_auto_vacuum()").fetch_one(&st.db).await?;
    Ok(Json(json!({
        "size_bytes": pages * page_size,
        "page_size": page_size,
        "free_pages": free,
        // Pages SQLite keeps for reuse. In `incremental` mode `db::reclaim` gives all but a reserve
        // back to the disk; in `none` only a VACUUM does.
        "free_bytes": free * page_size,
        "auto_vacuum": match auto_vacuum { 1 => "full", 2 => "incremental", _ => "none" },
        "journal_mode": journal,
        "tables": as_json(&tables)?,
        "migrations": as_json(&migrations)?,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstanceFilter {
    instance: Option<i64>,
}

/// The GUI's target preview (`POST /targets/preview`) for a stored target.
async fn target_preview(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    Query(q): Query<InstanceFilter>,
) -> Result<Json<targets::PreviewOut>, ApiError> {
    let target = targets::get_target(State(st.clone()), principal.clone(), Path(id)).await?.0;
    let req = targets::PreviewRequest { definition: target.definition, instance_id: q.instance };
    targets::preview_target(State(st), principal, ApiJson(req)).await
}

/// The GUI's rule preview (`POST /discovery/rules/preview`) for a stored rule.
async fn rule_preview(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<discover::RulePreview>, ApiError> {
    let rule = discover::get_rule(State(st.clone()), principal.clone(), Path(id)).await?.0;
    discover::preview_rule(State(st), principal, ApiJson(discover::RulePreviewIn { definition: rule.definition })).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatchQuery {
    instance: i64,
    release: String,
    media_id: Option<i64>,
}

/// The GUI's title match test (`POST /titles/match`); it only reads the in-memory title index.
async fn title_match(
    State(st): State<AppState>,
    principal: Principal,
    Query(q): Query<MatchQuery>,
) -> Result<Json<titles::MatchOut>, ApiError> {
    let req = titles::MatchIn { instance_id: q.instance, release_title: q.release, media_id: q.media_id };
    titles::match_release(State(st), principal, ApiJson(req)).await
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
    // Searched in the scrubbed text the answer shows, so `q` can't probe what was redacted.
    as_json(&LogBuffer::global().query_window_as(level, search, q.after, q.before, limit, scrub)).map(Json)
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
        let hex = "0123456789abcdef0123456789abcdef";
        let mut h = json!({ "plan_hash": hex, "note": hex, "file_hash": format!("apikey={hex}") });
        scrub_value(&mut h);
        assert_eq!(h, json!({ "plan_hash": hex, "note": REDACTED, "file_hash": "apikey=[redacted]" }), "a hash stays");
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
