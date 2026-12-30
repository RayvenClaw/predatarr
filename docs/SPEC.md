# predatarr — specification

Status: implemented. What a section leaves open, it says.

predatarr finds Radarr movies and Sonarr episodes whose file is missing or misses a
**target**: audio language, subtitle language, quality. It triggers throttled searches in the
*arr and checks that the new file actually fixes the problem. It replaces Huntarr.

- **Why another tool:** Huntarr searched for missing and cutoff-unmet items only and knew nothing
  about language. predatarr judges language, and it treats the *arr API keys it holds as secrets
  that no answer, log or export may contain (§8).
- **Stack:** Rust backend (axum, tokio, SQLite) serving a React + TypeScript web GUI. It ships as
  one hardened container.

## 1. Scope

| | v1 | Later | Never |
|---|---|---|---|
| Apps | Radarr ≥ 5, Sonarr ≥ 4 (API v3) | Lidarr, Readarr, Chaptarr, Whisparr 2 and 3: missing items and quality ([feature spec](specs/more-apps.md)) | — |
| Detect | missing, quality, audio language, subtitle language | per-track forced/commentary flags via ffprobe ("deep probe") | — |
| Fix | *arr search commands, *arr rescan, release check (§6.4), Bazarr subtitle download ([feature spec](specs/bazarr.md)), sending one release the user picked to a download client or an *arr's release push, opt-in and off by default (§6.3, [feature spec](specs/nzb-library.md#sending-a-release-on)) | webhook-triggered re-evaluation ([feature spec](specs/arr-webhook.md)) | predatarr choosing and grabbing releases on its own (§6.3) |
| Auth | local users (admins, and viewers who only watch, §8.1.2), optional TOTP with recovery codes, passkeys (WebAuthn), reverse-proxy header, API keys | finer roles | "no auth" or "local network bypass" mode |
| Ops | Web GUI, SSE live updates, JSON logs, History charts (§7.9), quiet hours (§5.6), scheduled database snapshots (§7.5), outbound proxies (§7.11), notifications by ntfy, webhook or email ([feature spec](specs/notifications.md)), media servers told to refresh a replaced title ([feature spec](specs/media-servers.md)), shareable target presets ([feature spec](specs/target-presets.md)), a compliance trend ([feature spec](specs/compliance-trend.md)), a configuration file that rebuilds a fresh install from typed keys ([feature spec](specs/config-transfer.md)), an optional check for new versions and a "What's new" window ([feature spec](specs/updates.md)) | Prometheus `/metrics` | — |
| Queue | import verifiably better stuck downloads, remove failed/stalled ones ([feature spec](specs/queue-automation.md)) | — | removing library files, blocklist management, speed limits |
| Discover | — | upcoming anime, series and movies → Sonarr and Radarr ([anime](specs/anime-discovery.md), [series and movies](specs/discovery-catalogs.md)) | auto-adding by title match |
| Indexers | — | index sync, Torznab/Newznab proxy and query cache, to replace Prowlarr ([feature spec, proposed](specs/indexer-proxy.md)) | Cardigann scraping engine (undecided, spec §14 D1) |
| Titles | — | local German title lookup from the *arr, the IMDb dataset and Wikidata; query expansion and release renaming in the indexer proxy, no third-party service ([feature spec](specs/language-titles.md)) | fuzzy matching, writing aliases into the *arr |
| *arr settings | — | webhook, language custom formats, extra-file import, delay profiles, health ([umbrella spec](specs/arr-settings.md)) | quality definitions, naming, release profiles, writes to items |
| Filter | — | drop releases an instance's quality profile and custom formats would reject before the proxy answers; one-sided, never removes what the *arr could grab ([feature spec, draft](specs/release-filter.md)) | ranking or choosing releases (§6.3) |

### Huntarr parity

| Huntarr concept | predatarr |
|---|---|
| Missing items per cycle | `batch_missing` |
| Upgrade (cutoff unmet) items per cycle | `batch_upgrade`, which covers quality, audio and subtitle findings |
| Sleep between cycles | `cycle_interval` |
| Hourly API cap | `hourly_search_cap` plus `daily_search_cap` |
| Download queue size check | `max_queue` |
| State reset interval (default 168 h) | per-item `item_cooldown`, `max_attempts`, `exhausted_retry_after` |
| Skip future releases, monitored only | `skip_unreleased`, `monitored_only` |
| Random / ordered selection | `order` |
| Settings import | **No.** |

## 2. Glossary

| Term | Meaning |
|---|---|
| Instance | One configured Radarr, Sonarr, Lidarr, Readarr, Chaptarr or Whisparr server. |
| Item | One movie (Radarr) or one episode (Sonarr). A multi-episode file yields one item per episode, all sharing one file. For the other apps an album, a book or a scene ([more-apps](specs/more-apps.md) §3). |
| Target | A predatarr rule set: acceptable audio/subtitle combinations plus quality rules. Not the *arr's *quality profile*. |
| Finding | The result of evaluating an item against its target: status, violation kinds, evaluation trace. |
| Violation kind | `missing`, `quality`, `audio`, `subtitle`. An item can carry several. |
| Hunt | One search command sent to an *arr for one or more items, tracked until it resolves. |
| Search unit | Budget unit: 1 movie in `MoviesSearch`, 1 episode in `EpisodeSearch`, 1 `SeasonSearch`, 1 album or book in `AlbumSearch` and `BookSearch`. |
| Fixability | Whether the item's *arr quality profile would accept a release that fixes the finding (§6.2). |

## 3. *arr data sources

All requests send the key in the `X-Api-Key` header, never in `?apikey=`, so URLs are always safe
to log. Redirects are not followed. The table is for Radarr and Sonarr; what the other apps are asked is in
[more-apps](specs/more-apps.md).

