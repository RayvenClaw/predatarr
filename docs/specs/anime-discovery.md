# predatarr — feature spec: upcoming anime discovery

Draft 0.3 · 2026-10-29 · status: implemented (backend, API, GUI); anime movies → Radarr added 2026-10-29 (§5.3, §6.5) · extends [SPEC.md](../SPEC.md) · milestone M4

predatarr watches free anime metadata APIs for **upcoming** shows: announced or premiering within
a window. It filters them with user **discovery rules**, maps each one to a TheTVDB series and
season, and then either proposes it for approval or adds it to Sonarr as an `anime` series. For a
new season of a series already in Sonarr, it monitors that season instead. Announced **films** go
the same way to Radarr: a movie rule maps each one to a TMDB movie and proposes or adds it (§5.3,
§6.5).

- **Why:** Sonarr's built-in AniList and MyAnimeList import lists sync a list that the user
  curates by hand. Nothing in the *arr stack answers "add next season's anime that match my taste,
  and pick up the sequels of what I already have". Sequels are the hard part: AniList and MAL
  model each season as a separate entry, TVDB models them as seasons of one series, and Sonarr
  only knows TVDB.
- **Principle:** predatarr only adds and monitors. It never deletes, unmonitors or changes the
  type, profile or path of anything in Sonarr or Radarr. It never auto-adds on a title match, only
  on an ID mapping (§5).

## 1. Scope

| | M4 | Later | Never |
|---|---|---|---|
| Sources | AniList (primary), Kitsu (fallback), Jikan (opt-in fallback) | TVmaze air-date cross-check | Scraping sites with no API (LiveChart, AnimeSchedule web); AniDB HTTP API (§3.3) |
| Media | TV, TV_SHORT, ONA, OVA, SPECIAL → Sonarr; MOVIE → Radarr (2026-10-29) | — | Adult entries (`isAdult`) |
| ID mapping | ARM API, then the Kometa and Fribb offline lists, then a prequel walk | User-submitted mapping overrides exported upstream | Title-search auto-add |
| Actions | Add series; monitor a new season of an existing series; add a movie; approval queue | Notifications on new proposals | Delete, unmonitor or retype anything in Sonarr or Radarr; grab releases |
| Search | `search_on_add` off by default; the hunt engine (SPEC §5) covers missing episodes after airing | — | — |

## 2. Glossary

| Term | Meaning |
|---|---|
| Candidate | One AniList media entry inside the discovery window, normalized (§4.2). One entry is one season or cour. |
| Discovery rule | User filter plus a Sonarr destination and an action (`propose` or `add`). Rules are ORed. The first matching rule (by `position`) owns the candidate. |
| Mapping | `anilist_id → (tvdb_id, tvdb_season?)`, plus its source and confidence (§5). |
| Franchise | The set of entries linked by AniList `PREQUEL`/`SEQUEL` relations. It is "in the library" if any member maps to a TVDB id that Sonarr already has. |
| Proposal | A candidate waiting for a human to approve or reject it. |
| Decision | One per candidate: the owning rule, state, reason, plan and Sonarr series id (§6.4). |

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

One tokio task (`src/discover/service.rs`) runs a non-overlapping loop every `fetch_interval`:
**fetch → normalize → map → filter → resolve → act**. Mapping comes before filtering because the
`library_only` sequel mode needs to know whether the franchise is already in Sonarr. "Run now",
rule and mapping changes (re-evaluate without fetching) and approvals (act only) arrive over the
worker's `mpsc` channel. Changes go out as `discovery.updated` on M2's `GET /api/v1/events`
stream (§7.3); the GUI polls `GET /discovery/status` only while that stream is down.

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
- **Undated announcements** (`startDate.year` null) fall outside the window and are not fetched.
  Fetching undated sequels of library franchises by id is a Later item. Year-only entries
  (`20270000`) are inside any window that reaches that year.
