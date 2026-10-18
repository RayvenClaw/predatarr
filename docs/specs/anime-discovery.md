# predatarr — feature spec: upcoming anime discovery

Draft 0.1 · 2026-10-18 · status: proposed · extends [SPEC.md](../SPEC.md) · milestone M4

predatarr watches free anime metadata APIs for **upcoming** shows: announced or premiering within
a window. It filters them with user **discovery rules**, maps each one to a TheTVDB series and
season, and then either proposes it for approval or adds it to Sonarr as an `anime` series. For a
new season of a series already in Sonarr, it monitors that season instead.

- **Why:** Sonarr's built-in AniList and MyAnimeList import lists sync a list that the user
  curates by hand. Nothing in the *arr stack answers "add next season's anime that match my taste,
  and pick up the sequels of what I already have". Sequels are the hard part: AniList and MAL
  model each season as a separate entry, TVDB models them as seasons of one series, and Sonarr
  only knows TVDB.
- **Principle:** predatarr only adds and monitors. It never deletes, unmonitors or changes the
  type, profile or path of anything in Sonarr. It never auto-adds on a title match, only on an ID
  mapping (§5).

## 1. Scope

| | M4 | Later | Never |
|---|---|---|---|
| Sources | AniList (primary), Kitsu (fallback), Jikan (opt-in fallback) | TVmaze air-date cross-check | Scraping sites with no API (LiveChart, AnimeSchedule web); AniDB HTTP API (§3.3) |
| Media | TV, TV_SHORT, ONA, OVA, SPECIAL → Sonarr | MOVIE → Radarr | Adult entries (`isAdult`) |
| ID mapping | ARM API, then the Kometa and Fribb offline lists, then a prequel walk | User-submitted mapping overrides exported upstream | Title-search auto-add |
| Actions | Add series; monitor a new season of an existing series; approval queue | Notifications on new proposals | Delete, unmonitor or retype anything in Sonarr; grab releases |
| Search | `search_on_add` off by default; the hunt engine (SPEC §5) covers missing episodes after airing | — | — |

## 2. Glossary

| Term | Meaning |
|---|---|
| Candidate | One AniList media entry inside the discovery window, normalized (§4.2). One entry is one season or cour. |
| Discovery rule | User filter plus a Sonarr destination and an action (`propose` or `add`). Rules are ORed. The first matching rule (by `position`) owns the candidate. |
| Mapping | `anilist_id → (tvdb_id, tvdb_season?)`, plus its source and confidence (§5). |
| Franchise | The set of entries linked by AniList `PREQUEL`/`SEQUEL` relations. It is "in the library" if any member maps to a TVDB id that Sonarr already has. |
| Proposal | A candidate waiting for a human to approve or reject it. |
| Decision | Per (rule, candidate): state, reason and Sonarr series id (§6.4). |

## 3. Data sources

All were probed from a disposable container on **2026-10-18** (§10.3). Limits marked "observed"
come from response headers that day; the rest are the providers' documented figures. None of the
sources needs an API key, so predatarr stores no third-party secret.

### 3.1 Discovery

| Source | Endpoint | Limit | Use |
|---|---|---|---|
| **AniList** GraphQL | `POST https://graphql.anilist.co` | 90 req/min documented. **30 req/min observed** (`X-RateLimit-Limit: 30`, a documented degraded state). Going over it gives 429 plus `Retry-After` and a 1-min lockout. | Primary. One query per page of 50 (≈ 65 KB). It returns MAL id, titles, format, status, country, adult flag, source, genres, ranked tags, main studio, partial start date, popularity, cover and relations in one call. |
| **Kitsu** JSON:API | `GET https://kitsu.io/api/edge/anime?filter[status]=upcoming&filter[subtype]=TV&page[limit]=20` | None documented; self-limited to 1 req/s | Fallback when AniList has failed for `source_failover_after`. In the probe, 3 of 17 rows returned for `filter[status]=upcoming` had a different status, so status and dates are **re-checked client-side**. Kitsu ids are mapped through ARM (`source=kitsu`). |
| **Jikan** v4 (unofficial MAL) | `GET https://api.jikan.moe/v4/seasons/upcoming`, `/v4/seasons/{year}/{season}` | 3 req/s and 60 req/min documented; responses cached upstream for 24 h | Opt-in fallback, **off by default**. It timed out twice (20 s and 45 s) in the probe, and the service is unofficial. |

### 3.2 ID mapping and Sonarr

