# Webhook: the *arr tells predatarr when something happened

Status: built (2026-10-25) through W2, except the e2e of §10 (`tests/e2e_webhook.rs`, not written yet: it needs the shared `compose.test.yaml` stack). Feature 1 of [arr-settings.md](arr-settings.md), whose shared rules
apply. Probe findings (**P:**) are from [arr-settings-probe/probe-output.txt](arr-settings-probe/probe-output.txt)
(Radarr 6.4.4, Sonarr 4.0.20). Replaces SPEC §1's "webhook-triggered re-evaluation" (Later).

## 1. Goal

predatarr learns about grabs, imports and file changes by polling: every hunt tick reads
`GET /api/v3/history/since` and refetches the items those events touched (SPEC §5.4). A busy worker ticks
every 5 s, but an idle one only every `cycle_interval` (default 15 min), and a movie or series added in the
*arr is not seen until the next full sync (default daily). So a finding that an import fixed stays open for
up to 15 minutes, a new movie is missing from Findings for up to a day, and queue automation looks at a fresh
grab only at the next cycle.

With one `Webhook (predatarr)` connection in each *arr, the *arr calls predatarr when something happens, and
predatarr does at once what the next poll would have done. The webhook is only a wake-up: what changed is
still read from the *arr's API, never taken from the payload, so a lost, late, repeated or forged call
cannot make predatarr wrong, only early or late.

Event times in Outcomes and hunt tracking already come from the *arr's history records; the webhook shortens
the time until predatarr notices, it does not change those times.

Not goals: acting on payload contents (release names, scores), per-event switches, a webhook for Bazarr or
Prowlarr, replacing the history poll.

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| The webhook nudges, the API stays the truth | Payloads are a second, partial copy of state (**P:** a Test event carries made-up ids; a Grab carries no file). Reading through the same code as polling keeps one path to the database | Applying payloads directly: two code paths, trusts the sender with state |
| HTTP Basic with a per-instance secret | **P:** both apps send `Authorization: Basic` with the configured username and password on the first request, and mask the password on read-back (`********`). Nothing secret sits in the URL, which the *arr shows in its UI and its error messages (**P:** the save error quotes the full URL) | A secret in the URL path or query: printed by the *arr. The `headers` field (**P:** exists, `keyValueList`): not masked on read-back in the schema (privacy `normal`) |
| One entry per instance, all useful events on | The *arr has no per-event cost; a single entry is easy to prove as predatarr's | One entry per event kind |
| Plain http allowed for `POST /hooks/{id}` from private networks | The *arr rejects predatarr's self-signed certificate by default (indexer-proxy.md §12.6); the same exception as `/torznab` (§9.4) | Requiring the CA in the *arr |
| Always answer an authenticated call with `204`, at once | **P:** a test the receiver answers with 500 fails the save; a failing receiver is put into the *arr's notification backoff (`NotificationStatus` escalation). **P:** the *arr waits for the answer (a 40 s receiver held the test for 40 s) | Doing the work in the request; answering 4xx to a body predatarr cannot use |

## 3. Setup (user view)

1. Instance → Overview → **Webhook**. The card shows the address the *arr reaches predatarr at (the same
   value index sync uses, e.g. `http://predatarr:9797`; editing it here changes it there too).
2. Switch **Webhook** on. predatarr creates `Webhook (predatarr)` in the *arr (Settings → Connect). The *arr
   tests it while saving (**P:** every save sends a `Test` event and fails unless it gets a 2xx), so the card
   shows *Last test received* right away, or the *arr's error ("Unable to send test message …").
