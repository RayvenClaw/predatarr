# Indexer proxy: index sync, proxying and caching (a slim Prowlarr replacement)

Status: built through I4, plus RSS prefetch (§7.6) and the request log (§8.5) (draft 0.5, 2026-10-25;
implemented parts are marked **[built]**; what is left is listed in §15). Companion to
[SPEC.md](../SPEC.md). §12 holds what real Radarr 6.4.4, Sonarr 4.0.20 and Prowlarr 2.6.5 did when probed, and the
rest of the document was corrected to match. Open decisions are in §14; D1 decides whether this can
replace Prowlarr for you, and the numbers in §12.9 make it a hard one for torrent trackers.

## 1. Goal

Prowlarr does three jobs for Radarr and Sonarr: it holds the indexer list and credentials once, it
**syncs** that list into each *arr as Torznab/Newznab indexers, and it sits **in the request path**
as a proxy that translates every *arr query to the real indexer. predatarr can do all three, and do
two things Prowlarr does not do well: **cache** repeated queries, and **budget** indexer traffic
(API hits and grabs per day) against the same caps predatarr already applies to searches.

```
Radarr / Sonarr ──Torznab/Newznab──▶ predatarr proxy ──cache──▶ real indexers (Newznab / Torznab)
       ▲                                   │
       └──── index sync (POST/PUT/DELETE /api/v3/indexer) ◀── predatarr indexer list
```

Not goals: scraping trackers that have no Torznab/Newznab API (Cardigann, §14 D1), solving
Cloudflare challenges, download-client management, choosing or grabbing releases (SPEC §6.3 stands:
the *arr decides what to grab, the proxy only relays), a search UI of its own, Lidarr/Readarr.

### 1.1 What Prowlarr does, and where it lands

| Prowlarr | predatarr |
|---|---|
| Indexer list, one key per indexer | §4 `indexer` table; keys encrypted at rest, write-only over the API |
| Native + Cardigann indexer definitions (633 of Prowlarr's 657, §12.9) | **Not in v1.** Only generic Newznab/Torznab indexers (every usenet indexer; torrent sites that expose a Torznab API themselves). §14 D1 |
| Apps: push indexers to *arr, three sync levels | §6 index sync: `off`, `add_remove`, `full` |
| Category mapping per app | §6.3 defaults per *arr kind, editable per link |
| Torznab/Newznab proxy endpoint for the *arr | §5 |
| No query cache (every *arr request goes upstream) | §7, and an RSS prefetch on predatarr's own timer (§7.6) |
| History: every query and grab, with its time and the app that sent it | §8.5 request log |
| Indexer stats, health, backoff | §8 |
| Indexer proxies (HTTP, SOCKS5, FlareSolverr) | HTTP and SOCKS5 per indexer (§9.3); FlareSolverr not built in (§14 D5) |
| Manual search UI, push-to-client | Never; the *arr's interactive search and predatarr's release check (SPEC §6.4) stay the entry points |

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| The proxy reads and **re-emits** results (parse into a `Release` struct, write canonical Torznab XML) instead of byte-forwarding | Lets predatarr rewrite download links (§5.4), strip upstream keys, filter categories, enforce size caps and cache a validated form | Byte pass-through: leaks the upstream key in `link`/`enclosure`, no validation, cache poisoned by garbage |
| Cache **inside** the proxy path, keyed on the normalised query, shared by all *arr instances | Radarr and Sonarr RSS-poll the same indexer; identical interactive searches repeat; one upstream hit serves both | A cache in front of predatarr: cannot see the apikey-stripped key or purge by item |
| Cache in SQLite (WAL), bounded | Survives restarts, no new moving part, hits well under 5 ms | In-memory only: cold after every restart, which is when RSS backfill hits the indexer hardest. Redis: another container |
| One URL and one proxy key **per (instance, indexer)** | Attribution, per-instance on/off, revoke one without the other | One shared URL/key |
| predatarr deletes *arr indexers **only** if it created them (§6.4) | Sync needs delete to be useful. README says "never deletes or unmonitors anything in Sonarr" for discovery; this is a narrow, explicit exception | Add-only sync: leaves dead entries after an indexer is removed |
| Hunts purge the cache for the item they search (§7.5) | A hunt that re-searches from a 1 h old cache cannot find a release posted 10 minutes ago | TTL only: hunts would be blind for the TTL |

## 3. Setup flow (user view)

1. Settings → **Indexers** → Add: name, protocol (`usenet` / `torrent`), base URL, API path
   (default `/api`), API key, optional limits. **Test** fetches `t=caps` and shows supported modes
   and categories, then runs one RSS-style search (`limit=1`, no `q`): many indexers answer caps
   without checking the key, so only the search proves it.
2. Link it to instances: on each Radarr/Sonarr instance, tick the indexer. Categories, RSS,
   automatic and interactive search default from the instance kind (§6.3).
3. Choose the instance's **sync level** (default `off` until chosen, so upgrading never touches an
   *arr). **Preview** shows exactly what would be added, changed or removed. **Sync** applies it.
4. The *arr now lists `<name> (predatarr)`. Its test button works: the *arr's save/test is a `caps` call
   plus one real RSS-style search (§12.2), both answered from the cache when possible.
5. Optional: **Adopt from Prowlarr** (§11) reads Prowlarr's indexer list once, so the entries only
   need their API keys.

## 4. Data model (migration `0012_indexers.sql`; Unix seconds UTC; STRICT tables)