| Source | Endpoint | Limit / licence | Use |
|---|---|---|---|
| **ARM** (anime relations mapper) | `POST https://arm.haglund.dev/api/v2/ids` body `[{"anilist":209939},…]`; `GET /api/v2/thetvdb?id=` | None documented; self-limited to 1 req/s, ≤ 50 ids per call. Server is AGPL-3.0; predatarr calls it over HTTP and links none of its code. | First choice. It returns `thetvdb` plus `thetvdb-season` per entry. Unmatched fields come back as `null`, not 404. |
| **Kometa Anime-IDs** | `https://raw.githubusercontent.com/Kometa-Team/Anime-IDs/master/anime_ids.json` (≈ 1.7 MB, 17 050 entries, MIT) | GitHub raw; refreshed every `mapping_list_refresh` | Offline mapping keyed by AniDB id: `tvdb_id`, `tvdb_season`, `tvdb_epoffset`, `anilist_id`, `mal_id`. Used when ARM is down or returns `null`. |
| **Fribb anime-lists** | `https://raw.githubusercontent.com/Fribb/anime-lists/master/anime-list-mini.json` (≈ 5.9 MB, 39 638 entries, **no licence file**) | GitHub raw; last commit 2026-10-13 | Second offline mapping (`tvdb_id`, `season.tvdb`). It is downloaded at runtime only, never committed, vendored or baked into the image. One upstream, manami-project/anime-offline-database, was **archived on 2026-07-04**, so freshness is monitored (§7.2). |
| **Sonarr** (≥ 4, API v3) | `GET /series/lookup?term=tvdb:<id>`, `POST /series`, `PUT /series/{id}`, `GET /rootfolder`, `GET /qualityprofile`, `GET /tag`, `GET /importlistexclusion` | Same client rules as SPEC §7.6 | Sonarr resolves TVDB metadata through its own metadata proxy, so predatarr never needs a TVDB or TMDB key. |

Probe results that shape the design:

- **Sequels are TVDB seasons.** *Frieren* S1/S2/S3 are AniList 154587 / 182255 / 209939, and all
  three map to TVDB 424536 with `thetvdb-season` 1 / 2 / 3.
- **Fresh announcements are often unmapped.** *Dandadan 3rd Season* (AniList 198966) has
  `thetvdb: null` in ARM, Kometa and Fribb, but its prequels are mapped. Hence the prequel walk
  (§5.1, step 4).

### 3.3 Rejected sources

| Source | Why not |
|---|---|
| MAL official API | Needs a registered client id, which is one more secret to manage. Jikan covers the same data. |
| AniDB HTTP/UDP API | Needs client registration, has strict flood bans, and has no "upcoming" query. |
| TheTVDB v4, TMDB | Both need an API key. Sonarr's lookup already resolves TVDB metadata without one. |
| AnimeSchedule.net API | Needs a token. |
| LiveChart.me | No public API; scraping breaks its terms and breaks on markup changes. |
| manami anime-offline-database direct | Archived 2026-07-04. |

## 4. Discovery pipeline

One tokio task runs a non-overlapping loop every `fetch_interval`: **fetch → normalize → filter →
map → resolve → decide → act**. "Run now" arrives over the same `mpsc` control channel as the
hunt workers (SPEC §5). Events go out on the `broadcast` bus.

### 4.1 Fetch

- **Window:** `from = today − lookback_days`, `to` = end of the broadcast quarter `seasons_ahead`
  quarters after the current one (Jan–Mar, Apr–Jun, Jul–Sep, Oct–Dec). AniList's own `MediaSeason`
  uses different months (Winter = Dec–Feb), so predatarr windows by `startDate` and never by
  `season`. Dates are AniList `FuzzyDateInt` (`YYYYMMDD`; an unknown month or day is `00`).
- **Query:** a compile-time constant. Only the `variables` change. Verified against the live API
  on 2026-10-18:

```graphql
query Upcoming($page: Int!, $from: FuzzyDateInt!, $to: FuzzyDateInt!) {
  Page(page: $page, perPage: 50) {
    pageInfo { hasNextPage }
    media(type: ANIME, isAdult: false, status_in: [NOT_YET_RELEASED, RELEASING],
          startDate_greater: $from, startDate_lesser: $to,
          format_in: [TV, TV_SHORT, ONA, OVA, SPECIAL, MOVIE], sort: [START_DATE, ID]) {
      id idMal title { romaji english native } synonyms format status(version: 2)
      countryOfOrigin isAdult source(version: 3) genres tags { name rank isAdult }
      studios(isMain: true) { nodes { name } } startDate { year month day }
      season seasonYear episodes popularity coverImage { large } siteUrl
      relations { edges { relationType(version: 2) node { id type format } } }
    }
  }
}
```

- **Paging:** stop at `hasNextPage == false` or `max_pages`. A run that hits `max_pages` is marked
  `truncated` in the run report.
- **Undated announcements** (`startDate.year` null) fall outside the window. If
  `track_library_sequels` is on, a second query fetches `status: NOT_YET_RELEASED` entries with no
  date, but only for franchises in the library, by AniList id via `id_in` (≤ 50 per page).
