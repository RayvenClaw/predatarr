# Bazarr: fetch the missing subtitle

Status: implemented. Companion to [SPEC.md](../SPEC.md); the first post-v1 feature SPEC §13 named.

## 1. Goal

A subtitle-only finding (audio is fine, a wanted subtitle language is missing) could only be
"fixed" by an *arr search that re-downloads the whole file, so SPEC §6.1 reports it by default.
[Bazarr](https://www.bazarr.media) manages subtitles for Radarr and Sonarr and can fetch just the
missing one from subtitle providers. predatarr can ask it to, per instance, and then follows the
result until the item meets its target.

Not goals: configuring Bazarr (language profiles, providers, path mappings stay there), uploading
or deleting subtitles, or searching Bazarr's whole library.

## 2. Setup

Per *arr instance (Instance → Overview → Bazarr): the URL and API key of the Bazarr that serves
it, with the same rules as an *arr connection: https unless `allow_http` is set, no credentials or
query in the URL, link-local addresses refused, no redirects followed, the key encrypted at rest
(AAD `bazarr:<instance id>:api_key`), write-only over the API, sent only in `X-API-KEY`, and
required again when the URL changes. The connection is stored in table `bazarr` (migration 0011)
and is not part of the configuration backup.

Then set `subtitle_fix = bazarr` (Settings → Hunting → Subtitle-only findings). The API refuses
that value without a connection (400 `bazarr_not_configured`); removing the connection puts the
setting back to `report`; a configuration restore never chooses Bazarr for an instance that lacks
one (it is listed in `bazarr_not_connected`).

| Setting | Default | Range |
|---|---|---|
| `bazarr_batch` | 5 | 0 – 50 items per cycle (0 turns the cycle's own picks off) |
| `bazarr_daily_cap` | 50 | 1 – 1000 items asked of Bazarr per 24 h (providers cap downloads per day) |
| `bazarr_wait` | 10 min | 1 min – 1 h to wait for Bazarr before giving up on a request |

## 3. API

| Endpoint | |
|---|---|
| `GET /instances/{id}/bazarr` | `{configured, base_url, allow_http, api_key_set, version, last_error, last_ok_at}`; also in every instance as `bazarr` |
| `PUT /instances/{id}/bazarr` | `{base_url, api_key?, allow_http}`; the key is required for a new connection and when the URL changes |
| `DELETE /instances/{id}/bazarr` | removes it; 404 when there is none |
| `POST /instances/{id}/bazarr/test` | `{base_url, api_key?, allow_http}` → `{ok, version, code, message}`; without a key it uses the stored one (same URL only) |

All audit-logged except the test; none returns the key. Error codes in `last_error` and test
results: `bazarr_unreachable`, `bazarr_auth_failed`, `bazarr_redirected`, `bazarr_error`,
`bazarr_response_too_large`, `bazarr_invalid_response`.

## 4. What predatarr asks of Bazarr

An allowlist in the client (`src/bazarr/client.rs`) refuses everything else, whatever the caller:

| Request | Use |
|---|---|
| `GET /api/system/status` | version, proves the key |
| `GET /api/movies?radarrid[]=…` / `GET /api/episodes?episodeid[]=…` | per item: `missing_subtitles` (`code2`, `code3`, `forced`, `hi`) and `profileId` |
| `GET /api/system/languages/profiles` | the languages each profile keeps |
| `GET /api/system/jobs` | whether Bazarr's job queue is empty (1.5+; a 404 means "unknown") |
| `PATCH /api/movies/subtitles?radarrid&language&forced&hi` | download one subtitle for a movie |
| `PATCH /api/episodes/subtitles?seriesid&episodeid&language&forced&hi` | the same for an episode |

No `DELETE`, no settings, no series- or library-wide search actions. Since Bazarr 1.5 these
`PATCH` calls queue a job and answer `204` at once (even for an unknown id), which is why the result
is read back from the item's state, not from the answer.

## 5. The flow

Runs in the instance worker, next to the *arr hunt. It sends nothing to the *arr except
`RescanMovie` (Radarr, below).

1. **Select.** A person's queued hunt of a subtitle-only item goes first and ignores the batch
   size (it obeys the daily limit). Then, when a cycle is due and the schedule window (SPEC §5.6)
   is open, the cycle's candidates whose finding has a subtitle problem, ordered like the *arr
   hunt, up to `bazarr_batch`. Findings blocked by the *arr preflight are included: the *arr
   profile does not matter for a subtitle Bazarr fetches. Cooldown, ignore and exhaustion apply as
   always.
2. **Decide per item** (`src/bazarr/plan.rs`, pure) from the target's wanted subtitle languages
   (every language any alternative's subtitle rule names, `$original` resolved, with its forced
   and SDH policy) and what Bazarr lists:
   - **Search**: Bazarr lacks a wanted language (forced and SDH tracks only where the target
     allows them) → ask for exactly those subtitles.
   - **Present**: Bazarr lacks nothing but its profile keeps a wanted language → it has the file;
     only the *arr needs to look (step 5).
     When the finding is `subs_unclear` (the *arr data could not show the subtitles, SPEC §4.2) this
     also counts as Bazarr's word that they are there: the item gets a subtitle waiver for its
     current file (source `bazarr`, SPEC §4.4) and turns ok, instead of waiting for the *arr to
     see a file it never will.
   - **Profile mismatch**: the item's Bazarr profile has none of the wanted languages, or no
     profile → Bazarr will never fetch it. A failed attempt, note `bazarr_profile_mismatch`.
   - **Not in Bazarr**: unknown to Bazarr (not synced yet). A cooldown without a failed attempt,
     note `bazarr_unknown_item`.
3. **Ask.** One hunt (command `BazarrSearch`, 0 search units, so the *arr caps are untouched) per
   trigger, `dispatching` → `dispatched`. The asked subtitles are stored in the hunt's outcome.
   A refused request returns the unsent items to idle; a Bazarr that cannot be reached returns a
   person's request to idle with note `bazarr_unreachable` instead of retrying it every few
   seconds. A hunt with Bazarr does not hold back the next *arr command.
4. **Follow.** Each tick, at least 20 s after asking, predatarr reads the items back. The hunt ends
   when none of the asked subtitles is on Bazarr's missing list any more, when Bazarr's job queue
   is empty (it has done whatever it was going to), or after `bazarr_wait`. A restart loses
   nothing: an interrupted hunt is settled from Bazarr's state, an unsent one is never resent.
5. **See it.** Radarr only lists subtitles it imported, so it is asked to `RescanMovie` (waiting up
   to 60 s); Sonarr is read from the folder and needs nothing. The items are refetched with their
   external subtitles read again, evaluated, and each is:
   - resolved when it now meets its target (attempts cleared, the outcome report credits
     `subtitle`);
   - otherwise a failed attempt with a cooldown, and a note: `bazarr_no_subtitle` (Bazarr did not
     get one) or `bazarr_not_visible` (Bazarr has it, the *arr does not list it: for Radarr turn
     on Import Extra Files). A Bazarr that did not answer by the end of `bazarr_wait` has said nothing
     about the subtitles: a cooldown without a failed attempt, note `bazarr_unreachable`.
   After `max_attempts` the item is exhausted, as for any hunt.

The hunt's outcome records `items`, `still_violating`, and `bazarr.{asked, downloaded, fixed,
gave_up}`; it shows on the Activity page and feeds the History charts.

## 6. Tests

| Where | What |
|---|---|
| `src/bazarr/*` unit tests | the request allowlist, parsing of Bazarr's answers, the per-item decision table, fulfilment |
| `tests/bazarr_api.rs` | connection API: auth, validation, key write-only and encrypted, URL change needs the key, test, audit, the `subtitle_fix` guard, removal, restore |
| `tests/hunt.rs` (Bazarr section) | mock Bazarr (shapes recorded from Bazarr 1.6.2): fetch and resolve, nothing found, an older Bazarr without a job queue, profile mismatch and unknown items, an item Bazarr already has, schedule, daily limit and manual requests, errors and refused requests, the *arr not held back |
| `tests/bazarr_sonarr.rs` | an episode through Bazarr; no command sent to Sonarr |
| `tests/bazarr_live.rs` (ignored) | the client against a real Bazarr |

### Checking against a real Bazarr

The client was checked against `lscr.io/linuxserver/bazarr` 1.6.2 in a disposable container on an
internal network (`docker network create --internal`), with a language profile for German and a
movie row seeded into its database:

    docker run --rm --network probe-net -e PREDATARR_TEST_BAZARR_URL=http://probe-bazarr:6767 \
      -e PREDATARR_TEST_BAZARR_KEY=… predatarr-dev:local cargo test --test bazarr_live -- --ignored
