# Health: show what the *arr itself says is wrong

Status: built (2026-10-25), except the e2e line of §7. Feature 5 of [arr-settings.md](arr-settings.md). Read-only: nothing is
written to the *arr. Probe findings (**P:**) are from [arr-settings-probe/probe-output.txt](arr-settings-probe/probe-output.txt).

## 1. Goal

When a hunt gets nowhere, the cause is often one Radarr or Sonarr already knows: no indexer with automatic
search, an indexer in backoff, a download client it cannot reach, a missing root folder. The *arr lists these
on its System → Status page (`GET /api/v3/health`), but a predatarr user looks at predatarr's Dashboard and
sees only "searched, nothing grabbed". This feature reads that list and shows it where predatarr shows its
own problems, and holds automatic searches back while the *arr says it cannot search at all.

Not goals: acting on the *arr's health (restarting, re-testing indexers), notifications, Prowlarr's or
Bazarr's health.

## 2. Reading

| Concern | Rule |
|---|---|
| Call | `GET /api/v3/health` (**P:** a list of `{source, type, message, wikiUrl}`) |
| When | after every full sync; at every hunt cycle (`cycle_due`, default 15 min, not every 5 s tick); at once on a webhook `Health`/`HealthRestored` ([arr-webhook.md](arr-webhook.md) §5); and when the GUI asks for an instance whose list is older than 60 s. A paused instance is not read |
| Validation | `source`: 1–64 characters of `[A-Za-z0-9]` else dropped; `type`: `notice`, `warning` or `error` (anything else becomes `warning`); `message`: up to 500 characters, control characters removed; `wikiUrl`: kept only if it starts with `https://wiki.servarr.com/` and is at most 300 characters. At most 50 items. Text is shown as text, never as HTML |
| Failure | A failed read keeps the last list and records the error; the instance's own sync error reporting already covers an unreachable *arr |
| Storage | table `arr_health` (§5), so the list survives a restart and the AI API can read it |

## 3. What each item affects

predatarr maps known `source` names to what they break for it, so the GUI can say why it matters:

| `source` (Radarr/Sonarr) | `affects` | Meaning for predatarr |
|---|---|---|
| `IndexerSearchCheck`, `IndexerRssCheck`, `IndexerStatusCheck`, `IndexerLongTermStatusCheck`, `IndexerJackettAllCheck` | `search` | Searches find nothing or only part of the indexers answer |
| `DownloadClientCheck`, `DownloadClientStatusCheck`, `DownloadClientRootFolderCheck`, `DownloadClientRemovesCompletedDownloadsCheck`, `DownloadClientSortingCheck` | `download` | Grabs fail or downloads are not handed over |
| `RootFolderCheck`, `ImportMechanismCheck`, `RemotePathMappingCheck`, `MountCheck` | `import` | Downloads are not imported, so hunts never settle |
| anything else (`UpdateCheck`, `SystemTimeCheck`, `ProxyCheck`, …) | `other` | Shown, no effect on predatarr |