- **Rate:** a token bucket at `anilist_rpm`, kept below the observed 30/min. A 429 sleeps for
  `Retry-After` (clamped to 1–300 s) and resumes. Three 429s in one run end the run as `partial`.
- **GraphQL errors:** a non-empty `errors` array fails the page, even with HTTP 200.
- **Failover:** if AniList has failed every run for `source_failover_after`, the next run uses
  Kitsu (and then Jikan, if enabled) for the same window. Candidates from a fallback carry
  `source=kitsu|jikan`, and their AniList id comes from ARM. A fallback candidate with no AniList
  id is shown but never auto-added.

### 4.2 Normalize (`src/discover/model.rs`)

| Field | From | Rule |
|---|---|---|
| `anilist_id`, `mal_id`, `kitsu_id` | `id`, `idMal`, ARM | 1 – 2³¹−1 |
| `titles` | `title.*`, `synonyms` | Each ≤ 512 chars, ≤ 32 synonyms; control characters stripped |
| `format`, `status`, `source`, `season` | enums | Unknown enum values become `other`; the record is kept |
| `country` | `countryOfOrigin` | ISO 3166-1 alpha-2, uppercase |
| `start_date` | `startDate` | Partial date: year 1940 – 2100, month 1 – 12 or null, day valid for the month or null |
| `genres`, `tags` | | ≤ 32 genres, ≤ 64 tags, rank 0 – 100. Tags with `isAdult` are kept for filtering only and never shown. |
| `studios` | main studios | ≤ 8 |
| `prequels` | relation edges with `PREQUEL`, `node.type == ANIME` | ≤ 16 ids |
| `popularity`, `episodes` | | ≥ 0 or null |
| `cover_url` | `coverImage.large` | Kept only if `https` and host is in the cover allowlist (§8) |

A record that fails validation is skipped and counted in the run report. It does not abort the
run.

### 4.3 Discovery rules

```json
{
  "name": "Seasonal TV I might like",
  "position": 0,
  "enabled": true,
  "match": {
    "formats": ["TV", "ONA"],
    "countries": ["JP"],
    "min_popularity": 5000,
    "min_episodes": null,
    "genres": { "include_any": [], "exclude_any": ["Hentai", "Ecchi"] },
    "tags": { "exclude_any": ["Isekai"], "min_rank": 60 },
    "sources": { "exclude_any": [] },
    "title_exclude": ["recap", "picture drama"],
    "sequels": "library_only"
  },
  "action": "propose",
  "sonarr": {
    "instance_id": 1,
    "root_folder": "/tv/anime",
    "quality_profile_id": 4,
    "tags": ["predatarr-discover"],
    "monitor": "future",
    "season_folder": true,
    "search_on_add": false
  }
}
```

| Field | Values | Default |
|---|---|---|
| `match.formats` | 1–6 of `TV`, `TV_SHORT`, `ONA`, `OVA`, `SPECIAL` | `["TV", "ONA"]` |
| `match.countries` | 0–16 ISO alpha-2 codes; empty = any | `["JP"]` |
| `match.min_popularity` | 0 – 10 000 000 (AniList list-entry count) | `0` |
| `match.min_episodes` | null or 1 – 10 000; unknown counts pass | `null` |
| `match.genres` / `tags` / `sources` `.include_any` / `.exclude_any` | 0–32 names each, ≤ 64 chars, matched case-insensitively against AniList's fixed vocabulary; an unknown name is rejected on save | `[]` |
| `match.tags.min_rank` | 0 – 100; tags below the rank are ignored for both include and exclude | `60` |
| `match.title_exclude` | 0–32 substrings, ≤ 64 chars, case-insensitive, plain substrings (no regex) | `[]` |
| `match.sequels` | `library_only`, `filter`, `skip` | `library_only` |
| `action` | `propose`, `add` | `propose` |
| `sonarr.instance_id` | an enabled Sonarr instance | required |
| `sonarr.root_folder` | must be one of the instance's `GET /rootfolder` paths at save time and at add time | required |
| `sonarr.quality_profile_id` | must exist in `GET /qualityprofile` | required |
| `sonarr.tags` | 0–8 labels, `^[a-z0-9-]{1,32}$`; missing tags are created in Sonarr on first add | `["predatarr-discover"]` |
| `sonarr.monitor` | `future`, `all`, `firstSeason`, `latestSeason`, `none` (Sonarr `MonitorTypes`) | `future` |
| `sonarr.season_folder` | bool | `true` |
| `sonarr.search_on_add` | bool. Sets `addOptions.searchForMissingEpisodes`. | `false` |

Limits: ≤ 32 rules. The rule body is ≤ 16 KiB, and DTOs use `deny_unknown_fields`.