- **Rate:** a token bucket at `anilist_rpm`, kept below the observed 30/min. A 429 sleeps for
  `Retry-After` (clamped to 1–300 s) and resumes. Three 429s in one run end the run as `partial`.
- **GraphQL errors:** a non-empty `errors` array fails the page, even with HTTP 200.
- **Failover:** if AniList has failed every attempt for `source_failover_after`, the run uses
  Kitsu (and then Jikan, if enabled) for the same window. Fallback records get their AniList id
  from ARM (`kitsu` or `myanimelist` key), or for MAL ids from the offline lists; records that
  can't be resolved are dropped and counted as skipped. If the AniList record is already stored,
  the richer stored record is used. Fallback candidates lack country, tags and AniList popularity,
  so an unknown country passes, popularity isn't checked, and they are **never auto-added**: they
  always become proposals.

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
| `match.formats` | Sonarr rules: 1–5 of `TV`, `TV_SHORT`, `ONA`, `OVA`, `SPECIAL`. Radarr rules: exactly `["MOVIE"]` | `["TV", "ONA"]` |
| `match.countries` | 0–16 ISO alpha-2 codes; empty = any | `["JP"]` |
| `match.min_popularity` | 0 – 10 000 000 (AniList list-entry count) | `0` |
| `match.min_episodes` | null or 1 – 10 000; unknown counts pass | `null` |
| `match.genres` / `tags` / `sources` `.include_any` / `.exclude_any` | 0–32 names each, ≤ 64 chars, matched case-insensitively. Genres and sources must name AniList's fixed vocabulary (rejected on save otherwise); tags are hundreds and still growing, so they are only length-checked | `[]` |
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
| `radarr` | instead of `sonarr`, for a **movie rule** (§6.5). A rule has exactly one of the two. | — |
| `radarr.instance_id`, `.root_folder`, `.quality_profile_id`, `.tags` | as for `sonarr`, checked against the Radarr instance | required / `["predatarr-discover"]` |
| `radarr.minimum_availability` | `announced`, `inCinemas`, `released` (Radarr `MovieStatusType`) | `released` |
| `radarr.search_on_add` | bool. Sets `addOptions.searchForMovie`. | `false` |

A movie rule:

```json
{
  "name": "Anime films",
  "match": { "formats": ["MOVIE"], "countries": ["JP"], "min_popularity": 5000, "sequels": "library_only" },
  "action": "propose",
  "radarr": { "instance_id": 2, "root_folder": "/movies/anime", "quality_profile_id": 4,
              "minimum_availability": "released" }
}
```

The API wraps a rule as `{ "position": 0, "definition": { … } }`; rules are checked in ascending
`position`. Limits: ≤ 32 rules, position 0 – 1000, the 64 KiB request cap, and
`deny_unknown_fields` on every level.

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
3. **Offline lists** (Kometa, then Fribb), looked up by AniList id.
4. **Prequel walk:** breadth-first over `prequels`, at most 5 hops and 32 entries, through steps
   2 – 3. The first hop level where a prequel maps decides: one series → `(tvdb_id, season: null,
   via: prequel)`; prequels in different series → no answer (too ambiguous to guess). Relations of
   entries outside the window are fetched from AniList (`id_in`, ≤ 50 per query) and cached for
   30 days.
5. Otherwise the candidate is **unmapped**. It is retried every run until
   `start_date + unmapped_give_up_days`, then becomes `expired`.

### 5.2 Confidence (shows)

| Confidence | When | Allows `action: add` |
|---|---|---|
| `confirmed` | Manual override, or ARM has an answer, or Kometa and Fribb agree | yes |
| `inferred` | Only one offline list has an answer (ARM down or silent), or the prequel walk | yes for an **existing** series. New series → proposal only. |
| `conflict` | Sources disagree on `tvdb_id` | no. Proposal shows both. |
| `title_guess` | Shown in the approval UI from `GET /series/lookup?term=<english or romaji title>`; never stored as a mapping until a human picks one | no |

### 5.3 Movies: AniList → TMDB