**P:** with no indexer, Radarr and Sonarr report `IndexerRssCheck` as `error` ("No indexers available with RSS
sync enabled …") and `IndexerSearchCheck` as `warning` ("No indexers available with Automatic Search enabled
…"), each with a wiki link.

A message naming one of predatarr's own indexer entries (`… (predatarr)`) links to the Indexers page.

## 4. The search gate

While the instance's list holds an `IndexerSearchCheck` item (of any type), the hunt sends no automatic
search: the dispatch gate `arr_cannot_search` holds it back like `max_queue` does (SPEC §5.3), the item is not
charged an attempt, and the search caps are not spent. The gate shows on the Dashboard and in the instance's
hunt state. A hunt the user starts still goes out (as with quiet hours). Rescans and Bazarr requests are not
affected. The setting `health_gate` (default on) switches the gate off.

`IndexerStatusCheck` (some indexers failing) does not gate: the others may still answer.

**Download clients.** The list can also hold automatic searches back because no download client works: a
`DownloadClientCheck` whose message says "No download client is available", or a `DownloadClientStatusCheck`
of type `error` (the *arr's text when every client is backed off after failures; a warning lists only the
failing ones). `DownloadClientCheck`'s other error, "Unable to communicate with <client>", names one client and
says nothing of the others, so it does not gate. The gate is a setting of its own, `download_client_gate`, on by
default: with no client a grab goes nowhere and the item would be charged an attempt for it. The wording above is
the *arr's code as remembered, not probed against a real Radarr or Sonarr. The instance page, `/instances`
(`health.gate_reason`: `indexers` or `download_client`) and the AI API's problems say which gate holds and why.

**Imports.** A third gate, `import_gate` (default off), holds automatic searches back while the list says the
*arr cannot import what it grabs: any `RootFolderCheck`, `MountCheck` or `RemotePathMappingCheck` item of type
`error`, or any `ImportMechanismCheck` item (completed download handling off, or a download folder the *arr cannot
see). Grabs would only pile up in the queue. Off by default because one missing root folder of several stops all
hunting; `gate_reason` is then `import`. The gates are checked in this order: indexers, download client, import.

**Told and listed.** When a re-read list starts holding searches back (or for another reason than before),
the notification `arr_health_gate` goes out with the reason (`indexers`, `download_client` or `import`; notifications.md); a list that keeps holding is
not told again. While a gate holds, `/system/problems` lists `arr_health_gate` (warning) with the instance's name
and the reason, so the Dashboard's "Needs attention" card and the AI API show it beside paused instances.

## 5. Data model (migration, STRICT)

| Table | Columns |
|---|---|
| `arr_health` | `instance_id` PK (ON DELETE CASCADE), `items_json` (the validated list), `fetched_at`, `last_error`, `changed_at` (when the list last differed) |

## 6. HTTP API, GUI, AI API

| | |
|---|---|
| `GET /api/v1/instances/{id}/health` | `{fetched_at, last_error, items: [{source, type, message, wiki_url, affects}]}`; refreshes first when older than 60 s |
| `GET /api/v1/instances` | each instance gains `health: {errors, warnings, gate: bool}` (counts, no text) |
| SSE | `InstanceStatus` when the list changes |
| Dashboard | the instance card gains one line when the list is not empty: "Radarr reports 1 error, 1 warning", the first `search`/`download`/`import` message, and "Searches held back" while the gate holds |
| Instance → Overview | a *Health (from Radarr)* card: every item with its type, what it affects, the message and its wiki link; when it was read; **Refresh** |
| AI API | `problems` gain one entry per `error` (severity `error`) and `warning` (severity `warn`) item: scope the instance, message `Radarr health: IndexerSearchCheck: No indexers available …`, see `/api/v1/ai/instances/{id}/health`; that endpoint mirrors the GET |

## 7. Tests

| Where | What |
|---|---|
| unit | validation (bad source, unknown type, long message, control characters, non-servarr wiki link, 60 items); the `affects` map; the gate decision |
| `tests/instance_retry.rs` | `/system/problems` lists `arr_health_gate` while `IndexerSearchCheck` is stored and not with `health_gate` off; the notification words |
| `tests/hunt.rs` (mock *arr) | a sync stores the list; the API answers it with `affects`; the instance list carries the counts; the gate holds a cycle's searches while `IndexerSearchCheck` is listed, does not charge attempts, lets a manual hunt through, and lifts when the item is gone; `health_gate: false` disables it; the AI overview lists the problems |
| e2e (real Radarr and Sonarr, no indexer configured) | after the first sync predatarr shows `IndexerSearchCheck` and `IndexerRssCheck` with their wiki links, and the gate holds |

## 8. Probe results

- `GET /api/v3/health` items have exactly `message, source, type, wikiUrl`. Both apps without an indexer:
  `IndexerRssCheck` `error` and `IndexerSearchCheck` `warning`, wiki links under
  `https://wiki.servarr.com/{radarr,sonarr}/system#…`.
- Adding an RSS-enabled indexer empties the list; deleting it brings both items back. No webhook health event
  was sent in the probe's first minutes (startup grace), so polling is the primary path.

## 9. Milestone

| | Delivers | Exit criterion |
|---|---|---|
| H1 | Reading, storage, `affects`, gate, API, Dashboard line, Overview card, AI problems, tests | the health tests in `tests/hunt.rs` pass; on the e2e stack the indexer checks show and the gate holds |