3. From then on the card shows the last event and its time. The *arr's own **Test** button works too.
4. Switching it off deletes the entry from the *arr (only predatarr's, §6.3).

## 4. The receiving endpoint

```
POST {base}/hooks/{instance_id}
Authorization: Basic base64("predatarr:" + secret)
Content-Type: application/json
```

| Concern | Rule |
|---|---|
| Credential | Username `predatarr`, password the instance's hook secret: 32 random bytes as 64 hex characters, encrypted at rest (AAD `hooksecret:<instance id>`), compared in constant time. While a rotation (§6.5) is being pushed, the pending secret is accepted too |
| Denied | Unknown instance, webhook `off`, missing or malformed header, wrong username or secret: all `401` with the same empty JSON error, so ids cannot be probed. Each failure counts in the login throttle under (`hook:<instance id>`, peer IP); a locked pair gets `429` |
| Separate class | A session cookie, predatarr API key, AI key or proxy key opens nothing here, and the hook secret opens nothing else. `csrf_guard` skips this path only (it has no cookie authority); the route is not in the OpenAPI document, like `/torznab` |
| Transport | https, or plain http from `PREDATARR_PLAIN_HTTP_NETS` (`plain_guard` allows `POST` of exactly `/hooks/<digits>`) |
| Body | `application/json`, at most 1 MiB (**P:** events are 1–2 KB; a season pack's Download lists every episode and file). Larger: `413`. Parsed leniently: only `eventType`, `movie.id`, `series.id`, `episodes[].id`, `isUpgrade` are read, each id an integer 1 – 2^53. Anything else is ignored |
| Answer | `204` for every authenticated request, also when the body is not JSON or the event unknown (counted as `ignored`). The answer never waits for the work |
| Logged | Method, path, status and latency like every request; never a header or the body. One `debug` line per event: instance, event type, ids count |

## 5. What each event does

Hints are merged per instance (§5.1); the worker acts on them under the instance lock, exactly as a poll would.

| `eventType` (**P:** observed) | App | Effect |
|---|---|---|
| `Test` | both | Nothing but `last_test_at` |
| `Grab` | both | Track now; queue scan now when queue automation is not `off` (a download can be prechecked minutes earlier) |
| `Download` (import; `isUpgrade` for an upgrade; Sonarr also sends one per completed download with `episodeFiles`) | both | Track now: the history read refetches the item and re-evaluates it, so a fixed finding closes and its hunt settles |
| `Rename`, `MovieFileDelete`, `EpisodeFileDelete` | | Track now |
| `MovieAdded`, `SeriesAdd` | | Refetch that movie or series (`refetch` inserts it and evaluates it; today it waits for the full sync) |
| `MovieDelete`, `SeriesDelete` | | Refetch it (a 404 deletes it locally) |
| `ManualInteractionRequired` | both | Queue scan now (this is the case queue automation exists for) |
| `Health`, `HealthRestored` (not observed, §11) | both | Re-read the health list ([arr-health.md](arr-health.md)) |
| `ApplicationUpdate` | both | Re-read `system/status` (version) |
| anything else | | Ignored, counted |

Not enabled: `onMovieFileDeleteForUpgrade` / `onEpisodeFileDeleteForUpgrade` (the upgrade's `Download` covers
it). `includeHealthWarnings` is on, so warnings arrive as well as errors.

### 5.1 Coalescing and limits

- A hint is `{track, queue, health, status, movies: set, series: set}`; calls merge into the instance's
  pending hint and send one `Control::Nudge` to its worker (the channel holds one; more are dropped, the hint
  already carries them).
- The worker runs a nudge pass at most every 2 s: refetch the hinted ids, then one `tick` with
  `cycle_due = false` (track, then the next planned dispatch, which the usual caps and quiet hours still gate),
  then the queue scan, health and status reads if asked. A burst of 50 calls is one pass.
- At most 500 ids per instance per minute are refetched from hints; beyond that the ids are dropped and a full
  sync is requested (at most one per hour from hints). So a stolen secret can cost predatarr bounded reads of
  the *arr and nothing else.
- A paused or disabled instance keeps no hints. A nudge never plans a cycle and never sends a search by itself.

## 6. The entry in the *arr

### 6.1 Level (per instance)

| Level | Behaviour |
|---|---|
| `off` (default) | Writes nothing. The endpoint denies every call. If a managed entry exists, it is deleted when switched off |
| `on` | Creates the entry when there is none, repairs it when it drifted (§6.4) |

### 6.2 Desired resource

Built from `GET /api/v3/notification/schema` (implementation `Webhook`), never hard-coded (**P:** the schema
lists `url`, `method` (1 POST, 2 PUT), `username`, `password`, `headers`, the `on*` flags and
`includeHealthWarnings`; Radarr and Sonarr differ in the flags).

| Field | Value |
|---|---|
| `name` | `Webhook (predatarr)` (**P:** names must be unique: "Should be unique") |
| `fields.url` | `<address>/hooks/<instance id>` |
| `fields.method` | `1` (POST) |
| `fields.username` / `password` | `predatarr` / the hook secret |
| `fields.headers` | left as the schema has it (empty) |
| `onGrab`, `onDownload`, `onUpgrade`, `onRename`, `onHealthIssue`, `onHealthRestored`, `onApplicationUpdate`, `onManualInteractionRequired` | true |
| Radarr: `onMovieAdded`, `onMovieDelete`, `onMovieFileDelete` · Sonarr: `onSeriesAdd`, `onSeriesDelete`, `onEpisodeFileDelete`, `onImportComplete` | true |
| `on…FileDeleteForUpgrade` | false |
| `includeHealthWarnings` | true |
| `tags` | `[]` (all items) |

Only flags whose `supportsOn…` is true in the schema are set; unknown future flags stay at the schema default.

### 6.3 Managed entry

An *arr notification is predatarr's if **all** hold: implementation `Webhook`; name ends in ` (predatarr)`;
the `url` field's path ends in `/hooks/<this instance id>` (any origin, so a changed address is repaired, not
duplicated); username `predatarr`. Anything else is unmanaged: never changed or deleted, listed in the preview.
Two managed entries (a manual copy): the lower id is kept, the other deleted. An unmanaged entry already named
`Webhook (predatarr)` blocks the create; the preview says so and asks to rename it in the *arr.

### 6.4 Sync

1. Read `GET /api/v3/notification` (one call) and, for a create or update, the schema.
2. Plan: `create` (none managed), `update` (managed, but `url`, `method`, `username`, a flag,
   `includeHealthWarnings` or `name` differ, or the pushed secret version is not the current one), `delete`
   (level `off`, or a duplicate), or nothing. The password is never compared from the read-back (**P:** it is
   `********`); predatarr compares the secret version it stored when it last pushed.
3. Apply: `POST /api/v3/notification`, `PUT /api/v3/notification/{id}` (the read-back resource with the owned
   fields replaced and the real password), `DELETE /api/v3/notification/{id}`. A create makes the *arr send a
   `Test` that must reach predatarr (**P:** a `PUT` sent none); if the address is wrong the *arr answers
   400 with its message, which is stored as `last_sync_error` and shown, scrubbed.
4. Store `arr_notification_id`, `pushed_hash` (SHA-256 of the canonical desired resource without the secret,
   plus the secret version), `last_synced_at`, `last_sync_error`.

Triggers: switching on or off, an address change, a secret rotation, **Sync now**, and a drift check every
6 hours (one GET, a write only if the plan is not empty). Its own per-instance
mutex; not limited by quiet hours (it sends no searches).

### 6.5 Secret rotation

`POST /instances/{id}/webhook/rotate`: a new secret is stored as *pending*, pushed with an update, and only
then made current (the old one stops working). While the push runs, both are accepted, so the *arr's save test
passes. If the push fails, nothing changes and the error is returned. The secret is never shown.

### 6.6 Safety rules for writes into the *arr

- Guard allowlist: `GET /api/v3/notification`, `GET /api/v3/notification/schema`, `POST /api/v3/notification`
  (implementation `Webhook` only), `PUT /api/v3/notification/{digits}` and `DELETE /api/v3/notification/{digits}`
  without a query. Nothing else under `/notification`.
- Delete and update only for entries that pass §6.3.
- Every write is audit-logged (`webhook_created`, `webhook_updated`, `webhook_deleted`, `webhook_rotated`):
  instance, *arr id, fields changed, never the secret.

## 7. Data model (migration `0030_arr_webhook.sql`, STRICT)

| Column | |
|---|---|
| `instance_id` | PK, references `instance(id)` ON DELETE CASCADE |
| `level` | `off` \| `on`, default `off` |
| `secret_enc`, `pending_secret_enc` | BLOB, nullable; AAD `hooksecret:<instance id>` (the pending one `hooksecret:<instance id>:pending`) |
| `rotated_at` | INTEGER |
| `arr_notification_id`, `pushed_hash`, `last_synced_at`, `last_sync_error` | sync state |
| `last_event_at`, `last_event_type`, `last_test_at`, `events_received`, `events_ignored` | receiving state; written off the request path |
| `updated_at` | INTEGER NOT NULL |

The address stays in `indexer_sync.proxy_url`; a webhook switched on for an instance without an
`indexer_sync` row creates one with level `off`.

## 8. HTTP API (`/api/v1`, session cookie or `X-Api-Key`; writes audit-logged)

| Endpoint | |
|---|---|
| `GET /instances/{id}/webhook` | `{level, address, hook_url, secret_set, rotated_at, entry: {state: "synced" \| "pending" \| "missing" \| "error", arr_id, last_synced_at, last_error}, last_event_at, last_event_type, last_test_at, events_received, events_ignored}` |
| `PUT /instances/{id}/webhook` | `{level, address?}`; `address` is validated like `proxy_url` (http/https, no credentials or query) and also changes index sync's address. Queues a sync; answers the new state |
| `GET /instances/{id}/webhook/preview` | `{action: "create" \| "update" \| "delete" \| "none", changes: [field names], unmanaged: [names], blocked?: "name_taken" \| "address_required"}` |
| `POST /instances/{id}/webhook/sync` | applies now; `{ok, action, error?}` |
| `POST /instances/{id}/webhook/rotate` | §6.5 |

Error codes: `address_required`, `arr_rejected` (the *arr's message, scrubbed), plus the existing *arr errors.

## 9. GUI, AI API, backup

- **Instance → Overview → Webhook card**, beside the Bazarr card: on/off switch, the address (with "Also used
  by index sync"), status line (*Last event: Download, 2 min ago* · *No event yet* · the last error), **Sync
  now**, **Rotate secret**, and what a switch would change (the preview, one line).
- **AI overview problems**: webhook `on` with a `last_sync_error` (error), or `on` without an address (warn).
  `/api/v1/ai/instances/{id}/webhook` mirrors the GET (no secret; the redaction filter covers it anyway).
- **Backup**: not part of the configuration backup. A restore must not create *arr entries, and the
  secret cannot leave predatarr; switching the webhook on again after a restore makes a new one.

## 10. Tests (all in containers, SPEC §11)

| Where | What |
|---|---|
| `src/webhook/*` unit tests | planner table (create, update per field, secret version, no-op, delete when off, duplicate, unmanaged same name, other instance's URL, other username); payload parsing against the probe's recorded payloads (Radarr and Sonarr, every event type) including ids out of range and non-JSON; hint merging and the per-minute id cap |
| `tests/webhook_api.rs` (mock *arr) | sync creates the entry with the expected body (flags per kind, `includeHealthWarnings`, Basic credentials); `off` deletes only the managed entry; rotation pushes the new secret and the old one stops working; settings API validation; audit rows; no secret in any API answer or log line |
| `tests/webhook_receive.rs` | right credentials → 204 at once; wrong secret, other instance's secret, unknown instance, level `off`, no header → identical 401; throttle → 429; session cookie and API key → 401; body over 1 MiB → 413; non-JSON → 204 and counted ignored; `MovieAdded` makes the worker GET that movie and the item appears; `Grab` runs a queue scan; ten calls in a burst → one pass |
| `tests/proxy_listener.rs` additions | plain http: `POST /hooks/1` reaches the handler from a private peer; `GET /hooks/1` and `/hooks/x` still get `421` |
| `tests/e2e_webhook.rs` (real Radarr and Sonarr in `compose.test.yaml`) | switching on creates the entry and the *arr's save test reaches predatarr (`last_test_at`); a movie added in Radarr and a series added in Sonarr appear in predatarr within 15 s without a sync; switching off removes the entry and leaves an unmanaged webhook alone |

## 11. Probe results

**P:** quoted from the probe, Radarr 6.4.4 and Sonarr 4.0.20, identical unless noted:

- Schema: `url (url); method (select: 1 POST, 2 PUT); username (privacy userName); password (privacy password);
  headers (keyValueList)`, top level `includeHealthWarnings`, `tags`. Radarr flags: `onGrab onDownload onUpgrade
  onRename onMovieAdded onMovieDelete onMovieFileDelete onMovieFileDeleteForUpgrade onHealthIssue
  onHealthRestored onApplicationUpdate onManualInteractionRequired`. Sonarr: `onSeriesAdd onSeriesDelete
  onEpisodeFileDelete onEpisodeFileDeleteForUpgrade onImportComplete` instead of the movie ones.
- Saving: the *arr sends a `Test` event; a receiver answering 401 or 500 fails the save with 400 "Unable to
  send test message: … HTTP request failed: [401:Unauthorized] [POST] at [<url>]", also with
  `?forceSave=true`. 200 → 201.
- Request: `POST`, `Content-Type: application/json`, `User-Agent: Radarr/6.4.4.10685 (alpine 3.24.2)`,
  `Authorization: Basic` with exactly the configured pair, plus `traceparent`.
- Read-back: `password` is `********`. A second entry with the same name: 400 "Should be unique".
- Payloads (ids are what predatarr reads): `MovieAdded` `{movie{id,tmdbId,…}, addMethod}`; `Grab`
  `{movie{id}, release{releaseTitle, indexer, customFormatScore, languages}, downloadClient, downloadId,
  customFormatInfo}`; Sonarr `SeriesAdd` `{series{id,tvdbId,…}}`, `Grab` `{series{id}, episodes[{id}], release…}`.
  The full list, with sizes, is in the probe output.
- Events seen, all carrying the configured Basic credentials: Radarr `MovieAdded`, `Grab`,
  `ManualInteractionRequired` (an import blocked as "Sample"), `Download` (after the manual import, with
  `downloadId`, `isUpgrade`, `movieFile`), `Rename`, `MovieFileDelete`, `MovieDelete`; Sonarr `SeriesAdd`,
  `Grab`, `ManualInteractionRequired`, three `Download` events for one import (one per file with
  `episodeFile`, two per completed download with `episodeFiles`, `fileCount`), `Rename`, `EpisodeFileDelete`.
  1–4 KB each.
- `PUT` of the read-back entry with the password left as `********` keeps the stored password: later events
  still carried the right credentials.
- A receiver answering 500 puts the entry into `NotificationStatus` (escalation level 1 after three failed
  tests); the next real event was still delivered and reset the level to 0. A 40 s receiver held the *arr's
  test for 40 s.
- No health event was sent when the indexer checks recovered and failed again within the first minutes after
  start (the *arr suppresses health notifications during its startup grace period). The event names `Health`
  and `HealthRestored` are Servarr's; the handler also accepts `HealthIssue`. Health is polled anyway
  ([arr-health.md](arr-health.md) §2).

## 12. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | Should a `MovieAdded` of a missing movie be searched at once? | No. The *arr's own "search on add" does that; a nudge never plans a cycle or spends the search budget |
| D2 | Per-event switches in the GUI? | No. All events are cheap for both sides; the effect table (§5) is fixed |

## 13. Milestones

| | Delivers | Exit criterion |
|---|---|---|
| W1 | Endpoint, auth, plain-http rule, hints and the nudge pass, entry sync, API, unit and integration tests | `tests/webhook_*.rs` pass; a hand-made webhook in a mock *arr nudges the worker |
| W2 | GUI card, AI overview, README, e2e with real Radarr and Sonarr | `e2e_webhook` passes: an added movie appears in seconds |