| Purpose | Radarr | Sonarr |
|---|---|---|
| Version check | `GET /api/v3/system/status` | same |
| Library | `GET /api/v3/movie` (one call; embeds `movieFile` incl. `mediaInfo`) | `GET /api/v3/series`, then per series `GET /api/v3/episode?seriesId=` and `GET /api/v3/episodefile?seriesId=` |
| Single item refresh | `GET /api/v3/movie/{id}` | `GET /api/v3/episodefile?seriesId=` |
| External subtitles | `GET /api/v3/extrafile?movieId=` (per movie, lazy, §5.1) | `GET /api/v3/filesystem?path=<episode folder>/&includeFiles=true` (Sonarr 4 has no extra-file API; see §3.1). The path ends in the separator of the system Sonarr runs on, `\` on Windows |
| Incremental changes | `GET /api/v3/history/since?date=` | same |
| Languages (id ↔ name) | `GET /api/v3/language` | same |
| Quality profiles, custom formats | `GET /api/v3/qualityprofile`, `GET /api/v3/customformat` | same |
| Tags | `GET /api/v3/tag` | same |
| Extra-file import and analysis settings | `GET /api/v3/config/mediamanagement` (`importExtraFiles`, `extraFileExtensions`, `enableMediaInfo`, `rescanAfterRefresh`) | same |
| Queue gate | `GET /api/v3/queue/status` (`totalCount`) | same |
| Search | `POST /api/v3/command` `{"name":"MoviesSearch","movieIds":[…]}` | `{"name":"EpisodeSearch","episodeIds":[…]}`, `{"name":"SeasonSearch","seriesId":…,"seasonNumber":…}` |
| Rescan (refresh mediaInfo) | `{"name":"RescanMovie","movieId":…}` | `{"name":"RescanSeries","seriesId":…}` |
| Command status | `GET /api/v3/command/{id}` | same |

### 3.1 Language evidence per file

| Dimension | Source field | Format | Notes |
|---|---|---|---|
| Audio (primary) | `mediaInfo.audioLanguages` | `/`-joined stream `language` tags, e.g. `ger/eng`; empty tags dropped | The *arr does not normalize these. They can be 639-1, 639-2/B, 639-2/T, `und`, or garbage. |
| Audio (fallback) | file `languages[]` (`{id,name}`) | Parsed from the release name (`German.DL` → German, English) | Used only when every audio tag is undetermined, and never under `undetermined_audio: fail` (a name is a claim, not evidence from the file). The finding is marked `inferred`. |
| Subtitles, embedded | `mediaInfo.subtitles` | `/`-joined, same as audio | No forced/SDH/default flag is exposed. Embedded tracks count as full, non-SDH. |
| Subtitles, external | extrafile `type=subtitle`: `relativePath`, `languageTags[]` | The resource has **no language field**. Language is parsed from the filename (§3.2). `languageTags` carries `forced`, `sdh`, … | Visible only if `importExtraFiles` is on and the extension is listed. Preflight warns otherwise. |
| Subtitles, external (Sonarr) | folder listing of each episode file's directory: file `name` | Names starting with the video file's stem plus `.` belong to it; language and flags are parsed from the name (§3.2). Names are parsed as strings; files are never opened. | Sees what is on disk, whether or not Sonarr imported it, so `extras_not_imported` applies to Radarr only. |
| Original language | movie / series `originalLanguage` (`{id,name}`) | *arr language name | Resolves `$original` in targets. |
| Quality | file `quality.quality` (`name`, `resolution`, `source`), `customFormatScore`, `qualityCutoffNotMet` | — | `qualityCutoffNotMet` is the *arr's own verdict. |

### 3.2 Normalization (`src/lang.rs`)

- Canonical form: ISO 639-3 / 639-2/T lowercase three-letter code (`deu`, `eng`, `jpn`).
- Accepted inputs, case-insensitive: 639-1 (`de`), 639-2/B (`ger`), 639-2/T (`deu`), *arr
  language names (`German`), and BCP-47 with region (`de-AT`). The region is dropped.
- A fixed alias table maps the 20 codes where 639-2/B ≠ /T (`ger→deu`, `fre→fra`, `chi→zho`,
  `cze→ces`, `dut→nld`, `gre→ell`, `per→fas`, `rum→ron`, `slo→slk`, `arm→hye`, `baq→eus`,
  `bur→mya`, `geo→kat`, `ice→isl`, `mac→mkd`, `mao→mri`, `may→msa`, `alb→sqi`, `tib→bod`,
  `wel→cym`).
- **Undetermined:** `und`, `unk`, `mul`, `mis`, empty, *arr `Unknown`, and anything unmapped. The
  raw value is kept for the UI.
- `zxx` (no linguistic content) is ignored entirely.
- External subtitle filename: `<video-stem>.<seg>[.<seg>…].<ext>`, with
  `ext ∈ {srt, ass, ssa, sub, idx, sup, vtt}`. The first segment that normalizes to a language is
  the language. The remaining segments merge with `languageTags`.
- **Known v1 limits:**
  - Regional variants (pt-BR vs pt-PT, es-419) match as their base language.
  - Commentary audio tracks count as audio languages (the API exposes no track titles).
  - Embedded forced subtitles count as full subtitles.
  - Deep probe (later) lifts all three.

## 4. Targets

### 4.1 Schema

```json
{
  "name": "German household",
  "accept": [
    { "audio": { "any_of": ["deu"] } },
    { "audio": { "any_of": ["$original"] },
      "subtitles": { "any_of": ["deu"], "source": "any", "forced": "exclude", "sdh": "include" } }
  ],
  "quality": { "use_arr_cutoff": true, "min_resolution": null },
  "undetermined_audio": "unknown"
}
```

| Field | Values | Default |
|---|---|---|
| `accept` | 1–8 alternatives; each has `audio` and/or `subtitles` | required |
| `audio` / `subtitles` `.any_of` / `.all_of` | 1–16 language codes or `$original`; exactly one of the two keys | — |
| `subtitles.source` | `embedded`, `external`, `any` | `any` |
| `subtitles.forced` | `exclude` (forced subs don't count), `include`, `only` | `exclude` |
| `subtitles.sdh` | `include`, `exclude` | `include` |
| `quality.use_arr_cutoff` | violation iff `qualityCutoffNotMet` | `true` |
| `quality.min_resolution` | `null`, 480, 576, 720, 1080, 2160 | `null` |
| `quality.min_cf_score` | `null`, or a whole number from -1000000 to 1000000: violation `quality` iff the file's custom-format score is lower. Judged only for a file whose score the *arr reported (else `unknown`) | `null` |
| `quality.meets_cutoff_score` | violation `quality` iff the file's score is below its quality profile's `cutoffFormatScore` (ignored while that is 0), the point where the *arr stops upgrading on custom formats | `false` |
| `quality.reject_low_sources` | violation `quality` iff the *arr's quality source is `cam`, `telesync`, `telecine` or `workprint`, or its name is `DVDSCR` | `false`; a target created without it gets `true` |
| `undetermined_audio` | `unknown`, `assume_original`, `fail` | `unknown` |
| `undetermined_subtitles` | `unknown`, `fail`: what a wanted subtitle language counts as when nothing matched it and the subtitle data is unclear | `fail` for a new target; a target saved before the setting existed has no value and keeps `unknown` |
| `upgrade_until` | `null`, or 1 – number of alternatives: keep hunting until one of alternatives 1–N passes | `null` |

Assignment, per instance: one default target plus ordered `*arr tag → target` overrides. The first
matching tag wins. A tag can also map to `exclude`.

On a Sonarr instance a rule can be limited to a series type (`standard`, `daily`, `anime`, as Sonarr
sets it per series), so anime can have another target than standard series. An item takes the first
tag override that matches (one limited to a type needs the series to have it), else the default of
its series type, else the default for every type. A movie, or an episode whose type is not read yet,
has no type and only matches rules for every type. Radarr instances reject series types.

### 4.2 Evaluation (`src/rules.rs`, pure, no I/O)

Three-valued (Kleene) logic, so missing data never masquerades as a violation:

```
clause      → Pass | Fail | Unknown
alternative = AND of its clauses   (Fail if any Fail, else Unknown if any Unknown, else Pass)
accept      = OR of alternatives   (Pass if any Pass, else Unknown if any Unknown, else Fail)
```

- **Audio clause:**
  - Pass if a determined track matches.
  - Otherwise, if undetermined tracks exist (or mediaInfo is absent):
    1. Try the release-parsed fallback (not under `fail`: there only determined tracks count, so a
       release name cannot pass what the target says to fail).
    2. If that fails, apply `undetermined_audio`. `assume_original` treats `und` as the original
       language, `fail` gives Fail, `unknown` gives Unknown.
  - Otherwise Fail.
- **Subtitle clause:** Pass if any allowed source has a matching, allowed (forced/SDH) track.
  If nothing matched and the subtitle data is unclear (embedded data absent or with `und` tracks,
  an external file whose name names no language, or external subtitles not read yet), apply
  `undetermined_subtitles`: `unknown` gives Unknown, `fail` gives Fail (the violation kind then
  follows the split below, so it is `subtitle` when the audio is fine). Otherwise Fail.
- **Decided by unclear subtitle data:** when judging that unclear data as present and as missing
  gives two different statuses, neither unknown, the finding is flagged `subs_unclear` (trace
  `subtitles_unclear`). Under `unknown` these are the items that are unknown only because of
  subtitle data; under `fail`, the violations that clear data could turn ok. `GET /items/facets`
  counts them (`subs_unclear`), `GET /items?subs_unclear=true` lists them, the target preview
  counts them for the edited definition, and the Findings page and target editor show the counts.
  A rescan does not help (the *arr reports `und` as it read it); Bazarr can (docs/specs/bazarr.md
  §5): under `fail` these items are subtitle findings that `subtitle_fix = bazarr` sends to it.
- `$original` with an undetermined original language → that clause is Unknown.
- **Violation kind when `accept` = Fail:** `subtitle` if some alternative's non-subtitle clauses all
  Pass (the audio is fine and only subs are missing). Otherwise `audio`. This split decides the fix
  path (§6.1).
- **`upgrade_until` = N:** only alternatives 1–N (the *preferred* ones) decide the status and the
  violation kind. A file that passes only a later alternative is kept, but is a violation the hunt
  searches an upgrade for; the trace still shows the overall `accept` and adds `preferred`.
  Download verification (queue automation) counts reaching a preferred alternative from a fallback
  one as `preferred_alternative`, leaving the preferred ones as `loses_language`, and lets any
  alternative fill a missing file.
- **Status precedence:** `excluded` (unmonitored when `monitored_only`, unreleased, tag-excluded) >
  `ignored` > `missing` > `violation` | `unknown` | `ok`.
- **Unreleased:** Radarr `isAvailable == false`; Sonarr `airDateUtc` null or in the future.
- The trace stores, for every alternative and clause, the result plus the evidence (matched or raw
  tracks). The UI shows it as the "why".

### 4.3 Acceptance cases (unit tests, table-driven)

Target: §4.1 example. Original language is English unless stated.

| File | Expected |
|---|---|
| audio `eng`, no subs | violation `subtitle` |
| audio `ger/eng` | ok |
| audio `und`, release languages `[German]` | ok, `inferred` |
| audio `und`, release languages `[]` | unknown |
| audio `und`, release `[]`, `undetermined_audio: assume_original`, no subs | violation `subtitle` |
| audio `eng`, external `Movie.de.forced.srt` only | violation `subtitle` |
| audio `eng`, external `Movie.de.srt` | ok |
| audio `jpn` (original `jpn`), embedded subs `ger` | ok via alternative 2 (`ger→deu`) |
| audio `fre` | violation `audio` |
| no file, monitored, available | missing |
| no file, `isAvailable: false` | excluded |

### 4.4 Set per title or item

What a person decides about one title or item is stored in predatarr, never written to the *arr,
and kept across every sync.

- **Original language** (table `title_original`, migration 0076): when Sonarr or Radarr report a
  movie's or series' original language wrong or as `Unknown`, `$original` clauses come out Unknown
  or judge the wrong language. A language set for the movie or the whole series replaces the
  *arr's: the sync writes it into `item.original_lang` (what every part of predatarr reads, the
  evaluation, Bazarr's wanted languages, dubs and release checks included) while
  `item.original_lang_raw` keeps what the *arr says. Clearing it goes back to the *arr's value at
  once. `PUT /items/{id}/original-language` (the item's movie or series) and
  `PUT /library/{id}/original-language`, body `{"language": "deu"}` or `{"language": null}`;
  any code §3.2 accepts. Audited; the instance is evaluated again. Item and library detail show
  it as `original_override` next to the *arr's value (also in the AI API).
- **Waivers** (table `item_waiver`, migration 0080): what the hunt leaves alone for one item.
  - *Kinds waived for good* (`quality`, `audio`, `subtitle`: "stop hunting subtitles, keep hunting
    quality"). The evaluation takes them off the finding (`rules::waive`): a violation with nothing
    left is ok, unless a check that was not waived could not tell (then unknown); an unknown item
    that only unclear subtitle data kept open is ok when subtitles are waived. `missing` and
    excluded findings are never waived.
  - *Accept this file*: every kind waived for the current file, keyed by the *arr's file id and
    size. When the file changes (a new import, a replaced file, a delete) the sync clears it
    (`db::waivers::clear_stale`, before each evaluation) and the item is judged as any other.
    Kinds waived for good survive a new file.
  - Bazarr: when it lists none of the wanted subtitles as missing for an item whose finding only
    unclear subtitle data decides (`subs_unclear`), the engine records a subtitle waiver for the
    current file with source `bazarr`; the item turns ok, and a new file clears it.
  - Because the waiver is applied inside the evaluation, the finding itself changes: the hunt
    candidate query, the facets, counts, history and outcomes need no special case. A waiver that
    turns a violation ok is a rule change to the outcome report, not a fix. `finding.waived` holds
    the kinds taken off; items list them as `waived`. Ignore stays separate: it hides an item in any
    status, a waiver changes what counts as a problem.
  - `PUT /items/{id}/waiver` `{kinds, accept_file, note}` replaces the waiver (nothing waived
    removes it; accepting a file needs one, else 409 `no_file`); `DELETE /items/{id}/waiver`
    undoes it. Audited; the instance is evaluated again. `GET /items/{id}` shows `waiver` (also in
    the AI API).

### 4.4.1 The language of untagged audio

Some releases carry no language tag on their audio, so a German file reads as no language at all: the
finding stays open and the hunt fetches the same kind of file until it is an upgrade loop. A person can
say once, for a movie, a series or one season, which language such audio is
(`PUT /items/{id}/audio-language`, `{"language": "deu", "scope": "title" | "season"}`; `null` undoes it).

- Table `title_audio` (0130). A season's own language wins over the series'.
- It fills in only what the file does not say: a track without a usable tag, or a file on which no track
  has one. A tagged track keeps its tag, also a wrong one, and a file without mediaInfo stays unknown.
- The sync lays it over the stored evidence (`item.file_json`, the track marked `declared`), so the
  evaluation, Findings' language filters, the release filter and queue automation all judge by it, for
  files that arrive later too. Nothing is written to the *arr or the file.
- What it settles counts as a rule change in the outcomes (§7.10), not as a fix.
- In the configuration export as `audio_languages` per instance.

### 4.5 Ignoring a whole series

Ignore is per item (`item_hunt.ignored_until`, SPEC §5.4). A series can be ignored as a whole,
future episodes included, with an optional end date and a reason (table `series_ignore`,
migration 0081):

- `PUT /instances/{id}/series/{series}/ignore` `{until?, reason?}` stores the ignore and gives
  every episode of the series the same `ignored_until` and reason, flagged `series_ignored`. After
  that every sync that adds or changes episodes gives the new ones the ignore too
  (`db::series_ignore::apply`, one indexed lookup when no series is ignored). Everything that
  reads an item's ignore (status `ignored`, candidates, rescans, forecast, the timer that wakes the
  hunt when an ignore ends) therefore needs no second path.
- An episode a person ignored on its own keeps its own end date and reason while it lasts; one a
  person unignored on its own stays unignored through later syncs.
- An ignore that ran out is forgotten at the next sync; the episodes' own `ignored_until` ends it
  for them at the same moment.
- `DELETE` on the same address undoes it: the episodes it ignored are hunted again; an ignore a
  person placed on an episode stays. `GET /series-ignores` (also in the AI API) lists the ignores
  in force; an episode's detail shows `series_ignore`. All audited.

## 5. Hunt engine

One tokio task per instance runs a non-overlapping loop: **sync → evaluate → select → dispatch →
track**. Control (pause, sync now, hunt now) arrives over `mpsc`. Events go out over `broadcast`
to SSE.

### 5.1 Sync

- **Full** (on start, every `full_sync_interval`, on demand): the library endpoints in §3.
  - Sonarr per-series calls share a per-instance semaphore (`http_concurrency`).
  - Radarr extrafiles are fetched lazily: only for items whose target has a subtitle clause that
    embedded tracks don't already satisfy. They're cached for 24 h.
  - External subtitles that cannot be read this time stay as last known while the file is the same one
    (counted in the report's `extras_failed`). A new target takes unread subtitles for missing ones
    (§4.1), so one failed request would otherwise have files with their subtitle beside them hunted.
  - Rows that read as stored are not written again.
- **Incremental** (every cycle): `history/since` from the last checkpoint. Items touched by
  `grabbed`, `downloadFolderImported`, `downloadFailed`, `*FileDeleted`, `*FileRenamed` or
  `*FolderImported` are refetched.
- A record that fails validation (§8.2) is skipped and counted in the sync report. It does not
  abort the sync.
- **Shrink guard.** A full sync whose answer has fewer than half of the stored items, and at least
  20 fewer, is not applied: a failed or half-empty read must not delete the library, with its ignores
  and history. The stored library stays, the sync report says `held` (the *arr returned N items, was M),
  the instance page and the AI API's problems show it, and the answer is applied when the next sync
  returns the same count, or when a person accepts it (`POST /instances/{id}/accept-library`, "Apply
  it now"). A library that is smaller by less, or small to begin with, changes freely.
- **File-loss guard.** The same hold covers an answer in which many items that had a file come back
  without one: at least 20, and at least 5 % of the items with a file, or 500 or more (one disk of a pool
  or a mount missing). Without it every such item would turn into a `missing` hunt at once and the *arr
  would download the lot again. The answer is held like a shrunk one, the report's `held` carries
  `lost_files`, and it is applied when the next sync agrees (the same item count and the same number of
  lost files) or a person accepts it. While an answer is held, `/system/problems` lists `library_held`
  (`files` or `items`) and the notification `library_held` goes out once per held answer. A few files gone
  (a person deleted them, an upgrade in progress) change freely.
- **Setup fingerprint.** Each full sync also hashes what a search depends on: the quality profiles and
  custom formats as read, and the *arr's indexers and download clients (id, enabled flags, priority,
  protocol; names do not count). A read that fails leaves the fingerprint alone. When it differs from
  the last one, the instance remembers when (`setup_change.at`), release checks made before are out
  of date (§6.4), and the exhausted and looping items are armed again (§5.4).
- **Titles that come back.** Items store the external ids of their movie or series (TMDB, TVDB, IMDb;
  an episode has its series') and an index lets them be found. A title removed from the *arr and added
  again gets new *arr ids, so its items are new rows. Before items are deleted (a full sync, or a
  refetch that finds a movie gone) what they had built up (an ignore with its reason, a note, attempts,
  exhausted or looping state, a waiver, outcome and grab history) is kept in `item_ghost` for 30 days,
  one statement per 500 items and only for items that have something. When items are written and ghosts
  exist, each ghost is matched by one indexed lookup (external id, plus season and episode) and its
  state is written onto the new item, unless that item has hunt activity of its own. A sync costs
  nothing extra while no ghost exists. The first sync after the ids were added rewrites every item once.
- **Rescans are read back.** When a `RescanMovie` / `RescanSeries` command finishes, its movie or series is
  fetched again and re-evaluated at the next tick, so the Rescan button and the automatic rescans
  show their effect within one cycle instead of at the next full sync.

### 5.2 Select

- **Candidates:** status `violation` or `missing`, hunt toggle on for the kind, not in cooldown,
  not `exhausted` or `looping` (§5.4), not `blocked` (§6.2).
- **Order:** `least_recently_searched` (default), `random`, `newest`, `oldest`. Missing items fill
  `batch_missing`; all other kinds fill `batch_upgrade`.
- **Mostly done series first (Sonarr):** with `series_stragglers_first` (on by default), the
  episodes of a series that mostly meets its target go ahead of other upgrades, so the last
  English or Japanese episodes of an otherwise German series are fixed first. A series' progress
  is the share of its judged episodes (finding `ok` or `violation`; missing, unknown and excluded
  episodes don't count) whose finding is `ok`, in whole tenths rounded down: a series at 80 % goes
  before one at 50 %, and series in the same tenth fall through to expected gain. A fresh release
  check that found a grabbable fix (§6.4) still goes first. Radarr ignores the setting.
- **By chance of success:** see §5.2.1; it comes before the two rankings around this line.
- **Upgrades, biggest improvement first:** upgrade candidates are then ranked by expected gain,
  compared in this order: resolution steps up to the quality profile's cutoff (480 → 576 → 720 →
  1080 → 2160), then custom-format score still to gain (`cutoffFormatScore` − the file's score),
  then the number of problems (quality, audio, subtitle). `order` only breaks ties.
- **Daily upgrade limit:** at most `daily_upgrade_cap` real upgrades per sliding 24 h. A real
  upgrade is a release the *arr grabbed during one of the cycle's own searches for an item that
  already had a file, and that was imported or is still downloading (`grab.upgrade`, stored, so
  the limit survives restarts). Items that were only searched, and grabs that failed or stalled,
  don't count. Before picking, the cycle also sets aside the upgrade items an automatic search is
  still running for, since each may still grab; a season pack must fit in what is left as a whole.
  A season with more episodes to upgrade than the limit itself never could, so its episodes are
  searched one by one. Missing items and manual hunts don't count.
- **Sonarr grouping:** if ≥ `season_pack_threshold` of a season's aired, monitored episodes share
  the same violation kind, send one `SeasonSearch` instead of per-episode searches.
- **Already downloading:** each cycle reads the *arr's queue (one request) and remembers the movies and
  episodes it is downloading (`queue_item`); automatic searches leave them out, since the grab is under
  way and a search would only spend a unit. A failed or ignored queue entry does not count, a read older
  than an hour is not trusted, and a person's hunt still goes out.
- **One file, one search:** the episodes of a multi-episode file (the same *arr episode file) share one
  `EpisodeSearch` id and one search unit, whichever of them is asked about; the others ride along in the
  same hunt (and cooldown, attempts) and fit into the batch for free. Ignoring or unignoring an
  episode does the same for the other episodes of its file.
- **Release checks and packs:** a release check asks about one episode, and a single-episode search does
  not return season packs, so a verdict of nothing out there (`rejected`, `nothing_better`, `no_releases`)
  keeps a Sonarr episode out of a single search only. It still counts toward a season search, which
  carries it along. (Not verified against a real Sonarr: the interactive search's treatment of packs is
  Sonarr's code, not probed.)
- **Hunting a season or series by hand:** the Findings group rows have a "Hunt season" / "Hunt series"
  action (`POST /items/group-hunt`). It counts first (how many episodes need a fix, how many season
  searches that costs) and then queues the not-ignored violating or missing episodes as
  `queued_scope = season`: the cycle sends one `SeasonSearch` per season, one search unit each, however many
  episodes it covers. The limits and the schedule apply as for any manual hunt.

### 5.2.1 Chance of success

Which upgrades a search is likely to fix is learned from the hunt's own past (`src/hunt/chance.rs`,
`hunt_by_chance`, on by default). Ranking by gain alone spends most searches where they never work: one
target can take most of a month's searches for few of the fixes.

- **Evidence:** the outcomes of §7.10 for upgrades, open or closed in the last 180 days. Each search of
  an item is a try, each outcome a hunt fixed a success. Missing items are not ranked this way.
- **Estimate:** a season's own rate, pulled towards the rate of the rest of its series, which is pulled
  towards that of all titles with the same target and original language, which is pulled towards the
  instance's average. A movie goes by itself, then its target and language. The wider group weighs as
  much as 20 tries, or 2 per item of the narrower one, so one empty season search does not condemn a
  season. Under 200 tries or 5 fixes on the instance nothing is judged and the order is as before.
- **Order:** the estimate is compared with the average in steps of a factor of two, ahead of "mostly done
  series first" and the expected gain, which decide within a step. A grabbable fix found by a release
  check still goes first of all.
- **Long shots:** an upgrade less than half as likely as the average. They get `long_shot_share` percent
  (default 20) of the automatic searches of a sliding 24 h, at least 24 a day, and that share of each
  batch, longest waiting first, so a dub that turns up late is still found. The share matters more than
  the order: with roomy limits every item is searched as soon as its cooldown ends, whatever its rank.
  `0` never searches them, `100` sets no limit. `hunt.long_shots` (0129) counts their search units.
- Items held back are not charged an attempt and stay eligible. Releases from the RSS feed reach them
  as always, and a person's hunt ignores all of this. An item's details name its chance (`hunt.chance`).

### 5.3 Dispatch

- Skip the cycle if `queue/status.totalCount ≥ max_queue`, or if the queue still has `max_queue_gb` GiB or more to download (queue-automation §5.9).
- Skip if the hourly or daily search units are exhausted. Windows are sliding and computed from
  persisted hunt rows, so they survive restarts.
- At most **one outstanding predatarr command per instance**. The next batch waits until the
  previous one is `completed`, `failed` or `aborted`.
- **Crash-safe:**
  1. Write the hunt row as `dispatching`.
  2. `POST /command` (**never auto-retried**).
  3. Store the command id and set `dispatched`.
  - On restart, a `dispatching` row is matched against `GET /api/v3/command`. If no match is found,
    it becomes `dispatch_unknown` and its items enter cooldown, never a blind resend.
- Items whose finding is `unknown` because mediaInfo is absent get one `Rescan*` per 7 days. Sonarr
  rescans a series as a whole, so one `RescanSeries` answers for every episode of it that waits for one,
  by itself or because a person asked. A rescan costs no indexer hits but still counts as the
  outstanding command. While the *arr's "Analyse video files" is off (`enableMediaInfo: false`, §6.2
  `media_info_off`) a rescan cannot bring mediaInfo, so no automatic one is sent; one a person asks for
  still is.
- The *arr's health list can hold automatic searches back (`health_gate`, `download_client_gate`, `import_gate`;
  [arr-health](specs/arr-health.md) §4): no indexer that can search, or no download client that works.

### 5.4 Track (per item)

```
queued → dispatched → searched ─┬─ no grab within the command  → cooldown (longer each time, below)
                                └─ grabbed → imported → re-evaluate ─┬─ ok          → resolved
                                           │                         ├─ violation   → attempt+1 → cooldown
                                           │                         └─ unknown     → unverified → cooldown
                                           ├─ downloadFailed           → attempt+1 → cooldown
                                           └─ no import in import_timeout → stalled → cooldown
