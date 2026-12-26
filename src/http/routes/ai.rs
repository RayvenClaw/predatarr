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
/// Distinct warnings the overview lists (see `fold_warnings`).
const RECENT_PROBLEM_LOGS: usize = 50;
/// The newest warnings the overview folds into those.
const RECENT_WARNING_WINDOW: usize = 2000;
/// Free pages worth a problem: over this, and over half the file.
const DB_FREE_WARN_BYTES: i64 = 256 << 20;

/// Every endpoint, for `GET /api/v1/ai`. The tests fetch each one, so this list can't rot.
const ENDPOINTS: &[(&str, &str, &str)] = &[
    (
        "/overview",
        "",
        "Start here: health summary, detected problems, config, instances, indexers, recent warnings (each kind once, with repeats and first_ts).",
    ),
    ("/config", "", "Runtime configuration (environment) with every secret left out."),
    ("/openapi.json", "", "The OpenAPI document: the full schema of every shared endpoint's answer."),
    ("/database", "", "SQLite size and free space, rows and bytes (table, indexes) per table, applied migrations."),
    (
        "/logs",
        "level=error|warn|info|debug|trace, q=<text>, target=<module prefixes, e.g. predatarr::usenet>, skip_target=<module prefixes, e.g. boringtun>, since=<unix s>, until=<unix s>, after=<seq>, before=<seq>, limit=1-1000 (the newest that match)",
        "In-memory log ring (10 000 newest entries since the last restart). Secrets scrubbed.",
    ),
    (
        "/logs/summary",
        "source=memory|stored (memory), level=error|warn|info|debug|trace (warn), q=<text>, target=<module prefixes>, skip_target=<module prefixes>, since=<unix s>, until=<unix s>, limit=1-200 kinds (50), include_own_slow=true|false (false)",
        "The log folded by kind (level, module, message, code field): count, first and last time, the newest entry's seq and fields, most frequent first; and entries per UTC hour, to spot bursts. Slow-statement warnings of this API's own queries (/database) are left out and counted in own_slow_statements_skipped.",
    ),
    (
        "/audit",
        "action=<prefix, e.g. nzb_library. or login>, actor=predatarr|user:<name>, since=<unix s>, before=<id>, limit=1-500",
        "Audit log: logins, key, instance, target and settings changes.",
    ),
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
        "Version, uptime, database and disk size, schema version, the last integrity check, every background job with its last and next run, the pre-migration snapshots, and the last starts of the server (runs) with how each ended: stopped, failed, panic (with its message) or lost (killed, out of memory, power loss).",
    ),
    (
        "/system/problems",
        "",
        "Everything wrong now in one list: paused instances, searches held back by an *arr's health list, failing or disabled indexers, indexers out of queries, paused Usenet providers, low disk, a failed integrity check or snapshot.",
    ),
    ("/users", "", "Who can sign in: username, last sign-in, two-factor on or off, open sessions. No hashes."),
    (
        "/logs/stored",
        "level=error|warn (warn), q=<text>, target=<module prefixes>, skip_target=<module prefixes>, since=<unix s>, until=<unix s>, before=<seq>, limit=1-1000 (200)",
        "Warnings and errors kept in the database across restarts (14 days by default, at most 20 000), scrubbed when written: what happened before the last restart.",
    ),
    ("/logs/level", "", "The log filter in force, the one from PREDATARR_LOG, and whether it was changed at run time."),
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
    (
        "/instances/{id}/queue-client",
        "",
        "The download client linked to the instance and its last queue reading: paused, held (paused, disk_full), speed, free space, bytes left, items. Read only; it is read live each hunt cycle.",
    ),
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
        "The quality profiles, custom formats (with specifications), sizes and release profiles the release filter judges with.",
    ),
    (
        "/instances/{id}/release-filter/explain",
        "title=<release>, size=<bytes>, indexer=<id>, query=<the *arr's Torznab query, urlencoded; absent: RSS>",
        "How the filter judges one release: parsed quality, languages, each profile's score interval and format answers, the sizes taken and the release profiles.",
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
        "/instances/{id}/propers",
        "",
        "The *arr's \"Propers and Repacks\" setting, read live, and the fix predatarr proposes.",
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
        "/indexers/overlap",
        "days=1-365, instance=<id>",
        "What each indexer alone brought: releases the *arr downloaded per indexer, how many no other indexer offered (only_here), how many another had too (elsewhere, with whom), and the hunts' fixes among them. since = first download on record.",
    ),
    (
        "/indexers/answers",
        "hours=1-720, instance=<id>, indexer=<id>",
        "predatarr's answers to the *arr per hour: cache hits, indexer answers, stale, errors, answer times.",
    ),
    (
        "/indexers/requests",
        "indexer, instance, kind, source, origin, error=<codes>, skip_error=<codes, e.g. query_limit_reached>, since=<unix s>, release=<title text>, before, limit=1-500",
        "The request log: each query, grab and RSS prefetch, newest first, with its answer's origin and time; arr_request_id links to what the *arr got.",
    ),
    (
        "/indexers/requests/arr/{id}",
        "",
        "What one *arr request got: each indexer's answer, indexers left out and why, every release (sent, renamed, filtered out by which rule and profile).",
    ),
    (
        "/indexers/requests/decisions",
        "instance, since=<unix s> (a day ago), rule=<code, e.g. imported_without_fix>, limit=1-200 samples (50)",
        "AI only: the releases of the kept *arr request details counted by decision, rule and note; rule= adds the newest releases that rule decided; with instance, how many names and groups its answers leave out now.",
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
        "instance, status, kind, media, quality, blocked, blocked_reason, audio_has, ..., subs_unclear, limit, cursor (see /api/v1/openapi.json)",
        "Library items with their findings.",
    ),
    ("/items/facets", "same filters as /items", "Counts per filter value."),
    (
        "/items/loops",
        "instance=<id> (required), group=<release group>, limit=1-100 (20)",
        "Upgrade loops: their counted imports by release group, indexer, audio and series; group= keeps the items one group looped on.",
    ),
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
        "/library/storage",
        "instance, media=movie|series, quality, target (0: none), q=<title>, sort=size|rate|extra, offset, limit=1-200",
        "What fills the disks: bytes and bytes per hour by instance, quality and target, and the titles that take the most.",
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
    (
        "/stuck",
        "instance, cause=<a cause of the answer>, q=<title>, offset, limit=1-200",
        "Why findings stay open: counts per cause, and with cause= the movies and series behind it.",
    ),
    (
        "/stats/forecast",
        "instance",
        "How long the backlog takes, what holds it, what a change would do; `check` holds the estimate against the measured daily counts (verdict agrees, disagrees, slower, unknown).",
    ),
    (
        "/hunts",
        "instance, item, state, trigger=auto|manual, command=MoviesSearch,SeasonSearch,…, since=<unix s>, grabbed=true|false, before, limit=1-200",
        "Search and rescan commands predatarr sent, with what each grabbed and imported.",
    ),
    (
        "/queue/episode-offsets",
        "",
        "How series' release names number their episodes where the *arr numbers them otherwise, as a person confirmed on an import.",
    ),
    (
        "/queue/actions",
        "instance, state=proposed,approved,…, action=import|remove, reason=not_upgrade,failed,…, before=<id>, limit=1-200",
        "What queue automation proposed or did.",
    ),
    (
        "/queue/entries",
        "instance, class=healthy,failed,stalled,import_wait, no_progress=true|false, left=true|false, q=<release title text>",
        "The *arr download queues as predatarr classified them.",
    ),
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
        "instance=<id> (required), release=<release title> (required), media_id=<the id of a /titles entry, not an item id: the title an id search was for>",
        "Dry run of the proxy's title matching for one release title: own, rename (to what), skipped (why) or none.",
    ),
    ("/titles/languages", "", "Languages titles can be kept in."),
    ("/titles/sources", "", "Title sources and their state."),
    ("/titles/stats", "instance_id, days=1-365", "Release-title matching statistics."),
    ("/client-keys", "", "Keys of other tools (names, settings and use only; never the keys)."),
    (
        "/instances/{id}/group-blocks",
        "limit=1-200 (5), offset",
        "Release groups left out for a title after an upgrade loop, with the title, the imports and when each ends; `total` counts them all.",
    ),
    (
        "/titles/yield",
        "instance_id, days=1-90",
        "What the extra searches of language titles brought, per link and title source: searches, new releases, sent, grabbed.",
    ),
    (
        "/titles/renames",
        "instance_id, media_id, applied=true|false, q=<text in either name>, before=<id>, limit=1-500 (200)",
        "Release renames the proxy did or would do, newest first.",
    ),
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
        .route(&format!("{BASE}/logs/summary"), get(log_summary))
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
        .route(&format!("{BASE}/instances/{{id}}/queue-client"), get(super::queue_client::ai_queue_client))
        .route(&format!("{BASE}/instances/{{id}}/formats"), get(super::formats::get_formats))
        .route(&format!("{BASE}/instances/{{id}}/health"), get(super::health::instance_health))
        .route(&format!("{BASE}/instances/{{id}}/proxy-key"), get(indexers::proxy_key_status))
        .route(&format!("{BASE}/instances/{{id}}/release-filter"), get(super::filter::filter_report))
        .route(&format!("{BASE}/instances/{{id}}/release-filter/rules"), get(super::filter::filter_rules))
        .route(&format!("{BASE}/instances/{{id}}/release-filter/explain"), get(super::filter::filter_explain))
        .route(&format!("{BASE}/instances/{{id}}/release-filter/diagnostics"), get(super::filter::filter_diagnostics))
        .route(&format!("{BASE}/instances/{{id}}/delay"), get(super::delay::get_delay))
        .route(&format!("{BASE}/instances/{{id}}/extra-files"), get(super::extra_files::get_extra_files))
        .route(&format!("{BASE}/instances/{{id}}/propers"), get(super::propers::get_propers))
        .route(&format!("{BASE}/instances/{{id}}/indexer-sync/preview"), get(indexers::sync_preview))
        .route(&format!("{BASE}/instances/{{id}}/webhook/preview"), get(super::webhook::webhook_preview))
        .route(&format!("{BASE}/targets"), get(targets::list_targets))
        .route(&format!("{BASE}/targets/{{id}}"), get(targets::get_target))
        .route(&format!("{BASE}/targets/{{id}}/preview"), get(target_preview))
        .route(&format!("{BASE}/languages"), get(targets::languages))
        .route(&format!("{BASE}/indexers"), get(indexers::list_indexers))
        .route(&format!("{BASE}/indexers/stats"), get(indexers::indexer_stats))
        .route(&format!("{BASE}/indexers/answers"), get(indexers::indexer_answers))
        .route(&format!("{BASE}/indexers/overlap"), get(indexers::indexer_overlap))
        .route(&format!("{BASE}/indexers/requests"), get(indexers::indexer_requests))
        .route(&format!("{BASE}/indexers/requests/arr/{{id}}"), get(indexers::arr_request))
        .route(&format!("{BASE}/indexers/requests/decisions"), get(release_decisions))
        .route(&format!("{BASE}/indexers/{{id}}"), get(indexers::get_indexer))
        .route(&format!("{BASE}/indexers/{{id}}/usage"), get(indexers::indexer_usage))
        .route(&format!("{BASE}/cache"), get(indexers::cache_stats))
        .route(&format!("{BASE}/retention"), get(retention::get_retention))
        .route(&format!("{BASE}/backup/schedule"), get(backup::get_schedule))
        .route(&format!("{BASE}/library"), get(library::list_library))
        .route(&format!("{BASE}/library/facets"), get(library::library_facets))
        .route(&format!("{BASE}/library/formats"), get(library::library_formats))
        .route(&format!("{BASE}/library/storage"), get(super::storage::library_storage))
        .route(&format!("{BASE}/library/{{id}}"), get(library::get_library_title))
        .route(&format!("{BASE}/library/{{id}}/dubs"), get(dubs::get_dubs))
        .route(&format!("{BASE}/items"), get(items::list_items))
        .route(&format!("{BASE}/items/facets"), get(items::item_facets))
        .route(&format!("{BASE}/items/loops"), get(upgrade_loops))
        .route(&format!("{BASE}/items/{{id}}"), get(items::get_item))
        .route(&format!("{BASE}/series-ignores"), get(super::overrides::list_series_ignores))
        .route(&format!("{BASE}/stats"), get(items::stats))
        .route(&format!("{BASE}/stats/history"), get(history::history))
        .route(&format!("{BASE}/stats/outcomes"), get(outcomes::outcomes))
        .route(&format!("{BASE}/stuck"), get(super::stuck::stuck))
        .route(&format!("{BASE}/stats/forecast"), get(forecast::forecast))
        .route(&format!("{BASE}/hunts"), get(hunts::list_hunts))
        .route(&format!("{BASE}/queue/actions"), get(queue::list_actions))
        .route(&format!("{BASE}/queue/entries"), get(queue::list_entries))
        .route(&format!("{BASE}/queue/episode-offsets"), get(queue::list_episode_offsets))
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
            "Every endpoint is GET and nothing here changes state. These read live from the *arr with its stored key (and answer 502 when it can't be reached): /instances/{id}/preflight, /tags, /formats, /health, /delay, /extra-files, /propers, /indexer-sync/preview, /webhook/preview, /discovery/sonarr/{id}/options, /discovery/radarr/{id}/options, /discovery/candidates/{id}/tvdb-suggestions and /discovery/candidates/{id}/tmdb-suggestions.",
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
    if let Some(before) = crate::runs::unclean(now) {
        let how = match before.ending {
            Some(crate::runs::Ending::Panic) => "with a panic",
            Some(crate::runs::Ending::Failed) => "with an error of its own",
            _ => "without a clean stop (killed, out of memory or power loss)",
        };
        let why = before.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default();
        problems.push(problem(
            "warn",
            "server".into(),
            format!(
                "The run before this one (started {}, last seen alive {}) ended {how}{why}. The in-memory log of that run is gone; /logs/stored keeps its warnings and errors.",
                before.started_at, before.last_seen_at
            ),
            format!("{BASE}/system/status"),
        ));
    }
    for i in &insts {
        let scope = format!("instance {} ({})", i.name, i.id);
        let see = format!("{BASE}/instances/{}", i.id);
        if let Some(reason) = &i.paused_reason {
            let retry = i.auth_retry_at.map(|t| format!("; the key is tried again at {t}")).unwrap_or_default();
            problems.push(problem("warn", scope.clone(), format!("Paused: {reason}{retry}"), see.clone()));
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
                if h.lost_files > 0 {
                    format!(
                        "{} items that had a file came back without one in the last full sync (a disk or mount missing?); not applied until it repeats or is accepted.",
                        h.lost_files
                    )
                } else {
                    format!(
                        "The *arr returned {} items, was {}; not applied until it repeats or is accepted.",
                        h.returned, h.stored
                    )
                },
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
        let held = crate::hunt::preflight::held_by_revision(&st.db, i.id).await?;
        if held > 0 {
            problems.push(problem(
                "info",
                scope.clone(),
                format!(
                    "{held} item(s) with an audio violation have a file the *arr holds to be a PROPER or REPACK. \
                     With its Propers and Repacks preferred it refuses every first release of the same quality \
                     for them, whatever the language (the release filter drops those as not_an_upgrade); only \
                     \"Do not Prefer\" in the *arr's Media Management lets a language upgrade replace them."
                ),
                format!("{BASE}/instances/{}/preflight", i.id),
            ));
        }
        let (looping, group) = crate::db::outcomes::looping_summary(&st.db, i.id).await?;
        if looping > 0 {
            let common =
                group.map_or_else(String::new, |(g, n)| format!(" {n} of their imports came from the group {g}."));
            problems.push(problem(
                "warn",
                scope.clone(),
                format!(
                    "{looping} item(s) were imported again and again without a fix and are no longer hunted \
                     (upgrade loops).{common} Each item's upgrade_loop says what the imports lacked; \
                     /items/loops?instance={} groups them by release group, indexer, audio and series.",
                    i.id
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
            let why = match reason.as_str() {
                "download_client" => "no download client works",
                "import" => "it cannot import (a root folder, mount or path mapping)",
                _ => "no indexer can search",
            };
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
        // Counted in the limit's own unit (`*_used`): today's count says nothing about a rolling
        // 24 hours, and a learned or reported limit is not the one set here.
        let per = |unit: &str| match unit {
            "rolling" => "the last 24 hours",
            "hour" => "this hour",
            _ => "today",
        };
        match x.limited.as_deref() {
            Some("rate_limited") | None => {}
            Some(code) => problems.push(problem(
                "warn",
                scope.clone(),
                format!(
                    "Query budget used up ({code}): {} in {}. Searches get only cached answers from it.",
                    x.queries_used,
                    per(&x.queries_unit)
                ),
                see.clone(),
            )),
        }
        if x.grabs_per_day.is_some_and(|g| x.grabs_used >= g) {
            problems.push(problem(
                "warn",
                scope.clone(),
                format!("Grab budget used up: {} in {}.", x.grabs_used, per(&x.grabs_unit)),
                see.clone(),
            ));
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
    let warnings = fold_warnings(
        LogBuffer::global()
            .query(tracing::Level::WARN, None, None, RECENT_WARNING_WINDOW)
            .into_iter()
            .filter(|e| !own_slow_statement(e)),
        RECENT_PROBLEM_LOGS,
    );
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

/// sqlx's slow-statement warning for a query this API ran itself, such as `/database`'s `dbstat`
/// pass over every page (seconds on a large library). It says nothing about the installation, yet the overview
/// listed it among the recent warnings: reading `/database` polluted the next overview. `/logs`
/// still shows it.
fn own_slow_statement(e: &crate::logs::LogEntry) -> bool {
    e.target == "sqlx::query"
        && e.fields.get("path").and_then(Value::as_str).is_some_and(|p| p == BASE || p.starts_with(&format!("{BASE}/")))
}

/// One distinct warning of the overview: the newest entry of its kind (level, module, message,
/// `code` field), how many of that kind the window held and when the first came.
#[derive(Serialize)]
struct RecentWarning {
    #[serde(flatten)]
    entry: crate::logs::LogEntry,
    repeats: usize,
    /// Unix milliseconds.
    first_ts: i64,
}

/// `entries` (oldest first) folded by kind, the `keep` kinds seen last, oldest first. One retry that
/// warns again and again would hide the few warnings that matter; folded, each kind takes one line
/// and says how often it came. The `code` field is part
/// of the kind, as in `/logs/summary`: "indexer request failed" is one message for a rate limit, a
/// timeout and an HTTP 500, and folded without it thirteen of them read as thirteen timeouts of the
/// indexer that failed last.
fn fold_warnings(entries: impl DoubleEndedIterator<Item = crate::logs::LogEntry>, keep: usize) -> Vec<RecentWarning> {
    let mut out: Vec<RecentWarning> = Vec::new();
    type Kind = (String, String, String, Option<String>);
    let kind = |e: &crate::logs::LogEntry| -> Kind {
        let code = e.fields.get("code").and_then(Value::as_str).map(str::to_owned);
        (e.level.clone(), e.target.clone(), e.message.clone(), code)
    };
    let mut seen: std::collections::HashMap<Kind, usize> = std::collections::HashMap::new();
    for e in entries.rev() {
        match seen.get(&kind(&e)) {
            Some(&i) => {
                out[i].repeats += 1;
                out[i].first_ts = e.ts;
            }
            None if out.len() < keep => {
                seen.insert(kind(&e), out.len());
                out.push(RecentWarning { first_ts: e.ts, repeats: 1, entry: e });
            }
            // Another kind past `keep`: older than every kept one, so it is not shown.
            None => {}
        }
    }
    out.reverse();
    out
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
        // Link to the rows counted, not to a queue of mostly healthy downloads.
        let classes: Vec<&str> = [(failed, "failed"), (stalled, "stalled"), (blocked, "import_wait")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(_, c)| c)
            .collect();
        let narrow =
            if classes.is_empty() { "no_progress=true".to_owned() } else { format!("class={}", classes.join(",")) };
        out.push(problem(
            "warn",
            scope.to_owned(),
            format!("Downloads: {}.", parts.join(", ")),
            format!("{BASE}/queue/entries?instance={}&{narrow}", i.id),
        ));
    }
    let filter = crate::db::queue::ActionFilter {
        instance: Some(i.id),
        states: &[crate::db::queue::state::PROPOSED],
        ..Default::default()
    };
    let proposed = crate::db::queue::list_actions(&st.db, &filter, None, 1000).await?.len();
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
    let req = targets::PreviewRequest { definition: target.definition, instance_id: q.instance, target_id: None };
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
struct LoopsQuery {
    instance: i64,
    group: Option<String>,
    limit: Option<usize>,
}

/// Counted imports read at most; far above what loops leave (3 per item by default).
const LOOP_IMPORTS_MAX: i64 = 20_000;

/// How many counted imports and items one value (a group, an indexer, …) stands for.
#[derive(Serialize)]
struct LoopShare {
    /// `null`: unknown (no release group in the name, no mediaInfo for the audio).
    name: Option<String>,
    imports: usize,
    items: usize,
    /// The series' Sonarr id, in `series` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    series_arr_id: Option<i64>,
}

/// The `limit` values with the most imports, by `key`.
fn loop_shares<'a>(
    rows: &[&'a crate::db::outcomes::LoopImport],
    key: impl Fn(&'a crate::db::outcomes::LoopImport) -> (Option<String>, Option<i64>),
    limit: usize,
) -> Vec<LoopShare> {
    // Per value: its imports and the items they went to.
    let mut by: std::collections::HashMap<_, (usize, std::collections::HashSet<i64>)> =
        std::collections::HashMap::new();
    for r in rows {
        let e = by.entry(key(r)).or_default();
        e.0 += 1;
        e.1.insert(r.item_id);
    }
    let mut out: Vec<LoopShare> = by
        .into_iter()
        .map(|((name, series_arr_id), (imports, items))| LoopShare { name, imports, items: items.len(), series_arr_id })
        .collect();
    out.sort_by(|a, b| b.imports.cmp(&a.imports).then(b.items.cmp(&a.items)).then_with(|| a.name.cmp(&b.name)));
    out.truncate(limit);
    out
}

/// What the instance's upgrade loops have in common: the counted imports by release group,
/// indexer, audio and series. The overview names only the top group ("34 of their imports came
/// from the group df68"), and each item's `upgrade_loop` only its own imports, so which series
/// that group loops on, or whether one indexer feeds most loops, took reading every item.
/// `group` keeps only the items with an import from that group (case-insensitive).
async fn upgrade_loops(State(st): State<AppState>, Query(q): Query<LoopsQuery>) -> Result<Json<Value>, ApiError> {
    if q.instance < 1 {
        return Err(ApiError::invalid("instance must be an id."));
    }
    let limit = q.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–100."));
    }
    let group = q.group.as_deref().map(str::trim);
    if group.is_some_and(|g| g.is_empty() || g.chars().count() > 100 || g.chars().any(char::is_control)) {
        return Err(ApiError::invalid("group must be 1–100 characters of text."));
    }
    let (looping, _) = crate::db::outcomes::looping_summary(&st.db, q.instance).await?;
    let all = crate::db::outcomes::looping_imports(&st.db, q.instance, LOOP_IMPORTS_MAX).await?;
    let truncated = all.len() as i64 >= LOOP_IMPORTS_MAX;
    let of_group: Option<std::collections::HashSet<i64>> = group.map(|g| {
        all.iter()
            .filter(|r| r.release_group.as_deref().is_some_and(|rg| rg.eq_ignore_ascii_case(g)))
            .map(|r| r.item_id)
            .collect()
    });
    let rows: Vec<_> = all.iter().filter(|r| of_group.as_ref().is_none_or(|ids| ids.contains(&r.item_id))).collect();
    let items: std::collections::HashSet<i64> = rows.iter().map(|r| r.item_id).collect();
    Ok(Json(json!({
        "instance_id": q.instance,
        "looping_items": looping,
        "group": group,
        "items": items.len(),
        "imports": rows.len(),
        "truncated": truncated,
        "release_groups": as_json(&loop_shares(&rows, |r| (r.release_group.clone(), None), limit))?,
        "indexers": as_json(&loop_shares(&rows, |r| (Some(r.indexer.clone()), None), limit))?,
        "audio": as_json(&loop_shares(&rows, |r| (r.audio.clone(), None), limit))?,
        "series": as_json(&loop_shares(&rows, |r| (Some(r.title.clone()), r.series_arr_id), limit))?,
        "see": format!("{BASE}/items?instance={}&hunt_state=looping&q=<series title>", q.instance),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionsQuery {
    instance: Option<i64>,
    since: Option<i64>,
    rule: Option<String>,
    limit: Option<i64>,
}

/// What became of the releases in the kept *arr request details: how many were sent, renamed away
/// or dropped, by rule and note. Each request's detail names its own releases, so whether a rule
/// drops anything at all, or what it dropped lately, took opening requests one by one. `rule` adds
/// the newest releases that rule decided; with `instance`, `left_out` says how many names and
/// groups its answers leave out right now (indexer-proxy §5.10, §5.12).
async fn release_decisions(
    State(st): State<AppState>,
    Query(q): Query<DecisionsQuery>,
) -> Result<Json<Value>, ApiError> {
    let now = crate::now();
    if q.instance.is_some_and(|i| i < 1) {
        return Err(ApiError::invalid("instance must be an id."));
    }
    let since = q.since.unwrap_or(now - 86_400);
    if !(0..=now + 86_400).contains(&since) {
        return Err(ApiError::invalid("since must be a Unix time in seconds."));
    }
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    let rule = q.rule.as_deref();
    if rule.is_some_and(|r| r.is_empty() || r.len() > 40 || !r.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')) {
        return Err(ApiError::invalid("rule must be a rule's code, e.g. imported_without_fix."));
    }
    let counted = crate::db::indexers::arr_release_decisions(&st.db, q.instance, since).await?;
    let releases: i64 = counted.iter().map(|c| c.3).sum();
    let decisions: Vec<Value> = counted
        .into_iter()
        .map(|(decision, rule, note, n)| json!({ "decision": decision, "rule": rule, "note": note, "releases": n }))
        .collect();
    let samples = match rule {
        Some(rule) => {
            let rows = crate::db::indexers::arr_release_samples(&st.db, q.instance, since, rule, limit).await?;
            let rows: Vec<Value> = rows
                .into_iter()
                .map(|(request, at, instance, indexer, title)| {
                    json!({
                        "arr_request_id": request, "at": at, "instance_id": instance, "indexer_id": indexer,
                        "title": title,
                    })
                })
                .collect();
            Some(rows)
        }
        None => None,
    };
    let left_out = match q.instance {
        Some(instance) => {
            let left = st.titles.blocked(instance).await;
            Some(json!({
                "titles_with_blocked_groups": left.groups.len(),
                "imported_without_fix": left.imported.len(),
                "files_of_violating_items": left.files.len(),
                "removed_no_upgrade": left.removed.len(),
                "removed_no_files": left.no_files.len(),
            }))
        }
        None => None,
    };
    Ok(Json(json!({
        "instance_id": q.instance,
        "since": since,
        "releases": releases,
        "decisions": decisions,
        "rule": rule,
        "samples": samples,
        "left_out": left_out,
        "see": format!("{BASE}/indexers/requests/arr/<arr_request_id>"),
    })))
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
    let targets = super::hunts::log_targets(q.target.as_deref(), q.skip_target.as_deref())?;
    let span = super::hunts::log_span(q.since, q.until)?;
    as_json(&LogBuffer::global().query_window_as(level, search, q.after, q.before, limit, &targets, span, scrub))
        .map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogSummaryQuery {
    source: Option<String>,
    level: Option<String>,
    q: Option<String>,
    target: Option<String>,
    skip_target: Option<String>,
    since: Option<i64>,
    until: Option<i64>,
    limit: Option<usize>,
    /// Keep the slow statements this API ran itself (`/database`), which the summary leaves out.
    include_own_slow: Option<bool>,
}

/// The rows `/logs/summary?source=stored` reads at most: every row the table keeps.
const STORED_SUMMARY_MAX: i64 = crate::db::logs::KEEP_ROWS;

/// One kind of log entry in `/logs/summary`: level, module, message and the `code` field.
#[derive(Serialize)]
struct LogKind {
    level: String,
    target: String,
    message: String,
    code: Option<String>,
    count: usize,
    /// Unix milliseconds of the oldest and newest entry of the kind.
    first_ts: i64,
    last_ts: i64,
    /// The newest entry's `seq` (pass as `before=` + 1 to read around it) and its fields.
    last_seq: u64,
    last_fields: serde_json::Map<String, Value>,
}

/// `entries` (oldest first) folded by kind, most frequent first, and counted per UTC hour.
fn summarize_logs(entries: Vec<crate::logs::LogEntry>, keep: usize) -> (Vec<LogKind>, usize, Vec<(i64, usize)>) {
    let mut kinds: Vec<LogKind> = Vec::new();
    let mut at: std::collections::HashMap<(String, String, String, Option<String>), usize> =
        std::collections::HashMap::new();
    let mut hours: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
    for e in entries {
        *hours.entry(e.ts.div_euclid(3_600_000) * 3600).or_default() += 1;
        let code = e.fields.get("code").and_then(Value::as_str).map(str::to_owned);
        let key = (e.level.clone(), e.target.clone(), e.message.clone(), code.clone());
        match at.get(&key) {
            Some(&i) => {
                let k = &mut kinds[i];
                k.count += 1;
                k.last_ts = e.ts;
                k.last_seq = e.seq;
                k.last_fields = e.fields;
            }
            None => {
                at.insert(key, kinds.len());
                kinds.push(LogKind {
                    level: e.level,
                    target: e.target,
                    message: e.message,
                    code,
                    count: 1,
                    first_ts: e.ts,
                    last_ts: e.ts,
                    last_seq: e.seq,
                    last_fields: e.fields,
                });
            }
        }
    }
    kinds.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_ts.cmp(&a.last_ts)));
    let total = kinds.len();
    kinds.truncate(keep);
    (kinds, total, hours.into_iter().collect())
}

/// The log folded by kind: what happened how often, from when to when, and how many entries per
/// hour. Reading 300 warnings to learn that 120 were WireGuard handshake retries and that 72 slow
/// statements came in one half-hour burst (a storage freeze) took a script; this is one request.
async fn log_summary(State(st): State<AppState>, Query(q): Query<LogSummaryQuery>) -> Result<Json<Value>, ApiError> {
    let level = parse_level(q.level.as_deref().unwrap_or("warn")).ok_or(ApiError::invalid("Unknown log level."))?;
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    let search = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if search.is_some_and(|s| s.chars().count() > 200) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    let targets = super::hunts::log_targets(q.target.as_deref(), q.skip_target.as_deref())?;
    let span = super::hunts::log_span(q.since, q.until)?;
    let source = q.source.as_deref().unwrap_or("memory");
    let entries = match source {
        // Searched in the scrubbed text, as `/logs`, so `q` can't probe what was redacted.
        "memory" => {
            LogBuffer::global().query_window_as(level, search, None, None, crate::logs::CAPACITY, &targets, span, scrub)
        }
        "stored" => {
            if level > tracing::Level::WARN {
                return Err(ApiError::invalid(
                    "Stored logs hold warnings and errors only: level must be error or warn.",
                ));
            }
            let error_only = level == tracing::Level::ERROR;
            crate::db::logs::query(&st.db, error_only, search, None, &targets, span, STORED_SUMMARY_MAX).await?
        }
        _ => return Err(ApiError::invalid("source must be memory or stored.")),
    };
    // The slow-statement warning of `/database`'s own `dbstat` pass says nothing about the installation
    // and, read from a cold cache, can be the commonest kind of a day's warnings.
    let before = entries.len();
    let entries: Vec<_> = if q.include_own_slow.unwrap_or(false) {
        entries
    } else {
        entries.into_iter().filter(|e| !own_slow_statement(e)).collect()
    };
    let own_skipped = before - entries.len();
    let entries_count = entries.len();
    let (from_ts, to_ts) = (entries.first().map(|e| e.ts), entries.last().map(|e| e.ts));
    let (kinds, kinds_total, hours) = summarize_logs(entries, limit);
    Ok(Json(json!({
        "source": source,
        "entries": entries_count,
        "own_slow_statements_skipped": own_skipped,
        "from_ts": from_ts,
        "to_ts": to_ts,
        "kinds_total": kinds_total,
        "kinds": as_json(&kinds)?,
        "per_hour": hours.into_iter().map(|(hour, count)| json!({ "hour": hour, "count": count })).collect::<Vec<_>>(),
    })))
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
    fn only_this_apis_own_slow_statements_leave_the_overview() {
        let entry = |target: &str, path: Option<&str>| crate::logs::LogEntry {
            seq: 1,
            ts: 0,
            level: "warn".into(),
            target: target.into(),
            message: "slow statement: execution time exceeded alert threshold".into(),
            fields: path.map(|p| [("path".to_owned(), json!(p))].into_iter().collect()).unwrap_or_default(),
        };
        assert!(own_slow_statement(&entry("sqlx::query", Some("/api/v1/ai/database"))));
        assert!(own_slow_statement(&entry("sqlx::query", Some("/api/v1/ai"))));
        for kept in [
            entry("sqlx::query", Some("/api/v1/items")),
            entry("sqlx::query", Some("/api/v1/aircraft")),
            entry("sqlx::query", None),
            entry("predatarr::indexers::service", Some("/api/v1/ai/database")),
        ] {
            assert!(!own_slow_statement(&kept), "{}", kept.target);
        }
    }

    #[test]
    fn loop_imports_are_counted_per_value_and_item() {
        let import = |item_id: i64, group: Option<&str>, title: &str| crate::db::outcomes::LoopImport {
            item_id,
            title: title.into(),
            series_arr_id: Some(item_id / 10),
            release_group: group.map(Into::into),
            indexer: "NZBdemo".into(),
            audio: None,
        };
        let all = [
            import(11, Some("df68"), "A"),
            import(11, Some("df68"), "A"),
            import(12, Some("df68"), "A"),
            import(21, None, "B"),
            import(22, Some("flux"), "B"),
        ];
        let rows: Vec<_> = all.iter().collect();
        let groups = loop_shares(&rows, |r| (r.release_group.clone(), None), 10);
        let seen: Vec<_> = groups.iter().map(|s| (s.name.as_deref(), s.imports, s.items)).collect();
        assert_eq!(
            seen,
            [(Some("df68"), 3, 2), (None, 1, 1), (Some("flux"), 1, 1)],
            "most imports first, then by name"
        );
        let series = loop_shares(&rows, |r| (Some(r.title.clone()), r.series_arr_id), 1);
        assert_eq!((series.len(), series[0].series_arr_id, series[0].imports), (1, Some(1), 3), "limit keeps the top");
        let v = serde_json::to_value(&groups[0]).unwrap();
        assert!(v.get("series_arr_id").is_none(), "{v}");
    }

    #[test]
    fn repeated_warnings_fold_into_one_line_each() {
        let entry = |seq: u64, target: &str, message: &str| crate::logs::LogEntry {
            seq,
            ts: seq as i64 * 1000,
            level: "warn".into(),
            target: target.into(),
            message: message.into(),
            fields: [("n".to_owned(), json!(seq))].into_iter().collect(),
        };
        let mut log = vec![entry(1, "a", "x"), entry(2, "boringtun", "HANDSHAKE")];
        log.extend((3..50).map(|s| entry(s, "boringtun", "HANDSHAKE")));
        log.push(entry(50, "a", "x"));
        log.push(entry(51, "b", "y"));
        let folded = fold_warnings(log.clone().into_iter(), 50);
        let lines: Vec<(&str, usize, i64, i64)> =
            folded.iter().map(|w| (w.entry.target.as_str(), w.repeats, w.first_ts, w.entry.ts)).collect();
        assert_eq!(lines, [("boringtun", 48, 2000, 49_000), ("a", 2, 1000, 50_000), ("b", 1, 51_000, 51_000)]);
        assert_eq!(folded[1].entry.fields["n"], 50, "the newest of a kind is shown");
        let v = serde_json::to_value(&folded[0]).unwrap();
        assert_eq!(
            (v["seq"].as_u64(), v["repeats"].as_u64(), v["first_ts"].as_i64()),
            (Some(49), Some(48), Some(2000))
        );

        // Only the kinds seen last; older kinds don't count into them.
        let two = fold_warnings(log.into_iter(), 2);
        let kinds: Vec<(&str, usize)> = two.iter().map(|w| (w.entry.target.as_str(), w.repeats)).collect();
        assert_eq!(kinds, [("a", 2), ("b", 1)]);
        assert!(fold_warnings(std::iter::empty(), 50).is_empty());

        // One message with two codes is two kinds.
        let coded = |seq: u64, code: &str| crate::logs::LogEntry {
            fields: [("code".to_owned(), json!(code))].into_iter().collect(),
            ..entry(seq, "indexers", "indexer request failed")
        };
        let folded = fold_warnings([coded(1, "limited"), coded(2, "limited"), coded(3, "unreachable")].into_iter(), 50);
        let kinds: Vec<(&str, usize)> =
            folded.iter().map(|w| (w.entry.fields["code"].as_str().unwrap(), w.repeats)).collect();
        assert_eq!(kinds, [("limited", 2), ("unreachable", 1)]);
    }

    #[test]
    fn the_log_summary_counts_kinds_by_code_and_entries_per_hour() {
        let at = |seq: u64, ts: i64, target: &str, code: Option<&str>| crate::logs::LogEntry {
            seq,
            ts,
            level: "warn".into(),
            target: target.into(),
            message: "m".into(),
            fields: code.map(|c| serde_json::Map::from_iter([("code".to_owned(), json!(c))])).unwrap_or_default(),
        };
        let h = 3_600_000;
        let log = vec![
            at(1, 10 * h + 5, "a", Some("x")),
            at(2, 10 * h + 9, "b", None),
            at(3, 11 * h, "a", Some("y")),
            at(4, 11 * h + 1, "a", Some("x")),
            at(5, 12 * h + 2, "a", Some("x")),
        ];
        let (kinds, total, hours) = summarize_logs(log, 2);
        assert_eq!(total, 3);
        // Most frequent first; the same message under another code is another kind.
        let got: Vec<_> =
            kinds.iter().map(|k| (k.target.as_str(), k.code.as_deref(), k.count, k.first_ts, k.last_seq)).collect();
        assert_eq!(got, [("a", Some("x"), 3, 10 * h + 5, 5), ("a", Some("y"), 1, 11 * h, 3)]);
        assert_eq!(kinds[0].last_ts, 12 * h + 2);
        assert_eq!(kinds[0].last_fields["code"], "x");
        assert_eq!(hours, [(36_000, 2), (39_600, 2), (43_200, 1)]);
        let (kinds, total, hours) = summarize_logs(vec![], 50);
        assert!(kinds.is_empty() && total == 0 && hours.is_empty());
    }

    #[test]
    fn every_listed_endpoint_has_a_route() {
        // The route table above and ENDPOINTS list the same paths; a typo shows in the HTTP test
        // (tests/ai_api.rs), which fetches every entry.
        let mut seen = std::collections::HashSet::new();
        assert!(ENDPOINTS.iter().all(|(p, _, _)| p.starts_with('/') && seen.insert(*p)));
    }

    #[test]
    fn every_route_is_listed() {
        // The other way round: a route missing from ENDPOINTS works but no agent finds it.
        let source = include_str!("ai.rs");
        let routed: Vec<String> = source
            .split(".route(&format!(\"{BASE}")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .map(|p| p.replace("{{", "{").replace("}}", "}"))
            .filter(|p| !p.is_empty() && p != "/" && p != "/{*rest}")
            .collect();
        assert!(routed.len() > 80, "{routed:?}");
        for p in routed {
            assert!(ENDPOINTS.iter().any(|(e, _, _)| *e == p), "{p} is routed but not in ENDPOINTS");
        }
    }
}