| Table | Columns (abridged) |
|---|---|
| `indexer` | `id`, `name` (unique), `protocol` (`usenet`/`torrent`), `base_url`, `api_path`, `api_key_enc` (AAD `indexer:<id>:api_key`), `allow_http`, `enabled`, `priority` (1–50), `proxy_id` (nullable, SPEC §7.11), `queries_per_day`, `grabs_per_day`, `min_interval_ms`, `max_concurrent`, `timeout_s`, `ttl_*` overrides, `caps_json`, `caps_fetched_at`, `state` (`ok`/`degraded`/`disabled`), `failures`, `backoff_until`, `last_error`, `last_ok_at` |
| `indexer_link` | `indexer_id`, `instance_id` (PK pair), `enabled`, `enable_rss`, `enable_auto`, `enable_interactive`, `categories_json`, `anime_categories_json` (Sonarr), `min_seeders`, `seed_ratio`, `seed_time`, `priority`, `tags`; sync state: `arr_indexer_id`, `desired_hash`, `last_synced_at`, `last_sync_error` |
| `proxy_key` | `instance_id` PK, `key_enc` (AAD `proxykey:<instance id>`), `created_at`, `rotated_at`, `last_used_at` |
| `cache_entry` | `key` BLOB PK (SHA-256 of the normalised request), `indexer_id`, `kind` (`caps`/`rss`/`search`/`nzb`/`torrent`), `status`, `bytes` (the stored body's length, what it takes on disk), `created_at`, `fresh_until`, `stale_until`, `last_hit_at`, `hits`, `terms` (the external ids and normalised text in the key, for purging §7.5) |
| `cache_body` | `key` BLOB PK → `cache_entry` (cascade), `body` BLOB: the answer's JSON with its release links in the clear, zlib-compressed and then encrypted as one (XChaCha20-Poly1305, AAD `cachebody:<indexer>:<key hex>`, so a body opens only as its own entry): about a twelfth of the JSON, where links encrypted one by one (hex of random bytes, half of each release) kept it above a third. Rows from before hold the JSON itself, links encrypted one by one, and still read. Apart so scans of `cache_entry` (term purge, statistics) and hit counts never read or rewrite the bodies |
| *(no `release_link` table)* | Download links are stateless: an XChaCha20-Poly1305 token holding the upstream URL and an expiry, with AAD `dl:<instance>:<indexer>`. Nothing to store, nothing to expire, and a token cannot be moved to another pair. The cache keeps each release's URL encrypted the same way (AAD `cachelink:<indexer>`) **[built]** |
| `indexer_usage` **[built, per indexer and day: no instance column, no latency]** | `(indexer_id, day)` PK: `queries` (upstream), `cache_hits`, `stale_served`, `grabs`, `errors`. Hits and errors are counted in memory and written every two seconds, `queries`/`grabs` at once (they enforce the limits) |
| `indexer_request` **[built, migration `0034`]** | The request log (§8.5): `at`, `instance_id` (NULL for a prefetch or a manual search), `indexer_id`, `kind` (`caps`/`rss`/`search`/`grab`), `source` (`arr`/`prefetch`/`manual`, the last since migration `0045`), `query` (canonical, never a key), `title` (a grab's release), `origin`, `error`, `ms`, `releases`, `filtered`, `extras`. A ring: the newest 100 000 rows of the last 30 days |
| `rss_feed` **[built, migration `0034`]** | The RSS feeds the *arr poll (§7.6): `(indexer_id, key)` PK, `query` (canonical), `polled_at`. With `indexer.rss_prefetch_minutes` (NULL = off) |

Cached bodies hold public release titles only and never contain the upstream key (§5.4). The
configuration backup (SPEC §7.5) gains indexers and links **without** keys, using the same restore
rules as instances (matched by name; keys never imported).

## 5. The proxy endpoint

### 5.1 URL and auth

```
GET /torznab/{instance_id}/{indexer_id}/api?t=…&apikey=<proxy key>&…
GET /torznab/{instance_id}/{indexer_id}/dl/{link_id}
```

The *arr stores `baseUrl = <predatarr origin>/torznab/{instance}/{indexer}`, `apiPath = /api` and
the proxy key as its `apiKey`. Radarr and Sonarr send the key **only** as the `apikey` query
parameter and no auth header (§12.2), which is an exception to SPEC §3's "key in a header, URLs
safe to log". They also print the whole request URL, key included, in their own validation errors
and logs (§12.3). So a proxy key must be treated as one that will be seen. Mitigations, all
required:

- A proxy key is valid **only** under `/torznab/{its instance}/…`, for `GET` of the paths above. It
  opens no GUI, no `/api/v1`, no other instance. A session cookie or predatarr API key does **not**
  open `/torznab`: separate credential classes.
- Compared in constant time against the instance's key; failures count in the existing per-IP
  `LoginThrottle` (→ 429).
- The `apikey` parameter is dropped before the request is logged, traced, audited or stored. A test
  asserts no log line, cache key or error body contains it (§13).
- Rotation (`POST /instances/{id}/proxy-key/rotate`) writes the new key and re-syncs the *arr
  entries; the old key stops working at once. With `{"create_only": true}` it only creates a
  first key and answers `409 key_exists` when there is one, so a key a sync made meanwhile is
  never replaced unasked. A sync that makes the first key likewise never overwrites one stored
  meanwhile: it uses that one.
- **Download links carry their own credential.** The *arr fetches a release's `link` exactly as
  given and stores it (`downloadUrl` is visible in its API and database, §12.5), without adding the
  `apikey`. So `/dl/{token}` is authorised by the token alone: an authenticated-encrypted blob bound to one
  (instance, indexer), valid 8 days, and scrubbed from logs like the key (the request log cuts the path after `/dl/`). The proxy key is not
  required on `/dl`. The 8 days are above the longest delay predatarr sets up (7 days): a delay
  profile has the *arr hold a release and its link until it grabs. An expired link is a `404` like
  a release that is gone and is logged as `link_expired`; it is never counted as a failed attempt,
  because only the *arr holds it, and enough of those would lock the *arr out of every grab. Forged
  links are counted.
- Unknown instance, indexer not linked, link disabled, or wrong key all answer the same
  `401` (Newznab error `100`), so ids cannot be probed.

### 5.2 Operations handled

Allowlist; anything else is `400` (Newznab error `202`, "no such function"), never forwarded.

| `t=` | From the *arr | Upstream | Cached |
|---|---|---|---|
| `caps` | on indexer test and periodically | `t=caps` | yes, §7.2 |
| `search`, `tvsearch`, `movie` | RSS (no query), automatic, interactive search | same mode, sanitised parameters | yes, §7.2 |
| `get` / `/dl/{id}` | grab | `link` of the release | file bytes only, short (§5.4) |

Allowed query parameters: `t`, `q`, `cat`, `limit`, `offset`, `extended`, `season`, `ep`,
`imdbid`, `tmdbid`, `tvdbid`, `tvmazeid`, `rid`, `year`, `genre`, `maxage`. The ones Radarr 6 and
Sonarr 4 actually send are `t cat extended offset limit apikey` always, plus `tmdbid imdbid` (Radarr),
`tvdbid imdbid season ep` (Sonarr) or `q` (and `season ep`) when the caps list no id search
(§12.5). Each has a type and length check (ids digits only ≤ 12, except `imdbid` which is `tt?` + digits
and is stored without the `tt`, because Radarr sends `0133093` and Sonarr `tt0903747`; `q` ≤ 256 chars, control characters rejected; `cat` ≤ 32
comma-separated integers; `limit` clamped to 1–100; `offset` 0–10 000). Anything else is dropped,
not forwarded. `cat` is intersected with the link's categories (§6.3), so an *arr can never query
categories it was not given. Modes the upstream's caps do not list are refused with error `203`.

### 5.3 Capabilities

`t=caps` is served from the cached upstream caps, **re-emitted** with: the link's categories only,
only the search modes and parameters the upstream really supports, `limits` clamped to our caps,
no upstream-specific `server` details. A function the upstream offers without listing what it takes
(`<tv-search available="yes"/>`, as Newznab's own documentation shows it) takes what Radarr and Sonarr
assume then: `q` for `search`, `q,rid,season,ep` for `tv-search`, `q,imdbid` for `movie-search` (probed
with Radarr 7.0.3 and Sonarr 4.0.20). An unreachable upstream with no cached caps answers the last
caps it gave (`indexer.caps_json`) or, for an indexer never reached, plain text search (`q`; `season`,
`ep` for TV) in the link's categories, never an error (§5.5).

### 5.4 Results and download links

Results are parsed (`quick-xml`, DTDs and entities disabled, depth ≤ 16, ≤ 5 MiB per page, ≤ 500
items) into `Release { guid, title, link, pub_date, size, categories, attrs }` and re-emitted as
Torznab XML (`torznab:attr`, `newznab:attr` kept for: `seeders`, `peers`, `infohash`, `magneturl`,
`imdbid`, `tmdbid`, `tvdbid`, `season`, `episode`, `grabs`, `downloadvolumefactor`,
`uploadvolumefactor`, `minimumratio`, `minimumseedtime`, `category`, `size`, `usenetdate`).
Unknown attributes are dropped. Items with no title, no link or no size are dropped and counted.

- **Link rewrite.** `link` and the enclosure `url` become `…/dl/{link_id}`; the upstream URL (which
  usually carries the upstream key) travels encrypted in the link and never leaves predatarr.
- **Magnets stay behind the link.** `magneturl` is kept but never written for the *arr: an *arr
  that sees one hands it straight to its download client (it prefers a magnet to the file), so the
  grab would pass predatarr by, unlogged, uncounted and outside the indexer's limit. The magnet
  travels encrypted in the link instead. `/dl/{id}` answers `302` to it, which Radarr and Sonarr
  hand to the client, in three cases: the release has only a magnet (`link`, `enclosure` or
  `magneturl`), the indexer redirects the file link to one, or the file cannot be had. All three
  count as a grab and are logged like one; a spent limit is the usual `404`. None of this applies
  to Usenet: such a release is dropped and such a redirect refused. A manual search shows the magnet
  as before and has no download link for a release that is only a magnet. The download client
  fetches a magnet's data itself, so an indexer's proxy never applies to that part.
- **Grab.** `/dl/{id}` fetches the file upstream, streams it to the *arr, counts one grab
  (`grabs_per_day`), and records it so the Outcomes page can attribute a fix to the indexer
  directly (SPEC §7.10, today inferred from *arr history). Expired id → `404` and the *arr
  re-searches. Every other failure past a valid id (upstream down, a refused or non-release file, a
  spent grab limit, our own `grabs_per_day`) is the same `404`: the *arr takes it for a release that
  is gone and tries the next one, where any other status marks the indexer failed.
- **Response checks.** `Content-Type` must be `application/x-bittorrent`, `application/x-nzb`,
  `application/octet-stream` or `text/xml` (nzb); ≤ 5 MiB torrent, ≤ 50 MiB nzb. An HTML or
  JSON error body (an expired-key page) is refused and **not** cached.
- **Short file cache** **[built]**. Downloaded `.torrent`/`.nzb` bytes (up to 8 MiB) are kept 10 min in `file_cache`, so a retried grab is served from it and does not count as a second grab. A file is accepted by what it looks like (an NZB is XML with `<nzb`, a torrent a bencoded dictionary), not by a content-type allowlist; HTML and JSON answers are refused.

### 5.5 Errors toward the *arr

**The *arr never learns that an indexer is offline.** Every failure toward the *arr costs the
indexer at least a minute of unavailability in that *arr (all searches, not only the failed one,
§12.4) and shows up in its health list, so predatarr keeps the indexer's health to itself (§8.2)
and the *arr only ever sees valid answers. The hunt holds its searches back while no linked indexer
can answer (§8.1), which is what the *arr's own backoff used to do.

| Situation | Answer |
|---|---|
| Upstream down / timeout / malformed XML / auth failure (`100`–`199`, HTTP 401/403) / rate limit / our quota or turn (§8.1) / breaker open / a mode the upstream no longer offers | stale entry if allowed (§7.3), else HTTP 200 with an **empty page**, marked `X-Predatarr-Cache: error` and counted as an `error` answer (§8.4). Never cached |
| Caps unavailable | the last known caps (§5.3) |
| Release download fails | `404` "no such item" (§5.4) |
| Validation failure | `400` with Newznab error code `200`–`203` |
| Wrong proxy key, unknown or unlinked indexer | `401` (§5.1); repeated failures `429` |

The cost of the empty page: an RSS poll or an interactive search during an outage finds nothing.
RSS loses nothing, as the *arr keeps its last-seen release only from a non-empty answer and pages
back to it on the next one. An empty page carries no `<error>`, so the *arr neither backs off
nor shows a health warning.

### 5.6 One entry per protocol (the combined entry) **[built]**

The *arr gets **one** indexer per protocol, not one per indexer: `/torznab/<instance>/torrent`
(Torznab) and, if usenet indexers are linked, `/torznab/<instance>/usenet` (Newznab). An *arr
indexer has one implementation, so torrent and usenet cannot share an entry. A search is then one
request from the *arr, however many indexers sit behind it, and predatarr fans it out itself
(`src/indexers/combine.rs`, `combined` in `http::routes::torznab`):

- **Who is asked.** Every enabled link of the protocol whose indexer is enabled. RSS goes only to
  links with `enable_rss`; a search to links with `enable_auto` or `enable_interactive` (the two
  cannot be told apart, §12.5). The calls run at once, each through that indexer's cache, budgets,
  breaker, language titles and release filter exactly as for its own entry, and an indexer that
  fails adds nothing (§5.5).
- **Fitting the request.** The combined caps offer what any linked indexer offers, so a request may
  carry an id or a function one indexer lacks. Ids an indexer does not list for the mode are dropped;
  a function it lacks becomes plain `search`. A season and episode the function has no parameter for are
  written into the text (`S01E02`, for a daily show its date `2026 10 05`), in a title search the *arr
  sent as well: without them the indexer answers with the newest episodes of the show. A search left
  with nothing to search by becomes a text search for the library's title of the item (`media_title`,
  with the year for a movie); without one that indexer is not asked, since an unrestricted search would
  bring the newest releases of anything. The text query keeps the item's ids outside the cache key
  (`owner`), so a hunt still purges it (§7.5). Text the *arr sent with the ids (an anime episode's
  absolute number, `q=08`) follows the title (`<title> 08`): on its own it would match any series'
  episode 8.
- **Indexers that ignore ids** (`indexer.ignores_ids`, set by hand on the indexer, "Search by title,
  not by ids"). Some indexers list `tvdbid`,
  `imdbid`, … in their caps but answer an id search with the newest `S02E07` of every series. For
  such an indexer every id parameter is struck from its caps as predatarr uses them
  (`combine::effective`): the combined entry fits the request to it as to an indexer without id
  search (title, season and episode), its own entry announces no id search, and a search that still
  carries ids on its own entry (an *arr holding old caps) is fitted the same way.
- **Per-link settings** the one *arr entry cannot hold are applied here: categories are narrowed per
  link (§6.3 unites them for the entry), and a torrent link's `min_seeders` drops its releases with
  fewer seeders (the entry carries the lowest minimum). Link tags and priorities only shape the entry
  (§6.3).
- **Merging.** Releases are merged newest first. A guid another indexer already used gets
  `#<indexer id>` appended (the *arr tells releases of one entry apart by guid). Download links stay
  per indexer (`/torznab/<instance>/<indexer>/dl/<token>`), so a grab reaches the right indexer.
- **Paging.** A search walks each indexer's pages at once (as the release filter's `on` mode does,
  up to 1 000 results) and answers page 2 (`offset > 0`) empty, since a page made of several
  indexers' first pages says nothing about any one of them. RSS passes `offset` to every indexer.
- **Caps.** Every linked indexer's caps united (modes and parameters, categories), page size 100,
  categories narrowed to the links' (a link without categories gives all). An indexer never reached
  adds plain text search.
- **Answer.** Always HTTP 200; `X-Predatarr-Cache: error` only when no indexer could answer. The
  smart-indexing statistics (§8.4) still count one answer per indexer asked.
- **Auth.** The instance's proxy key, as for a single indexer. The per-indexer endpoint
  `/torznab/<instance>/<indexer>` stays for a hand-made entry and for downloads.

### 5.7 Releases of other titles in an id search **[built]**

An id search (`tvsearch` or `movie` with `tvdbid`, `tmdbid` or `imdbid`) is for one library item.
An indexer that ignores the ids answers with the newest episode of anything; the *arr refuses those
releases itself ("unknown series"), but they cluttered its interactive search and the release filter
judged them as if they were the item. On both entries, for every indexer (marked or not, §5.6),
predatarr drops a release before the release filter unless:

- the indexer attaches the item's id to it (`tvdbid`, `tmdbid`/`tmdb`, `imdbid`/`imdb` attributes), or
- its name names the item (`titles::belongs`), by any name the library knows: the *arr's title and
  original title, the *arr's alternate (scene) titles and the language aliases (`names_of`), or
- its name cannot be read well enough to tell: nothing marks where its title ends (no season or
  episode marker, year, quality tag or episode number), or the name starts with the marker.

Names are compared leniently, since dropping a release that belongs loses it: separators,
punctuation, accents, umlaut spellings, a leading article and a trailing year are ignored; the
release may start with the name and run on (`Mahou Tsukai no Niwa Season 2 - 07`), or carry an
abbreviated name (two words or six letters at least); all meaningful words of one may stand in the
other; and romaji spellings are folded (`Mahoutsukai`/`Mahou Tsukai`, `Kyoujin`/`Kyōjin`/`Kyojin`,
Hepburn/Kunrei `shi`/`si`, `tsu`/`tu`, `m`/`n` before `b`/`p`). A one-word name must be followed by
a marker, so "Dark" does not claim `Dark.Matter.S01E01`. A name counts whatever its length: one of
thirteen words or more used to be left out, so an item known by such a title and a short one lost
the releases under the long title, and an item known only by long ones had no names at all. A name of seven letters or more also counts
where it stands whole anywhere in the release's title, since uploaders put their own word before it
(`Uploader Title - 23`) and a usenet subject repeats it (`Title - yEnc "[Group]_Title_-_24…"`);
such releases of the searched series used to be dropped. A second version of an episode (`07v2`)
ends the title like the episode number does. Without the item in the library (or with no
names stored) nothing is dropped.

**A movie's year decides before its id and its name** (rule `other_film`, 2026-12-22). Indexers attach a
film's id to releases of others, and the lenient name check takes `Miners.Lamp.2.1990` for "Miner's Lamp".
Radarr refuses such a release by title but believes the id, downloads 20 to 30 GB and then cannot import
them ("matched by ID"). So a
release goes when it gives a year and none it gives is the movie's, one more or less, or when a season
marker ends its title (`Evening.Club.S05` for the show's movie).
Years in one of the movie's own names do not count (`Blade.Runner.2049`), nor does a missing year, and a
release titled exactly like the movie may be three years off, since a festival's year and the release's
differ. A movie without a year in the library is judged by the season marker alone.

**A disc of extras is not the film** (rule `bonus_disc`): `Title.2019.Extras.1080p…`,
`Title.2023.BONUS.COMPLETE.BLURAY`. The word must stand right behind the year. This one needs no searched
item, so it also applies to RSS (`t=movie`).

A dropped release is logged as `filtered` with its rule, `other_title` for a foreign name (§8.6). When at least ten releases
and half of an answer go, an info log names the indexer: it likely ignores ids and wants marking.

#### 5.7.1 Another film of the same year is refused at the grab **[built 2026-12-22]**

An indexer may attach a film's id to another film of the same year. The name does not tell it from a
title the library lacks: `Station.S.O.Natuerliche.Wetterfahne.die.Schoener.ist.2022` would be downloaded for
"Dusk" (2022) and then not be imported. Radarr's lookup knows every film's titles, so `/dl` asks it
(`GET /movie/lookup?term=<title> <year>`) before anything is fetched:

- **When.** The link carries the film the *arr takes the release for (the ids searched, in a feed those the
  indexer attaches), the library has that film, the release gives a year, and no known name of the film is
  in the release's name (the queue's own check, queue-automation §4, step 4). So a normal grab asks nothing.
- **What is asked.** The release's title with written-out umlauts put back (`schöner`: Radarr finds nothing
  for `schoener`), then as it stands.
- **Refused** only when a film found has exactly the release's title among its title, original title and
  alternate titles, is of that year (one more or less), and the film grabbed for is not among those found.
  No answer in 8 s, an error, nothing found or a title only alike: the grab goes through.
- **The answer** is the `404` of a release that is gone, so the *arr takes its next one; the request log says
  `grab_other_film`. Decided answers are kept in memory for 6 hours.

Probed with Radarr 6.4.4: the title above finds "Blank" (2022), which lists it. Rejected: asking at the
search, which would cost a lookup per release; and any fuzzy match, since dropping the right film is worse.

### 5.8 Usenet releases are checked before the *arr gets them **[built 2026-11-03]**

Sonarr and Radarr hand an NZB to SABnzbd without knowing whether its articles still exist; a
release taken down (DMCA, NTD) downloads for a while and ends "Aborted, cannot be completed", and only
then does the *arr blocklist it and search again. Every *arr grab passes `/dl` (§5.4), so predatarr
asks first, with the providers it already has for streaming (`src/indexers/complete.rs`).

- **When.** A release of a `usenet` indexer fetched through `/dl`, while the setting
  `grab_check` (`PATCH /api/v1/usenet/settings`) is on **and** a Usenet provider is enabled. Default
  on: without a provider nothing changes, so an install only meets it once it has one. Manual
  search downloads and streams are not checked here (a stream has its own health check).
- **What is asked.** The NZB is parsed (as for a stream). Its files are sorted by name into data,
  recovery (`.vol…par2`) and extras (`.par2` index, `.nfo`, `.sfv`, images, …). Up to 8 articles of
  each data file are asked about with `STAT` (both ends and an even spread), 120 in all; with more
  than 120 data files an even spread of them, one article each. A part the NZB lacks (a gap in the
  numbers, or fewer parts than the subject's `(1/N)` announces) counts as missing without asking. The
  questions go through the stream's fetcher: the same pools, connection limits, outbound proxy and
  breaker (a paused provider is not waited for), 16 at a time, never a download.
- **Verdict.** Of the articles that got an answer, the share missing; the recovery data is the
  PAR2 volume bytes per data byte. **Incomplete** when at least 3 are missing and the share is at
  least 10 % and at least twice the recovery share (a release that par2 might still repair goes
  through). **Unknown** when fewer than half got an answer (provider unreachable, time out). Else
  complete.
- **Bounded.** The *arr waits on the HTTP answer, so the check gets 8 s; what has not answered by
  then is unanswered. An unknown verdict, an NZB that cannot be parsed or a provider that cannot be
  used lets the release through as before.
- **Answer.** An incomplete release is the usual `404` of §5.4: Sonarr and Radarr take it for a
  release that is gone (`ReleaseUnavailableException`), do not mark the indexer failed, and try the
  next release of the same decision. They do not blocklist it, so the verdict is remembered for 6
  hours (in memory, by indexer and link, at most 20 000): a repeat is refused at once, without a grab
  from the indexer and without asking the providers. The grab that fetched the NZB still counts
  toward `grabs_per_day`.
- **Seen.** The request log row of the grab has `error = release_incomplete`. Per indexer and UTC
  day (`indexer_usage`, migration `0074`): `grab_checks` (decided), `grab_incomplete` (refused,
  repeats included) and `grab_unchecked` (let through undecided), in `GET /indexers/{id}/usage` and
  as totals `grab_check {checked, incomplete, unchecked}` per indexer in `GET /indexers/stats` (an
  hourly range counts the days it touches); the AI API serves both. Logs carry counts and the
  indexer id only, never a name.
- **Limits.** predatarr's providers are not necessarily SABnzbd's: a release missing on predatarr's
  but whole on another provider SABnzbd has would be refused. Set up the same providers. Sampling can
  miss a release with scattered small gaps; SABnzbd still catches those.

#### 5.8.1 What audio a release really has **[built 2026-12-22]**

A release can be downloaded and imported and still leave its item in violation: its name says
"German" or "DL" and the file has no such track, or it says nothing and the *arr takes it for its
score. The player already reads a video's header from Usenet (streaming.md §7), so `/dl` can look
before the download client fetches gigabytes.

- **When.** `check_grab_audio` (per instance, **off** by default: like `refuse_no_upgrade_grabs` it
  is the explicit choice to let predatarr refuse what the *arr would accept, release-filter §1), a
  `usenet` indexer, an enabled provider, and a release whose items are all known: the conditions of
  queue-automation §11 (its own title, a readable quality, no `PROPER`, every item with a file and a
  target). After the completeness check, also for a grab that came from another indexer (§5.9).
- **What is read** (`src/indexers/audio.rs`). The posted video itself, or the first volume of its RAR
  set when the video is stored in it unencrypted: the first article and those with the track list,
  not the other volumes. With names that say nothing the first 4 files are tried (not for a pack). Files named as a
  sample are skipped. Of a pack the first, middle and last video are read, and all three have to be
  readable. Matroska and MP4 only. 10 s in all.
- **What counts as known.** Every audio track declares a language. A Matroska track without a
  language element is *not* English here, though the format says so: files of any language leave it
  out. An undetermined track, a lost article, a compressed, encrypted, 7z or ZIP archive, another
  container, or the time running out: not known, and the release goes through. A track named after
  another language than its tag counts as both.
- **Refused** when for every item (and every video read) the target surely fails on that audio, and
  the queue's own verdict (queue-automation §4) is that the release is no better: a better quality
  the *arr still asks for goes through, and so does anything for an item without a file. This also
  stops a release that would take a wanted language away from a file that has it. Subtitles are not
  read: a target they could still satisfy is not failed.
- **Answer.** The `404` of §5.8. The request log row has `error = grab_audio_missing`. What a release
  holds is remembered for 24 hours (in memory, at most 5 000), so a repeat costs neither a grab nor
  a look. Logs name no release.
- **Limits.** A wrong language tag in the file is believed. The Usenet data counts toward the
  provider's quota (a few articles per grab).

### 5.9 A grab over the download limit comes from another indexer **[built 2026-11-03]**

An indexer that hits its download limit refuses every grab for the rest of its day, while the same
Usenet post is usually listed on the other indexers too. When `/dl` cannot fetch a release because the limit is spent, by predatarr's own
`grabs_per_day` (`grab_limit_reached`) or by the indexer's answer (`indexer_rate_limited`: 429 or
Newznab `500`/`501`), predatarr looks for the same release elsewhere before it answers:

- **Where.** The other enabled indexers of the same protocol linked (link enabled) to the instance
  the link belongs to, not disabled or backing off, by the link's priority (else the indexer's),
  at most 3.