attempt ≥ max_attempts → exhausted   (auto-retry after exhausted_retry_after; manual reset anytime,
                                       per item or for a whole instance; re-armed when the *arr's
                                       setup changes, below)
loop_imports imports without a fix → looping   (auto-retry after loop_retry_after; manual reset anytime)
```

A `downloadFailed` followed by a new grab in the same read of the history (the *arr replaces a failed download
by itself) counts nothing: the item stays `grabbed` and follows the new download.

**Searches that find nothing wait longer.** Most searches bring nothing, and an item searched every
`item_cooldown` forever spends search units on the same empty answer. So each item counts its searches
in a row that ended without a grab (`item_hunt.empty_searches`), and the wait after such a search is
`item_cooldown` doubled once per empty search before it, at most `cooldown_max` (4 → 8 → 16 → 32 → 60
days with a 4-day cooldown and the default cap; a cap at or below `item_cooldown` means no growth).
`cooldown_growth` off makes every wait `item_cooldown` again; the count is still kept and shown. A search
the *arr did not finish (its command ended `failed`, `aborted`, `cancelled` or `orphaned`, for example
by a restart) says nothing about what is out there: it waits `item_cooldown` and is not counted. The
count goes back to 0 on evidence that something changed:

- a grab or an import of the item in the *arr's history, or its file deleted, whoever caused it;
- its finding's target or violation kinds changing, or a block (§6.2) going away: a target edit, an
  assignment, a new file evaluated differently;
- the *arr's setup changing (the re-arm of §5.1, automatic or by hand), a person's hunt or reset of the
  item, and a dub seen for its scope for the first time (dub-availability §4, which also re-arms the
  item);
- a release of the title passing the indexer proxy (a search answer or an RSS poll, cache included)
  that was published after the item was last searched and within the last 30 days. Only a release
  that surely is the title counts: the searched one by its ids or names, otherwise one the language
  titles index names as its own (so RSS needs the instance's language titles). A movie's release counts
  for the movie, a series release for the episode it names (`Name S2 - 05` for the fifth of season 2),
  or for its season when it names only that (a pack); one that names no season (an absolute anime
  number) counts for nothing, as an ongoing show would otherwise keep every old episode from waiting
  longer. The publication date stands for "first
  seen": a release cannot be seen before it is published, and a date more than an hour ahead is not
  believed. Releases the filter removed are not counted; what the *arr would make of the rest is not
  known.

The item detail (and the AI API's `/items/{id}`) shows `hunt.empty_searches` and `hunt.next_wait_secs`,
the wait after the next search if that brings nothing too, so it is clear why an item waits.

The searches of §5.4.1 are not counted either.

**Imports that cannot be judged.** A file the *arr imported but has not analysed (no mediaInfo) or
whose audio stays undetermined leaves the finding `unknown`. That is no fix: the grab is closed as
`unverified`, no attempt is counted, the outcome stays open and the item cools down as after a search.
Without mediaInfo the item's automatic rescan (§5.3) is due at once. Every tracking pass looks for
`unverified` imports whose finding a later read (the rescan, a history event, the next sync) can judge:
`ok` makes the grab `fixed`, credits the outcome that evaluation closed to the hunt and resolves the item;
`violation` or `missing` makes it `no_fix`, with the file's kinds and audio, and, while the item is still in
the cooldown the import left it in, a failed attempt that counts towards an upgrade loop like any other.

**Upgrade loops.** An import that leaves the item violating is kept with what it brought: the release
name and group from the grab event, and the violation kinds and audio languages after the import.
Once `loop_imports` of them have piled up while the finding is open (counting afresh after a retry
or a reset), the item becomes `looping`: the cycle no longer searches it until `loop_retry_after`
has passed, since another search would most likely grab the same kind of release again. The item
detail (`upgrade_loop`, also in the AI API) says what the imports have in common — what they still
lacked, the audio the files had, the group and indexer they came from — and what to look at: a
group that keeps mislabelling its releases, a custom format that does not score the language, the
profile cutoff. A manual hunt still goes out; the Outcomes report counts loops per target.

**Leaving out the group.** With `loop_block_group` on, an item that becomes `looping` also blocks the release
group most of its counted imports came from (at least two imports, and more than half of them), for that
movie or series only and for `loop_block_days` (the movie's or the series' other episodes included: a group
that mislabels one release usually does for the whole series). The proxy then drops that group's releases of
that title from every answer, searches and feeds alike, before the release filter, as the rule `blocked_group`
(indexer-proxy §5.10). The item detail says which group is left out until when, and "Allow again" lifts it; it also
ends when its days pass, and with the title leaving the library. A group is never blocked for other titles.
On by default and, since migration `0120`, for every instance that existed before (their items that were loops
already got their block then); the setting switches it off.

**Not the same release twice.** Whatever that setting says, the release an item's file came from, and
any a hunt's grab imported without a fix, is not offered to the instance again while the item still
violates its target and has a file: the proxy drops it by name from every answer, as the rule
`imported_without_fix` (indexer-proxy §5.12). The *arr would otherwise take it again as soon as it
scores the name above the file, which is what most loops are made of. It needs no
loop to begin, and not even a first wasted import when the file is that release already. The same
goes for a release whose download the queue automation removed as no upgrade (rule
`removed_no_upgrade`, 30 days): the *arr's blocklist knows a Usenet release by its upload, so the
same name came back from the next indexer. A download that held no file to import takes its name out
too when the name reads as a whole disc, or once a second download of it came as empty (rule
`removed_no_files`).

A grab or import for the item in history after `dispatched_at` is attributed to the hunt.

**Re-arming after a fix.** Nothing about an item changes when its cause is fixed in the *arr (a quality
profile edited, a custom format added, an indexer or download client added or repaired), so the instance-wide
reset covers exhausted and looping items alike, and the setup fingerprint (§5.1) tells when to offer it. With
`rearm_on_config_change` (on for instances made from now on, off for those that existed) the next full sync
after a change re-arms them by itself; otherwise the instance page shows "Re-arm N items" with the count.
Either way an audit entry (`instance_setup_changed`, counts only, no names) records it, and release checks made
before the change are out of date.

### 5.4.1 Release dates

Releases turn up in the hours after a date, when the waits of §5.4 are at their worst: a movie searched in vain
the day before its digital release waited a week or more. With `release_timing` (`src/hunt/release.rs`):

- **The date** is an episode's air date, or a movie's digital or physical release, the newest that has passed. The
  cinema date is none: what turns up then is filmed off a screen. A movie's dates come from its library browser
  row. Dates older than 30 days change nothing.
- **First search** `release_wait` after the date. Until then a missing item that was not searched since the date is held
  back, as a `cooldown` until that time. An upgrade is not held back.
- **Older waits end.** From then on, a wait left by a search from before that time ends and `empty_searches`
  goes to 0, for missing items and upgrades alike. Exhausted and looping items stay given up.
- **Quick searches.** A search of a missing item that brings nothing waits `release_retry` (never longer than
  `item_cooldown`) as long as the next one falls within `release_retry_for` of the first, and is not counted as empty. The
  search after that is counted, and the waits of §5.4 begin. A search the *arr did not finish is repeated the same way.
- **Order.** These items go before other missing ones, in at most half of `batch_missing` (at least one) while
  others wait. All limits, gates and the schedule apply.
- **Release checks** (§6.4) that found nothing do not hold an item back when they are from before the first search was
  due, or while quick searches last.
- Every cycle looks for what came out since the last full sync, whatever the setting: an episode whose air date passed
  becomes available and is judged again. Radarr decides for movies, so an unavailable one with a date (the
  cinema's included) since the last cycle is read again.

`GET /items/{id}` tells the times of a missing item as `hunt.release`.

### 5.5 Settings per instance

| Setting | Default | Range |
|---|---|---|
| `cycle_interval` | 15 min | 5 min – 24 h |
| `full_sync_interval` | 24 h | 1 h – 7 d |
| `batch_missing` / `batch_upgrade` | 5 / 5 | 0 – 100 (0 disables) |
| `hourly_search_cap` / `daily_search_cap` | 20 / 200 | 1 – 1000 / 1 – 10000 |
| `daily_upgrade_cap` | 50 | 1 – 10000 (real upgrades per 24 h, §5.2) |
| `max_queue` | 10 | 0 – 1000 (0 disables gate) |
| `max_queue_gb` | 0 | 0 – 100 000 GiB still to download in the queue (0 disables gate; queue-automation §5.9) |
| `item_cooldown` | 7 d | 1 h – 365 d |
| `cooldown_growth` | on | bool; each search in a row without a grab doubles the next wait (§5.4) |
| `cooldown_max` | 60 d | 1 d – 365 d, the longest a growing wait gets |
| `release_timing` | on | bool; time searches by release dates (§5.4.1) |
| `release_wait` | 6 h | 0 – 7 d from the release to the first search |
| `release_retry` | 2 h | 1 h – 24 h between searches while the item is still missing |
| `release_retry_for` | 1 d | 0 (one search only) – 14 d after the first search |
| `max_attempts` | 3 | 1 – 20 |
| `exhausted_retry_after` | 30 d | 0 (never) – 365 d |
| `loop_imports` | 3 | 0 (never stop) – 20 imports without a fix (§5.4) |
| `loop_retry_after` | 60 d | 0 (never) – 365 d |
| `loop_block_group` | on | bool: after a loop, the proxy leaves out the releases of its group for that title (§5.4) |
| `loop_block_days` | 30 | 1 – 365 days the group is left out |
| `import_timeout` | 48 h | 1 h – 30 d |
| `season_pack_threshold` | 0.5 | 0.1 – 1.0 |
| `hunt_missing` / `hunt_quality` / `hunt_audio` | on / on / on | bool |
| `subtitle_fix` | `report` | `report`, `search`, `bazarr` |
| `bazarr_batch` / `bazarr_daily_cap` / `bazarr_wait` | 5 / 50 / 10 min | 0 – 50 items per cycle / 1 – 1000 items per day / 1 min – 1 h |
| `monitored_only` / `skip_unreleased` | on / on | bool |
| `http_concurrency` | 4 | 1 – 16 |
| `series_stragglers_first` | on | bool; Sonarr only (§5.2) |
| `hunt_by_chance` | on | bool; upgrades by how likely a search is to fix them (§5.2.1) |
| `long_shot_share` | 20 | 0 – 100 percent of a day's automatic searches for long shots (§5.2.1) |
| `download_client_gate` | on | bool; hold automatic searches while the *arr says no download client works ([arr-health](specs/arr-health.md) §4). On because a grab with nowhere to go only burns an attempt |
| `import_gate` | off | bool; hold automatic searches while the *arr says it cannot import ([arr-health](specs/arr-health.md) §4: a root folder or mount missing or read-only, a remote path mapping that does not fit, completed download handling off). Off by default: one missing root folder of several would stop all hunting |
| `client_gate` | on | bool; hold automatic searches while the download client linked to the instance is paused or has under 1 GiB free ([queue-automation](specs/queue-automation.md) §5.10). Does nothing without a linked client: linking one is the opt-in |
| `rearm_on_config_change` | on (off for instances that existed) | bool; re-arm given-up items when the *arr's setup changes (§5.4) |
| `window_mode` | `always` | `always`, `only_within`, `never_within` (§5.6) |
| `window_start` / `window_end` | 18:00 / 23:00 | minutes after local midnight, 0 – 1439, not equal |
| `window_days` | all | weekday bitmask, bit 0 Monday, 1 – 127 |
| `window_time_zone` | empty | IANA time zone name, or empty for the offset below |
| `window_utc_offset` | 0 | minutes from UTC, -720 – 840; used without a time zone |

### 5.6 Schedule (quiet hours)

One window per instance decides when the hunt may send commands. `only_within` hunts only inside
it, `never_within` hunts only outside it (quiet hours, e.g. Plex peak time), `always` ignores it.
The window starts on the selected days at `window_start` local time and ends at `window_end`; an
end before the start runs past midnight and belongs to the day it started on (a Friday 22:00 –
06:00 window ends Saturday morning). Local time is that of `window_time_zone`, an IANA name, and
follows its daylight saving time; without one it is `window_utc_offset` from UTC, all year. The
window goes by the wall clock on the day the clocks change too.

The container has no time zone database, so the binary carries each zone's current rule
(`src/time_zones.txt`, written from tzdata by `examples/gen_time_zones.rs`). A country that changes
its rule needs a predatarr release with a newer table, and a change announced for a single year is
not known. The snapshot schedule reads local time the same way: a time that comes twice runs
once, at the first, and one the clocks skip runs an hour later.

Outside the window the cycle still syncs, follows commands already sent, records hunts and runs
queue automation; it sends no new automatic search or rescan, and a window that closes while
commands are planned drops them (the next open cycle plans again). Commands a person asked for
(hunt, rescan) go out regardless, still under the search caps. `GET /instances/{id}` reports
`hunt.schedule_open` and `hunt.schedule_changes_at`.

### 5.7 Hunt policy per target

The kind toggles and `subtitle_fix` of §5.5 are per instance. A target can set its own for the
items judged against it (`hunt` in the target definition, §4.1), so one instance hunts anime's
subtitles only through Bazarr and its movies in full:

```json
"hunt": { "hunt_missing": true, "hunt_quality": false, "hunt_audio": true, "subtitle_fix": "bazarr" }
```

- Every field is optional; an unset field uses the instance's value, so a target without `hunt`
  (all existing ones) behaves as before. A `hunt` with nothing set is stored as none.
- Applies to the automatic candidates, to the subtitle findings sent to Bazarr and to manual hunts
  of subtitle-only items (they go to Bazarr when the item's target does). The hunt still follows
  the instance's switch, schedule, batch sizes, caps and cooldowns: those are budgets of the
  instance, not of a target.
- `subtitle_fix: bazarr` on a target needs the instance's Bazarr connection (§5.5 of
  [bazarr.md](specs/bazarr.md)); without one its subtitle findings go the instance's way.
- Findings of an item are judged against one target (§4.1), so the policy follows the same tag and
  series-type assignment as the rules. The History forecast (§7.12) still reads the instance's
  toggles.

## 6. Fix strategy

### 6.1 Fix path per violation kind

| Kind | v1 action |
|---|---|
| `missing` | search |
| `quality` | search |
| `audio` | search (also fixes `quality` if both apply) |
| `subtitle` | `report` by default. `search` re-downloads the whole file, so it is opt-in. `bazarr` asks the instance's Bazarr for just the missing subtitle ([feature spec](specs/bazarr.md)). |

### 6.2 Fixability preflight

A search only helps if the *arr will grab **and import** the fixing release as an upgrade.
predatarr checks every quality profile on each sync and marks findings `blocked: <reason>` instead
of spending indexer hits:

| Reason | Condition |
|---|---|
| `upgrades_disabled` | profile `upgradeAllowed == false` |
| `profile_ignores_language` | audio/subtitle finding, and no custom format in the profile has a Language condition for the required language with score > 0 and a reachable `cutoffFormatScore` |
| `cutoff_below_target` | `quality.min_resolution` above the profile's cutoff quality |
| `extras_not_imported` | subtitle clause with `source ≠ embedded` while `importExtraFiles` is off or the extension isn't listed (warning only; doesn't block) |
| `media_info_off` | the *arr's "Analyse video files" is off (`enableMediaInfo: false`): no file gets mediaInfo, so languages stay unknown and the weekly rescan (§5.3) cannot help. A warning on the instance's preflight and on every finding left `unknown` for lack of mediaInfo; fix: turn it on in Media Management (Show Advanced) and rescan. `rescanAfterRefresh` is read too but needs no warning: predatarr's rescans are `Rescan*` commands, which read the disk whatever it says |
| `file_revision` · `propers_preferred` | the *arr prefers revisions ("Propers and Repacks" is not "Do not Prefer", `downloadPropersAndRepacks`) and a file is one (a PROPER, REPACK or v2: the *arr's `quality.revision`, kept as `revised` in the file evidence). The *arr then refuses every first release of the same quality whatever it scores (release-filter §4.3, probed in §13 P12), so another audio only gets in with a release marked the same or of a better quality. `file_revision` is a warning on each such item with an audio violation (it stays hunted: a PROPER in the wanted language may come); `propers_preferred` is the instance's warning while there are any, with their count (`held_by_revision` in the preflight report, an info line in the AI overview). Fix: "Do not Prefer" in Media Management |

A `min_cf_score` or `meets_cutoff_score` the profile's custom formats cannot reach is not blocked here:
the hunt tries until `max_attempts`, then gives up like any other item.

The Instances page shows the preflight matrix (profile × required language) with the fix for each
row.

### 6.3 Rejected: predatarr grabbing releases itself

Interactive search (`GET /release`) plus a push-grab would let predatarr pick a German release the
profile doesn't rate. The *arr then rejects the import as "not an upgrade", and the download sits
in the queue. Fixing the profile (§6.2) is the only path that holds. Release availability is shown by
a release check (§6.4), from which a person may take a release the *arr accepts.

**Exception, opt-in and off by default (2026-11-04).** predatarr still never picks a release for the
hunt. But a person who found a release in the manual search, or saved it in the NZB library, may now send
that one release on: to SABnzbd or NZBGet through their HTTP APIs, or to Sonarr or Radarr through
`POST /api/v3/release/push` ([feature spec](specs/nzb-library.md#sending-a-release-on)). Why it was a
non-goal and why it is allowed now: a person does the same by hand on the indexer's page, and the push
is their choice of one release, not an automatic one. What it costs is the rule above: a pushed release skips
the *arr's search and its choice. So it is off until the user adds a download client or switches the push on
for an instance (`allow_release_push`, default off, never switched on by a restore), the dialog says so, and
the *arr's own decision (approved, or why not) is shown, never hidden.

### 6.4 Release check: is a fix out there?

The read-only indicator §6.3 left open. From an item's details a person can ask the *arr which
releases it finds for the item (`GET /api/v3/release?movieId=` or `?episodeId=`, the interactive
search) and have predatarr judge them against the item's target. The check grabs nothing; of what it found, the person
may take the best release (below).

- **Cost.** The *arr queries its indexers for it just as for a search. A check therefore counts as
  one search unit toward the hourly and daily caps (stored as a finished hunt of command
  `ReleaseCheck`), is refused with 429 `search_cap_reached` when they are spent, and is never
  retried (a retry would repeat the indexer queries). Nothing runs on its own: predatarr never
  checks without a request, because a check costs as much as the search it would replace.
- **Judging.** Each release is judged like a finished download (`queue::verify`): its audio counts
  only through the languages in its name, its quality against the item's profile, and a release
  that cannot show is `unverifiable`, never better. The first 1000 releases are judged.
- **Verdict.** `fixable` (a release that fixes the item and that the *arr would grab), `rejected`
  (fixing releases exist, but the *arr rejects every one; the most common reasons are shown, which
  usually name the profile setting to change), `nothing_better`, `no_releases`, `unverifiable`.
  The best fixing release is shown with its indexer, quality, languages and size.
- **Running.** `POST /items/{id}/release-check` answers 202 and runs the check in the background
  (an interactive search can outlast the 30 s request limit); the item's `release_check` field
  reports `running`, the last `error` code and the last result. One check runs per instance.
  409: `nothing_to_fix`, `no_target`, `instance_paused`, `check_running`.
- **Taking it.** When the best fixing release is one the *arr itself accepts, a person can have it grabbed:
  `POST /items/{id}/release-check/take` sends the *arr the release's `guid` and `indexerId`
  (`POST /api/v3/release`), which is what its own interactive search does. That keeps the rule of §6.3: the
  profile rates the release, so its import holds, and predatarr never takes one by itself. A release the *arr
  rejects is not offered. It costs no search unit, where a search for the same item would cost one more and
  may bring another release. The *arr remembers what it found for 30 minutes, so the offer
  (`release_check.takeable_until`) ends after 29; it is kept in memory only and the guid is never shown, as it
  can be an indexer's link. The grab is stored as a finished hunt of command `ReleaseGrab`, and the item then
  goes through §5.4 like after a search. 409: `release_gone`, `already_downloading`, `instance_busy`,
  `instance_paused`, `nothing_to_fix`; 502 `release_refused` when the indexer or the download client refused.
  Probed with Radarr 5.0.3 and 7.1.2 and Sonarr 4.0.0 and 4.0.20
  ([output](specs/release-check-probe/probe-output.txt)): both fields are enough, a release it does not know
  is 404, one the indexer lost 409, no download client 500, and the grab is in the history before the answer.
- **In the hunt.** With `use_release_checks` (on by default), a result that is recent
  (`release_check_valid_for`, default 3 days) and made on the item's current file steers the
  cycle: items whose verdict is `rejected`, `nothing_better` or `no_releases` are skipped, and
  items with a `fixable` verdict are picked first, ahead of the gain ranking. Manual hunts ignore
  it. A result is also out of date once the *arr's setup changed after it was made (§5.1), whatever its age.
- **Scope.** A check of a Sonarr episode asks about that episode alone; it says nothing of a season pack,
  and the drawer says so. A futile verdict only keeps the episode out of a single-episode search (§5.2).
- **Many at once.** `POST /items/release-checks` takes up to 20 items and runs their checks one after the
  other, under the same one-check-per-instance slot. A result that is current for the item's file is not
  repeated; the batch takes no more units than the hourly and daily caps leave, and ends when the caps are
  spent, no linked indexer can answer, or the *arr cannot be reached. The rows of Findings show the
  verdict as a chip while it is current.

## 7. Backend

### 7.1 Stack

| Concern | Choice |
|---|---|
| Language | Rust stable, edition 2024, single binary crate |
| HTTP server | `axum`, with our own layers (`src/http/layers.rs`: limits, timeouts, request ids) and static files with SPA fallback (`src/http/files.rs`); in-process TLS with our own accept loop (`src/listener.rs`) over hyper and rustls. The GUI is compressed at image build time (`web/scripts/precompress.mjs`, brotli + gzip) and those copies are sent; hashed `assets/` files are `Cache-Control: public, max-age=31536000, immutable` and a missing one is a 404, everything else `no-cache` |
| Outbound | `reqwest`, `rustls-tls` only, `redirect::Policy::none()`, https-only unless the instance opts in |
| Storage | SQLite via `sqlx` (WAL, `foreign_keys=ON`, embedded migrations, offline query data committed) |
| Serialization | `serde`, `serde_json` |
| OpenAPI | `utoipa`; the frontend's types are generated from it |
| Crypto | `argon2` (argon2id), `aws-lc-rs` (TLS, digests, AES, certificates, passkeys, and the ChaCha20-Poly1305 under our XChaCha20, `src/xchacha.rs`), `subtle` |
| QR code | our own encoder (`src/qr.rs`) for the two-factor setup link; its tests compare it with the `qrcode` crate |
| Logs | `tracing` with our own subscriber (`src/logger.rs`: JSON lines) + in-memory ring buffer (10 000 entries) for the UI |

### 7.2 Layout

```
Cargo.toml  Cargo.lock  deny.toml
src/main.rs        CLI: serve | healthcheck | user add <name> | user passwd <name> | gen-key
src/config.rs      env parsing + validation (§7.4)
src/secrets.rs     key file, at-rest encryption, redacting newtypes
src/lang.rs        normalization, subtitle filename parsing
src/rules.rs       target schema + evaluator
src/arr/           client (limits, retries), radarr, sonarr, serde models
src/hunt/          worker loop, select, dispatch, track, preflight
src/http/          routes, auth middleware, DTOs, OpenAPI, SSE
src/db/            queries
migrations/
tests/             integration (wiremock) + fixtures/ (recorded, scrubbed *arr JSON)
web/               React app (§9)
Dockerfile  compose.yaml  compose.test.yaml
```

### 7.3 Storage (SQLite, `/data/predatarr.db`)

| Table | Key columns |
|---|---|
| `user` | `id`, `username` UNIQUE, `password_hash`, `created_at` |
| `session` | `token_sha256` PK, `user_id`, `created_at`, `last_seen_at`, `expires_at` |
| `api_key` | `id`, `name`, `key_sha256`, `created_at`, `last_used_at` |
| `instance` | `id`, `kind`, `name`, `base_url`, `api_key_enc`, `allow_http`, `enabled`, `settings_json`, `paused_reason`, `auth_retries`, `auth_retry_at` |
| `target` | `id`, `name`, `definition_json`, `updated_at` |
| `assignment` | `instance_id`, `position`, `arr_tag_id` (NULL = default), `series_type` (NULL = every type), `target_id` (NULL = exclude) |
| `item` | `id`, `instance_id`, `kind`, `arr_id`, `series_arr_id`, `season`, `episode`, `title`, `monitored`, `available`, `quality_profile_id`, `original_lang`, `tags_json`, `series_type`, `file_json`, `synced_at`; UNIQUE(`instance_id`,`kind`,`arr_id`) |
| `finding` | `item_id` PK, `target_id`, `status`, `kinds` (bitmask: missing 1, quality 2, audio 4, subtitle 8), `inferred`, `blocked_reason`, `trace_json`, `evaluated_at`; INDEX(`status`,`kinds`) |
| `hunt` | `id`, `instance_id`, `command`, `arr_command_id`, `item_ids_json`, `search_units`, `state`, `created_at`, `dispatched_at`, `finished_at`, `outcome` |
| `item_hunt` | `item_id` PK, `state`, `attempts`, `last_searched_at`, `cooldown_until`, `ignored_until`, `ignore_reason`, `note` |
| `bazarr` | `instance_id` PK, `base_url`, `api_key_enc`, `allow_http`, `version`, `last_error`, `last_ok_at` (one optional connection per instance) |
| `audit` | `id`, `at`, `actor`, `action`, `target`, `detail_json` (logins, user/key/instance/target changes) |
| `checkpoint` | `instance_id`, `history_since`, `last_full_sync_at` |
| `release_check` | `item_id` PK, `checked_at`, `file_id`, `verdict`, counts, `detail_json` (§6.4) |
| `item_outcome`, `grab` | when findings opened and closed, searches spent, who fixed them, and the indexer of each grab (§7.10) |

Every table is `STRICT`: a value of the wrong type is refused rather than stored as it came
(0106 rebuilt the four that were not), and `tests/db_writes.rs` checks it.

Every foreign key has an index that starts with its child columns (a partial index does not
count), so deleting a parent row never scans a child table per row; `tests/db_writes.rs` checks it.

**Free space** goes back to the filesystem: the file is `auto_vacuum = INCREMENTAL`, and every
10 min `db::reclaim` releases free pages beyond a reserve (4 MiB, or 5 % of the file) in 1 MiB
steps, so the write lock is never held long. A file from before (in `NONE` mode, where deleted rows
and replaced cache bodies only ever became free pages, which can reach more than half of the
file) is rewritten once at start with `VACUUM INTO` beside it, which needs free space for the copy
but no temporary files (the root filesystem is read-only); if that fails it is used as it is.
`tests/db_storage.rs` checks both.

**Snapshots around schema changes** (`src/db/snapshot.rs`). Before pending migrations run on an
existing database, `db::open` writes a consistent copy with `VACUUM INTO` into
`<data dir>/migration-snapshots/premigrate-<UTC stamp>-v<schema version>.db` (mode 0600; written
under a hidden name, synced, renamed) and keeps the newest `PREDATARR_MIGRATION_SNAPSHOTS` (0–20,
default 2) of them. It writes nothing for a new database or when no migration is pending, and
`0` turns it off. A snapshot that cannot be written stops the start (a migration without a copy
leaves nothing to go back to); the log line names the variable. The copy holds sessions and keys
like the live file, so it stays in the data directory and is private to the user.

**Older copies are thinner** (`snapshot::thin`). Only the newest scheduled snapshot and the newest copy
made before a migration hold the whole database. After each snapshot, and once at start, the older ones
lose `search_nzb` (with `search_nzb_info`) and `nzb_start`: NZBs a manual search kept, which an indexer
hands out again, and recorded starts, which playing makes again. They can be most
of the file. Compressing the copies was rejected: those rows are compressed and sealed already, so gzip
saves next to nothing on them. NZB library entries stay in every copy. The work is done on a second file
that takes the copy's name at the end; without free space for it twice over, the copy stays whole.

`predatarr restore <snapshot>` puts a snapshot (or a stored backup of `<data dir>/backups`) back
while predatarr is stopped. `serve` holds an advisory lock on `<data dir>/predatarr.lock` for its
whole life (a second `serve` on the same directory is refused), and `restore` refuses when it
cannot take it. It validates the file before touching anything: the SQLite header, `quick_check`,
a migration history in which every version is known to this build with the same checksum (`REWORDED`
in `src/db/mod.rs` lists the one whose comment changed before the first public release), none
failed, and none newer than this build (an older schema is fine and migrates at the next start,
with its own snapshot). Then it copies the file next to the database, moves the live file to
`predatarr.db.before-restore` (and a non-empty WAL to `predatarr.db.before-restore-wal`), drops
`-wal`/`-shm` and renames the copy into place. An earlier `.before-restore` is never overwritten:
the command refuses until it is moved. Restoring restores the data and the encryption key
must stay the same.

**Retention** (`retention_settings`, `GET, PUT /retention`, Settings → Data retention): how many
days each kind of record is kept, or `null` for forever. A job deletes older records every 5 min
and when the settings are saved. Defaults (what was fixed before): indexer request log 30 (1–365,
also at most 100,000 rows), what *arr requests got 7 (1–90, at most 3,000), daily indexer and
release filter statistics 365, finding history and closed outcomes/finished grabs 730 (30–3650),
finished hunts, finished download actions (7–3650) and the audit log forever (30–3650). Running
hunts, open actions and open outcomes are never deleted. Hourly statistics keep their fixed windows
(the pages that read them reach back no further).

### 7.4 Configuration (env; everything else is in the UI and stored in SQLite)

| Variable | Default | Rule |
|---|---|---|
| `PREDATARR_BIND` | `127.0.0.1:9797` (image sets `0.0.0.0:9797`) | socket address |
| `PREDATARR_DATA_DIR` | `/data` | must exist and be writable |
| `PREDATARR_SECRET_KEY` / `PREDATARR_SECRET_KEY_FILE` | one **required** | 64 hex chars (32 bytes), inline or in a file; not both. Refuse to start otherwise. Warn if a file is world-readable. |
| `PREDATARR_ADMIN_USER` / `PREDATARR_ADMIN_PASSWORD` or `_FILE` | `admin` / unset | Password inline or in a file, not both; read only while no user exists. Password 12–256 chars. |
| `PREDATARR_AUTH_MODE` | `local` | `local` or `proxy` |
| `PREDATARR_TRUSTED_PROXIES` | empty | CIDR list; required for `proxy`. Set it behind any TLS proxy: a request from one of these has its client read from `X-Forwarded-For` (the nearest entry that is not a listed proxy), for the login throttles and the audit log |
| `PREDATARR_PROXY_USER_HEADER` | `Remote-User` | HTTP token |
| `PREDATARR_PUBLIC_ORIGIN` | unset (falls back to `Host`) | `https://host[:port]`; its host is added to a generated certificate |
| `PREDATARR_BASE_PATH` | `/` | `^/[a-z0-9_/-]{0,64}$`; injected as `<base href>` into `index.html` |
| `PREDATARR_TLS_CERT_FILE` / `_KEY_FILE` | unset | both or neither; unset → a local CA and a server certificate are generated into `<data dir>/tls/` and reused (§8.3) |
| `PREDATARR_TLS` / `PREDATARR_TLS_HOSTS` | `auto` / unset | `off` serves plain http (behind a TLS proxy); hosts: extra names (≤16) for the generated certificates |
| `PREDATARR_EXTRA_CA_FILE` | unset | PEM bundle added to the trust store; verification never turns off |
| `PREDATARR_SECRET_KEY_PREVIOUS` / `_FILE` | unset | the key the data is sealed under while a new `PREDATARR_SECRET_KEY` is introduced; `predatarr rekey` moves the data (§8.4) |
| `PREDATARR_MIGRATION_SNAPSHOTS` | `2` | 0–20 database copies kept from before a schema change (§7.3); `0` writes none |
| `PREDATARR_LOG` / `PREDATARR_LOG_FORMAT` | `info` / `json` | comma-separated `level`, `target` or `target=level` (longest target wins; anything else logs at `info`) / `json`, `pretty` |