### 4.4 Rule evaluation (`src/discover/rules.rs`, pure, no I/O)

A candidate matches a rule iff every set clause passes:

1. `isAdult` → never matches (`filtered_out: adult`). This is fixed, not a setting.
2. Format, then country, then `title_exclude`, then genres, then tags, then source.
3. **Sequel handling.** A candidate is a sequel if it has at least one prequel.
   - `library_only`: the sequel matches iff its franchise is in the library. It then **skips**
     `min_popularity`, `min_episodes`, genres, tags and sources, because you already chose the
     show. Steps 1 and 2's format, country and `title_exclude` still apply. A sequel whose
     franchise is not in the library → `filtered_out: sequel_not_in_library`.
   - `filter`: the sequel is filtered like a new show.
   - `skip`: every sequel → `filtered_out: sequel`.
4. `min_popularity`, `min_episodes` (new shows only, under `library_only`).

The first failing clause is the reason (`filtered_out: <clause>`), so the UI can explain every
miss. Re-running the rules over stored candidates needs no network, which is what makes the
rule preview (§7.1) instant.

## 5. Mapping to TVDB

### 5.1 Resolution order (stop at the first hit)

1. **Manual override:** set by a user in the UI. It always wins and is audited.
2. **ARM** batch lookup by AniList id. It is trusted if `thetvdb` is non-null.
3. **Offline lists** (Kometa, then Fribb), looked up by AniList id or MAL id.
4. **Prequel walk:** breadth-first over `prequels`, at most 5 hops and 32 entries, through steps
   1 – 3. A hit gives `(tvdb_id, season: null, via: prequel <id>)`. If the matched prequel has a
   known season *s* and the chain is a straight line of TV entries, season *s + hops* is
   **suggested** but not used for automatic season monitoring.
5. Otherwise the candidate is **unmapped**. It is retried every run until
   `start_date + unmapped_give_up_days`, then becomes `expired`.

### 5.2 Confidence

| Confidence | When | Allows `action: add` |
|---|---|---|
| `confirmed` | Manual override, or ARM and an offline list agree, or only one source has data and its `media` type is TV-like | yes |
| `inferred` | Prequel walk | yes for an **existing** series (season unknown, see §6.2). New series → proposal only. |
| `conflict` | Sources disagree on `tvdb_id` | no. Proposal shows both. |
| `title_guess` | Shown in the approval UI from `GET /series/lookup?term=<english or romaji title>`; never stored as a mapping until a human picks one | no |

## 6. Acting in Sonarr

### 6.1 Resolve (read-only)

For each matched, mapped candidate, using the instance's cached series list (refreshed by the
SPEC §5.1 full sync, or `GET /series` at most once per discovery run):

| Situation | Outcome |
|---|---|
| `tvdb_id` in `GET /importlistexclusion` | `skipped: excluded_in_sonarr` (the user said no in Sonarr) |
| Series in Sonarr, `monitored == false` | `skipped: unmonitored_in_sonarr`. Never overridden automatically. |
| Series in Sonarr, monitored, target season known and already monitored | `skipped: already_monitored` |
| Series in Sonarr, monitored, target season known, exists and is unmonitored | plan `monitor_season` |
| Series in Sonarr, monitored, target season unknown or not on TVDB yet | plan `ensure_new_items` (sets `monitorNewItems: all` if it is `none`) |
| Series not in Sonarr | plan `add_series` |
| Existing series with `seriesType != anime` | Proceed, but attach the warning `series_type_mismatch` (predatarr never retypes). |

### 6.2 Act

- `action: propose` → state `proposed`. A human approves or rejects it in the UI or API.
- `action: add` → the plan runs immediately if confidence allows it (§5.2) and the caps
  (`max_adds_per_run`, `max_adds_per_day`) have room. Otherwise it falls back to `proposed`.
- **`add_series`:**
  1. `GET /series/lookup?term=tvdb:<id>`. Validate that the result has exactly one entry,
     `tvdbId == id` and a non-empty title. If the entry has `id > 0`, the series already exists,
     so re-resolve instead.
  2. Re-check `root_folder` against `GET /rootfolder` and `quality_profile_id` against
     `GET /qualityprofile`.
  3. Write the decision as `adding`.
  4. `POST /api/v3/series` with the lookup resource plus:

```json
{
  "qualityProfileId": 4,
  "rootFolderPath": "/tv/anime",
  "seriesType": "anime",
  "seasonFolder": true,
  "monitored": true,
  "monitorNewItems": "all",
  "tags": [7],
  "addOptions": {
    "monitor": "future",
    "searchForMissingEpisodes": false,
    "searchForCutoffUnmetEpisodes": false
  }
}
```

  5. Store the returned series `id` and set `added`.
  - The POST is **never auto-retried**. After a timeout or crash, an `adding` row is reconciled on
    the next run by `series/lookup` (`id > 0` → `added`). If it is still absent, the row becomes
    `failed: add_unknown` and needs a human retry.
  - A 400 whose validation error says the series already exists → `added`, linked to the existing
    id.
