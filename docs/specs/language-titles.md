# Language titles: local German (and other) title lookup, query expansion and release renaming

Status: built through T4 (draft 0.2, 2026-10-20; milestones in §16). Companion to
[indexer-proxy.md](indexer-proxy.md) and [SPEC.md](../SPEC.md). §3 holds what was checked against the
live sources; §14 lists the probes and §17 what they found. The README documents the feature for users.

**Where the build differs from the plan below** (the text of the spec is otherwise as built):

| Plan | As built |
|---|---|
| Settings as `titles.*` | Flat `titles_*` fields of the instance settings (`titles_enabled`, `titles_rewrite`, `titles_expand`, `titles_max_extra_queries`, `titles_imdb`, `titles_wikidata`), so the backup, the PATCH endpoint and the settings page need no new path |
| Per-link `titles_expand` (§4) | Built as a switch on the link (`indexer_link.titles_expand`, migration 0068, on by default, kept in backups), in the link dialog. It only leaves an indexer out when the instance's `titles_expand` is on; renaming still applies. A search with such a link does not count as "looked everywhere" for dub availability |
| `title.basics` for year and original title (§5.2) | Not used. The original-language title comes from the akas rows flagged `isOriginalTitle`, the year from the *arr |
| Status filter `ambiguous` (§8) | Built: an item is ambiguous when it shares a match key with another item of its instance (`TitleIndex::sharing_a_title`), which is what makes a release of that name skip unless a year or a search for the item decides. Only instances with language titles on are in the index. Ambiguous matches are also counted per day (`title_stat.ambiguous`) and shown by the release tester |
| Optional L1 cache of merged pages (§7.4, D5) | Built, but as a general in-memory copy of every decoded fresh cache answer (all hits, not only expanded ones), dropped by every purge through an epoch counter. The merged page is not cached. Measured in §10 |
| `PUT /instances/{id}/titles` (§8) | The settings travel with the instance (`PATCH /instances/{id}`) |
| Wikidata in T5 | Built with T3, still opt-in |
| Per-indexer learning of the productive spelling (T5) | Not built |

## 1. Goal

Radarr and Sonarr search and parse by the **English** (TVDB/TMDB) title. German releases carry the
German title, often with an umlaut that the indexer, the *arr's parser or both mishandle. Result: a
release exists and is never found, or is found and never recognised ("Der.Pate.1972.German…" is not
"The Godfather"). The community tool UmlautAdaptarr fixes this as a proxy between the *arr and the
indexer, but it asks a third-party web service (`umlautadaptarr.pcjones.de`) for every title.

predatarr already is that proxy (indexer-proxy.md §5). This feature adds two things to the path, with
**no third-party service and no API key**:

1. **Query expansion.** A search the *arr sends by id (`tvdbid`, `tmdbid`, `imdbid`) is also sent as
   text searches with the item's German title and its spelling variants, because indexers rarely
   tag German releases with ids.
2. **Result renaming.** A release whose name starts with a known alias of a library item is renamed
   to the title the *arr expects, keeping the rest of the name, so the *arr parses and imports it.

```
Radarr / Sonarr ──(tvdbid=81189 season=1 ep=1)──▶ predatarr proxy
                                                    │ 1 resolve id → library item          (memory, < 1 µs)
                                                    │ 2 plan: id query + ≤ N text queries  (§7)
                                                    │ 3 run through the existing cache + budgets (indexer-proxy §7, §8)
                                                    │ 4 merge, dedupe, rename              (memory, < 1 ms / page)
                                                    ▼
                                         real indexers (Newznab / Torznab)

 title data, filled in the background and never on the request path (§5):
   *arr sync (alternate titles) · IMDb dataset (akas) · Wikidata (optional) · your own aliases
```