### 7.5 HTTP API (`/api/v1`, JSON)

Every route requires a session cookie or `X-Api-Key` unless marked *public*.

| Method & path | Notes |
|---|---|
| `POST /auth/login` *public* | Rate-limited (§8.1). Sets the session cookie. |
| `POST /auth/logout`, `GET /auth/me`, `POST /auth/password` | |
| `POST /auth/login/2fa` *public* · `GET /auth/2fa` · `POST /auth/2fa/{setup,enable,disable,recovery-codes}` | §8.1 |
| `GET, POST /proxies` · `PUT, DELETE /proxies/{id}` · `POST /proxies/test` | §7.11. The password is write-only. |
| `GET /health`, `GET /ready` | public liveness, readiness (§7.13) |
| `GET /system/status` | version, uptime, DB and disk, jobs, integrity, the last runs and how each ended (§7.13) |
| `GET /system/problems`, `POST /system/integrity`, `POST /system/jobs/{id}/run` | §7.13 |
| `GET, POST /instances` · `GET, PATCH, DELETE /instances/{id}` | `api_key` is write-only. Responses carry `api_key_set: bool`. |
| `POST /instances/{id}/test` · `/sync` `{full}` · `/pause` · `/resume` | |
| `GET /instances/{id}/preflight` · `/tags` · `GET, PUT /instances/{id}/assignments` | |
| `GET, POST /targets` · `GET, PUT, DELETE /targets/{id}` | |
| `POST /targets/preview` | Dry-run of a target definition: counts + 50 sample items. Writes nothing. |
| `GET /targets/export?ids=` · `POST /targets/import` | A preset file of targets with no id, instance or key, and taking one in, all or none ([feature spec](specs/target-presets.md)). |
| `GET /items` | Filters: `instance`, `status`, `kind`, `audio_has`, `audio_lacks`, `sub_has`, `sub_lacks`, `quality`, `target`, `hunt_state`, `blocked`, `blocked_reason` (comma list, §6.2), `q` (≤ 200 chars). `sort`. Keyset `cursor`. `limit` ≤ 500. |
| `GET /items/facets` | counts for the same filters; `blocked_reasons` counts the blocked items per reason, whatever the `blocked` filters say |
| `GET /items/{id}` | Item, file evidence, trace, fixability, hunt history, last release check |
| `POST /items/{id}/release-check` | Start a release check (§6.4). 202; 404, 409, 429 |
| `POST /items/{id}/release-check/take` | Have the *arr grab the best release the check found (§6.4). 404, 409, 502 |
| `GET /items/{id}/poster` | Proxied *arr poster. `image/{jpeg,png,webp}` only, ≤ 5 MiB, `Cache-Control: private, max-age=86400`. |
| `POST /items/actions` | `{action: hunt\|ignore\|unignore\|reset\|rescan, item_ids: [≤1000], until?, reason? (≤200)}`. Manual `hunt` still obeys the search caps. An action that changed an item sends `item.updated` for its instance; so does the instance's worker when an `until` passes. Neither an ignore, an unignore nor an `until` passing sends anything to the *arr or brings the worker's next tick forward. |
| `GET /hunts` | Filters: `instance`, `item`, `state`, `trigger` (`auto`\|`manual`), `command` (≤ 8 *arr command names), `since` (Unix s), `grabbed` (`true`: grabbed a release; `false`: recorded grabbing none). Keyset `before`, `limit` ≤ 200. |
| `GET /stats` · `GET /logs` | `/logs` and `/logs/stored` also take `target` and `skip_target`: ≤ 8 comma-separated module prefixes each, and `since` / `until` (Unix seconds; `since` included) (§7.14). |
| `GET /stats/history?days=&instance=` | Trends, 1–365 days (default 30), one entry per UTC day (§7.9). |
| `GET /stuck?instance=&cause=&q=&offset=&limit=` | Why findings stay open, by cause and title (§7.12.1). |
| `GET /collections?instance=&q=&upcoming=&sort=&offset=&limit=` | Film series with parts missing from the library ([feature spec](specs/film-series.md)). |
| `GET /library/storage?instance=&media=&quality=&target=&q=&sort=&offset=&limit=` | What fills the disks, by title, quality, target and instance ([feature spec](specs/storage.md)). |
| `GET /moments` · `GET, PATCH, DELETE /moments/{id}` · `GET, POST /stream/{id}/moments` | Spots saved in videos, each person's own ([feature spec](specs/moments.md)). |
| `GET /stats/outcomes?days=&instance=` | Time to fix, cost per fix, targets and indexers over 1–365 days (§7.10). |
| `GET /stats/compliance?days=&instance=` | The share of files meeting their target per day, per instance and target, with marks for rule changes and new versions ([feature spec](specs/compliance-trend.md)). |
| `GET, POST /media-servers` · `PUT, DELETE /media-servers/{id}` · `POST /media-servers/{id}/test` | Jellyfin, Emby and Plex servers told to look at a title again after an import ([feature spec](specs/media-servers.md)); address and key are write-only. |
| `GET /stats/forecast?instance=` | How long the backlog takes at the current limits, what holds it, what a change would do, and each target's share of the searches (§7.12). |
| `GET /events` | SSE: `item.updated`, `library.updated`, `hunt.updated`, `queue.updated`, `sync.progress`, `instance.status`, `discovery.updated`, `log`, and `ping` (`{}`): first, then every 15 s whatever else is sent, so a client can tell a dead stream from a quiet one by 45 s without any event. Sent with `X-Accel-Buffering: no`. The stream ends on shutdown and once its session or API key no longer holds (re-checked every 60 s, without extending the session). |
| `GET, PUT, DELETE /instances/{id}/bazarr` · `POST /instances/{id}/bazarr/test` | The Bazarr connection ([feature spec](specs/bazarr.md)); the key is write-only. |
| `GET, PATCH /settings` · `GET, POST, DELETE /api-keys` · `GET, DELETE /sessions` | A new API key is shown once. |
| `GET, PUT /system/updates` · `POST /system/updates/check` · `GET /system/updates/notes` · `POST /system/updates/seen` | The optional check for new versions, off by default, and what is new ([feature spec](specs/updates.md)). |
| `GET, PUT /retention` | How many days each kind of record is kept (§7.3). |
| `GET, PUT /backup/schedule` · `POST /backup/snapshots` · `GET, DELETE /backup/snapshots/{name}` | Database snapshots written into `<data dir>/backups` on a cron schedule (five fields in a time zone as in §5.6, at most hourly; `src/backup/cron.rs`) and rotated by count and/or age, never the newest; one at a time, under the same lock as the snapshot download. A run missed while down happens once after the start. |
| `GET, POST, DELETE /ai-keys` · `GET /ai/…` | Read-only keys for AI agents and the read-only API they open (own credentials, GET only). See [specs/ai-api.md](specs/ai-api.md). |
| `GET /openapi.json` | |