- **`monitor_season`:** `GET /series/{id}`, set `seasons[n].monitored = true`, then
  `PUT /series/{id}` with the full resource. It changes nothing else. predatarr checks that the
  only difference between the sent and fetched resources is that one flag.
- **`ensure_new_items`:** the same GET-and-PUT with only `monitorNewItems: "all"`.
- Every write goes to the audit log with actor (`discover:<rule>` or the user), candidate, plan
  and Sonarr series id.
- Writes share the instance's `http_concurrency` semaphore and count against its outstanding-write
  slot: one discovery write at a time per instance.

### 6.3 Why `monitor: future` plus `monitorNewItems: all`

For a show that hasn't aired, `future` monitors every episode TVDB already lists. `all` on new
items covers episodes and seasons TVDB adds later; fresh anime entries on TVDB are often empty
when announced. Neither triggers a search. Sonarr's RSS sync grabs the episodes as they air, and
the hunt engine (SPEC §5) picks up anything RSS missed.

### 6.4 Decision states

```
discovered ─┬─ filtered_out(reason)                     (re-evaluated when rules change)
            └─ matched ─┬─ unmapped ──(retry each run)──┬─ mapped
                        │                               └─ expired
                        └─ mapped ─┬─ skipped(reason)
                                   ├─ proposed ─┬─ approved ─→ acting
                                   │            └─ rejected   (sticky until reset)
                                   └─ acting (adding | monitoring) ─┬─ added | season_monitored
                                                                    └─ failed(reason) → needs a human retry
```

- Key: UNIQUE(`rule_id`, `anilist_id`). `rejected`, `added` and `season_monitored` are terminal
  until a user resets them.
- When a candidate becomes `added`, every other `proposed` member of the same `tvdb_id` and
  instance is re-resolved, which usually turns it into `already_monitored`.

## 7. Settings, storage, API, GUI

### 7.1 Settings (global, stored in SQLite, UI-editable)

| Setting | Default | Range |
|---|---|---|
| `discovery_enabled` | off | bool |
| `fetch_interval` | 12 h | 6 h – 7 d |
| `seasons_ahead` | 1 | 0 – 4 |
| `lookback_days` | 14 | 0 – 60 |
| `max_pages` | 20 | 1 – 100 |
| `anilist_rpm` | 20 | 1 – 30 |
| `track_library_sequels` | on | bool |
| `source_failover_after` | 24 h | 1 h – 7 d |
| `kitsu_fallback` / `jikan_fallback` | on / off | bool |
| `mapping_list_refresh` | 7 d | 1 d – 30 d |
| `unmapped_give_up_days` | 30 | 1 – 365 |
| `max_adds_per_run` | 10 | 0 – 100. Auto-add only; 0 disables auto-add. |
| `max_adds_per_day` | 25 | 1 – 500. Every Sonarr write, approvals included. |

### 7.2 Storage

New migration (next free number at implementation time):

| Table | Key columns |
|---|---|
| `discovery_rule` | `id`, `position`, `name`, `enabled`, `definition_json`, `updated_at` |
| `anime_candidate` | `anilist_id` PK, `mal_id`, `kitsu_id`, `source`, `payload_json` (normalized §4.2), `start_date` (TEXT `YYYY-MM-DD` with `00` parts), `status`, `first_seen_at`, `fetched_at`; INDEX(`start_date`) |
| `anime_mapping` | `anilist_id` PK, `tvdb_id`, `tvdb_season`, `via`, `confidence`, `detail_json` (per-source answers), `checked_at`; INDEX(`tvdb_id`) |
| `discovery_decision` | `id`, `rule_id`, `anilist_id`, `instance_id`, `state`, `reason`, `plan`, `sonarr_series_id`, `warnings_json`, `decided_by`, `updated_at`; UNIQUE(`rule_id`,`anilist_id`); INDEX(`state`) |
| `discovery_run` | `id`, `started_at`, `finished_at`, `source`, `outcome` (`ok`, `partial`, `truncated`, `failed`), `counts_json` |
| `id_list` | `name` PK, `url`, `etag`, `sha256`, `entries`, `fetched_at`, `upstream_updated_at` |

- **Offline lists:** stored as files under `/data/idlists/<name>.json`, written to a temp file and
  renamed into place atomically. An in-memory index (`anilist_id → entry`, `mal_id → entry`) is
  built on load.
- **Freshness:** `upstream_updated_at` comes from the GitHub commits API. If it is older than 30
  days, the Sources panel shows a warning.

### 7.3 HTTP API (`/api/v1`, all behind the SPEC §8.1 auth layer)