- **How.** One text search per indexer for the release's title reduced to its words (`q` ≤ 256
  characters), through the cache, the budgets, the breaker and the pacing like any other search, so
  a recent identical search is a cache hit and costs nothing.
- **What counts as the same release.** The download link carries, beside the title, the release's
  size, its info hash and the indexer's own title when language titles renamed it (in the
  encrypted token; links minted before carry none of it and fall back to the title alone). A
  candidate matches when both have an info hash and they are equal; otherwise when its title has
  the same words (case, dots, dashes and underscores aside; a renamed candidate by its own original
  title) and its size is within 2 % (indexers count the same post's size a little differently: some
  the encoded articles, some the files). The words alone would match a repost of a different size,
  the size alone any release; together they name one post. The Usenet message ids would be exact,
  but they are inside the NZB, which is what the spent limit refuses.
- **Then.** The match is grabbed from that indexer (its own `grabs_per_day`), checked for
  completeness like any grab (§5.8), logged as a grab of that indexer for the instance, and served.
  The refused grab keeps its row with its error. The whole look elsewhere gets 20 s; nothing found
  (or no time left) is the usual `404`.
- **Seen.** `grab_elsewhere` per indexer and UTC day (`indexer_usage`, migration `0075`), on the
  indexer whose limit was spent: `GET /indexers/{id}/usage` and `grabs_elsewhere` in
  `GET /indexers/stats` (the AI API serves both). The log line names only indexer ids.

### 5.10 Releases of the group behind an upgrade loop **[built 2026-11-04]**