- **Errors:** `{"error":{"code":"instance_unreachable","message":"Could not reach the instance.","request_id":"…"}}`.
  The cause is logged under the same `request_id`.
- **Request bodies:** ≤ 64 KiB (4 MiB for `POST /backup/config`, which takes back a whole export),
  checked before routing; `Content-Type: application/json` required, DTOs use
  `#[serde(deny_unknown_fields)]`.
- **Restore** (`POST /backup/config`): every write in one transaction, on a task of its own, so a
  failure, the 30 s limit or a client that goes away never leaves half a restore. The affected
  instances are evaluated after the answer (each waits for its running sync); `item.updated` follows.

### 7.6 *arr client behaviour

| Concern | Rule |
|---|---|
| Timeouts | connect 5 s; request 30 s; library lists 300 s |
| Body caps | 512 MiB for library lists, 4 MiB otherwise. Over the cap → the request fails. |
| Retries | GET only: 3×, jittered 250 ms → 2 s, on connect error, timeout, 502/503/504. Never POST. |
| Auth failure | 401/403 → instance paused with `paused_reason=auth_failed`, plus a UI alert and the notification `instance_paused`. The key is tried again with a cheap `system/status` read 1 h after the first refusal in a row, 6 h after the second, 24 h after every later one (`auth_retries`, `auth_retry_at`, migration 0109), as indexers are (indexer-proxy §8.2). A good answer lifts the pause (`instance_back`) and a sync follows; no answer at all tries again in 1 h without taking a step. A new key or Resume clears it at once. A pause by hand (`user`) is never retried and never overwritten by a refusal |
| Unreachable | 3 hunt cycles in a row without an answer (unreachable or timeout) → the notification `instance_paused` (`unreachable`); the first good cycle after it → `instance_back`. Nothing is paused: the cycle keeps trying |
| Backoff | 5 consecutive failures → cycles slow to every 5 min until success |
| Versions | `system/status` must report the app of the chosen kind, Radarr ≥ 5 or Sonarr ≥ 4 (others: [more-apps](specs/more-apps.md) §1). Otherwise `test` fails with `unsupported_version`. |

### 7.7 Performance budgets (release gate, measured in the bench container)

| Metric | Budget |
|---|---|
| Library size handled | 50 000 movies; 500 000 episodes per instance |
| Evaluate 200 000 items | ≤ 500 ms, one core |
| `GET /items` p95, 200 000 items, `limit=100` | ≤ 50 ms |
| Idle RSS with 200 000 items | ≤ 64 MiB |
| Peak RSS during a 20 000-movie Radarr sync | ≤ 512 MiB |
| Image size | ≤ 40 MB |
| Frontend initial JS | ≤ 200 KB gzip |
| Findings table, 100 000 rows | virtualized, no dropped frames when scrolling |

Not budgeted, but measured by the same benchmark (`one_import_costs_the_same_on_a_large_library` in `tests/bench.rs`;
200 000 items with 113 333 open findings, 4 cores, two runs of each version on 2026-12-29):

| What a hunt cycle does | Before | Since | Why |
|---|---|---|---|
| Plan the cycle, p95 | 4.4 – 4.5 s | 1.0 – 1.2 s | The candidates are read as one JSON value with only the fields ranking needs, not as rows with their whole file evidence |
| Judge one import, p95 | 485 – 523 ms | 174 – 177 ms | Outcomes are compared for the judged items only, and written only where they differ |

About 150 ms of judging an import is counting the library for the history charts. After an import, a queue action or a
Bazarr search, only the items that were read again are judged, not the whole instance.

### 7.9 History

Findings exist only as their current state, so their trend is recorded as it happens:
`stats_snapshot` (migration 0008) holds one row per instance per UTC day with the dashboard's
counts (status, kind, blocked). The last snapshot of a day wins; one is written after every
evaluation (sync, target or assignment change) and every hunt cycle, and rows older than the
retention (§7.3, 730 days by default) are dropped. History starts when predatarr first ran: there is no backfill.

Hunts and queue actions are charted from their own tables, so those series reach back as far as
those rows do.