| Method & path | Notes |
|---|---|
| `GET, POST /discovery/rules` · `GET, PUT, DELETE /discovery/rules/{id}` · `PUT /discovery/rules/order` | Validated against §4.3 and the live Sonarr instance |
| `POST /discovery/rules/preview` | Dry-run of a rule over stored candidates: counts per outcome plus 50 samples. No network. Writes nothing. |
| `GET /discovery/candidates` | Filters: `state`, `rule`, `season` (`2027-WINTER`), `format`, `mapped`, `q` (≤ 200 chars). Keyset `cursor`; `limit` ≤ 500. |
| `GET /discovery/candidates/{anilist_id}` | Candidate, mapping detail per source, rule trace, plan, Sonarr lookup preview |
| `GET /discovery/candidates/{anilist_id}/cover` | Proxied cover: allowlisted hosts, `image/{jpeg,png,webp}` only, ≤ 5 MiB, `Cache-Control: private, max-age=86400` |
| `GET /discovery/candidates/{anilist_id}/tvdb-suggestions` | `title_guess` list via Sonarr `series/lookup`; ≤ 10 results; ≤ 1 call/s per user |
| `POST /discovery/actions` | `{action: approve\|reject\|reset\|retry\|map, ids: [≤ 200], tvdb_id?, tvdb_season?}`. `map` is single-id only. Approved writes past `max_adds_per_day` wait in `approved` for the next day. |
| `POST /discovery/run` | Starts a run now. 409 if a run is in progress. |
| `GET /discovery/sources` | Per source: last success, last error code (no bodies), rate-limit state; per id list: entries, age, sha256 |
| SSE `GET /events` | Adds `discovery.run`, `discovery.decision` |

### 7.4 Web GUI

| Page | Content |
|---|---|
| **Upcoming** (new) | Season tabs (`Fall 2026`, `Winter 2027`, …, `Undated sequels`). Card or table view with cover, title (English, then romaji), start date (partial dates shown as "Jan 2027" or "2027"), format, studio, episodes, popularity, matched rule, mapping chip (`TVDB 424536 · S3` / `inferred` / `conflict` / `unmapped`), state chip with reason text, and an "In Sonarr" badge. Facets stored in the URL. Bulk approve and reject. |
| Candidate drawer | AniList and MAL links (`rel="noopener noreferrer"`), rule trace ("rule *Seasonal TV*: format ✓ country ✓ popularity 3 100 < 5 000 ✗"), mapping per source, plan preview (the exact Sonarr change), a TVDB picker from `tvdb-suggestions` for unmapped or conflicting entries, and the decision history. |
| Discovery rules | Builder for §4.3 with genre/tag pickers from AniList's vocabulary, Sonarr root folder, profile and tag pickers loaded live from the instance, and a **live preview** before saving. |
| Dashboard | Discovery tile: next run, last outcome, open proposals, adds today versus cap, source health. |

## 8. Security

| Rule | Discovery |
|---|---|
| Input (rules, actions) | DTO limits in §4.3 and §7.3, `deny_unknown_fields`, a 64 KiB body cap, and Sonarr ids re-validated against the live instance at save time **and** at act time |
| Input (third-party responses) | Typed serde with the §4.2 bounds; GraphQL `errors` means failure. Body caps: AniList and Kitsu pages 2 MiB, Jikan 2 MiB, ARM 1 MiB, id lists 32 MiB, covers 5 MiB. Over the cap, the request fails. |
| Input (id lists) | A full JSON parse into typed structs before swapping, rejected if `entries < 80 %` of the previous load (truncation or poisoning guard). The old list stays in use, and `sha256` and ETag are recorded. |
| SSRF | Outbound hosts form a **fixed allowlist** in code: `graphql.anilist.co`, `kitsu.io`, `api.jikan.moe`, `arm.haglund.dev`, `raw.githubusercontent.com`, `api.github.com`. The cover proxy also allows the image hosts each source returns: `s4.anilist.co` and `media.kitsu.app` (both seen in the probe), plus Jikan's MAL image host, which is pinned from the probe (§10.3) once Jikan answers. URLs found in responses (`siteUrl`, `externalLinks`) are rendered as links, never fetched. Redirects are not followed, the same as the *arr client. |
| Injection | The GraphQL document is a `const`, and user input only reaches it as typed `variables`. Query strings are built with `url::Url::query_pairs_mut`, never by `format!`. SQL uses `sqlx` binds only. No subprocess and no regex from users (`title_exclude` is a plain substring). React escaping only; no `dangerouslySetInnerHTML`. |
| Secrets | No third-party keys exist. The Sonarr key is handled as in SPEC §8.2. `User-Agent: predatarr/<version>` carries no host or user data. |
| Auth | Every new route sits behind the existing deny-by-default layer, and the route-enumeration test (SPEC §8.1) covers it automatically. Approve, reject, map and every Sonarr write are audited. |
| Transport | https only, rustls, certificate verification on. `PREDATARR_EXTRA_CA_FILE` applies (for TLS-inspecting egress proxies). |
| Errors | Users see `{"error":{"code":"source_unavailable",…}}`. Upstream bodies are never echoed. Logs carry status, host and path, scrubbed. |
| Blast radius | Write paths are `POST /series` and `PUT /series/{id}` only, each with a diff check (§6.2). Daily cap. No delete, unmonitor or retype code path exists. |
| Supply chain | No new third-party services beyond those listed. The offline lists are data, not code; they are parsed with serde only. Test fixtures are small synthetic JSON, not copies of the provider databases. |
| Egress | Document the outbound hosts in the README, so firewalled setups can allow exactly those. |