A word a poster adds behind the group (`-xpost`, `-Obfuscated`, the *arr's own list) is not the group: a real
install had blocked "xpost" for a series.

When an item becomes an upgrade loop (SPEC §5.4) and the instance has `loop_block_group` on, the group most of
its counted imports came from is blocked for that movie or series (`group_block`: instance, `kind`, the *arr's
id, group, when it ends, the item and the imports behind it; migration `0081`). Every answer of the proxy, search or
feed, then drops the releases that carry that group and name that title, before the release filter and as the rule
`blocked_group` (an entry in the request log of §8.6, decision `filtered`):

- **Group:** read from the release name with the manual search's reader (`relinfo`, §8.7), compared in lower case
  with the *arr's own group of the imports.
- **Title:** the same name check as §5.7 (`ItemNames`), over every name the library knows for the title; a release
  whose name cannot be told (`unclear`) or that names another title is kept.
- **Cost:** the blocks are loaded into memory once a minute (and when one is lifted), so a request does one hash
  probe per release against a handful of groups, and the name check only for releases of a blocked group.
- **Seen and undone:** `upgrade_loop.blocked` on the item (the group, until when, `id`) in the item detail and the AI
  API, with "Allow again" in the GUI (`DELETE /api/v1/group-blocks/{id}`); `GET /api/v1/instances/{id}/group-blocks`
  lists them a page at a time (`limit`, 5 when left out, and `offset`; `total` counts them all), and the GUI
  shows five a page. A block ends by itself after `loop_block_days`; after a manual hunt reset (the item leaves `looping`)
  it stays until then, since the group was the cause.

### 5.11 Client keys for other tools **[built 2026-11-04]**

Tools that are not Radarr or Sonarr (cross-seed, autobrr, a script) can use an indexer through predatarr with a
**client key**, which belongs to no instance:

```
GET /torznab/client/{client_id}/{indexer_id}/api?t=…&apikey=<client key>
GET /torznab/client/{client_id}/{indexer_id}/dl/{link}
```

One URL per indexer, as such tools expect. The key is another credential class: it opens only these two paths for
its own client and only the indexers the client may use; an instance's proxy key, a session or an API key does
not, and a client key opens nothing else. Deny by default, in this order:

- The client exists, is enabled, the key matches (constant time, a missing client is compared against a dummy) and
  the indexer is enabled and one of the client's (none chosen = every enabled indexer). Anything else is the one
  `401` of §5.1, so ids cannot be probed; failures count in the per-IP lockout like the instance key's.
- **Limits.** `requests_per_minute` (1–600, default 60, a sliding minute in memory): over it answers `429` with
  `Retry-After`. `grabs_per_day` (1–1 000 000, empty = none): a release download past it is the `404` of §5.4.
  `queries_per_day` (1–1 000 000, empty = none; migration `0114`, built 2026-11-09): searches per UTC day,
  counted per client in `client_usage.queries` whether answered from the cache or not; past it a search answers
  `429` with `Retry-After` until the next UTC midnight (caps are free). All come on top of the indexer's own
  budgets, which every call spends as any other.
- **The *arr's reserve.** A client search never makes an upstream call into the last fifth of an indexer's own
  query limit, the share language-title expansion also leaves alone (language-titles §7.2): it gets a cached
  answer (an older copy too), else the empty page of §5.5. So a first cross-seed run cannot spend a private
  tracker's whole daily API limit and leave Sonarr's and Radarr's RSS and hunts without searches.
- **Filter.** The client has its own: `categories` (a search can only ask for these; empty = all) and
  `min_seeders` (torrent releases below it are dropped). The *arr release filter, language titles, the other-title
  drop and group blocks do not apply: nothing here knows an item.
- **What is answered.** The allowlisted parameters of §5.2, caps (the client's categories only) and searches
  through the cache and budgets as for an *arr; download links are bound to the client and the indexer (AAD
  `dl-client:<client>:<indexer>`, 8 days). A grab goes through the same file fetch as §5.4 (indexer limit,
  10-minute copy, magnets by `302`).
- **Logged as the client.** Each call is a request-log row with `source = client` and the client's name (migration
  `0092`; the log's `source` filter and its page know it). It holds the canonical request, never the key.
- **Keys.** Created or rotated through `/api/v1/client-keys`, shown once, stored encrypted (AAD
  `clientkey:<id>`); the lists show names, settings and use only.

### 5.12 Releases that were taken before and did not help **[built 2026-11-11]**

An *arr can take the same release again and again. It scores the name (`Eng.Ger.Sub`, a group it
favours), imports the file, scores the file lower, and calls the same name an upgrade at the next
search; or predatarr removes the download as no upgrade and blocklists it, and the *arr takes the
same name from the next indexer, because its blocklist knows a Usenet release by its upload, not by
its name. Most upgrade loops (SPEC §5.4) are one release imported two or three times, each a full
download that changes nothing, often anime, which Sonarr searches by text, so the release filter's
upgrade rule (release-filter §4.3) never saw the episode's file. And removed downloads came back
under the same name, several times within an hour.

The proxy therefore drops such a release by name from every answer of the instance, search or
feed, before the release filter, like §5.10. Logged as `filtered` (§8.6) with the rule that says
which case it was:

- **`imported_without_fix`: the item has had it and still violates its target.** Two things say so.
  The release the item's file came from (the *arr's scene name of the file), for every item that
  violates its target with a file: taking it again brings the same file, and the first hunt of such
  an item often did exactly that. And a `grab` of the instance with result `no_fix` and a release
  name, taken since the item's open finding began and within the last 90 days, while the item still
  violates its target and has a file: that covers the releases before the one it has now, which an
  *arr alternates between. So a name comes back by itself when the finding closes (another file, a
  waiver, a changed target that the file meets), when the file goes (the same release may fill a
  missing item), when the item leaves the library, and, for an earlier import, after 90 days, which
  bounds what a target changed in the meantime could cost. A hunt reset does not bring it back: the
  release is still the one that did not help. A movie's release always counts; a series' only when
  its name is for one episode, since a pack may bring other episodes. That is read leniently, as
  most of these are anime names (`hunt::loops`): a name that says season, batch, complete or a
  range of numbers (`01-12`) never counts; else the filter's own reader decides where it is sure of
  an episode (`facts::episodes`: one `SxxEyy` or one absolute number, not several); else the name
  must give an episode to the manual search's reader, or carry a number of its own, not a year,
  that closes the title before the first tag (`Title 05 [1080p]`, `Title-21.[BD]`,
  `Title S4 - 02 (1080p)`) or stands behind a free dash (`Title - 348 - Episode name`).
- **`removed_no_upgrade`: the queue automation removed its download as no upgrade.** A done
  `queue_action` of the last 30 days with reason `pending_not_upgrade` (always blocklisted), or
  `not_upgrade` when the instance blocklists what it removes (`queue_blocklist`). The whole
  download was judged, so packs count too. A failed or stalled download never counts: that may be
  the upload's fault, and another upload of the name may work. The verdict was against the file
  the item had then; should that file be lost within the 30 days, this one name stays out until
  they pass.
- **`removed_no_files`: its download held no file to import.** A done `queue_action` of the last 30
  days with reason `unimportable` whose evidence carries the *arr's "No files found are eligible
  for import", on an instance that blocklists what it removes. One such download may be a bad
  upload (a fake, a failed unpack), so the name goes only when it reads as a whole disc
  (`hunt::loops::names_a_disc`: `BDMV`, `ISO`, `BD25`–`BD100`, `COMPLETE` beside Blu-ray, or a
  Blu-ray with the disc's own codec `AVC`, `VC-1`, `MPEG-2`, `HEVC` or `MVC` and no `x264`, `x265`,
  `H.264`, `H.265`, `REMUX`, rip or `MKV`), or when a second download of the same name came as
  empty. The *arr reads `German.DL.1080p.BluRay.AVC-GROUP` as an ordinary Blu-ray
  quality (its own disc check lets German names through), fetches tens of gigabytes, finds no video
  file, and takes the same name again from the next indexer. Other unimportable downloads (matched
  by id only, a wrong episode) never count: a person may still sort those out.

- **Same name.** Letters and digits only, lower case, at least 16 of them (and a name of at most
  512 bytes); the release's title as the *arr will see it, and the indexer's own title when
  language titles renamed it. A PROPER, a REPACK or another group's release has another name and
  stays.
- **Cost.** The names are read with the group blocks, once a minute, into sets per instance; the
  files of violating items only every 15 minutes, as that walks all of them, and a fresh import
  without a fix is among the grabs within the minute anyway. A request does four probes per
  release.
- **What it must not do** is hide a release that could help. It hides only one that predatarr saw
  taken for this very library without helping, so the worst case is a release a person wants to
  download again on purpose: delete the file in the *arr first (for an import without a fix), or
  wait out the days. There is no switch: the name is the only thing left out, and each drop is in
  the request detail. Client keys (§5.11) and the manual search are not touched.

### 5.13 What MULTi means on an indexer **[built 2026-12-26]**

`Name.2020.MULTi.1080p` holds several languages and does not say which. On a French indexer it is the
original and French, elsewhere anything. Both *arr read such a name as the title's original language alone
(P21 in [release-filter.md](release-filter.md) §13), so it scores in no language format, a release check calls it no
fix, and a release that has the wanted language is passed over. The *arr have a setting for it, *Multi
Languages*, but it belongs to one of their indexer entries, and all of predatarr's indexers of a protocol
share one (§5.6): set there it would speak for the international indexers too.

So it is set per indexer in predatarr: `indexer.multi_languages_json`, up to 8 language codes, with
`$original` for the title's own language. Empty by default. The proxy then gives each MULTi release one
`language` attribute per language, by the *arr's names. Both believe those before the name, in a search and
in RSS, over Newznab and Torznab, in every version probed (P21). The name itself is not changed.

A release goes on as it came when

- its name has no `[_. ]multi[_. ]`, the *arr's own rule for these names;
- the feed names a language the *arr knows: the indexer knows its release better;
- the name names a language outside the setting (`MULTi.GERMAN` on a French indexer);
- `$original` is set and the title's original language is not known. The *arr drop an attribute `Original` (P21),
  and `French` alone would deny the original track. A search by id knows its title. A release of a feed or a
  text search is looked up by its name, which needs the instance's language titles;
- this *arr knows none of the languages set.

`$original` alone is refused as a setting: that is what the *arr assume anyway.

The attributes are written before the release filter and the dub check read the page, so both judge by
what the *arr will read. They are not cached: a change counts from the next request. The request detail (§8.6)
notes `multi_languages` on such a release. Client keys (§5.11) and the manual search get the feed as it is.

**Rejected:** setting the entry's `multiLanguages` in index sync to the wanted languages
(arr-language-formats §12 D2), as it speaks for every indexer behind the entry; and writing the language into the
name (Prowlarr's "replace MULTi by another language"), as the name goes on to the download client and the
file. Code: `src/indexers/multi.rs`; tests: there and `tests/indexer_multi.rs`.

## 6. Index sync

### 6.1 Levels (per instance)

| Level | Behaviour |
|---|---|
| `off` (default) | Nothing is written to the *arr. Preview still works. |
| `add_remove` | Creates missing managed entries, deletes managed entries whose link is gone. Never edits an existing entry. |
| `full` | Also updates a managed entry whose settings differ from the desired state (repairs manual drift, rotated keys, moved URL). |

### 6.2 Reconcile algorithm (`src/indexers/sync.rs`, a pure planner plus an applier)

1. Desired state: for every enabled `indexer_link` of the instance, the *arr indexer resource
   (§6.3). `desired_hash` is a SHA-256 of its canonical JSON without secrets.
2. Actual state: `GET /api/v3/indexer` (one call) and `GET /api/v3/indexer/schema` once per run
   (the field list differs between Radarr and Sonarr versions, so the resource is built from the
   schema, not hard-coded).
3. Match managed entries **[built]**: an *arr entry is predatarr's if its name ends in ` (predatarr)`
   **and** its `baseUrl` is exactly `<proxy_url>/torznab/<this instance id>/torrent` or `/usenet` (the
   combined entries, §5.6), or `…/<indexer id>` (one indexer's entry, as sync made them before entries
   were combined). A trailing `/` is ignored; Prowlarr's own entries end in `/`, §12.9. An old
   per-indexer entry is deleted once the combined entry of its protocol (by implementation) is saved;
   if that save fails, the old entries stay (`kept_until_replaced`), so an instance never loses its
   indexers to a refused save. Those deletes do not count toward the guard of step 4. An entry that fails either
   test is unmanaged: never changed or deleted, and listed in the preview ("not managed by predatarr").
   The `proxy_url` is a per-instance setting: the origin (plus base path) the *arr uses to reach
   predatarr, which is not necessarily `PREDATARR_PUBLIC_ORIGIN` (Docker network names).
4. Plan: `create` (no managed match), `update` (`full` only; managed entry differs, compared on
   the fields we own), `delete` (managed entry without a link, or link disabled). A plan with more
   than `max(3, half of managed entries)` deletes is refused unless confirmed (guard against an
   empty list after a bad restore).
5. Apply: `POST /api/v3/indexer`, `PUT` with the *arr's own `id`, `DELETE`. The *arr validates every
   save of an enabled entry by calling our proxy (`caps`, then one RSS-style search that must return
   at least one release inside the entry's categories, §12.3). `forceSave=true` does not skip it. So a
   save fails while the upstream is down and nothing is cached, or when the indexer has nothing in
   those categories; such an entry stays `last_sync_error` and is retried with backoff. An entry
   with all three enable flags off skips validation, so a link without any search enabled always syncs. Errors are
   per entry: stored in `last_sync_error`, retried with backoff; one failing entry never blocks
   the others.
6. Persist `arr_indexer_id`, `desired_hash`, `last_synced_at` on every link the entry stands for
   (they share the entry's id and hash; a link added since has another hash, which pushes the entry
   again at `full`).

Triggers: a change to an indexer or link (debounced 5 s), proxy key rotation, instance connected,
the periodic drift check (default 6 h, only `full` writes), and the Sync button. The planner runs
under the instance worker's lock so it never overlaps the hunt's own writes. Sync is **not**
limited by quiet hours (it sends no searches).

### 6.3 Desired resource

One per protocol with enabled links (§5.6); the *arr's per-entry settings become what lets every
link through, and the proxy narrows each request back down per link.

| Field | Value |
|---|---|
| `name` | `Torrent indexers (predatarr)` / `Usenet indexers (predatarr)` |
| `implementation` / `configContract` | `Torznab` / `TorznabSettings` or `Newznab` / `NewznabSettings` by protocol |
| `fields.baseUrl`, `apiPath` | `<proxy_url>/torznab/<instance>/torrent` or `…/usenet`, `/api` |
| `fields.apiKey` | the instance's proxy key |
| `fields.categories` | the links' categories united. A link without any gives its indexer's range (Radarr: categories inside 2000–2999; Sonarr: 5000–5999 minus anime) |
| `fields.animeCategories` (Sonarr) | the links' categories inside 5070 and its children, united |
| `fields.minimumSeeders` (torrent) | the lowest of the links (the proxy enforces each link's own, §5.6) |
| `enableRss`, `enableAutomaticSearch`, `enableInteractiveSearch` | on if any link has it on |
| `priority` | the best (lowest) of the links' priorities, else the indexers' |
| `tags` **[built]** | the links' tags united, created in the instance when missing; when any link has none (it reaches every item), the entry's own tags are left alone |

The resource is built from `GET /api/v3/indexer/schema`, never hard-coded. Probed field lists (§12.1):
Radarr 6.4.4 has `categories`, `multiLanguages`, `failDownloads`, `removeYear`, `requiredFlags` and no
`animeCategories`; Sonarr 4.0.20 has `categories`, `animeCategories`, `animeStandardFormatSearch` and
`seedCriteria.seasonPackSeedTime`, plus the top-level `seasonSearchMaximumSingleEpisodeAge`. The
schema's `enableRss`/`enableAutomaticSearch`/`enableInteractiveSearch` default to **false**: sync sets
them from the link. `priority` defaults to 25.

### 6.4 Safety rules for writes into the *arr

- Only `/api/v3/indexer` (+ `/schema`, `/test`) and `/api/v3/tag` (create) are added to the *arr
  client's allowlist. Nothing else changes.
- Deletes only for entries that pass all three managed-entry checks of §6.2 step 3.
- The *arr's masked fields (`********`) are never read back as truth: `apiKey` is compared by
  predatarr's own record, not by the *arr's answer.
- Every create/update/delete is audit-logged (instance, indexer name, *arr id, never keys).
- A restore from backup or an upgrade never turns sync on (`off` is the default), and a restore never
  turns it off: an instance keeps the level it has, and one whose sync is on keeps its address.

## 7. Cache

### 7.1 Key

`SHA-256( indexer_id | kind | canonical(params) )`, where `canonical` lowercases and trims `q`,
strips the `tt` from `imdbid`,
collapses whitespace, sorts `cat`, sorts parameters, and drops `apikey`, `limit` when equal to the
default, and every non-allowlisted parameter. The instance is **not** part of the key, so Radarr
and Sonarr share entries for equal requests (categories differ by instance, so category-bearing
queries naturally differ). Pagination (`offset`) is part of the key.

### 7.2 Freshness (per-indexer overrides in the table)

| Kind | Fresh | Stale-if-error | Why |
|---|---|---|---|
| `caps` | 24 h | 7 d | Changes almost never |
| `rss` (no `q`, no ids) | 5 min | 6 h | *arr polls every 15 min by default; keep it below that, but coalesce several apps and manual refreshes |
| `rss`, indexer with RSS prefetch (§7.6) | interval + 2 min | max(6 h, 2 × interval) | predatarr refetches before it goes stale, so every *arr poll is a hit |
| `search` by id (`imdbid`, `tvdbid`, …) | 1 h | 24 h | Old titles' releases rarely change |
| `search` by text | 1 h | 24 h | Same |
| empty result (negative) | 10 min | 1 h | New releases appear; a hunt purge (§7.5) overrides |
| `nzb` / `torrent` file | 10 min | 0 | Only to avoid a second counted grab |

`ttl_*` overrides are bounded (30 s – 7 d) and validated. Because the *arr's save/test search is
the same request as its RSS poll (§12.5), it shares the `rss` entry.

A global **maximum age** (`PUT /api/v1/cache/settings`, 1 min – 30 d, off by default) caps both
windows of every entry: no answer is served or kept past that age. Setting it cuts the existing
entries to it and deletes the ones already older.

An indexer can have its own **cache age** (`cache_max_age_minutes` on the indexer, 1 min – 30 d,
empty = the windows above). It replaces both windows of its `search` and `rss` entries (not `caps`):
an answer is served only while it is younger than the age, and an older one is never served, not
even when the indexer fails (no stale-if-error, no RSS stale-while-revalidate): the indexer is
asked and its answer is sent and stored. The global maximum age still caps it. Saving a different
age re-times the entries already cached (`created_at` plus the age) and deletes the ones that are
now too old.

### 7.3 Behaviour

- **Single flight.** Concurrent identical misses wait for one upstream call (a per-key
  in-flight map); all waiters get its result. The `coalesced` outcome counts them.
- **Stale-if-error.** On upstream failure, timeout, rate limit or open breaker, a stale entry
  inside its window is served with `X-Predatarr-Cache: stale`. The failure still counts toward
  the breaker.
- **Stale-while-revalidate for RSS.** An RSS entry past `fresh` but inside 2× `fresh` is served
  at once and refreshed in the background, so the *arr never waits on a slow indexer for RSS.
- **Never fail.** Each error costs the indexer 1–180 min in that *arr (§12.4). Order: fresh → stale
  (inside its window) → upstream → empty page (§5.5).
- **Only good responses are stored:** HTTP 200, well-formed, no Newznab `<error>`, passed the
  checks of §5.4. A zero-result page is stored as negative.
- **Budget interaction.** A cache hit costs no upstream query and no quota. A miss that would
  exceed `queries_per_day` is answered from stale if possible, else with an empty page.
- **Bounds.** Total size default 1 GiB (50 MiB–4 GiB) of compressed bodies on disk, entry ≤ 5 MiB before compression. A janitor (every 5 min)
  deletes expired entries and evicts least-recently-hit first down to 90 % of the bound. Every
  proxy answer carries `X-Predatarr-Cache: hit|miss|stale|coalesced` (no other internals).
- **Isolation.** Entries are per indexer; one indexer's entries can never answer another's key.
  The proxy key is not part of the key and is never stored in an entry.

### 7.4 What the cache does *not* do

It does not cache by *meaning* (a text search for "Dune 2021" and an `imdbid` search are separate
entries) and does not cache merged answers: the combined entry (§5.6) merges each indexer's own
cached answer per request, so entries stay per indexer and a hunt purge reaches every one.

### 7.5 Hunt-aware purge

Before the hunt (SPEC §5.3) sends `MoviesSearch`/`EpisodeSearch`/`SeasonSearch`, and before a
release check (SPEC §6.4) asks the *arr, predatarr deletes the `search` and negative entries whose
`terms` contain the item's external ids (`imdb`, `tmdb`, `tvdb`) on the indexers linked to that
instance. RSS entries are untouched. This is necessary, not an optimisation: an interactive search, the automatic
`MoviesSearch`/`EpisodeSearch`/`SeasonSearch` commands and (apart from the missing ids) the RSS poll all
arrive as the same kind of request, with nothing that marks a hunt (§12.5). The purge is one indexed `DELETE`, controlled per instance by
`purge_before_hunt` (default **on**), and never counts as upstream traffic. The hunt then pays the
real cost once, and every later repeat inside the TTL is free.

### 7.6 RSS prefetch (decision D6) **[built]**

Per indexer, off by default: `rss_prefetch_minutes` (5–120; Radarr and Sonarr poll RSS every 10–120
minutes). Then predatarr fetches the RSS feeds the *arr poll on its own timer, so their polls are
answered from the cache and upstream RSS traffic is one fetch per feed and interval, however many
instances poll.

- **Which feeds.** A feed is a first-page RSS request (`offset` 0) as the proxy received it after
  the category restriction, i.e. one cache key. Every poll notes it in `rss_feed` (at most every
  5 minutes per feed). Only feeds an *arr polled in the last 3 hours are prefetched (the *arr's
  longest interval is 2 hours), at most 16 per indexer, most recently polled first; feeds nobody
  polled for 7 days are deleted. Later pages are not prefetched: the *arr asks for them only when
  the first page is all new. The stored canonical request is parsed back and must give the same
  cache key, or the feed is skipped.
- **When.** Every 20 s a loop looks at the enabled indexers with prefetch on that are not disabled.
  A feed is fetched when its cached answer is missing or was fetched more than the interval minus
  30 s ago. The fetch goes through the single flight, the per-indexer pacing, the daily budget and
  the breaker like any miss (§7.3, §8), and stops for the indexer while it is backing off or has
  less than a fifth of its day's queries left (the same gate as the title expansion), so the
  prefetch never starves the *arr's own searches. A failed feed is not tried again for a minute;
  the breaker usually holds it back longer.
- **Freshness.** RSS answers of such an indexer stay fresh for the interval plus 2 minutes (§7.2),
  so a poll between two prefetches is a hit even when a prefetch runs late. Turning prefetch on
  needs no restart: the next fetch stores the longer freshness.
- **Seen in the request log** as `source = prefetch` with no instance (§8.5), and in the call
  statistics as `rss` calls.

## 8. Limits and health

### 8.1 Budgets **[built]**

Per indexer: `queries_per_day` (upstream calls, default unlimited), `grabs_per_day`
(default unlimited), each counted over a **unit** (`queries_unit`, `grabs_unit`, migration `0079`): `day`
(the UTC calendar day, resets at midnight: the default and what every indexer had before),
`rolling` (the last 24 hours) or `hour` (the current UTC hour). The names keep "per day" for the
default; an hourly limit is entered in the same field with the unit `hour`, `min_interval_ms` between upstream calls (default 0; 500+ recommended for
indexers that ban bursts), `max_concurrent` (default 2). A token bucket per indexer enforces the
interval; excess requests wait up to 5 s, then fail as `limited`. Counters live in
`indexer_usage` (per day), updated in the same transaction as the request log row.

**Rolling and hourly units.** They count in `indexer_take_hour` (`indexer_id`, UTC hour, `queries`,
`grabs`; primary key on the pair, kept with the other hourly tables): one conditional upsert adds a call
to the current hour's row only while the sum of the window's rows (at most 24, a primary-key range read, no scan)
is below the limit, in the same statement, so two calls cannot both take the last place. The window is whole UTC
hours, so a rolling 24 hours is the current hour and the 23 before it and is exact to within the hour: a call
stops counting when its hour leaves the window. A taken call also counts in the day's row, as the statistics read it.
Only indexers with such a unit write the hour table, and its history starts when the unit is chosen (the
first hours after a switch under-count). A refusal says to retry at the next full hour. The forecast reads an
hourly limit as 24 times itself per day.

**A fifth for RSS (2026-12-01).** The *arr's searches (anything with text or ids) never use the last fifth of
the query limit (`IndexerRow::search_limit`: `limit - limit / 5`); RSS polls and caps may spend all of it.
One Sonarr run over a long anime (absolute episode numbers, six aliases: about 600 text searches in under
two hours) spent a whole 2 000-query rolling day on one indexer, and its RSS polls were then refused with
`query_limit_reached` for hours: new releases of every series went unseen there. `limited`, the
`indexer_limited` problem and the hunt's all-indexers-spent gate (`all_linked_unavailable`) read the search
share, since that is what stops answering. The same fifth client keys and title expansion already leave alone
(§5.11, language-titles §7.2). Test: `searches_stop_a_fifth_short_of_the_limit_and_leave_it_to_the_rss_polls`.

**Limits the indexer reports.** Caps may carry `apimax` and `grabmax` on `<limits>` (any letter
case; whole numbers 1 to 10 million, else ignored): API hits and release downloads per day. Answers
may carry `X-RateLimit-Limit`, `-Remaining` and `-Reset` (or the standard `RateLimit-*`): the
last ones are kept in memory per indexer. Both are shown (`reported` on the indexer) and
never applied by themselves. With the indexer's setting `use_reported_limits` (off by default) the caps
figure applies when it is stricter than the limit set here or none is set (only beside a per-day unit, since
it is per day), and an answer with `remaining` 0 holds the indexer back until its `reset` (seconds, or a Unix time
when above one billion; a minute to a day) without calling it. Which indexers report these limits is not checked
against real ones.

The existing hunt caps (SPEC §5.5) count *search units*. With the proxy they can also read
`indexer_usage` and the breaker: a hunt that finds no linked indexer able to search (each out of
`queries_per_day`, backing off, or `disabled`) skips dispatch instead of burning a command that
returns nothing (gate `Indexers`, `db::indexers::all_linked_unavailable`). The *arr cannot do this
itself any more, since it never sees an indexer fail (§5.5).

### 8.2 Circuit breaker

| Event | Reaction |
|---|---|
| timeout, 5xx, malformed body, connection error | `failures += 1`; backoff `min(2^failures × 30 s, 1 h)`; `state = degraded` |
| 429 / `Retry-After` / Newznab 500 "request limit reached" / 501 "download limit reached" | backoff for the advertised time (cap 24 h; 15 min when none is given); a wait under an hour is a burst limit, see below |
| auth failure (`100`–`102`, HTTP 401/403) | `state = disabled` until a timed retry: 1 h after the first refusal in a row, 6 h after the second, 24 h after each later one (`auth_retries`, migration `0077`, in `backoff_until`). The next request after that time is let through; a good answer makes it `ok` and resets the count, another refusal takes the next step. Editing the connection or a good Test clears it at once. A short firewall 403 no longer removes an indexer for good. Indexers disabled before the change are tried at their next request. The GUI shows the reason and "Retrying in …" |
| first success | `failures = 0`, `state = ok` |

During backoff no upstream call is made; requests are served stale or with an empty page (§5.5).

**Burst limits** (built 2026-11-11). A 429 whose `Retry-After` is under an hour means too many calls in a
short time, not a spent quota: an indexer may refuse after some six calls in ten seconds, far below its daily
limit. Every such refusal used to hold the indexer back for at least a minute, its searches answered empty,
and read as "request limit reached".

- The first refusal of a run waits what the indexer asked, no longer. When that is 5 s or less the call waits
  it out and asks once more in its own turn (both calls count against the budget), so the search still gets
  its answer; the calls beside it are turned away for those seconds.
- A refusal within 10 minutes of the last one's wait ending belongs to the same run and waits at least
  1 min, then 2, 4, 8, 15 min, whatever the indexer advertised: an indexer whose quota is spent may ask for
  seconds at a time for hours.
- A refusal that arrives while the last one's wait still runs is the same refusal (it answers a call sent
  beside the refused one, since nothing is asked during a wait): it does not count towards the run. Two
  calls refused in the same second used to turn the indexer's ten seconds into a minute (2026-11-12).
- For an hour after a short refusal the indexer's calls are kept 500 ms apart (1 s from the second of a run),
  or `min_interval_ms` when that is more. When a new run starts within as long again after that spacing
  ended, the spacing is what kept the indexer quiet, and it then lasts four times as long, up to a day
  (2026-11-12: with an hour each time, an indexer with a burst limit refused once an hour, day after day).
  This is kept in memory; a restart, an edit of the connection or a good Test forgets it.
- The failure's log line carries `retry_after` (what the indexer advertised, absent when it gave none) and
  `wait` (what predatarr keeps to).

**Learned limits and "limited"** (built 2026-11-09, migration `0115`). Two things kept a starved indexer
looking healthy: a spent `queries_per_day` refuses calls locally (code `query_limit_reached`; `indexer_rate_limited` until 2026-11-11, which read as the indexer's word in the request log) without touching
`state`, and an indexer whose real daily quota is below the one set here kept being asked into its 429s.

- **Learning.** A 429 (or Newznab "request limit reached") with `Retry-After` of an hour or more, or none, is a
  daily quota, not a burst. When it comes beside a per-day unit, after at least 20 queries that day and below
  the limit in force, what the indexer let through that day becomes `learned_queries_per_day` (`learned_at`),
  and only ever goes down. `query_limit()` then enforces the lower of it and the limit set here (and a reported
  `apimax`), so the next day predatarr stops before the indexer refuses. `Retry-After` itself was already
  honoured (table above). A shorter wait teaches nothing.
- **Seeing it.** The indexer carries `limited`: `rate_limited` (the indexer said so and predatarr waits),
  `limit_reached` or `learned_limit_reached` (today's queries are spent, `state` may still be `ok`), or
  `window_limit_reached` (a rolling or hourly limit is spent; since 2026-11-12, before that it read `limit_reached`
  and the texts promised room at midnight). The
  indexer list shows it with the learned figure and a Forget button (`DELETE /api/v1/indexers/{id}/learned-limit`,
  audit-logged as `indexer_learned_limit_reset`); `/system/problems` lists a healthy indexer whose queries
  are spent, whatever its limit counts over, as `indexer_limited` (warning) with that detail; the AI API's indexer answers carry the same fields.
- The learned figure is state, not configuration: config export leaves it out.

A release download that brings a Newznab `<error>` document instead of the file (a spent download
limit is `501` with HTTP 200) is counted with the error it names and answered `404` (§5.4), without
backing the indexer's searches off.

### 8.3 Statistics **[built]**

Every upstream call (caps, RSS, search, and release downloads as `grab`) is counted in
`indexer_call` (migration `0019`): per indexer, UTC day, kind and outcome (`ok`, `timeout`, or the
error code), a latency histogram bucket (bounds in `src/indexers/stats.rs`, 50 ms to 30 s and one
open bucket), with the summed and largest time and, for RSS and search, the releases returned and
empty answers. A histogram instead of a row per call keeps the table to a few dozen rows per indexer
and day and the percentiles cheap; p50/p95 are interpolated within their bucket and never exceed the
slowest call. Calls are counted in memory and written with the usage counters (every 2 s, and before
a read). Cache hits, refused calls (backoff, budget) and the GUI's Test are not upstream calls and
are not timed. Rows older than a year are trimmed with the usage.

The same calls are also counted per unix hour in `indexer_call_hour`, with the cache hits and stale
answers per hour in `indexer_usage_hour` (migration `0028`; queries and grabs per hour are the calls
themselves); both are written in the transaction of the daily rows and kept 31 days.

**Estimated limits.** Indexers rarely publish their API and download limits. Each time an indexer
refuses with `indexer_rate_limited` (429, Newznab 500 or 501), the calls predatarr made to it of that
sort (caps, RSS and search; or grabs) in the 24 hours up to that hour, the refused ones aside, are
about what the limit allows. A run of consecutive limited hours is one hit; a hit whose 24 hours
reach before the hourly data counts but gives no number. Per indexer and sort, over the last 30 days:
the hits, the median, fewest and most calls before a hit, the latest hit, and the peak of any 24
hours (never refused, the limit is at least that), beside predatarr's own daily cap. It is an
estimate: other users of the API key, limits that reset at a fixed time rather than rolling, and
hourly granularity all blur it.

`GET /indexers/stats?days=1–365` (default 30) or `?hours=1–168` returns, per indexer: the usage
totals, successful and failed searches, avg/p50/p95/max of successful searches, results per answer
and empty answers, the same per kind, failures by reason, one entry per day or hour (queries, cache
hits, grabs, failures, avg and p95), and the estimated limits; `granularity` says which. The GUI's **Statistics** page (`/indexers/stats`) compares every indexer and opens one for
its charts (response time, answers and failures per day or hour) and tables, with the estimated
limits in both.

### 8.3.1 What only one indexer had **[built, 2026-11-12]**

The statistics above say how much each indexer was used, not what would be lost without it. For the
question "which paid account could I cancel", every release the *arr downloads through `/dl` is
recorded in `grab_offer` (migration `0122`): when, the instance, the indexer that served it, the
release's name (the indexer's own, and the renamed one when the *arr got that), and which other
indexers offered the same release.

- **Who else had it.** Looked up within a minute, off the download: the kept request details
  (§8.6) of the instance are read once for all waiting downloads, and every other indexer that
  brought a `sent` release of the same name in any kept answer is noted (`others`). Any answer,
  not only the one the download came from: with one entry per indexer in the *arr each answer
  holds one indexer, and a release seen in yesterday's feed of another indexer is on that indexer
  too. The same name means the same letters and digits in the same words (`elsewhere::words`, as
  for a grab elsewhere, §5.9), which SQL cannot compare. SQLite only leaves out the names that do not hold the
  ASCII words in their order (`LIKE`), for up to 4 different names at once; with more waiting the
  pass reads every kept name. Reading all of them for each download took 1 to 2 s with 300,000 kept,
  nearly all of it spent handing them over. A pass runs only while a download waits, and compares
  one that already waited only with the answers written since the last pass: the kept ones do not
  change, and reading them again every minute kept the disk busy for the whole ten. Sizes are not compared, because a
  repost of one release under its name is the same release to the viewer while its size differs
  per indexer. A release seen in the answers of one indexer only is `only here`. When no kept
  answer names the release at all (the details were trimmed, or the download came through a link
  older than the kept 3,000 requests), the row says so (`seen = 0`) and counts as `unknown`,
  never as "only here". A row is given ten minutes for its answer to be written before it is
  settled as unknown. Rejected: comparing only within the answer the download came from (wrong
  with one entry per indexer), an index on the release names (it would double the largest log
  table for a report read now and then), and working it out when the report is opened (the
  details are gone within hours on a busy install, the report covers a month).
- **A grab served elsewhere** (§5.9) is recorded for the indexer that served it, with the one that
  refused it as the other.
- **Fixes.** A hunt's grab (`grab`, SPEC §7.10) is the same download when its instance matches, its
  release name has the same words as the recorded name (either one) and the two times lie within 15
  minutes. Its result gives `fixed` and `fixed only here`. Downloads the *arr started by itself
  (RSS) have no hunt and count as downloads only.
- **Limits of the answer.** It is evidence, not proof: an indexer that names a release differently
  (obfuscated posts) looks like the only one that has it; a release that others carry but that was
  filtered out of their answers (§8.6 `filtered`, `min_seeders`) does not count as offered; and
  which indexer the *arr downloads from when several have a release depends on their priority, so
  "also elsewhere" for a low-priority indexer can be the more telling number. Manual searches and
  their downloads are never recorded (§8.7).

`GET /indexers/overlap?days=1–365` (default 30) `&instance=<id>` returns `since` (the first
recorded download, so a short history is not read as a whole month) and, for every indexer,
`grabs`, `only_here`, `elsewhere`, `unknown`, `fixed`, `fixed_only_here` and `with` (the indexers
that had the most of its downloads too, at most three). Indexers nothing was downloaded from are
listed with zeros: that is the clearest answer of all. Rows are trimmed with the outcomes
(`outcome_days`). The Statistics page shows it as **What each indexer alone brought** under the
comparison; the AI API mirrors the endpoint.

### 8.4 Smart indexing statistics **[built]**

§8.3 times the indexer; this times predatarr. Every answer the Torznab endpoint gives an *arr is
counted in `proxy_answer` (migration `0029`): per UTC hour, instance, indexer, kind (`caps`, `rss`,
`search`) and origin (`hit`, `miss`, `coalesced`, `stale`, `error`), in the same latency buckets,
with the summed and largest time and the releases sent back, removed by the release filter, and
extra title searches made. The time runs from the request arriving to the answer being built, so
it holds the cache lookup, waiting for the indexer, the title expansion, the page walk and the
filter. Refused requests (wrong key, unknown parameter) are not counted, so anyone reaching the
port cannot fill the table; nor are answers predatarr gives without asking anything (categories
the instance was not given, later pages of a walked search). Counted in memory and written with
the other counters; rows older than 32 days are trimmed, and an answer for an instance or indexer
deleted since is dropped.

`GET /indexers/answers?hours=1–720` (default 24), optionally `&instance=` and `&indexer=` (unknown:
`404`), returns the totals (answers by origin, releases, filtered, extras, and avg/p50/p95/max for
every answer, for the cache's answers and for those that waited for the indexer), one entry per
hour (counts by origin, avg and p95, cache and indexer averages), and the same totals by origin,
kind, instance and indexer. The GUI's **Answer statistics** page (`/smart-indexing/stats`, under
Smart Indexing) shows them as figures, answers per hour by origin, answer time per hour, and
tables by origin, instance and indexer.

### 8.5 Request log **[built]**

§8.3 and §8.4 count per hour; this keeps each request, as Prowlarr's history does. Every answer the
Torznab endpoint gives an *arr (the same ones §8.4 counts) and every release download through a
genuine link is a row of `indexer_request`: when, the instance, the indexer, the kind (`caps`,
`rss`, `search`, `grab`), the canonical request (§7.1: validated fields only, so never a key), a
grab's release title, the origin (`hit`, `miss`, `coalesced`, `stale`, `error`; a grab served from
the 10-minute file copy is `hit`), on error a stable code (`indexer_unreachable`,
`indexer_rate_limited`, `query_limit_reached`, `indexer_backing_off`, `indexer_disabled`, `grab_limit_reached`, …),
predatarr's answer time, and the releases sent, filtered out and extra title searches made. Each
RSS prefetch (§7.6) is a row too, with `source = prefetch` and no instance, and so is each indexer a
manual search (§8.7) asked and each file it downloaded, with `source = manual`. Those rows are
anonymous: `query` and `title` are always NULL, so the log shows that a search or download happened,
how it went and how many releases came back, never what was searched for or which release was taken.
`insert_request` enforces it for every caller, and migration `0052` emptied the older rows.

- The release title of a grab travels in the download token (encrypted with it, at most 300
  characters), so nothing per release is stored; tokens minted before the log open as before and
  log no title.
- Refused requests (wrong key, bad parameters, a forged link) are not logged, as in §8.4: anyone
  reaching the port could fill the table. An expired link is genuine, so it is logged as a grab
  that failed with `link_expired`.
- Rows are queued in memory and written with the other counters every 2 s; at most 20 000 wait, and
  more are dropped and counted in a warning rather than held. The janitor keeps the newest 100 000
  rows of the last 30 days; a row for an instance or indexer deleted since is dropped.

`GET /indexers/requests` lists them newest first, filtered by `indexer`, `instance`, `kind`, `source`
(`arr`, `prefetch`, `manual`) and `origin`, `limit` 1–500 (default 100), paged with `before` = the previous
page's `next_before`. The AI API serves the same. The GUI's **Request log** page
(`/indexers/requests`, reached from the indexer list) shows it with the filters in the URL.

### 8.6 What each *arr request got **[built]**

§8.5 keeps one row per indexer answer with counts. For diagnosis ("why did Sonarr not get this
release?") predatarr also keeps, per request an *arr made (`arr_request`, migration `0035`):

- the request as the *arr sent it (canonical, §7.1), the entry it asked (`torrent`/`usenet` for the
  combined entries of §5.6, or an indexer id), the time, and why nothing was asked when nothing was
  (`later_page`: a search comes whole on its first page);
- the §8.5 rows of the indexers asked (`indexer_request.arr_request_id`), and the indexers behind a
  combined entry that were **not** asked, with the reason: `rss_off`, `search_off`, `categories`
  (the link has none of the categories asked for), `unsupported` (no such search), `no_title` (no id
  search, and the item is not in the library to search by title);
- every release each indexer brought (`arr_request_release`), in order: the title as the indexer
  named it, the title the *arr got when language titles renamed it (`sent_title`) or would rename it
  in log mode (`would_title`), whether the title fitted several items and was left alone, size and
  seeders, and the decision: `sent`, `filtered` (with the rule, `quality_not_allowed`,
  `below_min_format_score`, `size_limit`, `release_profile` or `not_an_upgrade`, and the quality
  profile it was judged by),
  `min_seeders` (below the link's minimum behind a combined entry) or `no_link` (no download link
  could be made). A sent release can carry a note: `would_filter` (the filter only logs, with the
  rule), `kept_guard` (the RSS guard kept it), `unsure` (a rule could not be decided) or
  `filter_failed` (the filter could not judge the page);
- totals over all releases (received, sent, filtered, renamed, dropped), also when more than the 500
  kept per request came back (`truncated`).

The filter reports a verdict per release (`filter::service::Mark`) and the title rewrite marks each
release in attributes the answer never carries (`predatarr_would_title`, `predatarr_title_ambiguous`;
`predatarr_original_title` goes to the *arr as before). Requests are queued with the §8.5 rows, in
arrival order, and written by the same 2 s flush in one transaction; at most 200 000 releases wait,
and a request beyond that is dropped and counted like a log row. The janitor keeps the newest 3 000
requests of the last 7 days; their releases go with them, and log rows keep their counts without the
link. Grabs and prefetches have no *arr request.

`GET /indexers/requests/arr/{id}` returns one request with its answers, skipped indexers and
releases (with the profile's name from the instance's cached profiles); `GET /indexers/requests`
gains `release=<text>` (1–200 characters, matched as text against both titles) to find the answers
that brought a release, and each row its `arr_request_id`. The AI API serves both. On the Request
log page a search field finds answers by release title, and each answer of an *arr request opens
its detail (`/indexers/requests/arr/<id>`): the totals, the indexers asked and how each answered,
the indexers left out and why, and every release with what happened to it and why (the filter rule
and profile, the seeder minimum, the title it was renamed from or would be renamed to), filterable
by sent, not sent and renamed.

### 8.7 Manual search **[being rebuilt, 2026-10-30]**

The signed-in user searches every enabled indexer at once, the way Prowlarr's search page does,
without Radarr or Sonarr. Links, tags and link categories of §6 do not apply: every enabled indexer
is asked unless the request names some. Nothing reaches an *arr.

**It shows everything an indexer has for the query**, not the first page. The search runs in the
background and pages through each indexer until it is out of releases; the page shows what has
arrived while it runs. The releases are kept in memory on the server and served a page at a time,
sorted, filtered and text-searched there, so a few thousand rows cost the browser nothing.

#### Endpoints

- `POST /api/v1/search` `{q?, kind?: search|movie|tv, categories?, indexers?, season?, ep?, imdb_id?,
  tvdb_id?, tmdb_id?}` (`q` 0–256 characters, at most 32 categories and 200 indexers, season and
  episode only for `tv`) starts a search and answers `202 {"id": "<32 hex>"}` at once.
  **By id** **[built 2026-11-04]**: the ids are `imdb_id` (`tt` and 7–10 digits, or just the digits),
  `tvdb_id` and `tmdb_id` (digits, at most 12), or written in the text as `{ImdbId:tt0133093}`,
  `{TvdbId:81189}`, `{TmdbId:603}` (letter case free, as Radarr and Sonarr write them; the token is
  cut out of the text and the rest stays the text query; a token and a field that disagree are
  refused). They need `kind` movie or tv (`tvdb_id` only tv, since TVDB numbers series) and go to
  the indexers whose caps list the id for that function. An indexer without it gets the text query
  when there is one, else it is `skipped` (`not_supported`). **Browse**: no text and no id lists the
  newest releases of each indexer, RSS style, one page each (walking everything an indexer has would
  spend its limits for nothing); `q` is no longer required. Ids, like the text, never reach logs, the
  request log or the AI API.
  **Cache only** **[built 2026-11-05]**: `cache_only: true` asks no indexer. It reads every cached
  search and RSS answer (§7) of the chosen indexers that is still served (`stale_until` not passed),
  the last stored first, and predatarr matches the releases itself: the text as in the releases'
  text search (words, `"phrases"`, `-word`); ids by the release's own `imdb`/`imdbid`/`tvdbid`/
  `tmdbid` attribute or by the request the answer was for (`cache_entry.terms`), a release naming
  another id of that kind is left out, and with ids and text a release matching the text also
  counts; categories with a main category taking its subcategories, and `movie`/`tv` without
  categories meaning 2000/5000; season and episode from the parsed title. A release in several
  answers is kept once (guid, else title and size). Caps do not apply (nothing is skipped), no
  budget is spent, no request log row is written and no hit is counted. Each indexer's `origin` is
  `cache`, `pages` counts the answers read, and the status says `cache_only: true`. Download links
  work as in any search (the download itself is a grab).
- `GET /api/v1/search/{id}` is the status (below); 404 once the search is gone.
- `POST /api/v1/search/{id}/releases` takes the view as its JSON body and answers one page of the
  releases, with the facet counts (below). A body, because a query string with the filter words
  would land in the access log of any proxy in front.
- With `merge: true` in that body (the page always sends it, 2026-11-09) the same release on several
  indexers is one row: the same title words (`elsewhere::words`), the same protocol and a size within
  2 %, each copy on another indexer. The first copy found keeps the row and its place; the others are
  listed in its `copies` (row id, indexer, download path), `matched` counts releases, and the facets
  still count every copy. The page shows "on N indexers" and its Play sends the copies as
  `alternates` to `POST /stream`, which fetches the next one when a file does not arrive or is not
  an NZB (streaming.md §42). Download and Send use the first copy only.
- `POST /api/v1/search/{id}/stop` stops the collecting at once and keeps what came: the releases stay
  readable, the state becomes `cancelled`, the answer is the status (200; a finished search is left
  as it is; 404 when gone). Indexers still working end as `done` with `error: "cancelled"` and
  `more: true`.
- `DELETE /api/v1/search/{id}` stops a running search and drops it with its releases (204; 404 when gone).
- `GET /api/v1/search/download/{indexer}/{token}` is unchanged: the release file comes through
  predatarr, never straight from the indexer, with its own token (AAD `manualdl:<indexer>`).
- Every call needs a session or an API key. A search is shared by every principal that knows its id
  (all principals are admins in v1); the id is 128 random bits.

#### Collecting

Per indexer, in parallel across indexers and one page after the other within one: the query is
fitted to the indexer's caps (§5.6 `combine::fit`) and sent through the cache and the budgets (§7,
§8.1) with `limit` = the caps' `max` (clamped to 50–500; 100 when unknown) and an `offset` that
advances by what came back. It stops when a page comes back short, when the indexer's reported
`total` is reached, on an error (the releases so far stay, the error is recorded), at 40 pages or
20 000 releases (then `more` is true and the status says so), or after 5 minutes. A page that the
budget refuses (`indexer_rate_limited`, `query_limit_reached`, `indexer_backing_off`) ends that indexer with that error.
Each page is a request log row with `source = manual` (§8.5); an indexer that cannot search this
way was not asked and is not logged. A search holds at most 100 000 releases; the server keeps at
most 6 searches and drops one after 30 minutes without a call.

#### Status

```
{ id, state: "running"   cache_only,                                                                     // §8.7 cache only
| "done" | "cancelled", started, finished|null, total,   // releases collected
  indexers: [ { id, name, protocol, state: "waiting" | "running" | "done" | "failed" | "skipped",
                origin|null, error|null, pages, releases, reported_total|null, more, ms } ] }
```

`skipped` = it cannot search this way (`error: "not_supported"`). Times are Unix seconds, `ms` the
time that indexer has been working.

#### Releases

Query parameters (anything else is a 400): `q`, `sort`, `dir` (`asc`|`desc`), `offset`, `limit`
(1–500, default 50) and the filters below, each a comma list where it says so.

- `q`: words that must all appear somewhere in the title, in any order, also inside a longer word;
  `"quoted phrases"`, and `-word` to exclude one. Letter case, accents and punctuation do not count,
  `&` is `and`, and an umlaut matches both spellings (`für`, `fur`, `fuer`). An unquoted word of four
  characters or more with a letter in it is also found when the title splits or joins it
  (`webdl` = `WEB-DL` = `WEB.DL`), across spaces only as whole words, so `them` does not find
  `The Matrix`. Typing mistakes are not guessed: a near miss would bring releases without the word.
- `sort`: `published` (default, newest first), `title`, `indexer`, `protocol`, `size`, `grabs`,
  `seeders`, `peers`, `files`, `resolution`, `source`, `codec`, `audio`, `group`, `year`, `category`.
  A missing value sorts last whatever the direction; ties break on `published` then `title`.
- Filters: `indexer` (ids), `protocol` (`usenet`,`torrent`), `resolution` (`2160`,`1080`,…), `source`,
  `codec`, `audio`, `hdr`, `group`, `category` (`movies`,`tv`,`audio`,`pc`,`console`,`xxx`,`books`,
  `other`), `language`, `min_size`, `max_size` (bytes), `max_age` (days), `min_seeders`, `min_grabs`,
  `password` (`any` default | `no` | `yes`), `playable` (`true`: a Usenet release with a download
  link, i.e. the Play button works), and the indexer's own flags **[built 2026-11-04]**: `freeleech`
  (`true`: only releases whose download counts for nothing), `max_download_factor` (0–10: at most
  that share of the download counts, `0.5` is half), `tag` (the indexer's tags, any of them).

Answer: `{ total, matched, offset, limit, releases: [Release], facets }` where `total` is every
release of the search and `matched` those passing the filters. A `Release` is
`{ id, indexer_id, indexer, protocol, title, size, published|null, categories: [u32], category|null,
seeders|null, peers|null, grabs|null, files|null, passworded|null, info_url|null, magnet_url|null,
freeleech, download_factor|null, upload_factor|null, min_ratio|null, min_seed_time|null (seconds),
tags: [], download|null, parsed: { resolution|null, source|null, codec|null, audio|null, hdr|null, group|null,
year|null, season|null, episode|null, season_pack, languages: [], flags: [] } }`. `id` is the row's
number within the search. `facets` holds, for `indexers` (value = id), `protocols`, `resolutions`,
`sources`, `codecs`, `audios`, `hdrs`, `categories`, `languages`, `groups` (the 30 most common) and
`tags` (the 30 most common), a list of `{value, label, count}` counted over the releases that pass
every filter **except that facet's own**, so choosing 1080p still shows how many 720p there are.

**The indexer's flags.** A Torznab indexer says how a release counts toward the ratio:
`downloadvolumefactor` (0 = freeleech, 0.5 = half), `uploadvolumefactor` (2 = double credit),
`minimumratio`, `minimumseedtime` (seconds), and may tag it (`tag` attributes, kept up to 8 per
release of at most 32 characters, lower-cased). They are read from the attributes the proxy already
keeps (and `tag`, which now goes to the *arr with the rest, as Torznab defines it).
Numbers outside 0–1000 (ratio, factors) or 0–10 years
(seed time) are not believed. `freeleech` is true when the download factor is 0 or a tag is
`freeleech`. The table shows them as a **Flags** column of badges (Freeleech, the factors, the ratio and
seed time, the tags) and the filter panel has "Freeleech only" and the tags as a facet.

#### Reading a title (`indexers::relinfo`)

A lenient, table-driven reader of release names, pure and bounded (titles above 1 KiB are not
read): resolution (480/576/720/1080/2160 from `p`/`i` forms and `4K`/`UHD`), source (`bluray`, `remux`,
`web-dl`, `webrip`, `hdtv`, `dvd`, `cam`, …), codec (`h264` for x264/AVC, `h265` for x265/HEVC, `av1`,
`xvid`, `mpeg2`, `vc1`), audio (the best of `atmos`, `truehd`, `dts-hd`, `dts`, `ddp`, `ac3`, `aac`,
`flac`, `opus`, `mp3`), `hdr` (`dv`, `hdr10+`, `hdr10`, `hdr`, `hlg`), the release group, the year,
season and episode (`S01E02`, `1x02`, `S01` alone is a `season_pack`), languages (`german`, `french`,
…, with `multi`, `dual`, `vostfr` and the like) and flags (`proper`, `repack`, `internal`, `3d`,
`sample`, `extended`, …). This is for browsing; it is not the *arr's quality parser and never decides a
download.

The group and the languages are read by the release filter's port of the *arr's own parsers
([release-filter](release-filter.md) §5.4, §6.5) since 2026-12-29: languages from the first release marker
on, so `GER`, `PL` or `ITA.ENG` count and a word of the title does not, and `VFF` or `TRUEFRENCH` is
`french` too. Where the port is not sure of the group, the word after the last dash is taken when it looks
like one. What the *arr take for a group and is a tag (`[1080p]` at the end, the `HD` of `Raw-HD-GRP`) is
none here. `tests/relinfo_corpus.rs` counts how often the reader agrees with the recorded answers of Radarr
and Sonarr, and fails when that falls:

| Names read alike | Before | Since |
|---|---|---|
| Languages, 5 882 release shapes | 92.3 % | 99.2 % |
| Group, 5 882 release shapes | 90.1 % | 95.1 % |
| Languages, 2 000 random names | 84.2 % | 94.7 % |
| Group, 2 000 random names | 74.7 % | 87.6 % |

#### GUI

**Manual search** (`/indexers/search`) in the Indexers group. The page opens with the search box
and its button on one row, on every width, and no text above it: what the page does and the id
syntax are in a folded "Search tips" under the box. Under the box: the kind as three choices in a
row (Anything, Movies, TV), season/episode for TV, the indexer and category pickers and "Only
cached answers". Then a progress strip with one chip per indexer (pages, releases, state) while it
runs, and a Stop button; then a table.

**On a narrow page (under 768 px) each release is a card, not a table row**: the title, then size,
age and indexer, then the other facts of the shown columns that the release has (a column that
would hold a dash is left out; Downloads, Seeders / peers and Files carry their name), then the
actions at touch size with Play and Download written out. Nothing scrolls sideways. The headers
are gone there, so a "Sort" menu beside the filters chooses the column and the direction. The
indexer chips fold behind an "Indexers" button that says how many failed, the filter panel ends
with a "Show N releases" button that closes it, and the page buttons are under the cards only (a
press there goes back to the top of the list). It is the same markup at every width; the
stylesheet alone decides.

The table and what goes with it:

- columns (sortable by clicking the header, `aria-sort`): Title, Indexer, Age, Size, Resolution,
  Source, Codec, Audio, Group, Category, Grabs, Seeders/Peers, Files, Languages, Year, with Play (a
  Usenet release), Download, Magnet and Details as actions; columns can be hidden and the choice is
  kept;
- a text box for the results and a filter panel above the table (closed until opened, so the table is
  what the page shows) built from the facets (indexer, protocol, resolution, source, codec, audio,
  HDR, category, language, group), size range, age, minimum seeders and grabs, password and
  playable only; chosen filters show as removable chips with a "clear all", also while the panel is
  closed; Stop keeps what was found (`POST /search/{id}/stop`);
- a pager with the page size (25, 50, 100, 250, 500), first/previous/next/last and "x–y of N
  (of M)";
- the whole state (search, text, filters, sort, page size) survives a visit to a stream and back, as
  before (§13 of the streaming spec); a search the server forgot is run again.

#### As built (backend, 2026-10-30)

Where the contract left a choice, or the implementation differs from the first draft:

- **Default direction** of a column when `dir` is missing: `published`, `size`, `grabs`, `seeders`,
  `peers`, `files`, `resolution` and `year` newest/biggest first, the text columns A to Z.
- **`max_age`** drops releases without a date (they cannot be shown to be that recent); `min_seeders`
  and `min_grabs` drop releases that carry no such number (a Usenet release has no seeders);
  `playable=false` is no filter; `password=no` keeps releases the indexer did not flag.
- **A total that does not count.** An answer without a `total` makes the parser report the page's own
  size, so a total is believed (and stops the paging, and shows as `reported_total`) only when it is
  larger than the page; otherwise a page shorter than the one asked for ends the indexer. An indexer
  that answers with fewer releases than asked while its total says more is paged on by what came back.
- **Stopping.** `POST …/stop` and `DELETE` abort the collecting task; indexers still working end as
  `done` with `error: "cancelled"` and `more: true`. A stopped search stays in the store (and can be
  replaced like any finished one); an idle one is dropped after 30 minutes by a sweeper that runs once a
  minute, so a forgotten search does not hold its releases in memory.
- **The store is full** (six searches, all still running): `POST /search` answers `429`
  `searches_busy`. A finished or stopped search is dropped, oldest first, to make room.
- Sorting picks the rows of the requested page in linear time before ordering them (the order is total,
  so this equals sorting everything). Measured in a release build over 100 000 rows: 10 to 27 ms for the
  four queries of `speed_of_a_hundred_thousand_rows`, facets included (target 150 ms).
- Request log: one row per page (`query` carries the `offset`), not one per indexer.

### 8.8 Kept NZBs and release images **[built, 2026-11-11]**

**Kept NZBs.** Every NZB the manual search fetches from an indexer (Play, Download, Send, Try another
copy, Replace, Load images) is kept in the database for good, in `search_nzb`, so the same release
never costs the indexer a second download. A release is known by its link: the key is
`SHA-256("search-nzb" ‖ indexer id ‖ link URL)`, hex. A kept NZB is used before the indexer is asked
and counts against no budget; it logs no request row (the indexer was not asked). Only NZBs are kept,
not `.torrent` files or magnets, and only what parses as an NZB. The body is sealed like the NZB
Library's (zlib + XChaCha, AAD `search_nzb:<key>:body`), moves with `rekey`, stays in snapshots and
goes when its indexer is deleted (no search can name it then).

**Finding them again** (2026-11-12, migration `0121`). Beside each kept NZB, `search_nzb_info` holds what
the NZB Library's *Search all NZBs* lists (nzb-library.md, Searching everything stored): the indexer, the
number of files, their size, the NZB's SHA-256 (what the library knows its entries by, so a kept NZB that
was saved is told apart), and, sealed with the secret key, the release's title (AAD
`search_nzb:<key>:name`) and a `{{key}}` from its end (AAD `search_nzb:<key>:password`), without which
a kept encrypted release could not play again. The title is the only name of the release anywhere in the
database and is never in the clear; no log, request row, audit entry or `/ai/*` answer carries it. A
title the indexer did not send is replaced by the first file's name. A table of its own, so listing
5000 kept NZBs reads none of the sealed bodies. It moves with `rekey`, stays in snapshots, and an NZB
kept before it existed gets its row the next time a search uses that copy.

**Release images.** The user can ask, for one Usenet release or for every one chosen with the row
checkboxes, that predatarr downloads the pictures posted in its NZB, or packed in its archives, and
shows them in the list next to the release. Nothing else of the release is downloaded beyond what
finding them takes (see "Inside archives").

- Which files: those whose subject names a picture (`.jpg`, `.jpeg`, `.png`, `.gif`, `.webp`, `.bmp`,
  `.avif`), and, for obfuscated posts, small files whose subject names no extension at all (their
  first article is read and kept only if it starts like a picture). SVG is never taken. At most 20
  pictures per release, 16 MiB each and 64 MiB together; 8 obfuscated files are looked into at most.
- **Inside archives** (2026-11-11). When the NZB holds an archive or a split file (a name ending in
  `.rar`, `.rNN`, `.7z`, `.zip` or `.NNN`) or an obfuscated file (no extension), the release is
  opened the way a stream opens it (streaming.md §6, §18, §22): the first article of every posted
  file not skipped by name, the headers of every RAR volume, 7z archive and ZIP file, split pieces
  joined. RAR 3/4/5, 7z and ZIP members, stored or compressed, are read; encrypted archives open with
  the NZB's passwords or a `{{key}}` at the end of the release title (never logged; stored only sealed, beside a kept NZB). Every
  member whose first bytes show a picture is read whole, in name order, under the same caps; one with
  an article no provider had is left out. Solid archives stay refused, as for a stream, and a RAR set
  that holds a film ends the search there (its 7z and ZIP neighbours are not opened). Opening the
  archives is cut off after 5 minutes, reading one picture after 1 minute. Pictures posted as their
  own files come first. When no picture was found at all and the archives could not be opened, the
  release is `failed` with `needs_password`, `wrong_password`, `archive_unsupported`, `incomplete`,
  `providers_unavailable` or `too_slow`, so it can be asked for again; with a picture found, it is
  `done`.
- Every picture is checked by its first bytes (PNG, JPEG, GIF, WebP, BMP, AVIF) and served with that
  type, `nosniff` and a `sandbox` CSP.
- **Re-encoding** (2026-12-21). Every picture is kept as AVIF (`ravif`, quality 85, its fastest preset, at
  its own size) when that is smaller than what was posted: about a third of a JPEG and a twentieth of a
  PNG screenshot, under a second each. EXIF rotation is applied and another colour profile converted to
  sRGB. Kept as posted: AVIF, animated GIF/PNG/WebP, what does not decode, more than 16 megapixels, and
  whatever AVIF would not make smaller. The decoders are Rust, limited in size and memory, and a panic in
  them keeps the original; one picture is encoded at a time, on one thread. Pictures cached before this
  are re-encoded once in the background after a start (`search_image.checked`, migration `0127`). WebP
  was measured and rejected: about 30 % larger than AVIF at the same quality.
- The work runs in the background, two releases at a time, with the stream providers' pools at
  read-ahead priority (a playing stream comes first). A release in work is `queued` or `loading`; one
  that failed is `failed` with a generic `error` code (`grab_limit`, `nzb_unreachable`, `bad_nzb`,
  `no_provider`, `providers_unavailable`, `internal`, and the archive codes above) until it is asked
  for again. Opening archives reads at the stream's start priority, as a stream start does. A release whose NZB
  holds no picture is `done` with none, so it is not fetched again.
- **The cache.** The pictures are kept sealed on disk under `<data dir>/search-images/` (XChaCha, AAD
  `search_image:<random file name>`), listed in `search_image_set` / `search_image`. Together they stay under 5 GiB: after
  every release that adds pictures, the oldest releases' pictures are deleted until the total fits.
  At most 20 000 releases are remembered (those with no pictures cost nothing on disk). A snapshot
  holds no pictures (`search_image_set` is emptied in it), `rekey` empties the cache, and a file that
  is gone or does not open drops its release, so it can be loaded again.
- **Shown again.** Every Usenet release of a results page carries `images` when its pictures are
  cached or in work (the release's own link first, then its copies on other indexers). A search days
  later shows the pictures without any download.
- Anonymity (§8.7): no log line, request row or `/ai/*` answer names a release or a picture. Pictures
  have no names in the API; the GUI calls them "Picture 1 of 3".

Endpoints:

| Method | Path | |
|---|---|---|
| `POST` | `/api/v1/search/images` | `{releases: [{indexer, token}]}` (1–100): queues those not cached; answers each one's state. |
| `POST` | `/api/v1/search/images/state` | `{keys: [key]}` (1–200): each one's state, for polling. |
| `GET` | `/api/v1/search/images/{id}` | One picture, `Cache-Control: private, max-age=86400, immutable`. |

## 9. Outbound requests

### 9.1 Client

Reuses the hardened `HttpClient` (rustls with verification, redirects off, `GuardedResolver`
dropping link-local addresses; `src/arr/client.rs`). Fixed `User-Agent: predatarr/<version>`; no
cookies; `Accept-Encoding: gzip` (decompressed with a hard output cap).

**Identify as Sonarr** (`indexer.identify_as_sonarr`, off by default, set by hand on the indexer). Some
indexers answer only the programs on their list. With it on, every request to that indexer (caps, searches,
RSS, the Test button, release files and their redirects) carries the headers a real Sonarr sends, recorded
from Sonarr 4.0.20.3014 against a mock on 2026-12-22:

| Request | `User-Agent` | `Accept` |
|---|---|---|
| Caps, search, RSS | `Sonarr/4.0.20.3014 (alpine 3.24.4)` | `application/rss+xml, text/rss+xml, application/xml, text/xml` |
| Torrent file | the same | `application/x-bittorrent` |
| NZB file | the same | none (predatarr sends `*/*`) |

The version is the one of the first connected Sonarr that told one, so it ages with that Sonarr and not
with predatarr; without one it is the version above. It is used only when it is dotted numbers. It covers
Radarr's searches too: they stay `t=movie`, which Sonarr itself never sends. Switching it starts the
indexer over (caps, health, cache), as a new proxy does, so one that was refused is asked again at once;
the key is not asked for, since it goes to the same server. Not imitated: Sonarr's `br` in
`Accept-Encoding` (predatarr could not read such an answer), its `traceparent`, its order of query
parameters and its TLS handshake. An indexer that checks more than the name can tell the difference. No other
outbound request (the *arr, title sources, notifications) ever carries it. Test:
`tests/indexer_identity.rs`.

### 9.2 URL rules

Same as an *arr connection (`validate_base_url`): `https` unless `allow_http`, no
credentials/query/fragment in the stored URL, link-local refused, ≤ 512 chars. The key is sent as
`apikey=` (Torznab/Newznab allow nothing else), so every upstream error message is built
**without** the request URL, and `reqwest` errors are stripped of their URL before logging.
Redirects: not followed for API calls. Downloads may follow ≤ 3 redirects to the same host over
`https`, each hop re-validated. Newznab sites build links from their configured URL, which can
still say `http` behind a TLS proxy (some indexers' caps do): a plain `http` link or hop on the host of
an `https` indexer, with no port or the indexer's own, is moved to `https` before it is requested,
with `allow_http` on or off, because it carries the API key. A link or hop that fails the checks is never requested and is
`indexer_link_refused`, whose log line gives the reason without the link: it is not `https`, it
carries credentials, it leads to another host or to a refused address.

### 9.3 Outbound proxy (optional, per indexer) **[built]**

`proxy_id`: a proxy saved under Settings → Connections (SPEC §7.11), stored encrypted and write-only.
FlareSolverr is out of scope (§14 D5).

### 9.4 One port, https and plain http (inbound; decision D2) **[built]**

The *arr reach predatarr on its normal port (`PREDATARR_BIND`, default `127.0.0.1:9797`). Radarr and
Sonarr reject predatarr's self-signed certificate by default (§12.6), and an operator should not have to
change certificate validation or mount a CA to get a working indexer. So, when TLS is on, the one
listener answers **both**: it reads the first byte of each connection (`0x16` = a TLS ClientHello) and
hands the connection to the TLS acceptor or straight to the HTTP service.

| | |
|---|---|
| Setting | `PREDATARR_PLAIN_HTTP` = `proxy` (default) \| `off`, and `PREDATARR_PLAIN_HTTP_NETS` (default `127.0.0.0/8,::1/128,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,fc00::/7`). `PREDATARR_TLS=off` already means plain only; the settings then have no effect |
| What plain http serves | **Only** `/torznab/**` (and `/api/v1/health`). A browser's `GET`/`HEAD` of a GUI page (`Accept` names `text/html`; under the base path, outside `/api` and `/torznab`) answers `307` (`Cache-Control: no-store`; not `308`, which a browser would keep after TLS is switched off) to the same path and query over https, on `PREDATARR_PUBLIC_ORIGIN` or else the request's `Host`, which must be a plain `host[:port]` of ≤ 260 characters. Not when it came through a reverse proxy (it carries `Forwarded`, `Via`, `X-Forwarded-For`/`-Host`/`-Proto` or `X-Real-IP`, or the peer is in `PREDATARR_TRUSTED_PROXIES`): a TLS-terminating proxy forwarding in clear would send that https request straight back, a redirect loop, so it gets the `421`, whose message says to set `PREDATARR_TLS=off` or proxy to https. A proxy that adds none of those headers (nginx's plain `proxy_pass`) is caught on the way back: the `307` sets `predatarr_https_hop=<tag>` (`HttpOnly; SameSite=Lax; Path=<base>; Max-Age=10`; the tag is the first 8 bytes of the SHA-256 of its `Location`, in hex), and a plain-http request that carries the tag of the very `Location` it would be sent to gets that `421` too. A marker of a redirect to another host or page, or one that never reached predatarr over https (a certificate warning the user backed out of) and has run out, leaves the redirect alone. A request over https that carries it drops it, so the next plain-http visit is redirected again. Everything else (`/api/v1`, the OpenAPI document, any other method, a bad `Host`) answers `421` with a JSON "use https" error, without reading the body. No page, session or API key is ever served, accepted or issued over plain http |
| Who may use it | Only peers inside `PREDATARR_PLAIN_HTTP_NETS` (default: loopback, RFC 1918, `fc00::/7`, i.e. Docker bridges and a LAN). Any other peer address is closed before a byte is read. The check is on the socket peer, never on a header; behind a proxy it sees the proxy |
| What is exposed | The proxy key and the search traffic cross the Docker network unencrypted. The key opens `/torznab` only (§5.1) and is already visible in the *arr's logs (§12.3). This is a deliberate exception to "TLS for anything leaving the host" for private-network *arr traffic only; operators who object set `off` and use the CA route below |
| The sync's `baseUrl` | The per-instance `proxy_url` setting (the origin the *arr reaches predatarr at, `http://predatarr:9797` or `https://…`), so nothing is guessed from headers |
| Cookies | unchanged: `Secure`, so nothing session-related can ride on plain http |
| Healthcheck | `predatarr healthcheck` keeps using https where TLS is on |

Implementation (`src/listener.rs`): the accept loop peeks one byte with a 5 s timeout (a client that sends nothing is dropped) without consuming it. Plain connections register their peer address in a set for as long as they live; the `plain_guard` middleware asks that set whether a request arrived in clear, so the service types stay untouched. No second listener was needed.
The CA route stays supported and documented: put predatarr's `<data dir>/tls/ca.pem` where the *arr's OS
trust store reads it (§12.6), or set the *arr's *Certificate Validation* to *Disable for Local Addresses*.

## 10. HTTP API (`/api/v1`, session cookie or `X-Api-Key`; writes audit-logged)

| Endpoint | |
|---|---|
| `GET/POST /indexers`, `GET/PUT/DELETE /indexers/{id}` | CRUD. `api_key` write-only, required on create, when the URL, API path or protocol changes, and for a new saved proxy under `allow_http` (SPEC §7.11); `proxy_id` left out or unchanged keeps the caps, health and cache. Delete also unlinks and (per sync level) removes managed *arr entries |
| `POST /indexers/test` | `{…, api_key?}` → `{ok, caps summary, code, message}` (the stored key is used when the URL is unchanged) |
| `POST /indexers/bulk` **[built 2026-11-03]** | `{ids (1–200, all must exist, else 404), action: enable|disable|delete|edit|link_all, edit?}` → `{changed, links_added}`. `edit` (only with that action) sets any of `priority`, `timeout_s`, `min_interval_ms`, `max_concurrent`, `queries_per_day`, `grabs_per_day` (`null` clears a limit) with the form's ranges. `link_all` links each indexer to every instance it is not linked to yet, with a new link's defaults. One audit entry per indexer, then one sync request |
| `GET/PUT/DELETE /instances/{id}/indexers/{indexer_id}` | the link |
| `GET/PUT /instances/{id}/indexer-sync` | `{level, proxy_url, drift_check_hours, purge_before_hunt}` **[built]** |
| `GET /instances/{id}/indexer-sync/preview` | the plan of §6.2: `create`/`update`/`delete`/`unmanaged`, no secrets |
| `POST /instances/{id}/indexer-sync` | applies; body `{confirm_deletes?: bool}` |
| `POST /instances/{id}/proxy-key/rotate` | new key, **returned once** so it can be entered in the *arr by hand (I1); once sync exists (I2) the sync pushes it and the GUI never shows it **[built]**; optional body `{create_only?: bool}`: create only, `409 key_exists` when a key exists |
| `GET /indexers/{id}/usage?days=` | queries, hits, stale, grabs, errors, latency |
| `GET /cache` · `POST /cache/purge` | size, entries, hit ratio · purge by `indexer_id` / `kind` / all |
| `POST /prowlarr/inventory` **[built]** | §11, `{url, api_key, allow_http}` → list only, nothing stored |
| `GET /indexers/{id}/usage?days=` **[built]** | queries, hits, stale, grabs, errors per UTC day, with the limits |
| `GET /indexers/stats?days=\|hours=` **[built]** | §8.3: per indexer, response times (avg, p50, p95, max), outcomes, results per search, by kind, failures by reason, per UTC day or hour, estimated 24-hour limits |
| `GET /indexers/answers?hours=&instance=&indexer=` **[built]** | §8.4: predatarr's answers to the *arr per UTC hour, by origin (cache, indexer, stale, error), with answer times |
| `GET/POST /client-keys`, `PUT/DELETE /client-keys/{id}`, `POST /client-keys/{id}/rotate` **[built]** | §5.11: the keys of other tools: `{name, enabled, indexer_ids, categories, min_seeders, requests_per_minute, grabs_per_day}`; the key is returned once on create and rotate |
| `GET /indexers/requests?indexer=&instance=&kind=&source=&origin=&before=&limit=` **[built]** | §8.5: the request log, newest first, with `next_before` |
| `POST /search` · `GET /search/{id}` · `GET /search/{id}/releases` · `POST /search/{id}/stop` · `DELETE /search/{id}` · `GET /search/download/{indexer}/{token}` | §8.7: manual search that pages through every enabled indexer, its status, the releases (sorted, filtered, paginated) · its release file |

Error codes follow the existing envelope (`ErrorBody`). New: `indexer_unreachable`,
`indexer_auth_failed`, `indexer_invalid_response`, `indexer_response_too_large`,
`indexer_link_refused`, `sync_confirm_required`, `key_exists`.

### 10.1 Web GUI: indexer management is its own area **[built]**

Hunting (findings, targets, queue, discovery) and indexer management are different jobs with
different audiences and risks, so the GUI separates them instead of growing the Instances page.

- **Navigation.** Indexer pages have a task of their own in the sidebar, apart from hunting
  ([DESIGN.md](../design/DESIGN.md), principle 2). Prowlarr import is a sub-page reached from a button on the
  Indexers page, not a sidebar entry. Routes live under `/indexers/…`; code under `web/src/pages/indexers/`
  with its own queries (`queries.ts`).
- **Instances page** keeps only connection, target assignment and hunt settings. It shows one line,
  "Indexers: 4 synced, sync level add_remove", linking to `/indexers/sync`. The sync level, proxy key
  and `purge_before_hunt` are **not** edited there.
- **Indexers** (list + editor): name, protocol, URL, write-only key, limits, outbound proxy; state
  (`ok`/`degraded`/`disabled`, last error, backoff until), 7-day sparkline of queries, cache hits and
  failed searches with their totals (one `GET /indexers/stats?days=7` for the whole list, not one call per
  indexer); Test; per-indexer link matrix (instances × flags, categories). **[built 2026-11-03]** Each row
  has a Test button (the stored connection, `POST /indexers/test` with `indexer_id`) and a checkbox;
  the header has **Test all** (two at a time, the result shown on each row) and, once rows are
  chosen, **Enable**, **Disable**, **Link to all instances**, **Edit** (priority, timeout, daily
  limits) and **Delete** (confirmed) for the chosen ones (`POST /indexers/bulk`). The add form has
  "Link to every instance" (`link_all` on create, off by default).
- **Sync** (per instance): level, the address the instance reaches predatarr at, drift check, the
  pre-hunt purge switch, preview diff (add / update / remove / not managed), Sync now with the delete
  guard confirmation, per-entry last error, rotate proxy key (the new key is shown once, never loaded
  again).
- **Cache and health:** size against the bound, times served, per-indexer state, empty by indexer
  or kind. (Daily queries/grabs against limits come with the budgets, I3.)
- **Statistics** **[built]**: §8.3, a range (24 hours to a year, daily or hourly), a comparison table of every indexer, and per indexer its figures, charts per day, calls by kind and failures by reason. In the daily view, *Day by day* (loaded when opened) lists `GET /indexers/{id}/usage` newest first: queries and downloads against the limits set in predatarr, cache answers, older copies served and failures.
- **Prowlarr import** **[built]**: the inventory of §11 with portable/blocked, "already added" and an Add button that opens the indexer form prefilled (name, protocol, URL, API path; never the key).
- Accessibility names are unique across the two areas (Playwright matches substrings; see the
  existing note about "Outcome summary" vs "Summary"). Tests: component tests per page, and a
  Playwright flow add indexer → link → preview → apply against the e2e stack.

## 11. Moving off Prowlarr

predatarr never needs Prowlarr running, but a safe cutover goes in this order:

1. **Inventory** (`POST /prowlarr/inventory`, read-only, key used once and not stored): lists each
   Prowlarr indexer by its `implementation` field and classifies it **portable** (`Newznab` or
   `Torznab`) or **blocked** (`Cardigann`, `TorrentRssIndexer` and every native implementation such as
   `BroadcastheNet` or `IPTorrents`: they work only inside Prowlarr, needs D1). Prowlarr returns API keys
   masked (`********`, §12.9), so imports arrive **without keys** and show "needs key".
2. Re-create portable indexers (keys entered by hand), linked to instances with sync `off`.
3. Preview, then set `add_remove`: `X (predatarr)` entries appear **next to** the Prowlarr ones.
4. Run both for a few days; compare grabs, failures and latency on the Indexers page.
5. In the *arr, disable or delete the Prowlarr-synced entries (Prowlarr → Settings → Apps → remove
   removes them). predatarr does not touch Prowlarr-managed entries (they fail the managed check).
6. Stop Prowlarr. Rollback is the reverse: re-add the app in Prowlarr; predatarr's entries stay
   until you unlink them.

If inventory shows **blocked** indexers you rely on, keeping Prowlarr only for those (and predatarr
for the rest) is a supported, if untidy, state.

## 12. Probe results (what the real apps do)

Run 2026-10-19 with `sh docs/specs/indexer-proxy-probe/probe.sh` (needs only Docker; about 4 min). It
starts Radarr 6.4.4.10685, Sonarr 4.0.20.3014 (the pinned e2e images) and Prowlarr 2.6.5.5623 beside a
mock Newznab/Torznab indexer on an internal Docker network, and prints the answers; the last run's
output is in [indexer-proxy-probe/probe-output.txt](indexer-proxy-probe/probe-output.txt). Only the
hash-pinned images are trusted: the *arr get an egress network for TMDB/TVDB lookups, the mock does not.
The mock speaks Torznab only; real providers' pages were not available (§12.10).

### 12.1 Indexer schema (`GET /api/v3/indexer/schema`)

| | Radarr 6.4.4 | Sonarr 4.0.20 |
|---|---|---|
| Implementations | `Newznab`/`NewznabSettings`, `Torznab`/`TorznabSettings` | same |
| Torznab fields | `baseUrl apiPath apiKey categories additionalParameters multiLanguages failDownloads removeYear minimumSeeders seedCriteria.seedRatio seedCriteria.seedTime rejectBlocklistedTorrentHashesWhileGrabbing requiredFlags` | `baseUrl apiPath apiKey categories animeCategories animeStandardFormatSearch additionalParameters multiLanguages failDownloads minimumSeeders seedCriteria.seedRatio seedCriteria.seedTime seedCriteria.seasonPackSeedTime rejectBlocklistedTorrentHashesWhileGrabbing` |
| Top level | `enableRss enableAutomaticSearch enableInteractiveSearch` (all default `false`), `priority` 25, `downloadClientId` 0, `tags` | same plus `seasonSearchMaximumSingleEpisodeAge` |
| Default categories | 2000–2060 | 5030, 5040 |

`apiKey` has `privacy: apiKey`. Result: §6.3 builds the resource from the schema.

### 12.2 How the *arr calls an indexer

- The key is **only** the `apikey` query parameter. No `Authorization` or `X-Api-Key` header, no other
  header than `Host`, `User-Agent` (`Radarr/6.4.4.10685 (alpine 3.24.2)`), `Accept`
  (`application/rss+xml, text/rss+xml, application/xml, text/xml`) and `Accept-Encoding: gzip, br`.
  → §5.1 keeps the query-key exception and its mitigations; responses may be gzip-compressed.
- Saving or testing an enabled indexer sends `t=caps`, then **one real search** exactly like an RSS poll
  (`t=movie|tvsearch&cat=<all>&extended=1&offset=0&limit=100`, no `q`, no ids). → §5.3, §6.2, §7.2.
- The *arr **follows redirects** from an indexer (a 302 to another path was followed).

### 12.3 What blocks a save

| Upstream behaviour | Result of `POST /indexer` (also with `?forceSave=true`) |
|---|---|
| 429, 503 on the search | 400, "Unable to connect to indexer …" with the **full URL including `apikey`** in the message |
| Newznab error 100 | 400, "Invalid API Key" |
| A valid page with no release in the entry's categories | 400, "Query successful, but no results in the configured categories …" |
| Self-signed or untrusted https | 400, "The SSL connection could not be established" |
| All three `enable*` flags off | **201**, no validation at all |

→ `forceSave` is no escape hatch; sync must expect failures (§6.2 step 5), a cached empty page is not a
good answer to the save search, and the proxy key will appear in the *arr's UI and logs (§5.1).

### 12.4 Failure backoff and `Retry-After` (read from the *arr's own `IndexerStatus` table)

| Upstream answer | Backoff in Radarr and Sonarr (identical) |
|---|---|
| `429`, `Retry-After: 60` | 60 s (escalation level 1) |
| `429`, `Retry-After: 600` | **900 s** (level 3) |
| `429`, `Retry-After: 1800` | 1800 s (level 4) |
| `429`, `Retry-After: 7200` | **10 800 s** (level 6) |
| `429`, no header | 900 s |
| `503`, `Retry-After: 1800` | 60 s: the header is **ignored** on 503 |
| Newznab error 100 | 60 s, then escalating |

So `Retry-After` is honoured for 429 only, rounded **up** to the next step of a ladder (1, 5, 15, 30,
60, 180 … minutes). After one failure the indexer got no further request in either app (checked 20 s
later during `RssSync`; the backoff is per indexer, not per request type). → §5.5, §7.3.

### 12.5 Search requests (what the cache key must cover)

| Trigger | Request (apikey omitted) |
|---|---|
| Radarr interactive search, `MoviesSearch` command | `t=movie cat=2000,2010,2020,2030,2040,2045,2050,2060 extended=1 offset=0 limit=100 tmdbid=603 imdbid=0133093` |
| Radarr `RssSync` | the same without `tmdbid`, `imdbid` |
| Sonarr interactive search, `EpisodeSearch` | `t=tvsearch cat=5030,5040 extended=1 offset=0 limit=100 tvdbid=81189 imdbid=tt0903747 season=1 ep=1` |
| Sonarr `SeasonSearch` | the same without `ep` |
| Sonarr `RssSync` | `t=tvsearch cat=5030,5040 extended=1 offset=0 limit=100` |
| Caps without id search, Radarr / Sonarr | `t=search … q=Matrix 1999` / `t=tvsearch … q=Breaking Bad season=1 ep=1` |

Interactive and automatic searches are **byte-identical**: the proxy cannot tell a hunt from anything
else, which is why §7.5 purges by item before it hunts. One request per search (a page of fewer than
`limit` results ends paging). `imdbid` is `0133093` from Radarr and `tt0903747` from Sonarr.
`LastRssSyncReleaseInfo` and the `/release` API keep each release's `downloadUrl` verbatim, so the
upstream key would sit in the *arr's database if links were not rewritten (§5.4).

### 12.6 Certificates (D2)

| Setting in the *arr | Self-signed `https://mock:8443` |
|---|---|
| Default `certificateValidation = enabled` | rejected |
| `disabledForLocalAddresses` | accepted (private-network host) |
| `disabled` | accepted |
| `enabled` + the CA in the OS store (linuxserver.io `/custom-cont-init.d` script running `update-ca-certificates`, probe overlay `compose.ca.yaml`) | accepted, for the host name and for a SAN alias |

→ §9.4: a dual-protocol port serves plain http to private callers, and the CA route is documented.

### 12.7 Plain http works

`http://mock:8080` (a Docker-network name) is accepted by both apps without any setting.

### 12.8 `apiKey` readback

`GET /api/v3/indexer` returns `apiKey` as `********` (Radarr, Sonarr, and Prowlarr's own API). → §6.4
holds: sync compares against its own record. Restoring keys from Prowlarr is impossible (§11).

### 12.9 Prowlarr

- 657 definitions: **580 Cardigann, 53 native, 19 Newznab (usenet), 3 Torznab, 2 TorrentRssIndexer.**
  Only the 22 generic Newznab/Torznab entries are portable. Every torrent tracker Prowlarr knows
  by name is Cardigann or native, i.e. unreachable for predatarr without a scraping engine.
- It syncs `name = "<indexer> (Prowlarr)"`, `baseUrl = http://prowlarr:9696/<id>/` (trailing `/`),
  `apiPath = /api`, no tags, `apiKey` masked; per-indexer `baseSettings.queryLimit/grabLimit/limitsUnit`
  exist, the model of §8.1.
- Creating an indexer needs `appProfileId` ≥ 1.

### 12.10 Not covered

Real provider pages: needs accounts, so §5.4's parser is built from what the apps produce and consume.
Release files are therefore judged by their content (§5.4), which does not depend on a provider's content
type. Sonarr's anime-category split on a real anime search, and what the *arr does when `limit` in caps is
below 100, are also untested. Run `docker compose -f compose.test.yaml run --rm e2e-indexers` after
pointing it at a real indexer to check your own.
## 13. Tests (all in containers, SPEC §11)

| Where | What |
|---|---|
| `src/indexers/*` unit tests | param canonicalisation and allowlist, TTL selection, XML parse and re-emit round-trip (fixtures), entity/DTD bomb rejected, link rewrite hides the upstream key, planner (table-driven: create/update/delete/unmanaged/guard), breaker state machine |
| `tests/indexer_api.rs` | auth, validation, key write-only and encrypted, URL change needs the key, audit, delete cascades, backup without keys |
| `tests/indexer_proxy.rs` (wiremock upstream) | caps filtering; miss then hit (upstream called once); two parallel identical requests → one upstream call; stale-if-error; negative caching; RSS stale-while-revalidate; every upstream failure, backoff and quota → empty page, never an error; caps outlive their entry; failed downloads → `404`; daily quota; wrong/other-instance/foreign-credential key all `401` and indistinguishable; session cookie rejected on `/torznab`; no `apikey` in logs, cache rows or errors; HTML body not cached; oversize rejected; download counts one grab and a retry within 10 min counts none; redirect to link-local refused |
| `tests/indexer_prefetch.rs` **[built]** | §7.6: a polled feed is refetched shortly before its interval ends and the next poll is a hit, fresh for interval + 2 min; nothing while off, once nobody polled for 3 h, for searches or later pages, or with under a fifth of the day's queries left; a failed prefetch is logged, backs the indexer off and is not retried each tick; the interval is checked |
| `tests/indexer_requests.rs` **[built]** | §8.5: answers and grabs (with the release title; a retry from the file copy is `hit`) logged newest first; refused keys, bad parameters and forged links not logged; filters, paging and bad parameters; errors named (`indexer_error`, `indexer_backing_off`); no key in the log; trimming keeps the newest rows; deleting the indexer removes its rows |
| `tests/proxy_listener.rs` | one port serves both: TLS handshake and plain request on the same socket; plain http reaches `/torznab/**` and `/api/v1/health` only; a browser's `GET`/`HEAD` of a GUI page gets a `307` to https, but not through a proxy, nor once a proxy that adds no headers brings it back with the redirect's marker cookie (a marker of a redirect to another page or host, or a forged one, still redirects); `/api/v1`, other methods, non-browser clients, proxied pages and cookies get `421`; a peer outside the nets is closed; a silent client is dropped after 5 s; `PREDATARR_TLS=off` and `PREDATARR_PLAIN_HTTP=off` behave; the https side is unchanged (existing `http_security` tests still pass) |
| `tests/indexer_sync.rs` (mock *arr) | create, update (`full`) and no-op (`add_remove`), delete only managed, unmanaged same-name entry untouched, delete guard, per-entry failure isolation, `off` writes nothing, key rotation re-pushes |
| `tests/hunt.rs` additions | purge before dispatch; skip while every linked indexer is out of queries, backing off or disabled |
| `tests/e2e_indexers.rs` (real Radarr + Sonarr and a mock indexer in `compose.test.yaml`: `docker compose -f compose.test.yaml run --rm e2e-indexers`) **[built]** | sync adds the indexer, the *arr's own test passes, an interactive search through the *arr returns results via the proxy, the second search is a cache hit (upstream counter 1), unlink deletes the entry, an unmanaged entry survives |
| `tests/bench.rs` | cache hit p99 < 20 ms with 100 concurrent clients and 100k entries; miss overhead (parse + re-emit of 100 items) < 30 ms; cache stays under its bound |
| web tests / Playwright | Indexers page, link dialog, sync preview and apply, cache and usage views, keys never shown |

New dependencies, each tried in a disposable `--network none` container first, then pinned by
`Cargo.lock` and checked by `cargo deny`: `quick-xml` (parser/writer), reqwest's `socks` and
`gzip` features (outbound proxy, bounded decompression).

## 14. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | **Can you drop Prowlarr for your torrent trackers?** Probed: of 657 definitions, 22 are generic Newznab/Torznab; 580 are Cardigann and 53 native, which exist only inside Prowlarr (§12.9). **Usenet: yes, fully.** Torrent: only for sites with their own Torznab API, or if you put another Torznab source (Jackett, a tracker's native Torznab) behind predatarr. | Run the inventory (§11) first. If your trackers are Cardigann/native, either keep Prowlarr only for them (supported, §11) or make a Cardigann subset (public, no-login trackers; no private trackers' login flows) milestone I5 with its own spec |
| D2 | *(decided 2026-10-19)* The *arr rejects predatarr's self-signed certificate by default (§12.6). | **One port serving https and plain http** (§9.4), plain restricted to `/torznab/**` and private peers. The CA route and the *arr's *Disable for Local Addresses* stay documented as alternatives |
| D3 | Sync deletes: accept the narrow exception to "never deletes anything in the *arr" (§2)? | Yes, with the three-part managed check, preview and delete guard |
| D4 | Cache bound and TTL defaults (§7.2/§7.3) | Ship as written, tune with a week of real `indexer_request` data |
| D5 | *(decided 2026-10-25)* FlareSolverr / Cloudflare-protected trackers, inside the predatarr binary? | **No.** FlareSolverr solves Cloudflare's challenges by running them in a real Chrome (undetected-chromedriver); there is no way to do that without a browser engine. In the binary it would mean shipping and sandboxing a Chromium of several hundred MB in the small read-only, cap-dropped image, or re-implementing a JavaScript engine and Cloudflare's ever-changing challenge, which cannot be done reliably. It would also have nothing to do: the Newznab/Torznab APIs predatarr talks to take API keys and are not behind challenge pages; the Cloudflare-protected sites are scraped trackers, i.e. Cardigann (D1, I5). If I5 is ever built, it gets a user-supplied FlareSolverr URL, a separate container |
| D6 | *(decided and built 2026-10-25)* Should predatarr pre-fetch RSS itself on a timer, so the *arr's polls always hit cache? | Yes, per indexer and off by default (§7.6): it makes upstream RSS traffic independent of the number of *arr instances |

## 15. Milestones

| | Delivers | Exit criterion |
|---|---|---|
| I0 | Probe (§12), answers written into this spec | **Done 2026-10-19** (`probe.sh`; the `limit`/anime/real-provider gaps are listed in §12.10 and covered in I1) |
| I1 **[built]** | Indexer CRUD, key handling, upstream client, parser/emitter (fixtures recorded from real providers), `/torznab` caps + search + download, the dual-protocol port (§9.4), cache (§7.1–7.3), tests | A hand-configured *arr searches through predatarr; the second search is a hit |
| I2 **[built: sync, preview/apply, debounce and drift loop, hunt purge; e2e with real Radarr 6.4.4 and Sonarr 4.0.20 passes]** | Index sync (§6), proxy keys, preview/apply, e2e with real *arr | Sync adds, updates and removes only managed entries |
| I3 **[built, except the per-request ring log]** | Budgets, usage numbers, `indexers_exhausted`, the short file cache, breaker and health, hunt-aware purge, GUI pages | Bench numbers of §13 met: 10–14 ms p99 for 100 clients, 1 ms to parse and re-emit 100 releases |
| I4 **[built]** | Prowlarr inventory, outbound proxy, backup/restore (indexers, links and sync settings; no keys, no outbound proxies), README | The e2e stack includes a real Prowlarr whose Radarr entry coexists with predatarr's |
| I5 | Only if D1 demands it: a Cardigann subset | Separate spec |
| I6 **[built 2026-10-25]** | RSS prefetch (§7.6, D6), the request log (§8.5) with its GUI page | `tests/indexer_prefetch.rs` and `tests/indexer_requests.rs`: a polled feed is refetched before its interval ends and the *arr's next poll is a hit; nothing is prefetched while off, for searches, later pages, feeds not polled for 3 h, or under a fifth of the day's queries; every answer and grab is logged with origin, error, time and title, filtered and paged, never with a key |

SPEC.md §1 already lists this feature as proposed. For users: [Indexers](../indexers.md).