`GET /stats/history` zero-fills the range and returns per day: the counts (carried forward per
instance from its last snapshot, summed over instances; absent before an instance's first), hunts
by the day they started (count, failed, search units, upgrade items, items checked and how many no
longer violated when the hunt finished; rescans use no search units and are left out of the
checked/fixed totals), and completed queue imports and removals by the day they finished.

The History page shows the range (7, 30, 90 days, 1 year), the instance filter, four summary
tiles and four charts (findings per status, searches per day, hunt results, download queue), each
with a crosshair or per-column tooltip, keyboard stepping through days (arrow keys, Home, End) and
a table view of every value. Charts are plain SVG with the validated categorical palette; no chart
library is shipped.

### 7.10 Outcomes

What hunts achieved cannot be read from current state, so it is recorded as it happens
(migration 0009):

- `item_outcome`: one row per stretch during which an item violated its target. Evaluation opens it
  at the first sighting of a `violation` or `missing` finding and closes it at the first `ok`
  evaluation (`unknown`, `ignored` and `excluded` leave it open). It counts the searches that
  covered the item (a season search counts once per episode) and says who fixed it: `hunt` (search,
  grab and import tracked by the hunt), `queue` (an imported download), or nothing when the file
  changed some other way. The credit is given only to a fix that closed in the last 15 minutes, once.
  Time to fix is measured from the first sighting by predatarr: findings that existed before this
  was recorded start at the first evaluation after the upgrade.
- `grab`: a release the *arr grabbed for an item during a hunt, with the indexer from the *arr's
  history event (the *arr names the shared predatarr entry there; within a minute the grab is renamed
  after the indexer whose download predatarr served for it, §8.3.1 of the indexer proxy spec, matched by
  name within 15 minutes), closed as `fixed` (imported and the item then met its target), `no_fix`
  (imported, still violating), `unverified` (imported, the file could not be judged yet; settled as
  `fixed` or `no_fix` once a later read can, §5.4), `failed` or `stalled`. One pending grab per item.

Closed outcomes and finished grabs older than the retention (§7.3, 730 days by default) are dropped.

`GET /stats/outcomes?days=&instance=` (1–365 days ending now, default 30) returns:

| Field | Meaning |
|---|---|
| `summary` | findings opened and fixed in the range, fixed by hunt / queue / elsewhere, open now, search units in the range and per hunt fix |
| `time_to_fix` | fixes in the range: median and 90th percentile (nearest rank), and the median per kind (an item with several problems counts under each) |
| `targets` | per target, worst first by searches spent on findings still open: open, fixed, searches, searches on open findings, items the hunt gave up on. Counts the findings that were open at some point in the range; searches are over each finding's whole life |
| `indexers` | per indexer, grabs in the range by result and the share that fixed the item (of the grabs that ended and were judged; `unverified` ones are left out). A search goes to every indexer, so a per-indexer *search* success rate does not exist; only grabs can be attributed |

The History page shows these under the charts: four tiles, the time per kind, the targets table
and the indexers table.

### 7.11 Outbound proxies

Settings → Connections → Proxies keeps saved proxies (`proxy_server`): name, `http`, `https`, `socks5` or
`socks5h`, host, port and an optional login, or a `wireguard` or `openvpn` connection. The whole URL or config
is sealed under the instance key (AAD `proxy_server:<id>`); the password and config never come back, and an
edit keeps a password only for the same user at the same host or VPN server. Link-local, unspecified and
multicast addresses are refused, in the URL of every scheme and for every VPN server.

- **Who uses one.** An indexer names one (`indexer.proxy_id`). Usenet has one global choice
  (`stream_settings.proxy_id`): every NNTP connection, so every download to this server and every check, and the NZB fetch
  of a manual download when the indexer has no proxy of its own. It is global because a provider
  account is one identity: mixing paths would show the provider both addresses.
- **Fail closed.** A proxy that is down or cannot be read fails the connection. Nothing falls back to direct.
  A proxy in use cannot be deleted (409 `proxy_in_use`), and changing the Usenet proxy closes the running
  connections, so none keeps the old path.
- **Nothing ambient.** `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` of the environment are ignored by every outbound
  client: only a saved proxy is a route out. An indexer that has a proxy is not looked up on this host either:
  its name goes to the proxy, and for the address check on its release links it counts as public.
- **The stored key.** Over https a proxy carries a verified tunnel and cannot read an indexer's key, so
  choosing one needs no key. An indexer with `allow_http` on is another matter: a plain request, or a release
  link fetched in the clear, shows the proxy the key, so a new proxy (or `allow_http` switched on under one)
  asks for the key again. Taking a proxy away never does: that sends the key to no one new.
- **NNTP.** reqwest serves HTTP; NNTP needs its own tunnel, so `src/proxy.rs` has HTTP CONNECT (over TLS for an
  `https` proxy, verified) and SOCKS5 with RFC 1929 login. TLS to the provider runs inside the tunnel and is
  verified as on a direct connection: a proxy sees ciphertext. `socks5` resolves names here, `socks5h` at the
  proxy, where DNS should go when the point is to hide where predatarr reaches.
- **VPNs.** WireGuard (a wg-quick `.conf`) and OpenVPN (an `.ovpn` with everything inline) run inside the
  process, in user space, so the image needs no TUN device, capability or VPN binary, and only what is sent
  through one takes it. `src/vpn/` has the sessions (`boringtun` for WireGuard's Noise; the OpenVPN client is
  our own, on rustls and aws-lc-rs, as no Rust one exists), a TCP/IP stack (`smoltcp`) and a SOCKS5 port on loopback
  with a login made per tunnel. A saved VPN opens as a `socks5h` proxy on that port, so reqwest and the NNTP
  tunnels use it like any other, and the only sockets a tunnel owns are that port and the one to its server:
  when it is down there is no way out, and what is open fails. Names resolve through the tunnel, at its pushed
  or configured DNS servers, or `1.1.1.1` and `9.9.9.9` through it if it has none, never at the host's
  resolver. The VPN server's own name does resolve at the host: it must, to reach the tunnel. A tunnel connects
  on first use, retries while wanted, closes after 10 idle minutes, and ends when its proxy is changed or
  deleted. OpenVPN does tls-auth and tls-crypt, UDP and TCP, a certificate and/or login, AES-GCM and
  ChaCha20-Poly1305, the TLS exporter or the older PRF, `comp-lzo no`-style framing without compression,
  auth-token and rekeying from either side. It refuses tap, CBC-only servers (`data-ciphers` must offer an AEAD
  cipher), static keys, tls-crypt-v2, pkcs12, `fragment`, `verify-hash`, `peer-fingerprint` and a VPN behind
  another proxy. Certificates are checked as OpenVPN does: against the config's CA with `serverAuth` when the
  certificate has key purposes, and `verify-x509-name` for the name (`subject` compares its CN only), not
  against the `remote`'s host name. Scripts in a config never run, and a path in one is refused, never opened.
  WireGuard takes one `[Peer]`, and packets from outside its `AllowedIPs` are dropped. Keys of both are sealed
  like any proxy password. `docs/specs/vpn-probe/probe.sh` runs both against real servers.
- **A backup VPN.** A saved VPN may name another as its backup (`proxy_server.backup_id`, migration 0141);
  both must be VPNs, of either kind. The switch is at the first one's loopback port, so everything that uses it
  follows without knowing. A new connection takes the backup when the first one's connect failed or its session
  was lost, or when a first connect has no result after 4 s. The backup connects only when it is needed. The
  first VPN is tried again (5 to 60 s apart) while something wants it, and gets new connections back once it
  has been up for 30 s, or at once if the backup fails. Connections open on the backup finish there, so for a
  while a provider can see both exits. Those open on a VPN that is lost fail, and their callers connect again.
  With a backup a dead server is given up sooner: WireGuard after 25 s with data unanswered (its own limit is
  about 90 s of failed handshakes), OpenVPN after three of the server's pings, at least 25 s, when it pushed a
  `ping`. A server that answers with no internet behind it is the next point. A backup's own backup is
  not followed, so two VPNs may back each other; with both down, nothing gets out. A backup sees the same
  traffic, so choosing one, or changing one, is refused (409 `proxy_carries_plain_key`) in the same cases as
  moving the VPN itself. It cannot be deleted or become a plain proxy meanwhile (409 `proxy_in_use`).
  `on_backup` in the list says that traffic takes the backup now.
- **A VPN without internet** (`src/vpn/reach.rs`). New connections also take the backup when the first VPN's
  server answers but nothing beyond it does. What goes through the tunnel is the first witness: a connection
  opened to a public address, or data on one, proves the internet is there. DNS answers do not, as a VPN's own
  server gives those, and neither does anything on a private address. Only when a connection fails, or takes over
  3 s, and nothing has answered since it began, is there a check: a bare TCP handshake through the tunnel with
  `1.1.1.1:443` and `9.9.9.9:443` (their IPv6 addresses in a tunnel with IPv6 only), with no TLS and no data.
  They are the resolvers a tunnel without DNS servers asks anyway, by address so that no lookup is needed, and of
  two operators so that one's outage is not taken for the VPN's; either one answering is a pass. Two checks 5 s
  apart must fail, so new connections move after about 20 s, up to 30 s later if a check has just passed; after a
  pass there is none for 30 s. A VPN with no backup that is no backup itself is never checked, and one whose
  `AllowedIPs` leave those addresses out is trusted. The session stays up, and what is open on it is left alone.
  While the VPN is wanted it is checked every 30 s, and it gets new connections back once it has passed for 30 s;
  each time it loses the internet again within 10 minutes that doubles, up to 8 minutes. With no internet behind
  either VPN the first is used. A VPN that blocks both addresses can be taken for one without internet, but only
  when nothing else gets through it either. One whose DNS server alone fails is not noticed.
- **Test.** `POST /proxies/test` brings a VPN up first, so its failure gets a name, and leaves its backup out. It tunnels to `www.cloudflare.com` with TLS verified, reads the address the
  request came out of, then repeats it through the indexer path. That button is the only caller of that host.
- **Backups.** Database snapshots keep proxies sealed. The configuration backup holds none, like every other
  credential; a restored indexer keeps the proxy it has.
- **Migration.** 0061 keeps the old per-indexer sealed URLs in `legacy_proxy_url_enc`; at start
  `proxy::adopt_legacy` turns them into saved proxies, one per address. Until then, or if one cannot be read,
  the indexer stays unusable rather than going direct.

### 7.12 Backlog forecast

The limits of §5.5 are hard to judge from their values: what counts is how long the backlog takes
and which limit, if any, holds it. `GET /stats/forecast?instance=` (`src/hunt/forecast.rs`, pure, on
top of `src/db/forecast.rs`) answers per instance. It reads and estimates, and changes nothing.

**What waits.** Open findings (`violation`, `missing`) the cycle would search, by the same rules as
§5.2: its kind is hunted, and it is not ignored, blocked, given up, an upgrade loop or being searched
or downloaded already (a hunt under way, or in a fresh read of the *arr's queue), has no fresh
release check saying a search is futile, and its batch is not 0. Items in cooldown wait too. The
rest is listed as `held`, per reason, and never enters the estimate.

**How fast.** Every limit is turned into searches per day:

| Limit | Searches per day |
|---|---|
| `daily_search_cap` | as set |
| `hourly_search_cap` | × hours per day the schedule allows (§5.6) |
| `batch_missing`, `batch_upgrade` | × cycles per day in those hours; per lane |
| `daily_upgrade_cap` | ÷ grabs per upgrade item ÷ items per search; upgrade lane only. It counts real upgrades, not searches. 1 grab per item while fewer than 20 items were searched |
| indexers | the largest `queries_per_day` of the linked indexers, none if one has no limit: each search costs at least one query, and the hunt stops only when all are spent |
| recent pace | the busiest of the last 14 UTC days, when that is under 80 % of what the limits allow and could not have covered the backlog: something else held the searches (`max_queue`, one command at a time, a slow indexer, cooldown), so a higher limit will not help |

Missing items and upgrades are two lanes that share the search limits, missing first, as in §5.2.
Items per search is measured over 30 days: a season search covers several episodes for one unit.

**How long.** `round_days` is the time to search everything that waits once. Then:

```text
searches per fix = items searched / findings hunts fixed, last 30 days (at least 5 fixes, else unknown)
time for backlog = round + Σ (k = 1 … searches per fix − 1) max(round, wait k)
wait k           = item_cooldown, or with cooldown_growth min(item_cooldown × 2^(k−1), cooldown_max)
fixes per day    = waiting / time for backlog
net per day      = fixes per day + fixed some other way − new per day
clear_days       = waiting / net per day, when net per day > 0
```

With growing waits this is the longest the backlog takes at that rate: a new release that sets an item's
count back (§5.4) only shortens it. `cooldown_max_secs` reports the cap (`null` without growth).

New findings per day is the median of the observed days, so a first sync or a target edit that
opens thousands at once does not count as a daily rate. `trend` is `clear` (nothing waits),
`shrinking`, `growing` (new findings outrun fixes), `unknown` (too few fixes to tell) or `off`
(hunting off, or nothing can be searched).

`limited_by` names what holds the round: the limit whose removal shortens it most, or `cooldown`
when a round ends before its first items may be searched again, in which case no search limit helps.

**What a change would do.** `scenarios` recompute the same estimate with one setting changed:
`daily_search_cap`, `hourly_search_cap`, the batches and `daily_upgrade_cap` doubled,
`cycle_interval` and `item_cooldown` halved, each within its range. Each names the limit that then
holds, so a change that does nothing reads as such. Indexer limits and the recent pace stay fixed.

**Targets.** `targets` is the last 30 days of search units per target, largest first: a hunt's units
are split evenly over its items, and an item counts under the target it has now.

**Limits of the estimate.** Past results stand in for future ones. Findings that have no release at
all look like slow ones, and upgrades are ordered by gain, so when a round outlasts the cooldown
(`round_days` above it) the first items come back before the last are reached. Read it as an order
of magnitude. The estimate shares nothing between instances, though they may share an indexer.

The History page shows it under the charts, and the AI API serves it at `/stats/forecast`.

**Check against the counts.** The estimate rests on rates (fixes per search, a usual day's new
findings) that can lag what really happens: fixes are written when downloads import, so a day whose
grabs are stuck or vanished shows few fixes long after. Each instance's forecast therefore carries
`check`: the open findings (violations plus missing) per day from the daily snapshots over the same
window, the measured change per day, and what the estimate expects per day (new findings minus all
fixes). A step of more than 5 % and more than 200 findings at once is a jump (a target edit, a first
sync) and is left out. `verdict` is `disagrees` when one says shrinking and the other growing (beyond
1 a day), `slower` when both shrink but the counts at under a quarter of the expected pace, `agrees`
otherwise, and `unknown` with under 7 day-steps or no estimate. The GUI shows "The counts say
otherwise" (or "Slower than estimated") with both rates under the instance's tiles; the AI API has the
same `check` (`routes::forecast::tests::the_estimate_is_held_against_the_measured_counts`).

### 7.12.1 Why is this stuck?

`GET /stuck?instance=&cause=&q=&offset=&limit=` and the page **Upgrades → Why stuck** answer for the whole
backlog what an item's details answer for one item. Every open finding nobody ignored has exactly one
cause, the first that applies:

| Cause | Meaning | The one action per title |
|---|---|---|
| `in_progress` | searched or downloading now | none |
| a `blocked_reason` (§6.2) | a search cannot fix it | where the fix is: Preflight, or the title's dubs |
| `looping` | an upgrade loop (§5.4) | set the audio language if the files are untagged (§4.4.1), else try again |
| `given_up` | `max_attempts` used up | try again |
| `not_hunted` | hunting is off, or this kind is only reported | the instance's settings |
| `untagged_audio` | the file has audio that names no language | set the audio language |
| `no_release` | a fresh release check found nothing usable (§6.4) | ignore |
| `long_shot` | searches rarely fix its kind (§5.2.1) | ignore |
| `waiting` / `due` | cooling down / next in line | hunt now |

Without `cause` the answer holds the counts, the titles behind each and the searches spent; with it the
movies and series, most findings first, each with the item ids `POST /items/actions` takes. Ignoring a
series there ignores it as a whole (§4.5). Read-only and in the AI API too.

### 7.13 System status, readiness and problems (`src/sysmon.rs`)

- **`GET /health`** stays a static `ok`, public and cheap: the container's liveness probe.
  **`GET /ready`** is public too and answers 200 `{"status":"ready"}` when the database answers a
  query and every migration this build ships is applied, else 503 `not_ready`. The answer is
  reused for 2 s, so a probe polling every second costs one query per two seconds. Both are
  allowed in clear on the shared port.
- **`GET /system/status`** adds to version, uptime and database size: the schema version, free
  and total space of the data volume (`statvfs` through the `nix` crate, which has the safe call;
  `low` means under 512 MiB or under the database's own size), the last integrity check, the
  copies kept from before schema changes, the count of problems, and `jobs`.
- **Jobs.** One list, built from where each job already keeps its result, so nothing new writes
  per run: library sync and hunt cycle per instance (`checkpoint`, next run from the instance's
  intervals), indexer sync per instance (`indexer_sync`), snapshot (`backup_schedule`), discovery
  (`discovery_run`), retention (kept in memory, since the last start) and the integrity check.
  Each has `last_run_at`, `last_ok`, a fixed `last_error` code, `next_run_at` and `running`.
  `POST /system/jobs/{id}/run` (202) starts the safe ones: `sync:<instance>`, `indexer-sync:<instance>`,
  `backup`, `retention`, `discovery`, `integrity`; a job already running gives 409, an unknown id
  404. Hunt cycles have no run-now (the hunt's own pace is the point). Each is audited (`job_run`).
- **Integrity.** `PRAGMA quick_check(10)` runs weekly (an hour-by-hour look at the clock; the first
  five minutes after the first start) and on demand (`POST /system/integrity`, 202, one at a
  time). The result is one row (`integrity_check`, 0093): when, ok, how long, at most 10 clipped
  messages. A failed or impossible check raises `integrity_failed`; low disk raises `disk_low`
  (checked every 5 min, repeated at most daily while it stays low). Both are urgent
  notifications (notifications.md).
- **Runs** (`src/runs.rs`). How a run of the server ended is lost with the process: the log ring is
  memory, the stored log is written a second late, and a panic outside a request aborts. Under
  `restart: unless-stopped` a crash then looks like any other restart,
  and nobody can explain it afterwards. So the data directory holds a journal, `runs.json`
  (mode 0600, the newest 50 runs, written beside itself and moved into place): one entry per start
  with version and commit, a sign of life a minute (`last_seen_at`), and how it ended:
  `stopped` (a stop signal, everything written out), `failed` (the server gave up with an error
  of its own, kept as `detail`), `panic` (the panic hook writes message and place to
  `last-panic.json` before the abort, and the next start reads it, replaces credentials and
  deletes it) or `lost` (the entry was still open at the next start: killed, out of memory,
  power loss; it ended within a minute of `last_seen_at`). The journal starts before the database
  is opened, so a start that dies in a migration is on record. It is a file and not a table: a
  restored database would bring an old run back as a crash, and the journal has to outlive
  whatever is wrong with the database; one that cannot be read or written never stops a start.
  `GET /system/status` lists the last 10 as `runs` (this one first), Settings → System shows how
  the run before this one ended, and a run that did not end `stopped` is the problem
  `unclean_stop` (warning, detail `failed`, `panic` or `lost`) for a day after the start
  that followed it, a warning or error line in the log (so in the stored log too), and the first
  problem of the AI overview.
- **Problems.** `GET /system/problems` (also `/ai/system/problems`) is one list, errors first:
  `instance_paused`, `instance_sync_failed` (enabled instances only), `indexer_failing` and
  `indexer_disabled` (an enabled indexer whose state is not `ok`; one the user switched off is not
  a problem), `usenet_provider_paused` (a breaker that is not closed), `disk_low`,
  `integrity_failed`, `backup_failed`. Each names the instance, indexer or provider by the name
  the user gave it, a fixed detail code, and the GUI page. The Dashboard shows them in a "Needs
  attention" card when there are any; Settings → System shows jobs, disk and the check.

### 7.14 Logs: download, stored warnings, level at run time

- **Download.** `GET /logs/download?level=&q=&format=ndjson|text&source=memory|stored` returns
  the ring (the entries the Logs page shows, up to 10 000) or the stored warnings as a file. Every
  entry goes through the AI API's scrubber (predatarr and *arr keys, secret query parameters and
  fields, bearer tokens, `user:pass@` in URLs), and `q` is matched against the scrubbed text, so a
  guess at a secret finds nothing. `tests/logs_api.rs` checks it with a key, a password and a token
  in message and fields.
- **Stored log.** Warnings and errors (not this module's own, and of the `sqlx` lines not those about
  `log_stored` itself, which would each write another; its other slow statements are kept, since after
  a restart they alone say what held the database when a request met "database is locked") are also written to
  `log_stored` (0095) by a background writer: a queue of 1 024 that drops, never blocks, batches
  of up to 200 per second, scrubbed before the insert. They survive a restart; `GET /logs/stored`
  and `GET /ai/logs/stored` read them (`seq` is the row id), both, like `GET /logs`, filtered by module
  with `target` / `skip_target` (target prefixes: `predatarr::usenet` covers `predatarr::usenet::pool`) and by time with `since` / `until`. Kept 14 days by default
  (`retention_settings.log_days`, 1–365 or forever) and at most 20 000 rows.
- **Level at run time.** `GET, PUT /logs/level`: `filter` takes the text of `PREDATARR_LOG`
  (at most 256 characters); `null` returns to it. The logger's filter is swapped and the callsite
  cache rebuilt (`logger::reload`), so no restart. The change is audited (`log_level_changed`)
  and not persisted: a restart returns to `PREDATARR_LOG`, so a debug level left on by mistake
  cannot outlive one. Every signed-in principal is an admin in v1 (§8.1). Settings → System has a
  level select.

### 7.15 Detach from an *arr (`src/detach.rs`)

Deleting an instance writes nothing to the *arr, so what predatarr put there stays and fails with a
dead key. **Detach** takes it back in one step, offered on the instance page before Delete
(`GET /api/v1/instances/{id}/detach` previews, `POST` runs) and as `predatarr detach <INSTANCE> [--yes]`
for when the GUI is gone (name or id; without `--yes` it only shows; it takes the data-directory lock,
so the server must be stopped). Only what predatarr made and recorded is touched, through the existing
removals:

| Part | Taken back |
|---|---|
| `indexers` | index sync's entries (identified by their `/torznab/<instance>/` address under the saved proxy address); index sync goes `off` first so the drift check does not make them again |
| `webhook` | predatarr's connection (`is_managed`); the webhook goes `off` |
| `formats` | language formats' Remove: its formats deleted, recorded profile changes put back where nobody changed them since |
| `delay` | delay profiles' Remove: its profile deleted, the default profile put back |
| `extra_files` | Radarr only: the recorded extra-file settings that still hold what predatarr set |

Tags index sync made stay (harmless and possibly used by others). Each part runs on its own: one
that fails (the *arr unreachable for it) is reported with its code and the others still run. After
a run language formats and delay profiles are `off` in the instance's settings, the instance is
paused with `paused_reason = detached`, and `instance_detached` is audited. Resume uses it again;
Delete removes it. Texts carry counts, field names and predatarr's own entry names only.
`tests/detach.rs` (mock *arr indexer API: only predatarr's entry goes, a foreign one stays, paused,
index sync off, preview writes nothing); `src/main.rs` parses the command.

## 8. Security

### 8.1 Authentication and sessions

- **Deny by default:** the router wraps every `/api` route in the auth layer. Only the routes
  marked *public* are mounted outside it. A test enumerates every route from the OpenAPI document
  and asserts 401 without credentials.
- **First run:** while no user exists, all non-public API routes return 503 `setup_required`. The
  UI only shows how to create the admin:
  - `docker compose exec predatarr /predatarr user add admin` (password from stdin, no echo), or
  - `PREDATARR_ADMIN_PASSWORD_FILE`.
  - There are no default credentials and no setup token in the logs.
- **Passwords:** argon2id (m = 19 MiB, t = 2, p = 1), 12–256 chars, username ≤ 256 chars
  `[A-Za-z0-9._@+-]`. Unknown usernames are verified against a dummy hash so timing doesn't reveal
  them.
- **Login throttle:** 5 failures per (username, IP) in 15 min → 15 min lockout, plus an audit
  entry.
- **Sessions:** 32-byte random token. The cookie is
  `predatarr_session; HttpOnly; Secure; SameSite=Strict; Path=<base>`. Only the SHA-256 of the
  token is stored. Idle timeout 7 d, absolute 30 d. A password change revokes all other sessions.
- **CSRF:** state-changing requests require `Content-Type: application/json`, and their `Origin`
  must equal `PREDATARR_PUBLIC_ORIGIN` (or the request's own origin).
- **API keys:** `pdt_<id>_<secret>` with 32 random bytes. Only the SHA-256 is stored. Comparison
  uses `subtle::ConstantTimeEq`.
- **AI keys:** `pdai_<id>_<secret>`, stored and compared like API keys, but valid only on `/api/v1/ai` (read-only);
  API keys, sessions and the proxy header are not accepted there. See [specs/ai-api.md](specs/ai-api.md).
- **Two-factor sign-in:** optional per local user, under Settings → Two-factor sign-in. TOTP (RFC 6238:
  HMAC-SHA-1, 30 s, 6 digits, a step either side). `POST /auth/login` answers 202 with a challenge instead
  of a session when the password is right and the user has it on; `POST /auth/login/2fa` (public) swaps the
  challenge and a code for the session. A challenge lasts 5 minutes, only its SHA-256 is stored, and it
  ends with the sign-in. The secret is sealed under the instance key (AAD `user_totp:<id>`) and is on only
  once a code proved the app works; a setup nobody finished is dropped after an hour. Turning it on signs out
  every other session.
  - Each accepted code raises `last_step`, so no code works twice, even in parallel.
  - Five wrong codes in a row lock the account's codes for 15 minutes, from any address and through a right
    password: the per-(user, IP) login throttle alone would let a botnet with the password try far more of
    a million codes.
  - Ten recovery codes (`ABCDE-FGHIJ`, 50 random bits), shown once, stored as keyed digests, each good once,
    typed in any case or spacing. They take the same lockout.
  - Turning it off and replacing the recovery codes take the password and a code, not just a session.
  - API keys are unaffected (a signed-in user made them on purpose), and proxy users have their proxy's login.
  - Locked out with no recovery code: `predatarr user reset-2fa <name>` on the server. It is audited.
  - Database snapshots keep the sealed secret and the digests, so a restore keeps 2FA on, and drop challenges.
- **Passkeys (WebAuthn, 2026-11-13):** a local user can add passkeys under Settings → Account and
  then sign in with one instead of the password: the device's fingerprint, face or PIN (or a
  security key with its PIN) signs a challenge. Written against WebAuthn Level 2 with `aws-lc-rs` for
  the signatures and an own CBOR reader (`src/webauthn.rs`): no new dependency.
  - **What a passkey replaces.** Only discoverable credentials with user verification are made and
    accepted (`residentKey: required`, `userVerification: required`; an assertion without the UV
    flag is refused). Having the device and unlocking it are two factors, so a passkey sign-in
    opens the session without the TOTP step, and is audited as `login` with
    `second_factor: passkey`. The password (and TOTP) keep working: a passkey is an addition, and
    losing the device locks nobody out.
  - **Where it works.** WebAuthn names the site by a domain (the RP ID), never by an IP address,
    and browsers refuse it on a page with a certificate error. The RP ID is the host of
    `PREDATARR_PUBLIC_ORIGIN`, or else of the request's own origin (which the CSRF guard has
    already matched with `Host`); an address there is answered `passkeys_need_name` and the GUI
    says so instead of offering the button. A passkey is stored with its RP ID and only accepted
    under it.
  - **Adding one** (`POST /auth/passkeys/register/options`, then `POST /auth/passkeys/register`)
    takes the password and, with two-factor sign-in on, a code, like changing the second factor:
    a stolen session alone must not be able to plant a credential that outlives it. The options
    carry a challenge (32 random bytes, 5 minutes, only its SHA-256 stored, good once), the user
    handle (a keyed digest of the user id, no name) and the user's existing credential ids to
    exclude. The answer is checked as the specification orders: `type`, the challenge, the origin,
    no cross-origin use, the RP ID hash, user present and verified, the credential id (at most
    1,023 bytes, not known yet) and the public key: ES256, EdDSA (Ed25519) or RS256 (2048 bits or
    more), which is every algorithm current platforms make. Attestation is asked as `none` and not
    checked: predatarr does not restrict which authenticators its own admins use. A user holds at
    most 10 passkeys.
  - **Signing in** (`POST /auth/passkeys/login/options` and `POST /auth/passkeys/login`, public):
    the options name no user and no credential, so they tell a stranger nothing about who has a
    passkey. The assertion is checked likewise, the signature over the authenticator data and the
    SHA-256 of the client data with the stored key, and the user handle, when sent, against the
    credential's user. A signature counter that does not rise when either side counts is a cloned
    authenticator and is refused (synced passkeys always send 0, which is accepted). Failures go
    through the sign-in throttle of the address, with one generic answer.
  - **Managing them:** `GET /auth/passkeys`, `PATCH /auth/passkeys/{id}` (name),
    `DELETE /auth/passkeys/{id}`. Removing needs only the session: it narrows who can sign in. An
    admin removes another user's with `DELETE /users/{id}/passkeys` or
    `predatarr user remove-passkeys <name>`; deleting a user removes them. All audited
    (`passkey_added`, `passkey_renamed`, `passkey_removed`, `passkeys_reset`, `passkey_login_failed`).
  - **Stored** (migration `0124`): `passkey` holds the credential id, the public key, the counter,
    the name the user gave it, the RP ID and whether the authenticator says it is backed up;
    `passkey_challenge` the pending challenges. Public keys are not secrets and are not sealed; a
    database snapshot keeps passkeys and drops challenges. Neither is in the configuration file.
  - **Not done:** passkey autofill in the user name field (conditional UI), attestation checks, and
    a passkey as the only way in (no password).
- **Proxy mode:** the user header is honoured only from `PREDATARR_TRUSTED_PROXIES`. The same
  header from any other peer → 401 and an audit entry.
- **Authorization:** every authenticated principal is admin in v1. Roles come later, still behind
  the same layer.

**Users, keys and sessions (account management).** Every signed-in principal is an admin in v1,
so there are no roles to demote: the rules are that nobody deletes themselves and nobody deletes
the last user.
- `GET, POST /users`, `PATCH, DELETE /users/{id}`, `DELETE /users/{id}/two-factor` (Settings →
  API access → Users, and `predatarr user list|add|passwd|rename|delete|reset-2fa`). A user is
  listed with when they last signed in (`user.last_login_at`, 0099), two-factor on or off and
  their open sessions; never a hash. Rename and password reset validate like `user add`; a reset
  ends every session of that user except the caller's own. Their running streams end with a rename, a
  password change, a role change, a delete, two-factor turned on, or any of their sessions revoked (as
  an API key's do when it is revoked), and with them their cast links. Signing out ends none: the TV plays on. Deleting removes the user's sessions,
  two-factor secret, recovery codes and pending challenges (`ON DELETE CASCADE`); API keys belong
  to no user and stay. The last-user check and the delete are one statement, so two racing deletes
  cannot empty the table. All of it is audited (`user_created`, `user_renamed`, `password_reset`,
  `user_deleted`, `two_factor_reset`).
- **API keys** take `expires_in_days` (1–3650) and `scope` (`full` or `read`) at creation
  (`api_key.expires_at`, `api_key.scope`). An expired key is refused exactly like a wrong one (401)
  and the list marks it `expired`; a `read` key is refused every method but GET and HEAD with
  403 `read_only_key`. Scope is cheap here because one middleware sees every method; it does not
  make `POST /search` (a read in spirit that spends indexer queries) available to a read key.
  AI keys stay read-only and have no expiry.
- **Sessions** carry the client address (as the trusted-proxy rules read it) and a device name such
  as "Firefox on Linux" made from known words in the User-Agent; the raw header is never stored.
  `POST /sessions/revoke-others` ends the caller's other sessions.

### 8.1.2 Roles

A user is an `admin` (everything) or a `viewer` (`user.role`, 0131; every user that existed is an admin).
A viewer can watch what is on the server in the NZB library and look after their own password, two-factor sign-in and
passkeys, so the player can be shared with a household.

- **Deny by default.** `src/http/viewer.rs` lists the routes a viewer may call, by the route that matched;
  everything else, including what is added later, answers 403 `viewer_role`. They cannot change the
  library, search or send anything, download a file or the original video, add subtitles, or see
  findings, instances, indexers, logs, users or the live events.
- Streams, resume positions, watched marks and moments are each person's own already (§19 of the streaming spec).
  A saved entry's name and folder are visible to every viewer: there is no per-folder limit.
- An admin sets the role under Settings → Users and keys (`POST`/`PATCH /users`, `role`), or with
  `predatarr user role <name> <admin|viewer>`. Changing it ends the user's sessions. The last admin can
  be neither demoted nor deleted, and nobody demotes themselves.
- **Behind a proxy** (`PREDATARR_AUTH_MODE=proxy`) a signed-in name is an admin unless a predatarr user of
  that name is a viewer: create one to restrict a person. A user name may be an e-mail address, as many
  proxies send one. Deleting or renaming that viewer gives the person nothing: the old name stays
  a viewer's (`former_viewer`, 0137) until a user of that name exists with another role.
- API keys have no role; a `read` key still reads everything.

### 8.2 Checklist mapping (CONTRIBUTING.md, security checklist)

| Rule | predatarr |
|---|---|
| Input | DTO limits (§7.5). Settings ranges (§5.5). Target schema limits (§4.1). Env rules (§7.4). |
| Input (instance URL) | `http`/`https` only, no userinfo/query/fragment, path ≤ 256, `169.254.0.0/16` and `fe80::/10` rejected. |
| Input (*arr responses) | Typed serde, ids > 0, strings ≤ 4 KiB, language lists ≤ 64 entries, body caps (§7.6). A bad record is skipped. Filenames from extrafile are parsed as strings, never opened. |
| Injection | `sqlx` bind parameters only. No subprocesses in v1 (deep probe will use an argv array). No `eval`. Frontend never uses `dangerouslySetInnerHTML`. |
| Secrets | *arr keys encrypted at rest with XChaCha20-Poly1305 under the key file, never returned by the API. The newtypes of `src/secrets.rs` redact in `Debug`/`Display`. No header logging. URLs never carry keys. |
| Auth | §8.1 |
| Transport | Outbound https with verification. `allow_http` per instance is an explicit, UI-flagged opt-in for same-host/docker-network *arrs. Browser access from another machine needs TLS: built-in or a reverse proxy. The `Secure` cookie enforces it. |
| Errors | Generic message + `request_id` to the client. Details to logs, scrubbed. |
| Headers | `Content-Security-Policy: default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cross-Origin-Opener-Policy: same-origin`. No HSTS: it covers every port on the host (it would force other plain-http services on the same name to https) and browsers ignore it with the default self-signed certificate; a TLS-terminating proxy owns it. |
| Containers | §10 |
| Supply chain | `Cargo.lock` and `web/pnpm-lock.yaml` committed (integrity hashes). `cargo deny check` (advisories, licenses, sources) and `pnpm audit --prod` gate releases; `web/pnpm-workspace.yaml` adds a release-age gate, a trust policy, no git/tarball subdependencies and blocked dependency install scripts. Images pinned by tag + digest. |

### 8.3 Installing as an app (PWA) and the local CA

A browser offers a real install only on a page whose certificate the device trusts, and it refuses the service worker on any other, even after the user clicked past the warning. A self-signed certificate that is not a CA cannot be made trustworthy on a phone: Android installs only CA certificates. So with no certificate configured, predatarr runs a small CA of its own.

| File in `<data dir>/tls/` | Is | Lifetime |
|---|---|---|
| `ca.pem`, `ca-key.pem` (0600) | The local CA a device installs. `pathLen 0`, and **name-constrained to the configured hosts**: its key sits on the server, so a stolen key must not be able to impersonate any other site | 20 years; replaced only when a host outside its constraints is configured, which means installing it on devices again |
| `cert.pem`, `key.pem` (0600) | The server's certificate: the hosts as SANs, `serverAuth`, 800 days because Apple's clients refuse more than 825 | Replaced at a start when the hosts differ or under 60 days remain. `key.pem` stays, so a client can pin the key across certificates, and through the upgrade from the old pair |

All four are reused across starts, so a browser keeps a warning it was told to skip. A pair from before the CA existed is replaced once at the first start: it cannot be trusted for the address it serves, since it was issued without the configured hosts. `PREDATARR_TLS_CERT_FILE` and `PREDATARR_TLS=off` skip all of this; no local CA exists then.

`GET /api/v1/system/certificate` gives the CA's SHA-256 fingerprint (also logged at every start, so it can be compared over a channel the download did not use) and `GET /api/v1/system/certificate/download` the DER file. Both need a signed-in user, like the rest of the API, though a certificate is public by nature.

The PWA itself: `manifest.webmanifest` with relative URLs, so one build works under any base path; icons rendered from `favicon.svg` by `web/scripts/render-icons.mjs` and committed. `sw.js` answers page loads the server cannot reach with `offline.html` and does nothing else. It caches that one file: API answers are private to a session and must not outlive it, and hashed bundle files are already immutable in the HTTP cache. Static routes keep every other request from waking it. The CSP needs no change: `default-src 'self'` covers the worker and the manifest, and `offline.html` has no script or stylesheet. Settings shows the steps for the device: it reads a `SecurityError` from registering the worker as a certificate the device does not trust.

### 8.4 Certificate reload and secret key rotation

**Certificate reload.** `PREDATARR_TLS_CERT_FILE`/`_KEY_FILE` (and the generated pair in
`<data dir>/tls/`) are watched (`tls::watch`): every minute the modification time and size of both
files are compared with the last read, and on `SIGHUP` they are read regardless. When both load as a
valid pair the listener's acceptor is swapped (`listener::TlsHandle`): new connections use the new
certificate, open ones finish on the old. A pair that does not load (half written, a certificate for
another key) is logged and the old one stays; the next change or `SIGHUP` tries again. No file
watcher crate and no `unsafe`: polling and tokio's signal handling. `tests/tls_reload.rs` serves a
certificate, replaces the files, sees the new one, then writes a mismatched pair and sees the old
one stay.

**Certificate end.** The watch also reads the end date (`notAfter`) of the certificate served, at start and
after each reload. From 14 days before it, `/system/problems` lists `certificate_expiring` (`expiring`, a
warning; `expired`, an error) and the notification `certificate_expiring` goes out, at most once a day while
it lasts. The generated certificate renews itself at start, so this is mostly for a certificate you supply
(`tls::tests::a_certificate_end_is_read_and_warned_about_two_weeks_ahead`).

**Secret key rotation.** `PREDATARR_SECRET_KEY_PREVIOUS(_FILE)` gives `SecretKey` a second key it
tries when the current one does not open a value; every new value is sealed under the current key.
`predatarr rekey` (predatarr stopped: it takes `predatarr.lock`) writes a copy of the database into
`migration-snapshots/` first, then, in one `BEGIN IMMEDIATE` transaction, opens every sealed value with
the previous key and seals it under the new one with the same AAD (`src/rekey.rs`): `instance`,
`indexer` (key and the legacy proxy), `proxy_key`, `bazarr`, `arr_webhook` (secret and pending),
`usenet_provider`, `proxy_server` (URL or VPN secret), `notify_channel`, `client_key`, `user_totp`,
and the saved NZBs (`body`, `password`, and the start recall, whose AAD names the NZB's digest). A
value the new key already opens counts as moved (a rerun is harmless); one neither key opens aborts
the transaction with the table and row, never the value. What cannot move is deleted and reported:
the indexer answer and file cache (sealed under the old key; it refills), two-factor recovery codes
(keyed digests of codes nobody can read back; the TOTP secret itself moves) and resume positions
(keyed by a digest of the release name). Links handed to the *arr for downloads are sealed too and
stop working once the previous key is removed.
`tests/rekey.rs` seeds one real sealed value of every kind, and a schema test fails when a new BLOB
or `*_enc`/`secret` column is neither moved, dropped nor listed as not sealed (`rekey::NOT_SEALED`),
so the next sealed column cannot be forgotten. It also runs the command with the previous key
missing, with the instance running, and for real.

## 9. Web GUI

### 9.1 Stack

React 19, TypeScript `strict`, Vite. TanStack Query for server state; SSE events invalidate
queries. React Router. No UI component library: dialogs are the native `<dialog>` element, and
menus, tabs, the language picker and the findings and download-queue grids are small in-house
components following the WAI-ARIA patterns; TanStack Virtual renders only the grid rows in view.
Charts are plain SVG (§7.9). CSS Modules on custom-property design tokens. System font stack: the page makes no third-party requests. API
types are generated from `/openapi.json` by `examples/gen_types` into `web/src/api/schema.d.ts`
(committed; `tests/schema_types.rs` fails on drift, and on any document key the generator does not know).

### 9.2 Pages

| Page | Content |
|---|---|
| Dashboard | Per instance: counts by status and kind (audio / subtitle / quality / missing / unknown / blocked / ignored), search units used this hour/day, queue depth, next cycle, last sync, alerts. Pause/resume. Recent hunt outcomes. |
| Findings | The core view. Virtualized table with columns: title (`Series S01E02`), instance, status chips per kind, audio languages, subtitles split **embedded \| external**, quality + CF score, hunt state, last searched. Facet filters and text search are stored in the URL. Group by series → season. Multi-select bulk actions: hunt, ignore (reason, until), unignore, reset, rescan. |
| Item drawer | Relative path and release name. Audio tracks (raw tag → normalized). Subtitle tracks with source and forced/SDH. Evaluation trace ("alternative 2: audio `eng` = original ✓, subtitles `deu` ✗"). Fixability and its fix. Hunt timeline. |
| Targets | Alternatives builder (audio any/all; subtitles any/all + source + forced + SDH), searchable language picker, quality options. **Live preview** via `/targets/preview` before saving. |
| Instances | Add/edit: kind, name, URL, write-only API key, `allow_http` with a warning. Test connection (shows version). Tag → target assignments. Settings (§5.5). Preflight matrix. Sync now. |
| Why stuck | Every open finding by the one reason it is still open, the titles behind each, one action per title (§7.12.1) |
| Film series | Parts missing from the film series in the library, added like the parts beside them ([feature spec](specs/film-series.md)) |
| Moments | Spots saved in videos, with notes; a press plays from there ([feature spec](specs/moments.md)) |
| Storage | What fills the disks: the largest titles, size per hour, space by quality, target and instance ([feature spec](specs/storage.md)) |
| Activity | Hunts with state, items, search units, outcome; filterable |
| Logs | Live tail over SSE, level filter, search |
| Settings | Password, sessions (revoke), API keys (create once / revoke), backup (download the configuration or a database snapshot; restore a configuration after a dry-run preview), scheduled snapshots (schedule, retention, take now, download, delete), audit log, status (version, time running, database size) |

### 9.2.1 Saved views

A Findings filter can be saved under a name (**Save view**) and opened again from the page, pinned to the
sidebar under Upgrades, or shown with its count on the dashboard. Table `saved_view` (0132), `GET, POST
/views` and `PUT, DELETE /views/{id}`: each person's own, up to 50, so they are the same on every device.
A view holds the page's query string and nothing it found; the server only checks its length and
characters. Renaming a user moves their views, deleting one deletes them. Not in the configuration
export, which holds no users.

### 9.3 Requirements

- WCAG 2.2 AA: full keyboard operation including table row navigation, visible focus, labelled
  controls. Status is never conveyed by colour alone; chips carry text.
- Light/dark from `prefers-color-scheme`, plus a manual toggle.
- Usable at 360 px wide: the table collapses to cards.
- Nothing is cut at any width between. A shared table is cards on a phone and on a tablet beside the
  sidebar (768–1023 px); Findings gives up columns its rows' drawer shows as well, one by one; the
  download queue is cards below 1280 px. A choice shows its whole text, and a label takes one line, so that
  fields side by side stay level. `web/e2e-mocked/fit.audit.ts` steps every page through nine widths,
  with times at their longest and with one of everything.
- A phone (under 768 px wide) has the pages used most (Dashboard, Library, Findings, Downloads,
  with the counts of what waits there) and the menu with every other page in a bar at the bottom of
  the screen, in reach of a thumb. Nothing of a page lies under it: the page ends above it and a
  sticky bar stands on it. An installed app keeps its bars clear of the notch and the home bar.
  A dialog longer than the screen keeps its buttons at its lower edge; the video on the watch page
  runs from one edge of the screen to the other.
- A phone on its side (a touch screen at most 500 px high) has the same layout, not the sidebar: its
  top bar scrolls away with the page and its bottom bar is one line of 44 px. The condition is one
  constant, `PHONE` in `web/src/lib/hooks.ts`, and the stylesheets repeat it word for word.
- No page, menu or dialog is wider than its screen, whatever a name in it looks like: a release, path or
  address without a space breaks across lines (`web/src/styles.css`), but for the columns of a table,
  which scrolls in its own box. On a phone a wider page could be zoomed out to a strip beside empty
  space. `minimum-scale=1` backs that up; zooming in is never limited.
  `web/e2e-mocked/zoom.audit.ts` holds every page to it with unbroken names.
- A list on a phone scrolls with the page, never in a box inside it: Findings and the download queue
  follow the window (`web/src/lib/pageScroll.ts`). The log is the exception, since it follows its own
  end: it fills the screen between the bars. The actions on ticked rows stay under the top bar.
- The log stays at its end while lines of any height come in, a phone is turned or its bars move, until
  the reader scrolls up from it. Its lines are laid out only near the view, except the last hundred, which
  the end is measured by.
- A dialog opens with focus on its first control when that is a field, else on its ✕. On a touch
  screen not in a form of more than two text fields, so the keyboard does not cover one nobody has
  read yet. User names, hosts and addresses are never
  capitalised, and no hover tint stays on a button or row after a tap.
- On a touch screen (`pointer: coarse`) a control is at least 40 px high, and 44 px where it is a
  full-size button, field, tab or menu row; a tick box is 22 px, a link that stands by itself
  32 px. Text fields are 16 px there, so iOS does not zoom into them.
- What shares a row is level: a table row's text with its buttons (the cells share the buttons'
  baseline), a title with its tag, its action or its ✕, and the headings of one table in one size. A
  button inside a sentence does not push its lines apart. `web/e2e-mocked/align.audit.ts` measures it.
- A control's accessible name holds its visible words together ("Run now: Library sync"), so voice
  control finds it. In a contrast theme (`forced-colors`) an outline marks the open tab and page, whose
  tint such a theme drops.
- The API key field never pre-fills and is never echoed.

## 10. Packaging

- **Dockerfile**, multi-stage, every `FROM` that names an image pinned by tag + digest:
  1. `node:26-alpine` builds `web/` with `pnpm install --frozen-lockfile && pnpm run build` (pnpm through corepack, pinned by hash in `web/package.json`).
  2. `rust:<stable>-alpine` builds the static musl binary with `cargo build --release --locked`.
  3. `scratch` holds `/predatarr`, `/web`, an empty `/data` and `/tmp`, `USER 65532:65532`,
     `EXPOSE 9797`, `HEALTHCHECK CMD ["/predatarr","healthcheck"]`.
- **Runtime:**

```yaml
services:
  predatarr:
    image: ghcr.io/<owner>/predatarr:<version>@sha256:<digest>
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    ports: ["127.0.0.1:9797:9797"]
    volumes: ["./data:/data"]
    environment:
      PREDATARR_SECRET_KEY_FILE: /run/secrets/predatarr_key
      PREDATARR_ADMIN_PASSWORD_FILE: /run/secrets/predatarr_admin_password
    secrets: [predatarr_key, predatarr_admin_password]
secrets:
  predatarr_key: { file: ./secrets/predatarr_key }          # docker run --rm --network none <image> gen-key
  predatarr_admin_password: { file: ./secrets/admin_password }
```

- **Unraid:** the template (`templates/predatarr.xml` in
  [RayvenClaw/unraid-ca](https://github.com/RayvenClaw/unraid-ca)) starts the published image with the same
  hardening, but as `99:100` (`nobody:users`), because Unraid gives a new appdata folder to that user. A port, path
  or variable renamed here must be changed there too.

## 11. Testing (all in containers; CI runs the gates and the image test on a release tag)

| Layer | What it proves | Command |
|---|---|---|
| Unit | §4.3 table, Kleene logic, 639-2/B aliases, subtitle filename parsing, violation-kind split, settings ranges | `docker compose run --rm dev cargo test --lib` |
| Integration | wiremock *arr serving recorded fixtures: sync + incremental history, caps/queue gate/one-outstanding-command, cooldown/attempts/exhausted, crash recovery of `dispatching`, no redirect follow, body cap, 401 → paused | `docker compose run --rm dev cargo test --test '*'` |
| HTTP security | Every route 401 without credentials. CSRF origin check. `api_key` absent from every response and log line. Login lockout. Proxy header from an untrusted peer rejected. | same |
| Frontend | Target builder, URL filter state, table actions | `docker compose run --rm web pnpm test` |
| E2E | Real Radarr + Sonarr (pinned images, internal network). A fixture container generates 1-second MKVs with ffmpeg (`-metadata:s:a:0 language=ger`, embedded/external subs). Playwright: login → add instances → findings match the expected table → hunt dispatched. | `docker compose -f compose.test.yaml run --rm e2e` |
| Image | Starts with `--read-only --cap-drop ALL --security-opt no-new-privileges`, healthcheck passes, runs as uid 65532 | `docker compose -f compose.test.yaml run --rm smoke` |
| Lint | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo deny check`; `tsc --noEmit`, `oxlint`, `oxfmt --check` | `docker compose run --rm dev …` / `web …` |
| Bench | §7.7 budgets on a synthetic 200 000-item library | `docker compose run --rm dev cargo test --release --test bench -- --ignored --nocapture` |

## 12. Milestones

| # | Delivers | Done when |
|---|---|---|
| M0 | Repo layout, Dockerfiles, compose `dev`/`web`, `serve`/`healthcheck`/`user add`/`gen-key`, auth + sessions + API keys, deny-by-default test | Lint and the HTTP security tests pass in containers |
| M1 | **Identify (read-only):** instances, Radarr + Sonarr sync, `lang`, `rules`, findings API, Findings / Item / Targets / Instances pages, preflight | §4.3 table passes. E2E shows correct findings. No command is ever POSTed. |
| M2 | **Hunt:** worker loop, caps, dispatch, tracking, rescan, Dashboard, Activity, Logs, SSE | Integration hunt tests pass. E2E hunt is dispatched and tracked. |
| M3 | Release: image smoke + bench budgets, README quickstart, Huntarr migration notes | All §11 rows green. Image published by digest. |
| M4 | **Discover:** upcoming anime from AniList → TVDB mapping → Sonarr, approval first ([feature spec](specs/anime-discovery.md)) | That spec's §10.1 table passes. Offline E2E passes. |

## 13. Open decisions

| Decision | Recommendation |
|---|---|
| Subtitle-only findings | `report` by default; Bazarr (`subtitle_fix = bazarr`) fetches the subtitle alone. |
| Multi-user roles | Admin and viewer (§8.1.2). Per-folder limits wait until someone needs them. |
| Embed the web build in the binary vs `/web` in the image | `/web` in the image, no extra dependency |
| License | GPL-3.0-only (`LICENSE`), as Radarr and Sonarr |
| Default port | 9797 |