## 9. Failure handling

| Failure | Behaviour |
|---|---|
| AniList 429 | Wait `Retry-After` (clamped 1 – 300 s). Three in one run → `partial`. |
| AniList down | Retry the GET 3× with jitter (SPEC §7.6). After `source_failover_after` → Kitsu, then Jikan if enabled. |
| ARM down | Use the offline lists. Entries mapped only by an offline list get `confirmed` only if both lists agree; otherwise `inferred`. |
| GitHub raw down | Keep the current lists. Warn when they are older than 2 × `mapping_list_refresh`. |
| Sonarr unreachable or 401 | Same as SPEC §7.6 (401 pauses the instance). Planned adds stay `approved` and run when the instance is back. |
| Candidate disappears from AniList | Its decision is kept. predatarr never removes anything from Sonarr. |
| Partial run | No absence-based logic exists, so a partial run never causes a wrong action. It only delays new proposals. |

## 10. Testing (all in containers)

### 10.1 Acceptance cases (unit + integration, table-driven)

Default rule from §4.3 unless stated. "Library" is the Sonarr state served by wiremock.

| Candidate | Mapping | Library | Expected |
|---|---|---|---|
| TV, JP, popularity 50 000, no prequel | ARM 400001 S1 | absent | `proposed`, plan `add_series` |
| same, rule `action: add` | same | absent | `added`. POST body equals §6.2 (anime, `future`, `monitorNewItems: all`, no search). |
| *Frieren S3*-like: prequel → S2 → S1 | ARM 424536 S3 | 424536 monitored, S3 present and unmonitored | `season_monitored`. The PUT differs only in `seasons[3].monitored`. |
| same | same | 424536 monitored, no S3 on TVDB yet | `season_monitored` via `ensure_new_items` |
| same | same | 424536 **unmonitored** | `skipped: unmonitored_in_sonarr`, no write |
| sequel, popularity 300 | ARM 424536 S3 | 424536 monitored | matches despite `min_popularity` (`library_only`) |
| sequel | ARM 500001 S2 | 500001 absent | `filtered_out: sequel_not_in_library` |
| *Dandadan S3*-like | ARM `null`; prequel maps to 500002 | 500002 monitored | `inferred` → `ensure_new_items`, even with `action: add` |
| same | same | 500002 absent | `proposed` only, even with `action: add` |
| new show | ARM `null`, no lists, no prequel | — | `unmapped`; `expired` after `start + 30 d` |
| new show | ARM 1, Kometa 2 | — | `conflict` → `proposed` with both shown, never auto-added |
| any | ARM 400003 | 400003 in `importlistexclusion` | `skipped: excluded_in_sonarr` |
| `isAdult: true` (forced through a mock) | — | — | `filtered_out: adult` |
| format `MOVIE` | — | — | `filtered_out: format` (Radarr is later) |
| genre `Ecchi` | — | — | `filtered_out: genres` |
| title "… Recap" | — | — | `filtered_out: title_exclude` |
| `action: add`, 12 eligible, `max_adds_per_run: 10` | — | — | 10 `added`, 2 `proposed` |
| POST /series times out | — | — | `adding`; the next run's lookup has `id > 0` → `added`; exactly one POST seen |
| POST → 400 "already been added" | — | — | `added`, linked to the existing id |
| Existing series `seriesType: standard` | — | monitored | acts, with warning `series_type_mismatch`; the type is unchanged in the PUT |

### 10.2 Test layers

