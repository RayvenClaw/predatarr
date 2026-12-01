# AI API: a read-only view for debugging agents

Status: implemented. Companion to [SPEC.md](../SPEC.md).

## 1. Goal

An AI agent (Claude Code, for one) that helps debug an installation should look at the real
configuration and state instead of guessing: settings, instances and their sync and hunt state,
indexers and their errors, queue decisions, the log ring, the audit log. It must not be able to
change anything, and it must never see a stored credential.

## 2. Keys

The admin creates **AI keys** in Settings → AI keys (`POST /api/v1/ai-keys {"name"}`; list and
revoke with `GET` and `DELETE /api/v1/ai-keys[/{id}]`). A key reads `pdai_<id>_<64 hex>`, is shown
once, and only its SHA-256 is stored (table `ai_key`, migration 0024; stripped from the database
snapshot like `api_key`). Creating and revoking one is an audit event (`ai_key_created`,
`ai_key_revoked`); using one is not (its `last_used_at` is kept).

- The key goes in `Authorization: Bearer <key>` (or `X-Api-Key`).
- It opens **only** `/api/v1/ai/*`. On any other route it is an unknown credential: 401.
- A session, a regular API key or the proxy header open **nothing** under `/api/v1/ai`: 401.
  The two credential kinds cannot stand in for each other.
- Comparison is constant time; unknown id and wrong secret answer alike.
- Like the rest of the API it needs https (plain http serves the indexer proxy and `/health`
  only).

## 3. Read-only by construction

`/api/v1/ai` is a router of its own, behind its own authentication layer (`require_ai_key`), with
`GET` routes only: any other method answers 405 to a valid key and 401 to anyone else. There is
no event stream. Some endpoints read live from the *arr with the stored key (`preflight`, `tags`,
`formats`, `health`, `delay`, `extra-files`, `indexer-sync/preview`, `webhook/preview`, the
discovery Sonarr options and TVDB suggestions); none writes there. The GUI's dry runs that are
`POST`s there (target and discovery rule previews, the title matcher) are `GET`s here that run on
stored definitions or query parameters and apply nothing.

## 4. No secrets, twice

1. **By source.** The endpoints are the GUI's own read handlers (plus the few below). None returns
   a stored credential: the *arr, Bazarr and indexer API keys and the outbound proxy URL are
   `*_set` flags, password hashes and session tokens are not selected, the encryption key and
   `PREDATARR_ADMIN_PASSWORD` are not in `/config`.
2. **By filter.** Every JSON answer is rewritten before it leaves: object values under keys named
   like `api_key`, `password`, `secret`, `token`, `authorization` become `[redacted]`, and strings
   have predatarr keys (`pdt_…`, `pdai_…`), bare 32-character hex strings (an *arr key),
   `apikey=` / `?key=` / `token=` / `password=` values, `X-Api-Key:` and `Authorization:` values
   and `user:pass@` in URLs replaced. This catches what no schema can: a log line or an upstream
   error text that quotes a URL with its key. A 40-character info hash is left alone. An answer
   that is not valid JSON is not passed on (500).

## 5. Endpoints

`GET /api/v1/ai` lists them with their query parameters (the integration test fetches every
entry, so the list matches the router). All paths below are under `/api/v1/ai`.

New for this API:

| Endpoint | Gives |
|---|---|
| `/overview` | One call to start from: version, uptime, `problems` (see below), runtime config, instances with settings and sync/hunt state, findings per instance, indexers, discovery, the last 50 warnings. |
| `/config` | The environment configuration: bind address, data dir, auth mode, trusted proxies, public origin, base path, TLS mode and hosts, plain-http rules, log filter, whether the admin password, contact and extra CA are set. |
| `/database` | SQLite size, free pages and bytes, `auto_vacuum` mode, journal mode, rows and bytes (table and indexes) per table, applied migrations. |
| `/openapi.json` | The OpenAPI document (the same as `/api/v1/openapi.json`, which an AI key cannot open). |
| `/logs` | The in-memory log ring (10 000 entries since the last start), filtered by `level`, `q`, `after`, `before`, `limit`, and by module: `target` keeps and `skip_target` leaves out comma-separated target prefixes (at most 8 each; `predatarr::usenet` covers `predatarr::usenet::pool`, so `skip_target=boringtun` hides the WireGuard handshake noise), and by time: `since` (included) and `until`, Unix seconds. |
| `/logs/summary` | The log folded by kind (level, module, message and the `code` field): `count`, `first_ts` and `last_ts`, the newest entry's `last_seq` and `last_fields`, most frequent first (`limit` 1–200 kinds, default 50; `kinds_total` says how many there were), and `per_hour`: entries per UTC hour, so a burst (a storage freeze filling the log with slow statements) shows at once. `source=memory` (the ring, default) or `stored` (the table, warnings and errors only); `level` (default `warn`), `q`, `target`, `skip_target`, `since`, `until` as `/logs`. The slow-statement warnings of this API's own queries (`/database`'s `dbstat` pass, seconds on a cold cache) are left out and counted in `own_slow_statements_skipped`; `include_own_slow=true` keeps them. |

| `/streams` | Native NZB streaming, live: the registry (built or not, the providers it was built from, the limits) and every session: owner, indexer, phase, the failure code, message and **internal detail**, a timeline of when each phase began, the NZB and release summaries, health, counters. |
| `/streams/{id}` | One live session in full: every file of the NZB (parts, size), what each was recognised as, the size and parts of the posted files behind the media, the health reasons, the gap counters, the segment plan, tracks and codec strings. Streams come from manual searches, so nothing names the release: no title, subject, file name, track name or link (docs/specs/streaming.md §13). |
| `/streams/history` | The last 100 streams that ended (failed, stopped, idle, settings changed), same detail, newest first; in memory, so only since the last start. |
| `/download-clients` | The download clients a release can be sent to: kind, on or off, https, whether a proxy and a category are set, the last send and its failure code, and how many instances have the release push on. No name, address, key or category. |
| `/nzb-library` | The NZB Library: each saved entry's id, indexer, sizes, dates, folder, whether it has a poster, and the size of its remembered start; folders by id and parent; watch-progress counts; and counts of what the name suggestions would find (`series`, `movies`, `would_rename`). No release or folder name, NZB or key. |
| `/usenet/providers` | The Usenet provider settings (password and CA text never returned) and `/usenet/guide` the connection guide: the GUI's own read handlers. |
| `/system/problems` | Everything wrong now in one list (paused instances, failing or disabled indexers, paused Usenet providers, low disk, a failed integrity check or snapshot), errors first; names are the ones the user gave. `/system/status` carries the jobs with last and next run, disk space and the integrity check (spec §7.13). |
| `/users` | Who can sign in: username, last sign-in, two-factor on or off, open sessions. No hashes. |
| `/logs/stored` | Warnings and errors kept in the database across restarts (default 14 days, at most 20 000), scrubbed when written. `level=error\|warn`, `q`, `target`, `skip_target`, `since`, `until`, `before`, `limit`. |
| `/logs/level` | The log filter in force, the one from `PREDATARR_LOG`, and whether it was changed at run time. |
| `/usenet/runtime` | Live state of each provider's connection pool: connections in use, idle and allowed, the circuit breaker (closed, open with the time to retry, half-open), dials ok and failed, the last error (a failed dial or what broke a connection, e.g. `i/o error: ConnectionReset` or `server is busy or limiting connections (status 502)`), `throttled` ("try later" answers) with `dial_hold_retry_in_ms` while new connections wait, reuse, broken and cancelled returns; the fetcher's counters (cache hits, fetched, joined, missing, unavailable, retries, `waits` for reads that waited out a paused provider) and the article cache size. |

`problems` are derived: a paused or never-synced instance, a failed last sync, hunt cycles
failing in a row (with the error code), a closed schedule window, a hunt past the import timeout,
an indexer that is degraded or disabled (with its last error) or out of daily budget, indexer
links whose sync to the *arr failed, a Bazarr error, failed or stalled downloads, downloads without progress (`queue_no_progress_after`, queue-automation §5.8) and finished ones
waiting for an import past `queue_blocked_after`, queue actions waiting for approval, downloaded
files below the quality their release name claimed in the last 7 days (`info`, queue-automation
§10), a failed (or
erroring) last discovery run, a title source whose last pass failed, a failed last database
snapshot, and a database file that is
mostly free pages (over 256 MB and half the file). Each has a `severity`, a `scope`, a `message` and `see`, the
endpoint to read next.

Dry runs, as `GET`s of the GUI's previews:

| Endpoint | Gives |
|---|---|
| `/targets/{id}/preview[?instance=]` | `POST /targets/preview` for the stored target. |
| `/discovery/rules/{id}/preview` | `POST /discovery/rules/preview` for the stored rule. |
| `/titles/match?instance=&release=[&media_id=]` | `POST /titles/match`: what the proxy does with one release title. |
| `/instances/{id}/release-filter/diagnostics[?samples=&recent=]` | AI only: why the release filter kept releases unsure since the start, counted by rule, parser reason, format condition and language reason, with examples (release-filter §7.1). |
| `/indexers/requests/decisions[?instance=&since=&rule=&limit=]` | AI only: the releases of the kept *arr request details (indexer-proxy §8.6) counted by decision, rule and note since `since` (a day ago); `rule=` adds the newest releases that rule decided, and `instance=` how many names and groups its answers leave out now (`left_out`, indexer-proxy §5.10, §5.12). |

The rest mirrors the GUI's read endpoints one to one: instances (with `preflight`, `tags`,
`assignments`, `bazarr`, `indexers`, `indexer-sync` and its `preview`, `webhook` and its `preview`,
`formats`, `health`, `delay`, `extra-files`, `proxy-key`, `release-filter`), targets and
`languages`, indexers (with `usage`, `stats` (both with the counters of the Usenet grab check,
indexer-proxy §5.8), `answers`, `requests`, `cache`), items (with
`facets`; an item shows `original_override` and `waiver`, SPEC §4.4; `?subs_unclear=true` lists
the items unclear subtitle data decides), the library (`/library`, its `facets` and one title with episodes and files,
library-browser spec), the database snapshot schedule (`/backup/schedule`: last run, size, error,
snapshots kept), stats, history, outcomes, the backlog forecast, hunts, queue actions and entries, quality claims and their
summary (queue-automation §10: what release names claimed against what the files were, the
evidence for a future filter rule), discovery (settings, status, rules, candidates and their TVDB
and TMDB suggestions, Sonarr and Radarr options), titles (with languages, sources,
stats, yield (what the extra searches of language titles brought), renames), the audit log, API and AI key lists (names and last use only), sessions and
system status. Query parameters and response shapes are those of the regular endpoints
(`/api/v1/ai/openapi.json`).

Left out on purpose: the event stream (`/events`), posters and covers (images), the backup
downloads (`/backup/config` holds the whole setup and `/backup/database` and the snapshots the raw
file), `/auth/me`, and the
Prowlarr import inventory (it needs a Prowlarr key in the request).

## 6. Using it

```sh
curl -sS --cacert ca.pem -H "Authorization: Bearer $AI_KEY" https://predatarr:8080/api/v1/ai/overview
```

Not goals: writing anything, acting on a finding, playing a stream (the `/streams` endpoints only describe them), or exposing the host's own logs
(the ring holds what predatarr logged since it started; successful requests are not in it).