A film (`format: MOVIE`) maps to a **TMDB movie**, because that is what Radarr adds by. Its TVDB
answers (§5.1) are still gathered, prequel walk included, but only as evidence of its
**franchise**: a film whose franchise series is in any Sonarr counts as "in the library" for
`library_only` sequels (§6.5). The film's own mapping, stored in `anime_mapping.tmdb_id`, comes from
(stop at the first hit):

1. **Manual override** (`map` with `tmdb_id`, stored in `anime_manual_movie_mapping`).
2. **ARM**: `themoviedb`, but only when the entry's `media` is `MOVIE`. For shows ARM's
   `themoviedb` is a TMDB *TV* id (probe 2026-10-29: Frieren S1 `media: TV`, `themoviedb: 209867`,
   `themoviedb-season: 1`), which Radarr cannot add.
3. **Fribb**: `themoviedb_id.movie` of a `type: MOVIE` entry, used only when it names exactly one
   film (`[916224]`); several ids under one AniDB entry (`[73529, 73530, 122662]`) are ambiguous.
   The Kometa list has no TMDB field (only TVDB, MAL, AniList and some IMDb ids), so it never
   answers for a film.

There is no prequel walk for the film itself: a prequel names its franchise, not the film.

| Confidence | When | Allows `action: add` |
|---|---|---|
| `confirmed` | Manual, or ARM answered (Fribb agreeing or silent) | yes |
| `inferred` | Fribb alone | no: every movie plan is an add, so a human picks |
| `conflict` | ARM and Fribb name different films | no. Proposal shows both. |
| `title_guess` | Shown in the approval UI from Radarr's `GET /movie/lookup?term=<title>` (`tmdb-suggestions`) | no |

## 6. Acting in Sonarr

### 6.1 Resolve (read-only)

For each matched, mapped candidate, against a snapshot taken once per run per instance
(`GET /series` and `GET /importlistexclusion`; the M1 sync stores episodes, not TVDB ids). Sources
that agree on the series but disagree on the season leave the season unknown.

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
  1. `GET /series/lookup?term=tvdb:<id>`. Use the entry with `tvdbId == id` and a non-empty
     title. If it has `id > 0`, the series was added since the snapshot: the decision fails with
     `series_exists`, the snapshot is refreshed, and a reset re-plans it against the real series.
  2. Re-check `root_folder` against `GET /rootfolder` and `quality_profile_id` against
     `GET /qualityprofile` (`failed: root_folder_missing` / `quality_profile_missing` otherwise).
     Missing tags are created with `POST /tag`.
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
  and Sonarr series id: `discovery_series_added`, `discovery_season_monitored`,
  `discovery_add_unknown`, `discovery_write_failed`.
- All writes happen in the one discovery worker, so there is one discovery write at a time. An
  approval through the API only marks the row `approved` and wakes the worker; the act phase
  re-reads each row right before its write, so a rejection made meanwhile holds.

### 6.3 Why `monitor: future` plus `monitorNewItems: all`

For a show that hasn't aired, `future` monitors every episode TVDB already lists. `all` on new
items covers episodes and seasons TVDB adds later; fresh anime entries on TVDB are often empty
when announced. Neither triggers a search. Sonarr's RSS sync grabs the episodes as they air, and
the hunt engine (SPEC §5) picks up anything RSS missed.

### 6.5 Acting in Radarr (movies)

A rule with a `radarr` destination (§4.3) owns films only. Against a snapshot taken once per run per
Radarr instance (`GET /movie` and `GET /exclusions`, falling back to `/exclusions/paged` on a 404):

| Situation | Outcome |
|---|---|
| `tmdb_id` in `GET /exclusions` | `skipped: excluded_in_radarr` |
| Movie in Radarr, monitored | `skipped: already_in_radarr` |
| Movie in Radarr, unmonitored | `skipped: unmonitored_in_radarr`. Never re-monitored. |
| Not in Radarr | plan `add_movie` |