| Layer | What it proves | Command |
|---|---|---|
| Unit | §4.4 rule table, partial-date window maths and season boundaries, §5 mapping merge and confidence, prequel walk limits (cycles, 5 hops, 32 nodes), state machine transitions | `docker compose run --rm dev cargo test --lib discover` |
| Integration | wiremock AniList (paging, `hasNextPage`, 429 + `Retry-After`, `errors` array with HTTP 200, oversize body), Kitsu fallback and client-side status re-check, ARM batch with `null`s, id list download (ETag 304, truncated list rejected, atomic swap), Sonarr add, season monitoring and §10.1 rows; no redirect follow; a request to a host outside the allowlist fails | `docker compose run --rm dev cargo test --test discover` |
| HTTP security | New routes 401 without credentials (the existing enumeration test). The cover proxy rejects hosts outside the allowlist, `text/html` and oversize bodies. An `api_key` never appears in discovery responses or logs. | `docker compose run --rm dev cargo test --test http_security` |
| Frontend | Rule builder validation, season tabs, URL facet state, bulk actions, TVDB picker | `docker compose run --rm web npm test` |
| E2E (offline) | Real pinned Sonarr image on an internal network. AniList, ARM and the id lists are served by a wiremock container. Sonarr's own metadata proxy is unreachable, so this layer stops at `proposed` and asserts no write happens without an approval. | `docker compose -f compose.test.yaml run --rm e2e-discover` |
| E2E (online, opt-in) | The same, with egress. Approve one known mapping and assert the series appears in Sonarr as `anime` with the expected monitoring. Not a release gate, because it depends on third parties. | `docker compose -f compose.test.yaml --profile online run --rm e2e-discover-online` |

### 10.3 Source probe (done for this spec)

The reachability, rate-limit, mapping and cover-host facts in §3 come from
[`anime-discovery-probe.sh`](anime-discovery-probe.sh). It runs in a throwaway Alpine container
with only `docs/specs` mounted read-only, and exits non-zero if a required source fails:

```sh
docker run --rm --security-opt no-new-privileges -v "$PWD/docs/specs":/probe:ro,Z \
  alpine:3.22@sha256:5291449c3df73caf6ed85e649dec1b9e818b39a5d8c871e97afc13e9cd5e8fa8 \
  sh /probe/anime-discovery-probe.sh
```

Result on 2026-10-18:

- **Working:** AniList (200, `X-RateLimit-Limit: 30`, the §4.1 query without errors, 50 entries
  ≈ 65 KB), Kitsu (200, covers on `media.kitsu.app`), ARM (200, Frieren S1–S3 mapped, Dandadan S3
  `null`), Kometa (17 050 entries), Fribb (39 638 entries, last commit 2026-10-13). A manual check
  of TVmaze (`/lookup/shows?thetvdb=81797`, 301 → 200) is not part of the script, because TVmaze is
  a later feature.
- **Failing:** Jikan (connection timeout on all three attempts).

Re-run the probe before implementation starts; these services change.

## 11. Milestone

| # | Delivers | Done when |
|---|---|---|
| M4a | **Discover, read-only:** sources, normalization, rules, mapping, id lists, Upcoming page, rule preview | §10.1 rows that end in `proposed`, `filtered_out`, `skipped`, `unmapped` or `conflict` pass. No Sonarr write code is compiled in. |
| M4b | **Approve and add:** `add_series`, `monitor_season`, `ensure_new_items`, audit, caps, crash reconciliation | All §10.1 rows pass. The offline E2E passes. |
| M4c | **Auto-add:** `action: add` | Caps and confidence gates proven by integration tests. Off by default. |

Depends on M1 (Sonarr client, instances) and M2 (worker loop, audit, SSE).

## 12. Rejected designs

| Design | Why not |
|---|---|
| Expose predatarr as a Sonarr "Custom List" import list | Sonarr would need an unauthenticated URL or a key in the query string, which breaks deny-by-default and "keys never in URLs". It also can't express "monitor season 3 of an existing series". |
| Use Sonarr's AniList import list | It syncs a list the user curates by hand; there is no seasonal or upcoming feed and no rule filter. |
| Auto-add by title search | Romaji and English titles, and sequels sharing a name, make wrong matches likely. A wrong add is noisy and costs indexer hits. Title search is only a suggestion in the UI. |
| Bundle the id lists in the image | Fribb has no licence file, the data goes stale, and the image grows by about 7 MB. They are downloaded at runtime instead. |
| Default `action: add` | Auto-adding is irreversible from predatarr's side (it never deletes). Proposals first; auto-add is an explicit opt-in per rule. |

## 13. Open decisions

| Decision | Recommendation |
|---|---|
| Default `seasons_ahead` | 1 (the next season). Two seasons ahead is mostly unmapped. |
| Donghua and other non-JP | Excluded by default (`countries: ["JP"]`); users can widen it. |
| Anime movies → Radarr | Later, with the same pipeline: ARM `themoviedb` → Radarr `movie/lookup?term=tmdb:`. |
| Reliance on ARM (one maintainer, hosted) | Accept it. The offline lists keep discovery working without it, with lower confidence. |
| Contributing manual mappings upstream | Later. Export as a Kometa `anime_id_edits.json` patch. |