Not goals: a title database of the whole world (only titles of items **in your libraries** are
resolved); languages other than German in v1 (the schema and normaliser are language-keyed, §4, §6.4);
Lidarr/Readarr (the original tool's book and music support); fixing release naming of specific
groups (UmlautAdaptarr's "bad naming" feature is unfinished upstream; out of scope, §13);
changing anything in the *arr's library (predatarr reads titles, it never writes them).

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| Title data is **resolved ahead of time** into SQLite and an in-memory index; the request path does no network I/O for titles | A search must stay as fast as a cache hit. Lookups are hash probes; the sources are slow and rate limited | Look up per request (like UmlautAdaptarr's per-request web call and its mandatory 1 s delay) |
| Scope is **the library**, not the world | Renaming only ever concerns items the *arr tracks. A library is thousands of titles, not millions, so the index is megabytes and a bulk dataset can be filtered while streaming | Load all of IMDb (hundreds of MB resident) |
| Match with **precomputed variant keys and a hash probe per token boundary**, not one regex per variation | UmlautAdaptarr runs a regex per variation per release (O(variations) each). A hash probe is O(tokens) and allocation-free (§6) | Regex per variation; fuzzy matching |
| Renaming happens **after** the cache, at response time | The cache keeps the indexer's raw page, shared by every instance. Alias changes apply at once with no cache flush, and Radarr and Sonarr (different libraries) get different renames from one entry | Rename before caching: stale renames, one entry per library |
| Expansion queries go through the **same cache, budgets and breaker** as any query | They cost the indexer's `queries_per_day`. Single-flight, stale-if-error and negative caching come for free | A second HTTP path inside the feature |
| Extra queries are **bounded and ranked**, not "every variant" (§7.2) | UmlautAdaptarr sends up to one query per spelling variant per title, sequentially. For a capped usenet indexer that is the whole day | Unbounded fan-out |
| **Rewrite mode `log` before `on`** | A wrong rename is worse than a missed release. `log` records what would change and changes nothing | Ship `on` as the only mode |
| Every source is **optional and replaceable**; a manual alias always wins and can also *block* a bad one | Source coverage differs per title (§3). The user needs the last word | Trust a single source |
| Wikidata is **opt-in** (D2) | It is the only source that sends your library's ids out, one batch per gap | On by default |

## 3. What the sources really offer (checked 2026-10-19)

| Source | Needs | Gives | Checked |
|---|---|---|---|
| **The *arr's own API** (`/api/v3/series`, `/api/v3/movie`) | nothing new: predatarr already syncs these | `tvdbId`, `tmdbId`, `imdbId`, `title`, `year`, `alternateTitles`, Radarr `originalTitle` | Fields are in the *arr schema; **whether `alternateTitles` already contains German titles is not known: probe P1** |
| **IMDb dataset `title.akas.tsv.gz`** | `https://datasets.imdbws.com/`, no key | per IMDb id: `title`, `region`, `language`, `types`, `attributes`, `isOriginalTitle` | Reachable. **518 154 103 bytes** gzip, `ETag` and `Last-Modified` present, rebuilt daily (last 2026-10-19 00:49 UTC) |
| **IMDb dataset `title.basics.tsv.gz`** | same | `primaryTitle`, `originalTitle`, `startYear`, `titleType` | **228 843 053 bytes** gzip, same headers |
| **Wikidata** SPARQL (`query.wikidata.org`) | no key; a descriptive `User-Agent` | German `label` and `altLabel`, found by IMDb id (`P345`), TheTVDB series id (`P4835`), TMDB movie id (`P4947`), TMDB TV id (`P4983`) | The four property ids were read from the live API. A batched `VALUES` query returned `Der Pate` + aliases `Mario Puzo's Der Pate`, `Es war einmal in Amerika`. `Dark`, `Dune`, `Babylon Berlin` have a German label equal to the original (no alias): that is correct data, not a miss (§5.4) |

IMDb's dataset terms allow personal, non-commercial use and forbid redistribution. predatarr downloads
it on the user's machine for the user's own library, keeps only the rows of library titles, and never
ships or serves it. This must be stated in the README (§12). TVDB and TMDB were rejected as sources:
both need a registered key, which this feature must not require.

## 4. Data model (migration `0015_titles.sql`; Unix seconds UTC; STRICT tables)

| Table | Columns (abridged) |
|---|---|
| `media_title` | `id`, `instance_id`, `kind` (`movie`/`series`), `arr_id`, `tvdb_id`, `tmdb_id`, `imdb_id` (digits, no `tt`), `title` (as the *arr has it: the **expected** title), `year`, `original_title`, `original_lang`, `synced_at`. Unique `(instance_id, kind, arr_id)`. Filled by the existing library sync, no extra *arr call |
| `title_alias` | `id`, `media_id`, `lang` (`de`), `region` (`DE`/`AT`/`CH`/NULL), `title`, `source` (`arr`/`imdb`/`wikidata`/`manual`), `role` (`official`/`alternative`/`original`), `blocked` (0/1), `rank`, `fetched_at`, `season_bound` (0/1, migration `0118`: the *arr lists the title for one season only, §6.5). Unique `(media_id, lower(title), source)` |
| `title_source_state` | `source` PK, `etag`, `last_modified`, `last_pass_at`, `last_ok_at`, `status`, `last_error`, `rows_kept` |
| `title_gap` | `media_id`, `source`, `checked_at`, `result` (`none`/`error`). Negative cache: an item with no German title is not asked again for 30 days (7 days after an error) |
| `title_stat` | `(instance_id, indexer_id, day)` PK: `expanded` (searches expanded), `extra_queries`, `renamed`, `would_rename` (log mode), `ambiguous` (skipped). Same flush rule as `indexer_usage` |

Per-instance settings (in `settings_json`, SPEC §7.3): `titles.enabled` (default **false**, so an
upgrade changes nothing), `titles.languages` (default `["en"]`), `titles.expand` (bool, default true),
`titles.rewrite` (`off`/`log`/`on`, default `log` once enabled), `titles.max_extra_queries` (0–6, default 3),
`titles.sources` (`arr`, `imdb`, `wikidata`; default `arr`, `imdb`). Per link (`indexer_link`): `titles_expand`
(default true) so a tightly capped indexer can opt out of expansion and still get renames.

Aliases are data; the **match keys are derived** at index build time, so a better normaliser never needs
a migration. The backup (SPEC §7.5) carries manual aliases and blocks, never fetched ones.

## 5. Sources and refresh (background only; `src/titles/sources/`)

### 5.1 Library sync (always on)

The sync that already reads every series and movie also stores their ids, `title`, `year`,
`originalTitle`/`originalLanguage` and `alternateTitles` into `media_title` and `title_alias` (`source=arr`).
`Series` and `Movie` in `src/arr/models.rs` gain these fields with `#[serde(default)]` and the same
`valid()` bounds as the rest (title ≤ the existing `ok_str` limit, ≤ 64 alternates, no control characters).
Costs nothing extra: same requests, same cycle.

### 5.2 IMDb dataset pass

**One streaming pass** over `title.akas.tsv.gz` (and `title.basics.tsv.gz` for the year/original check):

1. Wanted set = the `imdb_id`s of `media_title` rows, as a `HashSet<u32>`.
2. `GET` with `If-None-Match`/`If-Modified-Since` from `title_source_state`; `304` ends the pass.
3. Stream the body through a gzip decoder on `spawn_blocking`; never write the file to disk (works with a
   `--read-only` container and a small `/data`). Memory is `O(wanted set)`, not `O(file)`.
4. Per line: cut at the first tab, parse the numeric id, **discard immediately** unless wanted; then keep rows
   with `region ∈ {DE, AT, CH}` or `language = de`, excluding `types` containing `working` or `festival`.
   `imdbDisplay` and `dvd`/`tv`/`alternative` rank above the rest.
5. Replace this source's rows for the touched items in one transaction, then rebuild the index (§6.1).

Schedule: weekly, immediately after an item with an IMDb id and no IMDb rows appears (at most once per 24 h),
inside the instance's schedule window (SPEC §5.6), at low priority (one blocking thread). The expected cost is a
download of ≈ 520 MB (the akas file alone is all that is read; `title.basics` is not used). P6 measured it: the pass is
bound by the network, not the CPU (§17). Per-pass bounds: compressed ≤ 2 GiB (4× today), decompressed ≤ 16 GiB
(zip-bomb guard), line ≤ 4 KiB (longer lines are skipped and counted), pass wall time ≤ 2 h. Failure keeps the old rows.

New dependency: `flate2` with the pure-Rust backend (no C, no `unsafe` of our own). Tried in a disposable
`--network none` container first, then pinned by `Cargo.lock` and checked by `cargo deny`.

### 5.3 Wikidata (opt-in, `titles.sources` contains `wikidata`)

For items still **without a German title** after §5.1/§5.2 and not in `title_gap` (so, mostly items added
since the last IMDb pass): one SPARQL `VALUES` batch of ≤ 50 ids per request, matching `P345`, `P4835`,
`P4947` or `P4983`, selecting `rdfs:label` and `skos:altLabel` with `lang = "de"`. One request in flight, ≥ 2 s
apart, body ≤ 1 MiB, 20 s timeout, a `User-Agent` of `predatarr/<version>` plus the optional operator contact
(`PREDATARR_CONTACT`) as Wikimedia's policy asks. HTTP 429/503 honour `Retry-After`. An empty result writes a
`title_gap` row. The ids sent are public catalogue ids of titles in your library: this is the one place library
content leaves the host, which is why it is opt-in (D2) and why §12 lists the host.

### 5.4 When the German title equals the original

`Dark`, `Dune`, `Babylon Berlin` need no alias. The index still records "resolved: no alternative needed",
so the GUI does not show them as gaps and no Wikidata call is made for them. Expansion then sends the id query
and, if configured, the plain text query once (§7.2).

### 5.5 Manual aliases

`POST /api/v1/titles/{media_id}/aliases` adds an alias (`source=manual`, always ranked first);
`PUT …/aliases/{id}` with `blocked: true` suppresses any alias from any source (the generic ones: "Die",
"Das Haus", a title shared with another item). Limits: ≤ 200 chars after normalisation, ≥ 4 normalised
characters or ≥ 2 tokens, ≤ 64 aliases per item, control characters rejected. Blocks and manual aliases are the
only user-edited rows and are in the backup.

## 6. The local index and matching (`src/titles/index.rs`, `normalize.rs`, `matcher.rs`)

### 6.1 Structure

An immutable `TitleIndex`, rebuilt from SQLite after any change and **swapped atomically** (`RwLock<Arc<TitleIndex>>`:
a request clones the `Arc` once; no lock is held while matching).

```
by_id:     HashMap<(InstanceId, IdKind, u64), ItemRef>          // tvdb / tmdb / imdb → item
by_title:  HashMap<InstanceId, HashMap<Box<str>, SmallVec<[ItemRef; 1]>>>   // variant key → item(s)
max_tokens: u8                                                   // longest key, caps the probe loop
```

`ItemRef` is an index into an arena of `ItemData { expected_title, year, kind, ranked aliases, search variants }`.
Built before the listener accepts requests; empty or failed build means the feature is a no-op, never an error.

### 6.2 Variant keys (what an alias is indexed under)

For each non-blocked alias, after the normaliser (§6.3), add these keys, de-duplicated:

| Variant | Example for `Für Immer Kiosk` |
|---|---|
| as written | `für immer kiosk` |
| transliterated (`ä→ae ö→oe ü→ue ß→ss å→aa ø→oe`) | `fuer immer kiosk` |
| marks dropped (`ä→a ö→o ü→u ß→ss å→a ø→o`) | `fur immer kiosk` |
| those letters deleted (an indexer that strips everything outside ASCII; only when every word keeps a letter and six letters remain) | `fr immer kiosk` |
| without leading article (`normalize::ARTICLES`: German, English, French, Spanish, Italian, Portuguese, Dutch, Nordic) | `immer kiosk` (only when ≥ 2 tokens remain, or one long word) |
| a full stop between two letters or digits deleted, as the *arr writes the title into a text search (`normalize::searched_form`, 2026-11-12; `Title2.0` is searched as `title20` and never resolved to its item) | `title20`, `shield` for `S.H.I.E.L.D.` |
| `:` and ` - ` interchangeable (already one token break) | `star trek discovery` |
| trailing `(DE)`/`Germany` ⇄ `German` handling and a trailing year, as UmlautAdaptarr does | `good luck guys`, `avatar 2024` |

Keys are stored lower-case with single spaces. A key that maps to **more than one** library item of the same
instance is kept (`SmallVec`) and treated as ambiguous at match time (§6.5).

### 6.3 Normaliser

One function, used for aliases at build time and for release names at request time, so both sides agree:
Unicode lower-case; separators `. _ - + : , ; ! ?` and ` ` → one space; apostrophes, `'`, `’`, `` ` `` removed;
`&` → `and` (also `und`, `et`, `y`, `e`, `en`, `i`, `och`, `og`, `ja`, `ve`); accents folded to the base letter, every Latin alphabet plus Greek tonos and Cyrillic `ё`, **except** `ä ö ü ß å ø`, which are kept for the
"as written" key and folded only through the variants above. No regex; one pass over the bytes into a reusable
`String` buffer. Language is a parameter (`de` in v1): another language adds a table of folds and article
lists, not code paths.

### 6.4 Matching a release name (the hot path)

1. Normalise the release title once into tokens `t0 t1 … tn` with their byte offsets in the **original** string.
2. For `k = min(max_tokens, n) … 1`: probe `by_title[instance]` with the key `t0…t(k-1)` (the key is built
   incrementally from the same buffer; no allocation per probe). The **longest** key that hits is the match.
3. Accept only if the token after the match is a **title boundary**: a year (`19xx`/`20xx`), `Sdd`, `SddEdd`,
   a resolution (`720p 1080p 2160p 4k`), a season word of any language (`staffel saison temporada stagione …`), a known tag (`german deutsch multi dl ml dubbed bluray web hdtv …`), a language word another tag follows (`FRENCH.1080p`, but not `The.Great.French.Food.Fight`, §6.7),
   or the end. This generalises UmlautAdaptarr's "the expected title starts with the variation" guard
   (`Frieren` vs `Frieren: Beyond Journey's End`).
4. If the match is the expected title itself (any variant of it) the release is already fine: no rename.
5. **Anime-style names.** A release no title starts is matched once more behind its leading `[group]`, `(…)`,
   `{…}` and `【…】` tags (`[Group] Title - 05 [1080p]`); the tags stay in front of the renamed title. For a
   series, an episode number behind a dash also ends the title: two to four digits, optionally `v` and a digit
   (`Title - 05`, `Title_-_12v2`). The dash must stand apart from the name, so `Catch-22` and `Title 99` do not
   pass. Only in an id search for that series does the number alone do (`[Group]_Title_05_[720p]`): there the
   indexer already says whose release it is.

Complexity: at most `max_tokens` (≤ 8) hash probes per release, none per variation. Target in §10.

### 6.5 Ambiguity and false-positive rules (a skipped rename is a bug; a wrong rename is worse)

- Two items share the key: use the year (release year within ±1 of the item's `year`) or, for series, do not
  rename in an RSS result; in an **id search** the searched item wins.
- **A film's year is also read after tags** (`Der.Pate.German.AC3.1995.DVDRip`): where no year follows the
  title, the first year behind up to four quality or language tags is the release's year, and one more than a
  year off the item's is `year_mismatch`. German releases of older films put the year there, and a namesake
  from another year was renamed to the library's film. For a series this year is ignored: it may be a season's.
- **A title of one season is searched, never renamed from.** Sonarr binds some alternate titles to a season
  (`seasonNumber` or `sceneSeasonNumber` set): the name a sequel season was released under, which is often the
  name of another show too. A release found under it keeps its name, since Sonarr maps that name to the right
  season itself, and renaming it to the series title made `S01E05` of the sequel the first season's episode
  five. Such a title is no match key from any source (IMDb and Wikidata list the same names), but stays a
  search title (§7). A title Sonarr also lists for the whole series is not bound.
  IMDb and Wikidata name later seasons without marking them ("Star Voyage II" for "Star Voyage"), so a
  series title from them that is another of its titles plus a number (`II`, `2`, `Season 2`, `2nd Season`,
  `S2`, `Part 2`; 2 to 20) counts as that season's: a release is renamed from it only when it gives the
  same season (`Title.II.S02E04`), else skipped as `season_title`:
  `[Group] Star Voyage II - 04` is not episode 4 of season one. A manual alias, one Sonarr lists for the whole
  series, and a number the series' own title carries are not held back.
- **Id searches only rename to the searched item.** A result for another library item is left alone; it will be
  renamed when its own search or the RSS pass sees it.
- Kind must match the instance (Sonarr → `series`, Radarr → `movie`) and the result's category range
  (5xxx / 2xxx) must too. The category sniffing of the original tool is not needed because the instance already says.
- No rename when the matched key is shorter than 4 normalised characters or a single token on a stop list.
- **A series title with a year needs it** (`year_missing`). Sonarr's "Dark Matter (2024)" carries the year
  because another show has the name. Outside an id search for that item, a release without the year is left
  alone: renaming it to the expected title would add the year and hand a namesake's release (`Dark.Matter.S01E01`,
  `Avatar.Der.Herr.der.Elemente.S01E01` of the 2005 show) to the item. In an id search the result is for the
  item, and the year is what lets Sonarr match it.
- Never rename in `t=caps`, never touch `guid`, `link`, `size` or attributes.

### 6.6 Renaming

Replace the matched prefix of the **original** string (offsets from step 1) by the item's expected title, joined
with the separator the release used (`.`, `_`, ` `; read behind leading group tags), and keep the tags before it and the suffix byte for byte. A year the release lacks
is not invented, except the one in a series title (§6.5: only in a search for that item). The unmodified title goes into a `torznab:attr` named `predatarr_original_title` (the *arr ignores
unknown attributes) and into the GUI log. `rewrite = log` computes everything, counts `would_rename`, changes nothing.

### 6.7 Every language, not only German

German set the shape of this spec; none of the rules stop at it.

- **Order:** an instance's `titles_languages` is a preference. Aliases rank by the place of their language in that list, then by the language's region table (`src/titles/lang.rs`: home region first, `DE` `AT` `CH`, `FR` `CA`), then by source. The first title is what extra searches use first.
- **Rows per language:** the IMDb pass keeps 48 titles per item *and language*, so a heavily translated title cannot crowd a small language out.
- **Switzerland:** a `CH` row is German unless it says `fr` or `it`. `DE` and `AT` rows stay German whatever they say.
- **Language words as boundaries:** they are ordinary title words too, so one ends a title only when another tag, or nothing, follows it. German's `german deutsch dl ml` keep their older, unconditional behaviour.

## 7. Query expansion (`src/titles/plan.rs`, `src/indexers/service.rs`)

### 7.1 Which searches expand

Only `search`, `tvsearch`, `movie` with `titles.expand`, the link's `titles_expand`, and an item that resolves:
by id (`tvdbid` for Sonarr; `tmdbid` then `imdbid` for Radarr; id form as in indexer-proxy §5.2), or, when only
`q` is present (a manual text search, or an indexer whose caps list no id search), by `by_title`. **RSS is never
expanded** (no item), it is only renamed. Expansion is skipped when the upstream caps do not list `q` for the mode
and `search` has none either (the plan degrades to renaming only).

### 7.2 The plan

`plan(item, query, caps, budget) → Vec<Query>`, the first entry always the *arr's own query, unchanged:

| # | Query | When |
|---|---|---|
| 0 | the *arr's query, exactly as received | always |
| 1 | `q = first title`, `season`/`ep` kept, ids removed | the item has a title in one of the instance's languages different from `title`; the first language in `titles_languages` wins, then its home region (§6.7) |
| 2 | `q = first title, plain spelling` (`Fuer`, `Amelie`, `Nino`) | the title has `ä ö ü ß å ø` or any accent |
| 3 | `q = original/expected title` | `titles.rewrite` is not `off` and the item has any German alias (indexers often lack ids; the original tool forces this too) |
| 4 | `q = first title, marks dropped` | `ä ö ü ß å ø` title, and the budget allows more |
| 5+ | best remaining `official` alias | only when `max_extra_queries` > 4 |

**Anime searches keep their episode number** (built 2026-11-09). Sonarr searches an anime episode by
id with the absolute number as the text and no season: `t=tvsearch&tvdbid=…&q=04` (unless the
indexer's "Anime Standard Format Search" is on). Replacing `q` with a title used to drop the number,
so every extra search asked for the newest releases of the whole series and older German episodes
were never found. Such a query (id, no season or episode, `q` of 1 to 4 digits) now gets, per
title, the season/episode form when the library knows which episode the number is (`q = title`,
`season`/`ep` set, or `title S01E04` on plain search: German releases mostly use it), then the
absolute form (`q = title 04`). Sonarr's `absoluteEpisodeNumber` is synced into
`item.absolute_episode` (migration `0112`) for this; with no single episode of that number in the
series only the absolute form is sent. Both forms count against `max_extra_queries` like any other
entry, so the budget is unchanged: with the default 3, an anime search sends the first title's two
forms and the next title's first.

`max_extra_queries` (default 3) cuts the list. Queries whose normalised, indexer-token-equal text duplicates an
earlier entry are dropped (`Dune` ≡ `dune`). **Budget rule:** expansion is skipped (plan = entry 0 only) when the
indexer's remaining `queries_per_day` is below 20 % of its limit, or its breaker is open, so renaming-only
behaviour continues and RSS is never starved. A later milestone (T5) learns, per indexer, which umlaut form ever
produced a rename and stops sending the others.

### 7.3 Execution and merge

- All plan entries run concurrently through `cached()` (existing: key, single flight, stale-if-error, budget,
  breaker). `min_interval_ms` and `max_concurrent` still serialise per indexer, so latency is `max(entry)`
  when allowed and degrades to the sum only for an indexer that demands spacing. Entry 0's failure fails the
  request as today; failures of entries 1+ are ignored and logged (an expansion never makes a search worse).
- Each extra entry's cache `terms` include the item's external ids, so the hunt purge (indexer-proxy §7.5)
  deletes the expansion entries too; otherwise a hunt would be served a stale German query.
- **Merge:** concatenate in plan order, drop duplicates by `guid` (then by normalised title + size), order by
  `pub_date` descending with entry 0's items first on ties, cap at the existing 500-item page limit.
- **Paging:** an expanded answer is not paginated by `offset`: offset 0 returns the merged page, any higher
  offset returns an empty valid page (so an *arr that asks for page 2 stops). Whether the *arr accepts a first
  page larger than `limit` is probe P5; if it does not, the merged page is truncated to `limit` and the
  remainder is dropped, which the spec then treats as a limitation to report.
- Rename (§6.6) runs on the merged page, then link minting as today.

### 7.3a What the extra searches bring **[built 2026-11-04]**

An extra search costs the indexer a query, and they can be over half of all its queries, so
predatarr measures whether they pay off. Each plan entry knows the **source of its title**: `library` (the *arr's
own title of the item), or the source of the alias searched for (`arr` its alternate titles, `imdb`, `wikidata`,
`manual`); the spelling variants of the best alias count for its source. A release that only an extra search
brought (the *arr's own search and the entries before it did not return it, by the merge of §7.3) carries an
internal marker with that source, which never leaves predatarr. Per instance, indexer (the link), source and UTC day
(`title_yield`, migration `0083`) predatarr counts:

| | |
|---|---|
| `queries` | extra searches run (not the ones a cache answered; a search that ran all its entries counts each) |
| `fresh` | releases the extra searches brought that nothing earlier had |
| `sent` | of those, still there after the other-title drop and the release filter, with a link |
| `grabs` | of those, grabbed through `/dl` (the marker travels in the encrypted download link, 8 days; a retry served from the file copy does not count twice) |

Counted in memory and written with the title counters (every 2 s), kept 120 days. `GET /api/v1/titles/yield?days=1–90`
(also in the AI API) lists them by link and source, with each row's `stopped` state; the GUI shows the same on the
Language titles page.

**Switches.** `PUT /api/v1/titles/yield/settings` `{trim, min_queries, min_grabs, window_days, off_sources}`:

- `off_sources` (default none): the extra searches of those sources never run, on any link. The per-link
  `titles_expand` and the instance setting stay as they were.
- `trim` (**off by default**; so nothing changes until chosen): a source is stopped on a link when, over the last
  `window_days` (7–90, 30) days, at least `min_queries` (20–100 000, 300) extra searches ran and fewer than
  `min_grabs` (1–1 000, 1) of their releases were grabbed. It is worked out every 5 minutes and when the settings
  change. A stopped source stops running, so its numbers stop growing and age out of the window; it is tried
  again then and stopped again only if it still never pays. The marker does not tell *which* extra search a
  grab came from, only its source: two spellings of one title are one measurement.
- Grabs happen days after the search (a delay profile holds a release up to 7 days), so a window shorter than
  that undercounts.

### 7.4 Cache interplay

Raw pages stay cached per indexer and normalised query exactly as in indexer-proxy §7. A repeated expanded search
costs zero upstream queries: every plan entry is a hit. The merged and renamed page is cheap to recompute, so it is
**not** stored (one less invalidation to get wrong). If the bench (§10) shows merge + rename + XML emit above budget,
add an in-process L1 cache of `Arc<Page>` keyed by `(plan hash, index generation)`; the generation counter makes alias
changes invalidate it for free.

## 8. HTTP API (`/api/v1`, session cookie or `X-Api-Key`; writes audit-logged)

| Endpoint | Purpose |
|---|---|
| `GET /titles?instance=&q=&status=resolved\|gap\|ambiguous&limit=&offset=` | Items with their resolved German title, alias count, sources, status |
| `GET /titles/{media_id}` | One item with all aliases (source, region, role, blocked) |
| `POST /titles/{media_id}/aliases`, `PATCH/DELETE …/aliases/{id}` | Manual alias, block or unblock (§5.5) |
| `POST /titles/match` `{instance_id, release_title, [media_id]}` | **Dry run**: which item matches, the key, the rewritten name, or why it was skipped. Powers the GUI tester and the corpus tests |
| `GET /titles/sources` | State per source: last pass, rows kept, ETag age, last error, gap count. The item and resolved counts are kept until a fingerprint of `title_alias` or an instance's languages change, and while a pass runs for at most 10 s (`http::counts`) |
| `POST /titles/refresh?source=imdb\|wikidata` | Start a pass now (rate limited to one running pass) |
| `GET/PUT /instances/{id}/titles` | The settings of §4 |
| `GET /titles/stats?days=` | `title_stat` per instance and indexer: expansions, extra queries, renames, would-renames, ambiguous |
| `GET /titles/yield?instance_id=&days=1-90` | §7.3a: extra searches, new releases, sent and grabbed per link and title source |
| `PUT /titles/yield/settings` | §7.3a: `trim`, `min_queries`, `min_grabs`, `window_days`, `off_sources` |

Input rules as everywhere (SPEC §3): ids digits only, `release_title` ≤ 512 chars without control characters, alias
rules of §5.5, list limits ≤ 200. OpenAPI types regenerate for the web client (`cargo run -q --example gen_types`; the drift test applies).

### 8.1 Web GUI

A **Titles** area per instance: the source status strip (last IMDb pass, gaps, Wikidata on/off), the item table
(German title, aliases with a source chip, status filter *gap / ambiguous / resolved*), an item drawer to add or
block aliases, the **release tester** (paste a name, see the match and the rewrite), and a *log mode report*:
the last 200 would-be renames with the original name, so you can look before switching `rewrite` to `on`.
A **Title activity** card adds `/titles/stats` up per instance over 7, 30 or 90 days: searches widened, extra
queries, renames, would-be renames and releases left alone because a title is shared.

## 9. Security and hardening

- **Hosts pinned.** Exactly `datasets.imdbws.com`, `query.wikidata.org` (and `www.wikidata.org` if the entity
  endpoint is used). TLS verification on; a redirect to any other host is refused; the existing outbound client
  rules and DNS/IP checks of indexer-proxy §9 apply (no link-local or private targets).
- **Untrusted input everywhere.** Dataset lines, Wikidata JSON, *arr titles and release names are untrusted.
  TSV parsing is byte-bounded (§5.2), JSON is size-capped and typed, aliases pass §5.5 validation before they
  are stored or indexed, nothing is interpolated into SQL (parameterised `sqlx`), the SPARQL `VALUES` list is built
  only from validated digit/`tt` ids. No regex over release names (no ReDoS), no `eval`, no subprocess.
- **Output.** Renamed titles are written by the existing XML emitter (escaped). The suffix is the indexer's own
  text and was already passed through before this feature.
- **Privacy.** Default sources send nothing about your library (the IMDb dataset is one bulk file). Wikidata, when
  on, sends public catalogue ids of unresolved items only. No telemetry, no title ever goes to an indexer except as
  the search text the user's own configuration asks for (a German title is sent to the indexers you already query).
- **Failure isolation.** A source failure never fails a search. A panic-free matcher: all indexing is checked, and
  the index swap is the only shared mutation. Logs never contain API keys (existing rule) and carry item ids, not
  library titles, at `info`.
- **Container.** No new volume, no new port, no download written to disk; `--read-only`, `--cap-drop ALL`,
  `no-new-privileges`, non-root stay valid. One new egress allowlist (§12).

## 10. Performance (budgets are test gates; `tests/bench.rs`)

The dominant cost is upstream latency, so the first rule is *send fewer, better queries* (§7.2, T5). The local
work must be negligible next to it.

| Operation | Budget |
|---|---|
| Resolve an *arr id to an item (`by_id`) | < 1 µs |
| Match one release name (§6.4), 10 000 library items, 20 aliases each | p99 < 10 µs |
| Plan + merge + rename for a 5-entry expansion of 100 releases per entry | p99 < 3 ms |
| Rename-only pass on a 100-release RSS page | p99 < 1 ms |
| Cache hit of an expanded search, 100 concurrent clients (the existing bench) | p99 stays inside the existing 20 ms budget; regression ≤ 2 ms against the same bench without the feature |
| Index build, 10 000 items, 20 aliases each | < 2 s, off the request path; swap < 1 ms |
| Index memory | ≤ 64 MiB at 10 000 items × 20 aliases; above that the lowest-ranked aliases are dropped, never the match |
| IMDb pass | CPU negligible next to the download (§17), memory flat (`O(library)`: 33 MiB peak) |
| Wikidata | ≤ 1 request per 2 s, ≤ 50 ids each |
| Startup | index loaded before listening; no network |

Implementation rules that make these true: one normalised buffer reused per request; keys hashed in place; a
single `Arc` clone per request; `SmallVec` for the common single-item key; no per-release regex; the index built
off-thread and swapped; the gzip pass on a blocking thread so the runtime stays responsive.

## 11. Tests (all in containers, SPEC §11)

| Where | What |
|---|---|
| `src/titles/normalize.rs` unit | table-driven folds (`ä ö ü ß`, accents, apostrophes, `&`, articles, `Germany`/`(DE)`), idempotent, no allocation growth |
| `src/titles/matcher.rs` unit + **corpus** (`tests/fixtures/titles/`) | ≥ 200 hand-written German release names with expected result; a **negative corpus** (≥ 100 near-misses: prefix-of-another-title, `Frieren`, remakes, sequels, generic one-word titles) where the false-rename count must be **0**; ambiguity (two items one key); year disambiguation; id search renames only the searched item |
| `src/titles/sources/imdb.rs` unit | akas/basics fixture of ~50 lines: region/language filter, `working`/`festival` excluded, wanted-set filter, over-long and malformed lines skipped, decompression-bomb cap, truncated gzip keeps old rows |
| `tests/titles_sources.rs` (wiremock) | IMDb pass with `304`, `ETag` update, redirect off-host refused, failure keeps old data; Wikidata batch, `429` + `Retry-After`, empty result writes a gap, oversize body rejected |
| `tests/titles_proxy.rs` (wiremock indexer) | an id search expands to the planned queries (counted at the mock); the second identical search makes **zero** upstream calls; entry 0 failing fails the request, entry 1 failing does not; budget < 20 % skips expansion; merge dedupes by `guid`; renamed page keeps `guid`/`link`/`size`; `rewrite=log` changes nothing but counts; hunt purge removes the expansion entries; RSS is renamed but never expanded; paging at `offset > 0` is empty |
| `tests/titles_api.rs` | auth, validation, manual alias, block, dry-run endpoint, backup carries manual aliases and blocks only, instance isolation |
| `tests/bench.rs` additions | every row of §10 |
| `tests/e2e_titles.rs` (real Sonarr and Radarr, a mock indexer that returns only German-named releases and ignores ids, `compose.test.yaml`) | the *arr's interactive search finds and **accepts** the release through predatarr; without the feature it finds nothing |
| web tests | Titles page, tester, alias block, log-mode report |

New dependency `flate2` is tried in a disposable `--network none` container first.

## 12. Documentation and egress

README gains a short section and two rows in the egress table:

| Host | Used for |
|---|---|
| `datasets.imdbws.com` | IMDb title dataset (weekly stream; personal, non-commercial use) |
| `query.wikidata.org` | German titles for items the IMDb data lacks (only if enabled) |

SPEC.md's feature table gets a row pointing here.

## 13. Not doing (and why)

| Not doing | Why |
|---|---|
| Fuzzy / edit-distance matching | Cannot be made safe against wrong renames; the variants of §6.2 cover the real German spellings |
| Rewriting `guid`, `link` or the NZB/torrent | Out of scope and unsafe; only the visible title changes |
| Release-group "bad naming" fixes (missing `GERMAN` tag, `HEVC`→`x265`) | Unfinished upstream, group-specific; a separate small spec if wanted |
| Lidarr/Readarr | Different matching problem (author + title); the *arr set predatarr supports is Radarr and Sonarr |
| Writing aliases into the *arr | Neither exposes an API for custom alternate titles; renaming at the proxy is the only lever |
| Mirroring or serving the IMDb dataset | The license forbids redistribution |
| Anime absolute numbering | The title prefix is renamed, the numbering part of the name is untouched |

## 14. Probes to run before code (new `docs/specs/language-titles-probe/`, results written into this spec as §17)

| # | Question | How |
|---|---|---|
| P1 | Do real Sonarr 4 and Radarr 6 `alternateTitles` already contain German titles for a sample? Which id fields are filled (`imdbId` on series, `originalTitle`, translations)? | Read-only `GET` of your own library through the API, in a container; no change to the *arr |
| P2 | **Coverage:** for your actual library, the share of items with a German title from (a) the *arr, (b) IMDb akas, (c) Wikidata, and the union | Script in a container: stream akas once, one Wikidata batch; output a table and the gap list |
| P3 | Which spelling an indexer needs: `Für`, `Fuer`, `Fur`, per your real indexers | A few `t=search` calls per indexer for known umlaut titles; sets the order in §7.2 |
| P4 | Does an *arr import a download whose release title was renamed, for **usenet** (the *arr uploads the NZB under the renamed name) and **torrent** (the torrent keeps its own name)? | Real Sonarr/Radarr with SABnzbd and qBittorrent in `compose.test.yaml`; if torrents fail, renaming is offered for usenet only |
| P5 | Does the *arr accept a first page with more than `limit` items, and an empty page 2? | Mock indexer behind predatarr in the e2e stack |
| P6 | Real time, CPU and memory of the IMDb pass, and the dataset sizes at the day of the test | `docker stats` around one pass; sets the caps in §5.2 |
| P7 | Wikidata: latency of a 50-id `VALUES` batch and the `User-Agent`/rate rules in force | One batch and the policy page |

## 15. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | Default `rewrite` after enabling: `log` or `on`? | `log`. Switch to `on` after reading the report once |
| D2 | Wikidata on by default? It sends the public ids of **unresolved** items to Wikimedia | Off by default; the GUI shows the gap count and a one-click enable. Default-on only if P2 shows the IMDb data leaves many gaps |
| D3 | Renaming for torrents if P4 shows the import breaks | Usenet only until a fix exists; the setting is per instance and the tester warns |
| D4 | Extra-query default (3) | Ship 3; revisit after T5 with real per-indexer hit data |
| D5 | L1 `Arc<Page>` cache in front of SQLite for all hits, not only expanded ones | Decide from the bench; it is independent of this feature |
| D6 | Languages beyond German | Any of the ~50 languages in `src/titles/lang.rs::LANGUAGES` (instance setting `titles_languages`, ISO 639-1 codes, default `["en"]`, at least one; `GET /api/v1/titles/languages` lists them for the GUI's searchable picker). IMDb rows carry their language, or are judged by region when they have none (a multilingual region such as BE or IN counts for no language); the IMDb pass keeps only the languages some instance asks for, and the set is part of its `wanted_hash`, so a change downloads again. Wikidata is asked for the same languages. *arr alternates, which have none, are judged by script (a non-Latin script counts when a chosen language is written in it), and Latin ones are kept only while a Latin language is chosen and no IMDb or Wikidata data exists for the item. The Titles page counts, ranks and classifies (`resolved`/`gap`) an item by the same filtered titles its dialog lists. Folds for other languages are still not built (the normaliser folds accents to the base letter) |

## 16. Milestones

| | Delivers | Exit criterion |
|---|---|---|
| T0 **[partly done]** | Probes P1–P7; results become §17 of this spec | P5, P6, P7 done; P1–P4 need your libraries and a download client (§17) |
| T1 **[built]** | Migration, `media_title`/`title_alias`, library-sync fields, normaliser, index, matcher, `POST /titles/match` | Corpus and negative corpus pass; match p99 < 10 µs |
| T2 **[built]** | Renaming in the proxy (`log`/`on`), settings, stats, GUI tester and log report | `tests/titles_proxy.rs` rename cases; e2e finds and accepts a German-named release |
| T3 **[built]** | IMDb pass, state and gaps, manual aliases and blocks, backup | Source tests pass; P6 caps applied |
| T4 **[built]** | Query expansion, merge, purge integration, budget rule | Expansion tests pass; the repeat search makes zero upstream calls |
| T5 **[partly built]** | Per-indexer learning of the productive spelling (not built); optional Wikidata and the L1 cache (built) | Fewer extra queries at equal recall on the coverage set |

## 17. Measured and probed (2026-10-20)

### 17.1 Performance (§10), release build, `tests/bench_titles.rs` and `tests/bench.rs`

| Operation | Budget | Measured |
|---|---|---|
| Resolve an *arr id | < 1 µs | one `HashMap` probe (not separately timed) |
| Match one release name, 10 000 items × 20 aliases (408 000 keys) | p99 < 10 µs | **p99 1.3 µs** |
| Rename a page of 100 releases | p99 < 1 ms | **p99 79 µs** |
| Index build, same library | < 2 s | **0.62 s**, off the request path |
| Cache hit, 100 clients, 100 000 cached entries | p99 < 20 ms | **60 µs** (12.4 ms before the in-memory copy, §7.4) |
| The same hit with language titles on, 10 000 items, 3 text searches per search | +2 ms | **85 µs** (the first version, without the in-memory copy, was +9 ms) |
| IMDb pass memory | `O(library)` | **33 MiB** peak with the real dataset |

The in-memory copy of decoded cache answers (§7.4) is what made the expanded hit cheap: an expanded search reads
several cache entries, and each was a SQLite read plus a JSON decode. It helps every hit, with or without this feature.

### 17.2 Probes (§14)

| # | Result |
|---|---|
| P5 | **Radarr 6.4.4 accepts a first page larger than `limit`.** The e2e (`tests/e2e_titles.rs`) returned 101 releases for a 100-item page 0 (the *arr's id search plus the German text search), Radarr listed them all and asked for the next page, which predatarr answers from the base search alone |
| P6 | The real `title.akas.tsv.gz` (518 MB, 2026-10-19): a pass over 8 library items took **1029 s, almost all waiting for the download (CPU about 2 %)**, memory 33 MiB. So the pass is limited by the network; the timeout was raised from 30 min to 2 h. German-region rows found for the sample: *The Godfather* → "Der Pate" (region AT; there is no DE row), *Money Heist* → "Haus des Geldes", *Once Upon a Time in America* → "Es war einmal in Amerika" (AT), *Das Boot* → "Das Boot - Director's Cut". *Dark*, *Babylon Berlin*, *Dune* and *Game of Thrones* have a German title equal to the original, so no alias is needed. Original-language titles (`La casa de papel`, `C'era una volta in America`) arrive as role `original` |
| P7 | Wikidata answered a 5-id `VALUES` query with the German label and aliases (spec §3); the property ids are the ones in §5.3. Request latency was not measured; one request every 2 s is the pace the pass keeps The policy asks for a contact in the User-Agent: `PREDATARR_CONTACT` |
| P4 (partly) | In the e2e, Radarr **maps the renamed release to the movie** (`mappedMovieId`, `movieTitles: ["The Matrix"]`), parses German as a language and the quality as Bluray-1080p, and its only rejections are about the movie's existing file. A real grab and import needs a download client and was **not** run. Usenet should work (the *arr uploads the NZB under the renamed title); torrents keep their own internal name, which is why the rename defaults to `log` and is a per-instance switch (D3) |
| P1, P2, P3 | Need your libraries and indexers. P2 (coverage) is what the Titles page now shows per instance (items with an alternative title versus gaps) once a pass has run; P3 (which umlaut spelling an indexer needs) is what the three spellings in §7.2 are for, and what T5 would learn |

### 17.3 Behaviour worth knowing

- The proxy's per-indexer daily query limit is respected by the extra searches: below 20 % of the day left, the
  search is sent alone (tested in `tests/titles_proxy.rs`).
- `rewrite = log` fills the report on the Titles page; switching to `on` takes effect at the next search (the index
  is rebuilt within about two seconds of a settings change).
- A fetched title that matches wrongly is blocked, not deleted, so the next refresh cannot bring it back.