**Sequels.** A film with an AniList prequel (most films follow a TV season) is a sequel. Under
`library_only` it matches when the film itself is in the rule's Radarr, or when its franchise's TVDB
series (from ARM/Kometa/Fribb or the prequel walk, §5.3) is in **any** enabled Sonarr: "films of
shows I watch". Its taste filters are then skipped, as for shows.

**`add_movie`**, the same way as `add_series` (§6.2):

1. `GET /movie/lookup?term=tmdb:<id>`. Radarr 6.4.4 answers `id: null` for a film it doesn't have
   and its id for one it has (probed 2026-10-29). An id > 0 means it was added since the snapshot:
   `failed: movie_exists`, and a reset re-plans it.
2. Re-check the root folder and quality profile (`GET /rootfolder`, `GET /qualityprofile`; Radarr
   serves both like Sonarr), create missing tags with `POST /tag`.
3. Write the decision as `adding`, then `POST /api/v3/movie` with the lookup resource (minus `id`
   and `path`) plus:

```json
{
  "qualityProfileId": 4,
  "rootFolderPath": "/movies/anime",
  "monitored": true,
  "minimumAvailability": "released",
  "tags": [7],
  "addOptions": { "monitor": "movieOnly", "searchForMovie": false }
}
```

4. Store the returned movie id (in `discovery_decision.sonarr_series_id`, which holds the *arr's id;
   the API reports it as `radarr_movie_id`) and set `added`. The POST is never retried: an `adding`
   row is settled by lookup on the next run, and a 400 "This movie has already been added" (Radarr
   6.4.4's `MovieExistsValidator`) counts as added. Audit: `discovery_movie_added`.

The daily cap (`max_adds_per_day`) counts Sonarr and Radarr writes together. Radarr's write paths
are `POST /movie` and `POST /tag` only; nothing is ever changed or deleted in Radarr.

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

- Key: one decision per candidate (`anilist_id`); the owning rule is a column. `pending` holds new
  and reset rows, and rows whose rule's Sonarr instance was unavailable.
- `approved`, `adding`, `added`, `season_monitored`, `rejected` and `failed` are sticky: runs never
  recompute them. A run decides from a snapshot, so its writes use a conditional upsert that
  leaves alone any row that became sticky in the meantime (an approval made during a run
  survives it).
- Every run re-resolves open decisions against a fresh library, so the next season of a series
  that was just added with `monitorNewItems: all` turns into `skipped: already_monitored`.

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
| `source_failover_after` | 24 h | 1 h – 7 d |
| `kitsu_fallback` / `jikan_fallback` | on / off | bool |
| `mapping_list_refresh` | 7 d | 1 d – 30 d |
| `unmapped_give_up_days` | 30 | 1 – 365 |
| `max_adds_per_run` | 10 | 0 – 100. Auto-add only; 0 disables auto-add. |
| `max_adds_per_day` | 25 | 1 – 500. Every Sonarr write, approvals included. |

### 7.2 Storage

`migrations/0003_discovery.sql`:

| Table | Key columns |
|---|---|
| `discovery_settings` | single row (`id = 1`), `settings_json` |
| `discovery_rule` | `id`, `position`, `name` UNIQUE, `definition_json` (incl. `enabled`), `updated_at` |
| `anime_candidate` | `anilist_id` PK, `source`, `payload_json` (normalized §4.2), `start_key` (`FuzzyDateInt`, 0 = undated), `title`, `format`, `first_seen_at`, `fetched_at`; INDEX(`start_key`, `anilist_id`) |
| `anime_mapping` | `anilist_id` PK, `tvdb_id`, `tvdb_season`, `tmdb_id` (movies, 0042), `via`, `confidence`, `detail_json` (per-source answers; `movie` holds the TMDB ones), `checked_at`; INDEX(`tvdb_id`) |
| `anime_manual_mapping` | `anilist_id` PK, `tvdb_id`, `tvdb_season`, `set_by`, `set_at` |
| `anime_manual_movie_mapping` | `anilist_id` PK, `tmdb_id`, `set_by`, `set_at` (0042) |
| `anime_relation` | `anilist_id` PK, `prequels_json`, `fetched_at` (prequel-walk cache) |
| `discovery_decision` | `anilist_id` PK, `rule_id`, `instance_id`, `state` (CHECK), `reason`, `plan_json`, `sonarr_series_id`, `warnings_json`, `trace_json`, `decided_by`, `acted_at` (daily cap), `updated_at`; INDEX(`state`, `updated_at`), INDEX(`acted_at`), INDEX(`rule_id`), INDEX(`instance_id`) |
| `discovery_run` | `id`, `started_at`, `finished_at`, `source`, `outcome` (`ok`, `partial`, `truncated`, `failed`), `report_json` |
| `id_list` | `name` PK, `etag`, `sha256`, `entries`, `fetched_at`, `changed_at` |

- **Offline lists:** stored as files under `/data/idlists/<name>.json`, written to a temp file and
  renamed into place atomically, and loaded at startup. In memory: `anilist_id → answer` and
  `mal_id → anilist_id`. If the data directory isn't writable, lists stay in memory only.
- **Freshness:** `changed_at` records when the downloaded content (sha256) last changed. Unchanged
  for 30 days → the status endpoint flags the list `stale`. No GitHub API call is made, so
  `api.github.com` is never contacted.

### 7.3 HTTP API (`/api/v1`, all behind the SPEC §8.1 auth layer)

| Method & path | Notes |
|---|---|
| `GET, PATCH /discovery/settings` | §7.1; a partial object, validated |
| `GET /discovery/status` | Enabled, running, next run, last run report, per-source health (last success, last error code; no bodies), id lists (entries, fetched, changed, `stale`), writes in the last 24 h versus the cap, decisions per state |
| `POST /discovery/run` | Starts a run now (202). 409 if a run is in progress. |
| `GET, POST /discovery/rules` · `GET, PUT, DELETE /discovery/rules/{id}` | Validated against §4.3 and the live Sonarr instance (kind, root folder, quality profile). Changes trigger a re-evaluation. |
| `POST /discovery/rules/preview` | Dry-run of a rule over stored candidates: counts per outcome plus 50 matching samples. No network. Writes nothing. |
| `GET /discovery/sonarr/{id}/options` · `GET /discovery/radarr/{id}/options` | Root folders, quality profiles and tags of a Sonarr or Radarr instance (rule builder); 400 for an instance of the other kind |
| `GET /discovery/candidates` | Filters: `state` (comma list), `rule`, `format`, `mapped`, `q` (title, ≤ 200 chars, LIKE wildcards literal), `from`/`to` (`YYYYMMDD` start-date bounds, for season tabs). Keyset `cursor`; `limit` 1 – 500. |
| `GET /discovery/candidates/{id}` | Candidate, mapping and per-source evidence, decision and plan, rule trace |
| `GET /discovery/candidates/{id}/cover` | Proxied cover: fixed hosts, `image/{jpeg,png,webp}` by magic number, ≤ 5 MiB, `Cache-Control: private, max-age=86400` |
| `GET /discovery/candidates/{id}/tvdb-suggestions?instance_id=` | `title_guess` list via Sonarr `series/lookup`; ≤ 10 results; ≤ 1 call/s (429 otherwise) |
| `GET /discovery/candidates/{id}/tmdb-suggestions?instance_id=` | The same for films via Radarr `movie/lookup`: `{tmdb_id, title, year, in_library}`; shares the 1 call/s gate |
| `POST /discovery/actions` | `{action: approve\|reject\|reset\|map, ids: [1–200], tvdb_id?, tvdb_season?, tmdb_id?}`. `map` takes `tvdb_id` (and `tvdb_season`) for a show, `tmdb_id` for a film, never both. `approve` takes `proposed` rows with a plan and `failed` rows (retry); a conflict needs `map` first. `map` is single-id only and wins over every source. Approved writes past `max_adds_per_day` wait in `approved`. |
| SSE `GET /events` (M2) | `event: discovery.updated`, `data: {"phase": "run_started" \| "run_finished" \| "decisions" \| "settings", "outcome"?}`. Sent when a run starts or finishes, after every Sonarr write, after approve/reject/reset/map and settings changes. The GUI refreshes every `discovery` query on it (coalesced), and on reconnect. |

### 7.4 Web GUI

| Page | Content |
|---|---|
| **Upcoming** (new) | Season tabs (`Fall 2026`, `Winter 2027`, …, `Undated sequels`). Card or table view with cover, title (English, then romaji), start date (partial dates shown as "Jan 2027" or "2027"), format, studio, episodes, popularity, matched rule, mapping chip (`TVDB 424536 · S3`, `TMDB 916224` for films, / `inferred` / `conflict` / `unmapped`), state chip with reason text, and an "In Sonarr" badge. The bulk button names the *arr the selection goes to. Facets stored in the URL. Bulk approve and reject. |
| Candidate drawer | AniList and MAL links (`rel="noopener noreferrer"`), rule trace ("rule *Seasonal TV*: format ✓ country ✓ popularity 3 100 < 5 000 ✗"), mapping per source, plan preview (the exact Sonarr or Radarr change), a TVDB picker from `tvdb-suggestions` (films: a TMDB picker from `tmdb-suggestions`) for unmapped or conflicting entries, and the decision history. |
| Discovery rules | Builder for §4.3: shows (Sonarr) or movies (Radarr), genre/tag pickers from AniList's vocabulary, root folder, profile and tag pickers loaded live from the instance, Radarr's minimum availability, and a **live preview** before saving. |
| Dashboard | Discovery tile: last and next check, last outcome, counts (to review, added, waiting for TVDB, failed) linking into the Upcoming views, Sonarr changes in the last 24 h versus the cap, failing sources; "Set up discovery" when no rule exists. Hidden if the discovery API can't be loaded. |

## 8. Security

| Rule | Discovery |
|---|---|
| Input (rules, actions) | DTO limits in §4.3 and §7.3, `deny_unknown_fields`, a 64 KiB body cap, and Sonarr ids re-validated against the live instance at save time **and** at act time |
| Input (third-party responses) | Typed serde with the §4.2 bounds; GraphQL `errors` means failure. Body caps: AniList and Kitsu pages 2 MiB, Jikan 2 MiB, ARM 1 MiB, id lists 32 MiB, covers 5 MiB. Over the cap, the request fails. |
| Input (id lists) | A full JSON parse into typed structs before swapping, rejected if `entries < 80 %` of the previous load (truncation or poisoning guard). The old list stays in use, and `sha256` and ETag are recorded. |
| SSRF | Outbound hosts form a **fixed allowlist** in code: `graphql.anilist.co`, `kitsu.io`, `api.jikan.moe`, `arm.haglund.dev`, `raw.githubusercontent.com` (`src/discover/net.rs`). The cover proxy fetches only https URLs on `s4.anilist.co`, `media.kitsu.app` (both seen in the probe) and `cdn.myanimelist.net`, with no port or userinfo. URLs found in responses (`siteUrl`, `externalLinks`) are rendered as links, never fetched. Redirects are not followed, the same as the *arr client. |
| Injection | The GraphQL document is a `const`, and user input only reaches it as typed `variables`. Query strings are built with `url::Url::query_pairs_mut`, never by `format!`. SQL uses `sqlx` binds only. No subprocess and no regex from users (`title_exclude` is a plain substring). React escaping only; no `dangerouslySetInnerHTML`. |
| Secrets | No third-party keys exist. The Sonarr key is handled as in SPEC §8.2. `User-Agent: predatarr/<version>` carries no host or user data. |
| Auth | Every new route sits behind the existing deny-by-default layer, and the route-enumeration test (SPEC §8.1) covers it automatically. Approve, reject, map and every Sonarr write are audited. |
| Transport | https only, rustls, certificate verification on. `PREDATARR_EXTRA_CA_FILE` applies (for TLS-inspecting egress proxies). |
| Errors | Users see `{"error":{"code":"source_unavailable",…}}`. Upstream bodies are never echoed. Logs carry status, host and path, scrubbed. |
| Blast radius | Write paths are `POST /series`, `PUT /series/{id}` (with a one-field diff check, §6.2) and `POST /tag` only. Daily cap. No delete, unmonitor or retype code path exists. |
| Supply chain | No new third-party services beyond those listed. The offline lists are data, not code; they are parsed with serde only. Test fixtures are small synthetic JSON, not copies of the provider databases. |
| Egress | Document the outbound hosts in the README, so firewalled setups can allow exactly those. |

## 9. Failure handling

| Failure | Behaviour |
|---|---|
| AniList 429 | Wait `Retry-After` (clamped 1 – 300 s). Three in one run → `partial`. |
| AniList down | Retry the GET 3× with jitter (SPEC §7.6). After `source_failover_after` → Kitsu, then Jikan if enabled. |
| ARM down | Use the offline lists. Entries mapped only by an offline list get `confirmed` only if both lists agree; otherwise `inferred`. |
| GitHub raw down | Keep the current lists; the status endpoint shows their age and the source's last error. |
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
| format `MOVIE`, show rule | — | — | `filtered_out: format` |
| film, movie rule `propose` (`tests/discover_movies.rs`) | ARM `media: MOVIE`, `themoviedb` 916224 | absent from Radarr | `proposed`, plan `add_movie`; approved → `added`, POST body as §6.5, audit `discovery_movie_added`, nothing sent to Sonarr |
| film, movie rule `add` | ARM 11 / Fribb alone 12 / ARM 13 vs Fribb 99 | absent | `added` / `proposed` (inferred) / `proposed: conflict` |
| film | ARM 21 / 22 / 23 | 21 monitored, 22 unmonitored, 23 excluded in Radarr | `skipped: already_in_radarr` / `unmonitored_in_radarr` / `excluded_in_radarr`, no write |
| film after a TV season, popularity 300 | its prequel maps to TVDB 424536 | 424536 in Sonarr | matches (`library_only`), mapping stays TMDB-only; a film of an unknown franchise → `filtered_out: sequel_not_in_library` |
| film, POST answers 503 / 400 "already been added" | — | — | `adding` then `added` by lookup with exactly one POST / `added` |
| genre `Ecchi` | — | — | `filtered_out: genres` |
| title "… Recap" | — | — | `filtered_out: title_exclude` |
| `action: add`, 12 eligible, `max_adds_per_run: 10` | — | — | 10 `added`, 2 `proposed` |
| POST /series times out | — | — | `adding`; the next run's lookup has `id > 0` → `added`; exactly one POST seen |
| POST → 400 "already been added" | — | — | `added`, linked to the existing id |
| Existing series `seriesType: standard` | — | monitored | acts, with warning `series_type_mismatch`; the type is unchanged in the PUT |

### 10.2 Test layers

| Layer | What it proves | Command | Status |
|---|---|---|---|
| Unit | §4.4 rule table, partial dates and window maths (quarters, year wrap), §5 mapping merge and confidence, plan/decide table, settings ranges, AniList/Kitsu/Jikan/ARM/id-list parsing and bounds, cover-host allowlist, PUT diff check | `docker compose run --rm dev cargo test --lib discover` | done |
| Integration | §10.1 rows against mock AniList/ARM/id lists and a stateful fake Sonarr: proposals, auto-add body, season monitoring and new-items PUTs, exclusions, prequel walk with relation fetch and cache, conflicts, expiry, caps, unknown POST outcome reconciled (one POST), 400 "already added", type-mismatch warning, rejection stickiness, a run never overwriting a decision made meanwhile, 429 + `Retry-After`, GraphQL `errors` with HTTP 200, Kitsu failover, id lists when ARM is down, truncated list refused | `docker compose run --rm dev cargo test --test discover` | done |
| Network layer | Body caps, redirects never followed, ETag → 304, `Retry-After` captured | `docker compose run --rm dev cargo test --test discover_net` | done |
| Movies | §10.1 film rows against a stateful fake Radarr shaped like the 2026-10-29 probe of Radarr 6.4.4 (lookup `id: null`, `MovieExistsValidator` 400, `/exclusions`), plus a fake Sonarr for franchises | `docker compose run --rm dev cargo test --test discover_movies` | done |
| API | Rules validated against the live Sonarr or Radarr (movie rules: films only, Radarr options, wrong-kind instances refused), TMDB suggestions and `map` with `tmdb_id`, both user flows (auto-add, pick from the list), approve/reject/reset/map, TVDB suggestions (1/s), preview counts, listing filters and keyset paging, input bounds, cover proxy refuses non-allowlisted hosts, the Sonarr key never appears in a response | `docker compose run --rm dev cargo test --test discover_api` | done |
| HTTP security | Every new route answers 401 without credentials (the existing route-enumeration test reads the OpenAPI document) | `docker compose run --rm dev cargo test --test http_security` | done |
| Frontend | Upcoming list, bulk approve/reject, mapping, rule editor, settings | `docker compose run --rm web pnpm test` | see the GUI commit |
| E2E (online, opt-in) | The real predatarr image and a pinned real Sonarr 4 against the live AniList, ARM and id lists (`tests/e2e_discover.rs`): a run proposes shows; approving one adds it to Sonarr as `anime` with the rule's profile, root folder and created tag (`monitor: future`, `monitorNewItems: all`); a manual mapping onto an existing series' unmonitored season, once approved, monitors exactly that season and changes nothing else; both writes are audited. Not a release gate: it depends on third parties and today's announcements. | `docker compose -f compose.test.yaml run --rm e2e-discover` | done (2026-10-18: 100 fetched, 64 mapped, 60 proposed) |
| E2E (offline) | The same flow with mocked sources | — | Later; the integration tests cover it against the fake Sonarr |

### 10.3 Source probe (done for this spec)

Movies (2026-10-29, throwaway containers, then removed): ARM `POST /api/v2/ids` for Suzume (AniList
142770) answers `media: MOVIE`, `themoviedb: 916224`, `thetvdb: null`; Fribb has 1 393 `movie`
entries, `{"movie": [372058]}`-shaped, some naming several films; Kometa has no TMDB field. A
pinned Radarr 6.4.4 (`linuxserver/radarr:version-6.4.4.10685`, the e2e image) answered
`movie/lookup?term=tmdb:916224` with `id: null`, created the film from the §6.5 body (201,
`minimumAvailability: released`), refused a second POST with 400 `MovieExistsValidator` "This movie
has already been added", then looked it up with its id, and served `/exclusions` and
`/exclusions/paged`.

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

| # | Delivers | Status |
|---|---|---|
| M4a | **Discover, read-only:** sources, normalization, rules, mapping, id lists, Upcoming page, rule preview | done |
| M4b | **Approve and add:** `add_series`, `monitor_season`, `ensure_new_items`, audit, caps, crash reconciliation | done; verified against a real Sonarr (§10.2) |
| M4c | **Auto-add:** `action: add` | done; proposals stay the default |

Depends on M1 (Sonarr client, instances). Live updates and the dashboard tile build on M2's
`/events` stream and dashboard.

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
| Anime movies → Radarr | Done 2026-10-29 (§5.3, §6.5): ARM `themoviedb` (MOVIE entries only) or Fribb → Radarr `movie/lookup?term=tmdb:`. |
| Reliance on ARM (one maintainer, hosted) | Accept it. The offline lists keep discovery working without it, with lower confidence. |
| Contributing manual mappings upstream | Later. Export as a Kometa `anime_id_edits.json` patch. |
