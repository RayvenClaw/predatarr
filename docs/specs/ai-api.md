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
no event stream. Two endpoints read live from the *arr with the stored key (`preflight`, `tags`);
neither writes there.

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
| `/database` | SQLite size, free pages, journal mode, rows per table, applied migrations. |
| `/logs` | The in-memory log ring (10 000 entries since the last start), filtered by `level`, `q`, `after`, `limit`. |

`problems` are derived: a paused or never-synced instance, a failed last sync, hunt cycles
failing in a row (with the error code), a closed schedule window, a hunt past the import timeout,
an indexer that is degraded or disabled (with its last error) or out of daily budget, and indexer
links whose sync to the *arr failed. Each has a `severity`, a `scope`, a `message` and `see`, the
endpoint to read next.

The rest mirrors the GUI: instances (with `preflight`, `tags`, `assignments`, `bazarr`, `indexers`,
`indexer-sync`, `proxy-key`, `release-filter`), targets, indexers (with `usage`, `stats`, `cache`), items (with
`facets`), stats, history, outcomes, hunts, queue actions and entries, discovery (settings, status,
rules, candidates), titles (with sources, stats, renames), the audit log, API and AI key lists
(names and last use only), sessions and system status. Query parameters and response shapes are
those of the regular endpoints (`/api/v1/openapi.json`).

## 6. Using it

```sh
curl -sS --cacert ca.pem -H "Authorization: Bearer $AI_KEY" https://predatarr:8080/api/v1/ai/overview
```

Not goals: writing anything, acting on a finding, streaming, or exposing the host's own logs
(the ring holds what predatarr logged since it started; successful requests are not in it).
