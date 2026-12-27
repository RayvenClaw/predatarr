# Release filter: judge releases per instance before they reach it

Status: draft 0.3, 2026-12-26. Stage 5 of the Smart indexing flow (`/indexers/flow`). Companion to
[indexer-proxy.md](indexer-proxy.md) (the proxy and cache this runs inside) and
[language-titles.md](language-titles.md) (stage 4, which runs just before it). Probe answers are in §13;
open decisions in §14.

## 1. Goal

Every release the proxy returns is parsed and judged by the *arr: quality, custom formats, profile,
upgrade rules. Most of them are rejected. On a library hunted for upgrades, an id search for a movie that
already has a good file often brings 100 releases of which none can be grabbed, and RSS brings pages of
releases in qualities no profile allows. predatarr already knows each instance's quality profiles, custom
formats and library (`arr_cache`, `item`), so it can drop the releases the instance would reject anyway
and send only the rest.

```
cache (shared, raw) ──▶ 4 rename (per instance) ──▶ 5 FILTER (per instance) ──▶ links ──▶ *arr
```

What it must never do: remove a release the *arr would have accepted. A release that slips through costs
the *arr one evaluation, which is what happens today; a release wrongly removed is a grab that never
happens. Every rule below is therefore one-sided: a release is removed only when predatarr is **sure** the
instance would reject it, and anything predatarr cannot judge with certainty is kept.

Not goals: choosing or ranking releases (SPEC §6.3: the *arr decides), predatarr grabbing anything,
replacing the *arr's decision engine (blocklist, history, delay profiles, free space, seeders and the
like stay the *arr's), filtering by release language (§4.4).

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| predatarr parses titles and evaluates custom formats **itself**, in memory | The point is to spare the *arr; a judge must cost less than 2 ms for a page of 100 (§10) | Calling the *arr's `GET /api/v3/parse` per release: 100 calls back into the *arr while it waits for our answer, i.e. the work we meant to remove, plus latency. It stays the ground truth for the conformance tests (§11) |
| One-sided, three-valued judgement: every check answers *yes*, *no* or *unknown*; only a definite *no* removes | A wrong removal loses a grab; a wrong keep costs nothing new | Best-effort parsing that guesses: a guessed quality that differs from the *arr's removes good releases |
| Names are read with the *arr's own rules, ported, and an answer is sure only where every version the *arr may have gives it (§5) | What the *arr reads is decided by the order of its patterns and by its fallbacks, not by single tags. A port can be compared with the real parser on any name, and is, for every version (§11) | A small table of markers with *unknown* for the rest (until 2026-12-26). It agreed with the recorded corpus, whose names it was written for. In new random names 3 % of the qualities it was sure of were wrong, and it left 63 % of those the *arr read *unknown* (§13 P16) |
| Filter **after** the cache and after renaming, per instance | The cache keeps the indexer's raw page, shared by every instance (indexer-proxy §2). Profiles and libraries differ per instance, and a profile change applies at the next request with no purge | Filtering before caching: one entry per instance, stale after any profile change |
| Off by default; `log` mode first | Same rollout as title renaming (language-titles §6.6): see what would be removed before anything is | On by default: an upgrade changes what the *arr sees |
| Custom-format regexes run under `fancy-regex` with a backtracking limit; a pattern that does not compile or hits the limit is *unknown* | The patterns are .NET regexes written by users and guides (lookarounds are common, so the plain `regex` crate cannot run them); they are external data and must not be able to stall the proxy | The `regex` crate alone: no lookaround, so most TRaSH formats would be *unknown*. PCRE bindings: a C dependency |

## 3. Where it runs, and on what

The filter runs in `GET /torznab/{instance}/{indexer}/api` for `t=search|tvsearch|movie` (never for
`caps` or downloads), after `search_with_extras` and `rewrite_page`, before links are minted. It sees the
same `Release` fields the *arr will see: `title` (possibly renamed), `size`, `categories`, `attrs`.

### 3.1 Which profile judges a release

| Request | Profile | Upgrade rule (§4.3) |
|---|---|---|
| Search with a movie id (`tmdbid`/`imdbid`) that resolves to a library movie | That movie's profile | Yes, against the movie's file |
| Search with `tvdbid` + `season` + `ep` that resolves to one library episode by the numbers Sonarr searches it by (below) | The series' profile | Yes, against that episode's file |
| Search with `tvdbid` (+ `season`, no `ep`) that resolves to a library series | The series' profile | No (a season pack covers many files) |
| Search with text (`q`) beside a movie id, or text that surely names one library movie (its title, optionally with its year) | That movie's profile | Yes, against the movie's file |
| Search with text beside `tvdbid` (an anime search's absolute number), or text that surely names one library series (its title, optionally with its year, an episode number, or both: `Title 05`) | The series' profile | No: the text names no one episode for sure (below) |
| RSS, a release that surely names one library item (below), with `filter_rss_items` on | That item's profile | A movie: yes, against its file. A series: no |
| RSS (no `q`, no ids) otherwise, text that names no one item, or ids that resolve to nothing | **Every** profile used by an item of the instance | No |

With several profiles a release is removed only if **every** one of them rejects it: predatarr does not
know which item such a release belongs to, so a release some profile could want stays. An instance whose
items use no known profile (sync not run yet, profile deleted) filters nothing. Items are resolved through
the filter's own snapshot (`src/filter/service.rs`): `media_title` ids joined with `item` profiles and files, built
only for instances whose filter is not `off` (the titles index covers only instances with titles on). A
file counts for R3 only when the *arr reported its score and cutoff state (`FileEvidence.scored`).

**Text searches (2026-11-12).** Sonarr searches anime by text (`t=search&q=Title 05`, or the number
as `q` beside `tvdbid`), and an indexer without id search gets text for everything, so on an anime
library text was the largest share of all judged releases, and every profile in use judged them:
no quality was ever "not allowed", and the language formats had no item to read the original
language from. A search is for one item whatever it is asked by: the *arr rejects a release of
another series or movie in a search's answer (the same fact the id rows rest on). So when the text
surely names one library item, that item's profile judges. "Surely" is the title index's
`resolve_text_sure`: the whole text is one item's title or alias, optionally followed by a year,
by a number of up to four digits, or by both, and every such reading names the same item (`Area 88`
is a title, or episode 88 of `Area`: with both in the library every profile judges, as before). A
year counts only when it is the item's own, give or take one, which also tells two items of one
title apart; a number counts only behind a series (`Rocky 2` is not an episode of the film
`Rocky`). It needs language titles on for the instance (the index covers only those), and the item
in the filter's snapshot.

**Scene numbers (2026-12-26).** Sonarr does not search an episode by its TVDB number but by the
scene's (`sceneSeasonNumber`, `sceneEpisodeNumber`) where the series has them, and by the season of an
alternate title (`sceneSeasonNumber` of `alternateTitles`) where one is mapped (§13 P18). Until then the
filter took the numbers for TVDB's, compared a release with the file of another episode, and could remove
a wanted one. The library sync now works out what Sonarr may search each episode by
(`Episode::search_numbers`) and keeps it in `item.search_numbers` (migration `0139`, `NULL` for the
episode's own number alone; the migration makes every Sonarr sync in full once). A search finds its
episode by these. Where it could mean more than one (two TVDB episodes the scene has as one, or an
alternate title whose season is another's number), or only an episode Sonarr would not ask for by that
number, no file is compared; the profile still judges. Sonarr's API does not tell whether an alternate
title replaces the series' own in a search, so both numbers count.

The upgrade rule stays off for a series' text search. The number is the *arr's scene absolute
number, which predatarr does not store (its `absolute_episode` is the *arr's own numbering, and
the two differ wherever a scene mapping exists), and anime release names do not give an episode
the parser is sure of; a file picked by the wrong numbering would remove a wanted release. The
releases an item already had are left out by name instead (indexer-proxy §5.12). Diagnostics count
these requests under `season_search` (a series) or `item_with_file`/`item_without_file` (a movie);
`text_search` is what is left: text that names no one item.

**RSS releases that name an item (2026-12-26).** With every profile in use as the judge, one
permissive profile lets most of an RSS page through. The *arr maps each of those releases to an item by
its name, and the title index can do the same for many. So a release that surely names one library item
is judged by that item alone. "Surely" is the title index's `sure`, and all of this must hold:

- the release carries the *arr's own title of the item (`TitleIndex::find` → `Own`; after a rename that
  is the renamed name), and a movie's release also its year, one more or less;
- no other reading leads to another item: not a shorter title in front of a number (`Area - 88` with
  `Area` and `Area 88` in the library), not a title that is no match key but that the *arr knows its item
  by (one of a single season, one a person blocked, one in a language the instance did not ask for, one
  too short, too common or too long);
- no id the feed attaches (`tmdbid`, `imdbid`, `tvdbid`) is another one than the item's;
- the filter's snapshot has the item and its profile.

Anything else is judged by every profile in use, as before. It needs language titles on for the instance
(the index covers only those). A movie's file counts as in a search. A series' does not: a release may
carry the scene's episode numbers, which predatarr does not store, and a file picked by the wrong number
would remove a wanted release. The guards of §3.2 hold as for every RSS page. Diagnostics count these
releases under `rss_item`.

`filter_rss_items` (§7) is `log` at first: whatever the item's profile would remove beyond the others is
listed in the recent removals (`would`) and marked `would_filter` in the request log, but it stays on the
page and does not count as removed.

### 3.2 Paging (the *arr's search loop)

The *arr asks for the next page while a page holds `limit` releases (indexer-proxy §12.5, language-titles
P5), and stops at the first shorter one. A filtered page is shorter, so filtering page 0 of a 300-result
search would hide pages 1 and 2. Rules, per request kind:

- **Searches (id or text), in `on` mode** (`log` changes nothing the *arr sees, paging included). At `offset=0`, when the upstream page was full, the proxy fetches the
  following upstream pages itself (through the cache and the budgets, like any request) until a short
  page, a page that brings no new release, or the *arr's own cap of 1 000 results and 10 pages (§13 P2),
  filters all of them, and answers with every kept
  release in one page (the *arr accepts a first page larger than `limit`, language-titles P5). Any
  `offset > 0` request is answered with an empty valid page, so the *arr ends there. The upstream traffic
  is the same the *arr would have caused by paging itself, and every page is cached for the next
  instance.
- **RSS.** The *arr never asks for a second RSS page, not even with 2 500 releases newer than its
  last sync (§13 P3), so filtering an RSS page hides nothing behind it. The oldest release of a filtered
  RSS page is always kept, so the *arr's "covered since last sync" date check sees the same oldest date as
  before.
- **Never empty an RSS answer.** The *arr's indexer save and test send an RSS-shaped search and fail
  when it holds nothing (indexer-proxy §12.3). An RSS page that would be filtered to zero releases is
  sent unfiltered.

## 4. Rules

A release is removed when at least one rule says *no* for every profile that judges it (§3.1). The
reasons are recorded per removal (§7).

### 4.1 R1 `quality_not_allowed`: the profile does not allow the release's quality

The parsed quality (§5) must be known and listed in the profile, with `allowed` false on its item and its
group. A quality the profile does not list at all is *unknown* (the *arr's list and ours may differ). An
`Unknown` parse is *unknown*, even though the *arr itself would reject a release of unknown quality
unless the profile allows `Unknown`.

### 4.2 R2 `below_min_format_score`: the custom-format score cannot reach `minFormatScore`

The score is an interval `[low, high]` (§6.3). The release is removed when `high < minFormatScore`.

### 4.3 R3 `not_an_upgrade`: the item's file is already as good or better (switch `filter_upgrades`)

Only for the requests marked in §3.1, and only when the item has a file with a known quality and
custom-format score (the per-file score comes from `GET /api/v3/moviefile`, see queue-automation). The
*arr's rules, the same ones `queue::verify::arr_upgrade` applies to downloads, give a definite *no* when:

- the profile does not allow upgrades; or
- the file meets the cutoff: the *arr says `qualityCutoffNotMet = false` and the file's score is at least
  `cutoffFormatScore`. One release passes all the same: a revision (`PROPER`/`REPACK`/`v2`+, §5.4) of
  the file's own quality, which both *arr take at the cutoff whatever it scores (§13 P17). It is
  *unknown* (`upgrade_revision`), as is a revision whose quality predatarr cannot read, unless
  "Propers and Repacks" is `doNotPrefer`: then the cutoff refuses it too; or
- the release's quality is known and ranks **below** the file's in the profile; or
- the qualities rank equal (same quality, or same group), the release carries no revision above the
  file's (no `PROPER`/`REPACK`/`v2`+, §5.4), and the release's `high` score is below
  `file score + max(1, minUpgradeFormatScore)`; or
- the qualities rank equal, the release carries no revision, the file is one (the *arr's
  `quality.revision` of the file: version above 1, or `real`), and the *arr prefers revisions: its
  "Propers and Repacks" (`downloadPropersAndRepacks` of `config/mediamanagement`, read with every
  sync) is `preferAndUpgrade` or `doNotUpgrade`. Both *arr then answer "Existing file on disk is of
  equal or higher revision" before any score is read (§13 P12), so a first release in the wanted
  language never replaces a PROPER of the same quality. With `doNotPrefer` the score decides as
  above; an *arr that does not say leaves the release *unknown* (`upgrade_revision`).

Anything else (better quality, unknown quality, a revision, an unknown file) is *unknown* and kept.
The explanation (§8) shows the file's side as `file.revision`: `first`, `held` or `unknown`.

Interactive searches cannot be told apart from automatic ones (indexer-proxy §12.5), so with this rule
on, an interactive search in the *arr no longer lists the releases its own "Not an upgrade" rejection
would have greyed out. That is the reason for the separate switch.

Releases in the wanted language can then be sent to Sonarr hunt after hunt and
never be grabbed: the episode's file is a PROPER, the releases are not. Such items now show the
warning `file_revision`, and the instance's profile check counts them and warns
(`propers_preferred`, SPEC §6.2) with the way out: "Do not Prefer".

### 4.4 R4 `size_limit`: the size is outside what the *arr takes for the quality

The *arr has a smallest and a largest size per quality, in MB per minute (Settings → Quality), and a largest
size for any release (Settings → Indexers → Maximum Size). Both are read with every sync. All 13 probed
versions compute alike (§13 P19): the limit is rounded to whole bytes per minute and multiplied by the
minutes; a size equal to it is taken, a size of 0 (the indexer does not say) is always taken, and a limit of
0 or none is no limit.

| Item | Minutes |
|---|---|
| Movie | its runtime |
| Episode | its own runtime, or the series' when it has none |
| Several episodes, a season pack | the sum of their minutes |

The rule needs a library item: the one searched for, or the one an RSS release surely names (§3.1). The latter
counts as `filter_rss_items` says: with `log` a removal for its size or a tag is only recorded. Without an item
only the maximum for any release counts. The answer is
*unknown*, and the release stays, when:

- the *arr does not know the runtime. It then assumes one (Radarr 110 minutes, Sonarr 45 for some new
  episodes), but may learn the real one before predatarr's next sync;
- the name does not say which episodes it is, or names one that is not in the library;
- the name may be a special's (`OVA`, `Special`): Sonarr does not check the size of some of them;
- the *arr lists no size for the quality (`size_quality_not_listed`).

**Series numbered another way.** With scene numbering (`useSceneNumbering`) or an alternate title bound to a
season, and for absolute numbers, a release's number may mean another episode than the same number in Sonarr.
Then a release is removed only if it is too small for the shortest episode or too large for the longest one,
times the number of episodes; season packs of such a series stay.

An unknown quality is the doubt of R1 alone.

### 4.5 R5 `release_profile`: a release profile refuses the words of the title

Release profiles (Settings → Profiles → Release Profiles) refuse a release that holds none of their required
terms or one of the ignored ones. The enabled ones are read with every sync. The versions agree (§13 P20):

- **Text** counts anywhere in the full title, in any case, spaces and dots as written.
- **`/pattern/`** is a regular expression and minds the case unless it ends in `/i`. It runs within the bounds of §6.4.
- **For which release:** a profile with tags is for items with one of them, one with an indexer for the
  releases of that entry of the *arr. A profile with tags is for no release without a library item.

*Unknown*, unless another term settles it: a pattern that does not run here, modifiers other than `i`, `m`
and `s`, text around a pattern, letters whose upper and lower case disagree (`ı`), a profile for one indexer
when more than one entry of the *arr may have asked (the combined entry of indexer-proxy §5.6 beside the
indexer's own), and a profile with a setting this predatarr does not know.

R4 and R5 do not depend on the quality profile, so they reject for every profile alike. The reason shown is the first
that applies in the order quality, score, size, words, upgrade. Like R1 and R2 they have no switch of their
own, and with `on` they also hide releases from an interactive search.

### 4.6 Not in v1

| Rejection in the *arr | Why not yet |
|---|---|
| Profile language (Radarr's own profile setting) | Language custom formats are judged (§6.5); the profile's language field is a follow-up on the same facts |
| Unknown movie or series, not monitored, not wanted | A release that surely names an item is judged by it (§3.1); that a release names none is a separate, riskier decision (§14 D3) |
| Blocklist, history, delay profiles, seeders, free space, age | The *arr's own state |
| Names the *arr parses higher than their files turn out (`HR.WS.PDTV` grabbed as HDTV-720p, refused as SDTV) | No evidence yet which markers always over-claim. predatarr records each listed download's claimed and actual quality first (queue-automation §10, `GET /queue/quality-claims/summary`); a rule follows only for markers whose files are nearly all `lower` |

## 5. What a name says

`src/filter/quality.rs`, `src/filter/title.rs`, `src/filter/facts.rs`. What the *arr read in a name depends
on the order of their patterns and on their fallbacks more than on the tags in it: the last source counts
and the first resolution, `720p.WEB` is HDTV to Radarr and WEB-DL to Sonarr, a Blu-ray with `XviD` in its
name is 480p whatever else it says. So predatarr runs their rules: the parts of `QualityParser`, `Parser`
and `ReleaseGroupParser` that decide, ported from their source (GPL-3, THIRD-PARTY.md). Most lookarounds
are checked in code, so nearly all patterns run on the `regex` crate's linear engine. Where a name takes
a way the port does not follow, the answer is *unknown*.

### 5.1 Versions

The supported versions do not read alike. The quality patterns changed four times in each *arr; the
versions are the oldest in which each change was seen:

| | Radarr | Sonarr |
|---|---|---|
| 0 | 5.0 | 4.0.0 |
| 1 | 5.14: `WEB.AVC` and `WEB.HEVC` are WEB-DL, `480i` a resolution, `Hybrid-Remux` and a remux without a source remuxes; `TELESYNCH`, `NEWCAM` | 4.0.5: `480i`, a remux without a source |
| 2 | 5.28: `1080p.Hybrid.WEB`, `UHDBDRip`, `HD-DVDRip`, `[4K]` | 4.0.9: `WEB.AVC`, `WEB.HEVC` |
| 3 | 7.1: H.266 | 4.0.15: `Hybrid-Remux`, `Bluray-576p` |

A name with one of the words that changed is read by each of them **from the instance's version on**, and
the quality is known only when they agree (`versions_differ` otherwise). The version is the one of the
last sync. The *arr may have been updated since, but it never goes back, so the newer readings always
count and the older ones do not: for an up-to-date *arr nothing differs. Without a version every supported
one counts. The same bound holds for episodes (§6.5), editions and languages; groups and the movie's name
are what all versions read.

A later version may read something else again. `docs/specs/release-filter-probe/versions/probe.sh` asks
every version in its list the same 2 000 names and prints what changed from each to the next. Add a new
version there; the test over its recording (§11) names every answer the port no longer gets right.

### 5.2 Qualities

As `ParseQualityName` does it, `_` being a space:

1. `Raw-HD` is Raw-HD, unless the name is a disk image's (below).
2. The **last** source marker, with the **first** resolution:

| Marker | Quality | Without a resolution |
|---|---|---|
| `BluRay`, `HD-DVD`, `BDMux`, a `BD` that does not end the name; in Radarr also `BD25`, `BD50`, `BDISO`, `UHDBD`, `BR-DISK` | `Bluray-<res>`; a remux at 1080p or 2160p is `Remux-<res>` (Sonarr: `Bluray-<res> Remux`), a disk image in Radarr `BR-DISK`, and with `XviD` or `DivX` it is `Bluray-480p` | 720p, a remux 1080p |
| `BDRip`, `BRRip`, `BDLight` | `Bluray-<res>` | 480p |
| `WEB-DL`, `WebHD`, `AmazonHD`, `iTunesHD`, `NetflixHD` and the like; a bare `WEB` beside a resolution, in front of a codec (`.WEB.x264`), behind `AMZN`, `NF` or `DP`, or in capitals at the very end | `WEBDL-<res>` | 480p, `[WEBDL]` 720p |
| `WEBRip`, `WEB-Rip` (behind a resolution, `1080p.WEB-Rip`, it is WEB-DL) | `WEBRip-<res>` | 480p |
| `HDTV` | `HDTV-<res>`, with `MPEG2` in capitals `Raw-HD` | `SDTV`, `[HDTV]` 720p |
| `PDTV`, `SDTV`, `TVRip`, `DSR` | `HDTV-1080p`, `HDTV-720p` (`HR.WS` too) or `SDTV` | `SDTV` |
| `DVD`, `DVDRip`; in Sonarr also `PAL`, `NTSC` | `DVD` | `DVD` |
| Radarr alone: `DVD-R`, `DVD5`, `DVD9`; `R5`, `REGIONAL`; `SCR`, `DVDSCR`; `TS` with a separator behind it, `TELESYNC`, `HDTS`; `TC`, `TELECINE`; `CAM`, `HDCAM`; `WORKPRINT` | `DVD-R`, `REGIONAL`, `DVDSCR`, `TELESYNC`, `TELECINE`, `CAM`, `WORKPRINT`; TELESYNC keeps the resolution for a resolution condition | the same |

3. Without a source: a remux by its resolution; a `BD` or `WEB` in an anime's brackets (`[BD 1080p]`,
   `(WEB 1080p)`); a resolution alone, as HDTV or as the source its file extension stands for (`.mkv` is
   WEB-DL to Radarr and HDTV to Sonarr, `.m2ts` a Blu-ray, `.iso` a DVD); `x264` alone, `SDTV`; markers
   joined to other words (`bluray1080p`, `HD-TV`); the extension alone.

Below 720p everything is 480p, except `576p` on a Blu-ray (`Bluray-576p`; in Sonarr since 4.0.15 and
never for a rip). A resolution is `360p` to `2160p`, `960p` (720p), `1440p`, `1080i` and `FHD` (1080p),
one of the sizes `640x480`, `848x480`, `1280x720`, `1920x1080`, `3840x2160`, or `4K` next to `UHD`,
`HEVC`, `BD` or `H.265`; `UHD`, and `[4K]` in brackets, count as 2160p when the name has none of these.
Other sizes (`1440x1080`), `4K` alone and glued ones (`720p50`) are none.

A **disk image** (`BRDISKRegex`, Radarr alone) is a Blu-ray named with a disc's codec (`AVC`, `HEVC`,
`VC-1`, `MPEG-2`), `BDMV` or `ISO`, a `COMPLETE` or `Disc` one, or a name with `BD50`, `UHD66`, `3D BD`,
`Full BluRay` and the like, when no word of an encode or a remux stands in it (`x264`, `H.265`, `720p`,
`BDRip`, `REMUX`, `MKV`, `XviD`, `DVD`, `German … DL`, `1080p` with `HEVC`). A German Blu-ray with a
disc's codec is a remux to Radarr (`2020.German.DL.1080p.BluRay.AVC`).

### 5.3 What stays unknown

| Reason | The name |
|---|---|
| `too_long`, `control_character` | is over 512 bytes; has a control character |
| `odd_character` | has a character .NET takes for another kind than Rust does: combining marks, joiners, digits of other scripts, `²`, `½`, the Kelvin sign, the Turkish `İ` and `ı`, wide letters and those beyond 16 bits. Letters of every script are fine |
| `reversed` | is written backwards (`p0801`, `20E10S`); both *arr turn it around, each in its own way |
| `no_source_no_resolution` | is `Unknown` to every version. predatarr does not claim that: a newer version may know a marker these do not, and a wrong `Unknown` would remove releases it accepts |
| `versions_differ` | is read differently by the versions the *arr may have (§5.1) |

### 5.4 Revision and release group

**Revision.** `PROPER`, `REPACK`, `RERIP`, `v2`…`v9` or a `REAL` in capitals put the release above the
first (the *arr: version 2, or `real` 1). R3 needs no more than that: such a release makes it *unknown*
at equal quality (§4.3), also when the file meets the cutoff, because it may be the *arr's "proper"
upgrade. The other way round is certain: a
release without one never replaces a file that has one while the *arr prefers revisions (§4.3).

**A `[Group]` in front** (anime): the text of the first bracket, when it has no `.` (a name such as
`[Nekomoe.kissaten]` looks like a website and is dropped first), no inner bracket, no outer whitespace,
is no checksum and no quality word (`[1080p]`, `[x264]`, `[BD]`: Sonarr reads them as a group, Radarr
not), and the name follows it. `[Group][Second]` is *unknown*: Sonarr reads both brackets as the group,
Radarr the first. This reading wins over a `-GROUP` at the end.

**Any other name.** Both *arr first cut off the file extension, a torrent site's tag at the very end
(`[rartv]`, `[rarbg]`, `[ettv]`, `[cttv]`, `[publichd]`) and the words a poster adds (`-xpost`,
`-Obfuscated`, `-postbot`, `-Rakuv…`; `-Obfuscation` in Radarr alone). Then Radarr goes on with its simple
title (§6.2) and Sonarr behind the episode number, so the name itself never gives a group (`Spider-Man`).
What counts is, in this order:

1. a group they know by name, wherever it stands (`KRaLiMaRKo`, `E.N.D`, `D-Z0N3`, `YTS.MX`, `[QxR]`; the
   lists grew with the versions);
2. the last `-WORD` or `-TWO-WORDS` that is not the tail of a tag (`WEB-DL`, `Blu-Ray`, `DTS-HD`, `-ES`,
   `-EN`, `-CAT`; in Radarr since 5.28 also `-GER`, `-ENG` and others) and has no resolution behind it, or
   a `[WORD]` at the very end. A number, eight hex digits and `S01` are no group.

`title::groups` collects what the versions read. One answer is the group; "" means that every version
reads none, which fails every group condition; several are *unknown*, though the languages are read with
each of them (§6.5).

**A group that is not sure** still leaves many conditions sure. A `ReleaseGroupSpecification` is asked
about every group a version may read (`title::possible_groups`) and is *unknown* only when they answer
differently (diagnostics reason `group_may_match`). Where the port does not follow a name (a website in
front, no year in a movie's), that is none, any word, any two joined by one dash and the groups known by
name; there a bracket, a character outside ASCII or more than 120 words keep it *unknown* (`no_group`).

## 6. Custom formats

`src/filter/formats.rs`. Built once per instance from `arr_cache.custom_formats_json` and rebuilt when
the cache row changes (its `fetched_at`); a release is then judged with no allocation beyond its tokens.

### 6.1 Matching (the *arr's semantics)

A custom format matches when every **group** of its specifications matches, a group being all
specifications of one implementation. A group matches when none of its `required` specifications fails
and at least one of its specifications passes. `negate` flips a specification's own result before that.
With three values (Kleene logic): a failing required spec makes the group *no*; else a passing spec makes
it *yes*; else an unknown spec makes it *unknown*; else *no*. A format is *yes* when all groups are *yes*,
*no* when any is *no*, otherwise *unknown*.

### 6.2 Specification types

| Implementation | Evaluated as | Unknown when |
|---|---|---|
| `ReleaseTitleSpecification` | regex, case-insensitive, on the title without its file extension (`XviD`, `AVC` and `DV` at the end count as one). Sonarr: as it is, and a `[Group] Name [05]` also as its anime rules rewrite it. Radarr: its `simpleReleaseTitle` (§13 P5), with the movie's name replaced by `A Movie`, or `A.Movie` when the name has a dot. `title::simple_title` finds where the name ends: at the year, of a row of years at the last | the pattern does not compile, is over 1 000 chars, or hits the backtracking limit; Radarr: the end of the name is not sure (no year; a bracket or website in front; a resolution, a language or an edition in front of the year); Sonarr: the two forms answer differently, or a Chinese name behind the group |
| `SourceSpecification` | the parsed source against the format's source value (Radarr and Sonarr enums, §13 P4) | the quality is *unknown* |
| `ResolutionSpecification` | the parsed resolution | the resolution is *unknown* |
| `QualityModifierSpecification` (Radarr) | the quality's modifier: regional, screener, rawhd, brdisk, remux (a DVD image is the remux of a DVD) or none | the quality is *unknown* |
| `SizeSpecification` | the release size against `min`/`max` (GB, as the *arr defines them) | the size is 0 |
| `ReleaseGroupSpecification` | regex on the parsed group (§5.4); fails for a release without one | a group that is not sure when a word of the title could be it (§5.4), or the regex is unusable |
| `LanguageSpecification` | the release's languages (§6.5) contain the value; `exceptLanguage`: contain another; `Original` (-2) is the item's original language | the languages are *unknown*; `Original` without a known item; a language id the table lacks |
| `IndexerFlagSpecification` | the flag bits of the release (§6.5) | — (always known: from the feed the proxy passes on) |
| `ReleaseTypeSpecification` (Sonarr) | single episode, multi-episode or season pack from the title (§6.5) | a numbering predatarr does not read for sure |
| `EditionSpecification` (Radarr) | regex on Radarr's parsed edition, "" when none (§6.5) | an edition word in a name whose end is not sure; `Encore` and `Redux` before 7.1, which made them editions |
| `YearSpecification` (Radarr) | the year in the title, else the movie's | no year and no known movie, or it is not sure which of two years it is |
| anything else | — | always |

### 6.3 Score

For each format in the judging profile's `formatItems` with a non-zero score: *yes* adds the score to
`low` and `high`; *unknown* adds it to `high` when positive and to `low` when negative. The release's score
is then known to lie in `[low, high]`. Formats missing from `formatItems` score 0, as in the *arr.

### 6.4 Bounds on external patterns

Patterns come from the *arr's API and are untrusted input: at most 1 000 characters each,
at most 2 000 specifications per instance, compiled with `fancy-regex` with a backtrack limit of 100 000
steps and a compiled size limit of 1 MiB; a failure on any of these makes that specification *unknown*
and is counted (shown on the report page, §8). A pattern that hits the backtracking limit once stays
*unknown* until the engine is rebuilt: in the trial a pathological pattern took 3–5 ms per title to reach
the limit, too much to pay on every release of every page. Titles are at most 512 bytes (§5.3). The title
is matched as given, never interpolated into a pattern.

The patterns are .NET regular expressions (`src/filter/pattern.rs`). Syntax with a clear Rust equivalent
is translated: character-class subtraction `[a-z-[aeiou]]` becomes `[a-z--[aeiou]]`, and what .NET reads
literally is escaped (`[` and `&&`/`~~`/`--` inside a class, `{,n}`). .NET-only constructs (conditionals,
balancing groups) are *unknown*. fancy-regex 0.20 accepts lookbehinds of varying length but answers some
wrongly: a word boundary after the start of one (`(?<=\b(19|20)\d{2}\b.*)proper` misses
`Movie 1999 proper`). A varying-length lookbehind that holds any assertion but a start anchor is
therefore refused (*unknown*); fixed-length ones, and `(?<=^|[\s.-])`, run.

### 6.5 Release facts: languages, flags, release type, edition, year

`src/filter/facts.rs` and `src/filter/language.rs`. The filter needs what the *arr will decide, not the
truth, so these port the *arr's own code and are checked against it by the
corpus (§11). Each fact is the *arr's value or *unknown*.

**Languages** (`AggregateLanguages`). In this order:

1. The feed's `language` attributes, mapped by the *arr's language names (`IsoLanguages.FindByName`, any
   case; Radarr has no Flemish there). Torznab: one language per attribute, a comma list is one unknown
   name; Newznab: a comma list (P7). If there are any, they are the languages and the title is not read.
2. A MULTi title (`[_. ]multi[_. ]`) with no feed languages: the languages of the *arr indexer entry's
   multi-language setting, when it has one (P7: `MULTi.FRENCH` on a German-multi indexer is German only).
   predatarr reads the setting of its proxied entries in the library sync (`arr_cache.indexers_json`: base
   URL and setting, never a key): an indexer's own entry (`/torznab/<inst>/<indexer>`) or its protocol's
   combined entry (`/torznab/<inst>/torrent|usenet`, indexer-proxy §5.6). No entry, two entries for one
   target that disagree, or an own and a combined entry that disagree (predatarr cannot tell which one
   asked) leave MULTi titles *unknown*.
3. Otherwise `LanguageParser.ParseLanguages` on the text the *arr parses: Sonarr's release tokens (after
   the last season/episode number, an absolute one such as ` - 05` or `.-.05` included), Radarr's simple title with the release group replaced by `RlsGrp`.
   predatarr reads every text it can be (Sonarr: the whole title and the part after the episode number;
   Radarr: with each group one of its versions reads, §5.4) and answers only when all agree. Language words of an episode title (Sonarr) or of the movie's name repeated after the
   year (Radarr) are dropped by the *arr: when such a name names a language the title also names, the
   answer is *unknown*; Sonarr needs the episode titles for that, so a title that names a language and
   whose episodes are not known is *unknown*. An absolute number may mean any episode: there every title
   of the series that names a language counts, provided the library has that many episodes.
   A release's season and episode find the title by the numbers Sonarr searches by (`item.search_numbers`,
   §3.1), the scene's where it has them; where they may mean several episodes, all their titles count.
4. No language, or only `Unknown`: the item's original language (needs the item).
5. `Original` in the list (German `DL`, `ORIGINAL`): replaced by the original language, or by `Unknown`
   when that is already in the list.

**Versions.** The ported `LanguageParser` is the one of Radarr since 5.27.5 and Sonarr since 4.0.10. The
ones before know fewer languages and partly no `German.DL`, so little would be left that all agree on.
So for an instance of an older version every language that comes from the name is *unknown*
(`old_version`), while the feed's and a MULTi setting's stay known. `Irish` needs Radarr 7.0. A new
version rebuilds the filter.

**The item.** A search names its item (§3.1). An RSS or text-search release names one when it carries the
*arr's own title of exactly one library item (`TitleIndex::find` → `Own`, the language-titles index); only
for instances with `titles_enabled`. Original languages are the *arr's (`item.original_lang_raw`).

**Indexer flags** (`TorznabRssParser.GetFlags`): `downloadvolumefactor` 0 freeleech, 0.5 halfleech, 0.25
freeleech75, 0.75 freeleech25; `uploadvolumefactor` 2 double upload; a `tag` attribute `internal` or
`scene`. The proxy passes `tag` on for this. A Newznab feed gives no flags (P8). Bits per *arr as P4.

**Release type** (Sonarr): one `SxxEyy` group is a single episode or several (`E01E03`, `E01-E03` and
`E01-03` all count from the first number to the last), a bare `Sxx` a season pack, an anime
`[Group] Name - 12` a single episode. So is `[Group] Name S2 - 05`: Sonarr leaves the `S2` in the name and
reads the absolute episode 5 (predatarr itself keeps the 2: for dubs, new releases and confirmed
numberings such a name speaks for season 2). Sonarr tries about a hundred patterns in turn, so any other number one of them
could take makes the answer *unknown*: a second numbering, a date, `S01.Part.2`, `1x05`, `S01E05_720`,
`S03.720`, a number of the name beside a checksum. Since 4.0.9 an anime's season pack is one whatever
numbers stand around it (`[Group] The 100 S02 [1080p HEVC-10]`); before, the `100` or the `10` was an
episode.

**Edition and year** (Radarr): `ParseEdition` (`^.+?` + `EditionRegex`) on the simple title; the year at
which the name ends, else the movie's. Where the end of the name is not sure (§6.2), a title without any
edition word still has no edition, the only year in it is the year, and one without any language word
names no language.

## 7. Modes, counting and the report

Instance settings (flat, like `titles_*`):

| Setting | Values | Default |
|---|---|---|
| `filter_mode` | `off` (nothing judged), `log` (judge and count, remove nothing), `on` (remove) | `off` |
| `filter_upgrades` | apply R3 | `true` |
| `filter_rss_items` | an RSS release that surely names one library item (§3.1): `off` (every profile in use judges it), `log` (as `off`, and record what the item's profile would remove as well), `on` (the item's profile judges it). `filter_mode` still decides whether anything is removed | `log` |

Counting, per instance and UTC day, in memory and flushed with the other indexer counters (every 2 s):
`judged`, `removed`, `kept_unknown` (kept because something was *unknown*), `kept_guard` (kept by the RSS guards of §3.2), and
removals per rule. Stored in `filter_day (instance_id, day, judged, removed, kept_unknown, kept_guard,
quality_not_allowed, below_min_format_score, not_an_upgrade, size_limit, release_profile)` (migrations `0026`, `0140`), trimmed after a year. In `log` mode `removed`
counts what *would* have been removed.

The last 200 removals per instance (title, indexer, rule, the profile that decided, time) are kept in
memory only (they hold public release names, but nothing needs them after a restart), for the report.

A release counts as `kept_unknown` only when no judging profile wants it for sure and at least one
could not decide a rule. One profile that surely keeps it (its quality allowed, its score surely at
the minimum, the upgrade rule surely passing or not applying) makes it a sure keep, whatever the
other profiles could not decide: knowing more would not remove it. Before 2026-10-29 the first
keeping profile decided, so an RSS release that the lowest-id profile could not judge counted as
unsure even when another profile surely wanted it.

### 7.1 Diagnostics: why releases stay unsure

To find what to teach the filter next, every `kept_unknown` release is diagnosed in the proxy path
(`src/filter/diag.rs`) and counted per instance, in memory, since the server started:
`GET /api/v1/instances/{id}/release-filter/diagnostics?samples=<key prefix>&recent=0–50`, mirrored by the AI API.
The Release filter page shows it as *Why releases stay unsure* (loaded when opened): the rules that could
not decide, what was unknown, the formats and profiles behind it, the last unsure releases, and the
examples of one key at a time.

| Part | What it counts |
|---|---|
| `scopes` | every judgement by case of §3.1 (`rss`, `rss_item`, `text_search`, `id_not_in_library`, `item_without_profile`, `season_search`, `item_without_file`, `item_with_file`): judged, removed, kept sure, kept unsure, kept by the guards, removals per rule |
| `routes` | unsure releases per rule that could not decide for some profile: `quality_unparsed`, `quality_not_listed`, `score` (the interval straddles `minFormatScore`), `upgrade_release_quality`, `upgrade_file_quality`, `upgrade_revision`, `upgrade_score`, `size_runtime`, `size_quality_not_listed`, `release_profile_indexer`, `release_profile_word`, `no_profiles` |
| `only` | releases with exactly one route: deciding that one would decide them |
| `quality_unparsed` | why the quality is unknown (`Parsed::unparsed`, the reasons of §5.3) |
| `quality_not_listed` | parsed qualities a judging profile does not list |
| `formats` | each scored format left unknown in a straddling score: how often, how often it was the only thing left (`only`), and its unknown conditions as `Implementation 'name': why` (`no_group`, `group_may_match`, `name_not_sure`, `name_changes_match`, `pattern_limit`, `quality_unknown:<reason>`, `no_size`, `size_at_limit`, `languages:<reason>`, `original_language_unknown`, `edition_unknown`, `year_unknown`, `release_type_unknown`, and for conditions never evaluated `not_supported`, `invalid`, `unknown_language_id`, `over_spec_budget`) |
| `languages_unknown` | why the languages were unknown (`language::Unsure`): `multi_setting_unknown`, `old_version`, `no_text`, `readings_disagree`, `movie_name_language`, `episode_titles_unknown`, `episode_title_language`, `no_item`, `original_unknown` |
| `upgrade`, `profiles` | upgrade-rule reasons; unsure releases per profile |
| `sample_keys`, `samples`, `recent` | up to 5 examples per key (`route:`, `quality:`, `not_listed:`, `format:<id>`, `languages:`; at most 300 keys) and the last 50: title, scope, indexer, item and file, quality and its reason, group, languages and their reason, and every profile's answer with its unknown formats and conditions. `samples=` picks the keys by prefix |

Counters hold at most 500 keys each (the rest under `(other)`). `explain` (§8) gives the same
reasons for one title: `quality_unparsed`, `languages_unknown`, each profile's `doubts` and each
unknown format's `unknown` conditions.

## 8. API and GUI

| Endpoint | |
|---|---|
| `GET /api/v1/instances/{id}/release-filter?days=1–90` | mode, the per-day counters, the recent removals, and the engine state: profiles known, formats known, specifications *unknown* by implementation, patterns that failed to compile (names only) |
| `GET /api/v1/instances/{id}/release-filter/rules` | the quality profiles (with `minFormatScore`, cutoffs, format scores) and custom formats (with specifications) the filter judges with, as read at the last sync, the size limits and release profiles (`limits`), and the profiles in use; 404 while the filter is off |
| `GET /api/v1/instances/{id}/release-filter/explain?title=&size=&indexer=&query=` | one release judged as the proxy would judge it in an answer to `query` (the *arr's Torznab query as the request log shows it; absent: RSS) from `indexer`: parsed quality, group, revision, languages and other facts, the library item and file used, the sizes taken and the minutes counted (`size_limit`, `size_maximum`), the answer of each release profile that is for the release (`release_profiles`), and for **every** judging profile the quality's place (allowed, not allowed, not listed, unknown), the score interval, each scored format's answer and the rule that rejects it or whether it stayed unsure. The feed's attributes are not known here, so none are assumed (flags and feed languages differ from a real answer) `recorded`: the verdict is that of the item an RSS release names, which the instance only records (`filter_rss_items` `log`) |

Session cookie or API key, read permission like the other instance reads; the AI API (`/api/v1/ai`)
mirrors all three, so a running server's judgements can be checked against the real profiles. No writes besides the settings
(the existing `PATCH /instances/{id}` with `settings`). The answer also carries the server's UTC day (`today`), so the page fills the days without reading the clock.

- **Instance settings:** a "Release filter" section (its switch turns the mode to `log`) with the mode and the upgrade switch, explaining that
  `on` also hides rejected releases from interactive searches.
- **Release filter page** (`/indexers/filter`, Smart Indexing group): per instance the counters (stacked chart per
  day: kept, removed by rule), the recent removals table, and the engine state with the unsupported
  specifications, so a user can see why little is removed. Below them, while the filter runs, **Try a
  release** (`explain`: a name, optionally its size, indexer and the query, then the verdict and what every
  profile answered) and **What it judges with** (`rules`, loaded on opening).
- **Smart indexing flow:** stage 5 becomes *Working* and links to the page.

## 9. Interplay

- **Language titles.** The filter judges the renamed title (what the *arr will parse). Releases added by
  an expansion are judged like the others.
- **Cache.** Untouched: entries stay raw; the `X-Predatarr-Cache` header describes the base search.
- **Hunt purge.** Unchanged. A hunt whose search is filtered to nothing finds nothing, as it would have in
  the *arr.
- **Release check (SPEC §6.4).** It asks the *arr, whose search comes through the proxy, so it sees the
  filtered answer, the same releases the *arr can grab.
- **Queue automation.** Independent; R3 and `arr_upgrade` share the rule code.

## 10. Performance

| Measure | Budget | Measured 2026-12-26 (`tests/bench.rs`, release build) |
|---|---|---|
| Read and judge 100 releases never seen before, 46 scored formats (the corpus formats twice), 1 or 6 profiles | p99 < 10 ms | 4.8–5.8 ms |
| The same 100 releases again (RSS polls, cache hits) | p99 < 2 ms | 0.2 ms with 1 profile, 0.55–0.8 ms with 6 |
| Engine build (compile all patterns) | < 200 ms, off the request path | 10–11 ms |

The first draft's 2 ms budget for a cold page was missed: patterns with lookarounds go through
fancy-regex's backtracking VM, about 50 µs per release for 46 formats. Two measures keep that off the
common path: what a name says, its facts and its matches are remembered per instance (up to 20 000 each,
emptied when full, rebuilt with the engine), and a group stops at its first failing required or first
passing optional specification. Reading a name costs 4–7 µs, its facts 9–14 µs. A cold page only comes
with an indexer call, which takes hundreds of milliseconds anyway.

Sizes and release profiles are judged anew for every release, since they depend on the item and on the entry
that asked. The benchmark's 50 words and patterns in two release profiles add about 0.1 ms to a page: the title is
put into upper and lower case once, not per word.

## 11. Tests (all in containers)

| Where | What |
|---|---|
| `src/filter/quality.rs`, `title.rs` unit tests | 121 name shapes with the quality, 47 with the group and 23 with the simple title that every probed version gives them; what the versions read differently; that they differ only by the words of `CHANGED`; revisions; the names of §5.3 |
| `tests/filter_corpus.rs`, all versions | `tests/fixtures/filter-versions.json`, 1 000 names per *arr read by 7 versions of Radarr and 6 of Sonarr (`docs/specs/release-filter-probe/versions/probe.sh`): whatever predatarr is sure of for an instance of some version (quality with source, resolution and modifier, revision, group, simple title, edition, year, episodes, languages) must be the answer of that version and **each** later one, for every version and for an unknown one; a quality they all read alike must be known. A format for exactly the group a version reads must not fail |
| `tests/filter_corpus.rs`, one version | the recorded corpus (`tests/fixtures/filter-corpus.json`, made by `docs/specs/release-filter-probe/probe.sh` from the pinned Radarr 7.0.3 and Sonarr 4.0.20, with a small library of known original languages): for every title where predatarr returns a quality, the *arr's quality name, revision and group must be equal; where it returns languages, an edition, a year or a release type, those must be the *arr's; for every recorded custom format, predatarr's *yes*/*no* must equal the *arr's match, and *unknown* is allowed; the same for the attribute probe's releases (feed languages, flags, multi-language setting) that pass through the proxy. Zero disagreements is the exit criterion, and languages must be known for over 75 % of the titles with an item |
| `src/filter/language.rs`, `facts.rs`, `pattern.rs` unit tests | parser cases (German DL/ML, `WEB-DL`, Sonarr's first case-sensitive match), the aggregation order, the versions, flags, episode forms, languages beside an absolute number, editions, .NET pattern translation and refused lookbehinds |
| `src/filter/formats.rs` unit tests | group semantics with `required` and `negate`; three-valued results; score interval; unusable and catastrophic patterns become *unknown* within the time limit |
| `src/filter/judge.rs` unit tests | R1–R5 table-driven, several profiles (RSS), the upgrade cases of §4.3 |
| `src/filter/limits.rs` unit tests | minutes of movies, episodes, packs and series numbered another way; terms, patterns, tags and indexers |
| `tests/filter_limits.rs` | `tests/fixtures/filter-limits.json`, what 7 versions of Radarr and 6 of Sonarr said about sizes and terms (`docs/specs/release-filter-probe/limits/probe.sh`): whatever predatarr is sure of must be their answer |
| `tests/filter_proxy.rs` (wiremock indexer) | `off` changes nothing; `log` changes nothing and counts; `on` removes; a language format judged with the item's original language in a search and, by the title index, in RSS; MULTi by the indexer's multi-language setting; a search with a full first page is walked and merged, `offset>0` is empty; an RSS page is filtered and keeps its oldest release; an RSS page never becomes empty; an unknown item is judged by every profile in use; an RSS release that surely names an item is judged by that item, or that is only recorded, and one without a year or with another film's id is not; the cache stays raw (switching the upgrade rule changes the answer with no upstream call); `log` does not walk pages |
| `tests/filter_api.rs` | settings validation, report shape, auth |
| `tests/bench.rs` addition | §10 budgets |
| web tests | settings section, report page, flow stage |

New dependency: `fancy-regex` (and its `regex` dependency), tried in a disposable `--network none`
container, pinned by `Cargo.lock`, checked by `cargo deny`.

## 12. Security

- Patterns, profile and file data come from the *arr's API (an authenticated, validated source, but
  external): bounded as in §6.4; JSON is parsed with the existing tolerant models.
- No new outbound traffic: the search walk of §3.2 goes through the same cache, budgets and limits.
- Release titles in the recent-removals list are public names; they are escaped by React and never logged
  at `info` or above.
- The report endpoint is behind the normal API auth; it exposes no keys or URLs.

## 13. Probe questions and results

| # | Question | Result |
|---|---|---|
| P1 | Does `GET /api/v3/parse?title=` give the *arr's quality, revision, group and matched custom formats without a library item? | **Yes**, both (probed 2026-10-25 with Radarr 6.4.4 and Sonarr 4.0.20). Radarr returns `parsedMovieInfo.quality.quality {name, source, resolution, modifier}`, `releaseGroup`, `simpleReleaseTitle` (the name replaced by `A.Movie`) and `customFormats`; a format with a lookbehind pattern (`(?<=\b)remux\b`) matched. Sonarr returns `parsedEpisodeInfo.quality` (`Bluray-1080p Remux`, source `blurayRaw`), `releaseGroup`, `releaseType` and `customFormats` |
| P2 | Does the *arr stop paging a search at 1 000 results, and after the first page shorter than `limit`? | **Yes.** Against 1 500 results in full pages, Radarr's `MoviesSearch`, its interactive search (1 000 releases listed) and Sonarr's `EpisodeSearch` each asked offsets 0, 100, …, 900 and stopped: 10 pages. The stop at a short page was already known (indexer-proxy §12.5) |
| P3 | Does RSS page past page 0, and what ends it? | **Never.** Four `RssSync` runs per *arr, with 0, 0, 250 and 2 500 releases newer than the last sync on a feed of full pages: one request each, offset 0 |
| P4 | The specification enum values (`GET /api/v3/customformat/schema`) | Radarr `SourceSpecification`: unknown 0, cam 1, telesync 2, telecine 3, workprint 4, dvd 5, tv 6, webdl 7, webrip 8, bluray 9; `QualityModifierSpecification`: none 0, regional 1, screener 2, rawhd 3, brdisk 4, remux 5. Sonarr `SourceSpecification`: unknown 0, television 1, televisionRaw 2, web 3, webRip 4, dvd 5, bluray 6, blurayRaw 7 (Remux). `ResolutionSpecification` (both): the vertical resolution, 360 … 2160 |
| P5 | What does a release-title regex see? | Radarr: `simpleReleaseTitle` (`\bMatrix\b` matched none of the 77 `The.Matrix.1999…` titles). Sonarr: the full title (`\bOffice\b` matched all 77 `The Office US…` titles) |
| P6 | Which tags do the two *arr read differently, or differently by name? | `720p.WEB-Rip` (Radarr WEBRip, Sonarr WEBDL); `1080p.x264` with no source (Bluray or HDTV, by name); `WEB-DL` with no resolution (480p or 720p, by name); disk images (Radarr BR-DISK, Sonarr Bluray); `DVD9`, `DVDSCR`, `CAM`, `TS`, `R5` (Sonarr `Unknown` or `SDTV`). Of these P10 settled the defaults and sizes; the rest are *unknown* in §5.2. Recorded: 1 050 Radarr and 1 117 Sonarr titles in `tests/fixtures/filter-corpus.json` (language and edition tags added for P9) |
| P7 | Which languages does the *arr take from the feed and from an indexer's multi-language setting? | Probed 2026-10-25 with an interactive search against a mock feed. Feed `language` attributes win over the title (`FRENCH` title + `German` attribute: German); Torznab takes each attribute as one name (`German,English` is unknown: the fallback), Newznab splits the comma list; names match in any case, ISO codes (`de`) do not; a `<language>` element counts too, but the proxy does not pass elements on. A MULTi title on an indexer whose multi-language setting is German is German, even `MULTi.FRENCH`; without the setting MULTi is ignored |
| P8 | Which indexer flags does the *arr take from the feed? | Torznab: download factor 0 / 0.5 / 0.25 / 0.75 and upload factor 2 as in §6.5, `tag` `internal` and `scene` (Radarr `G_Internal` 32, `G_Scene` 128; Sonarr 8, 16). Newznab: none, also not from `prematch` or `nuked` |
| P9 | What languages does the *arr decide for a title, with and without a library item? | With an item: the parsed languages, else the item's original language; `German.DL` adds the original (English → German + English, German original → German + Unknown). The French Dispatch keeps English: Radarr parses the simple title, so the name's "French" never counts. Radarr refuses `ES`, `EN`, `CAT`, `ENG`, `JAP`, `GER`, `FRA`, `FRE`, `ITA` as a release group, Sonarr `ES`, `EN`, `CAT` |
| P10 | Which titles does the filter leave unsure, and what do the two *arr say about them? | Probed 2026-11-02 with Radarr 6.4.4 and Sonarr 4.0.20: about 1 400 new titles per *arr in four rounds (`GAP_SHAPES` in `titles.py`, each shape behind two names; the shapes come from the filter's own diagnostics, with made-up names). **Group**: both read a `[Group]` in front of the name (anime) before any `-GROUP`, the two agree on a single bracket without a dot and differ on `[Group][Second]` (Sonarr both, Radarr the first), on `[1080p]`, `[x264]` (Sonarr a group, Radarr none) and on a leading space; a dotted bracket is a website and dropped; they clean `-xpost`, `-Obfuscated`, `-Scrambled`, `-RP`, `-1`, `-sample`, `-Pre`, `-postbot`, `-WhiteRev`, `-BUYMORE`, `-AsRequested`, `-GEROV`, `-Chamele0n`, `-4P`, `-4Planet`, `-AlteZachen`, `-RePACKPOST`, `-Rakuv…` (not `-Obfuscation`), file extensions (all of the list tried) and `[TGx]`; a number or eight hex digits (any case) is no group, seven or nine are; `ES`, `EN`, `CAT` never (Radarr also `ENG`, `GER`, …). **Resolution**: `640x480`, `848x480` are 480p, `1280x720` 720p, `1920x1080` 1080p, `3840x2160` 2160p, in both and in either case; every other size and `1920x1080p` is no resolution; `540p` and `576p` are 480p except with a disc (`576p.BluRay` is `Bluray-576p`) and a rip (Sonarr 480p, Radarr 576p); the first of two resolutions wins; `UHD` alone is 2160p, `4K` counts only when it is the only hint, `720p50`/`4320p` are no resolution (Sonarr: `HDTV.720p50` is `SDTV`). **Defaults** (same in both): `HDTV` and `HDTVRiP` with no resolution `SDTV`, `WEBRip`/`WEB-DL`/`WEB` `…-480p`, `BluRay`/`BD` `Bluray-720p`, `BDRip`/`BRRip` `Bluray-480p`; `x264` alone `SDTV`, but `x264` beside `h264` and every other codec alone `Unknown`; `WebHD`, `AmazonHD`, `AmazonSD`, `iTunesHD`, `NetflixHD` are WEB-DL; a lone `BD` is a disc in both. **Differences**: Radarr calls a Blu-ray with `AVC`/`VC-1`/`MPEG-2` or, at 2160p, `HEVC` without `x265` BR-DISK (Sonarr Blu-ray); a title ending in `.mkv` with no source is WEB-DL in Radarr and HDTV in Sonarr; `TS]` and a trailing `.ts` are no telesync; `WEB-Rip` and `DVD`/`PAL`/`NTSC` differ or have no quality here (DVD, DVD-R). Radarr drops these extensions from `simpleReleaseTitle`: `.mkv .mp4 .avi .m4v .mov .wmv .m2ts .strm .nzb .par2 .ts .iso` (not `.zip`, `.rar`, `.srt`, …) and keeps a `(2024)` bracket with the year (`A Movie (2024)`); with a `[Group]` or website in front it keeps and garbles parts of them. Titles the *arr cannot parse at all (no episode number) have no quality in the answer and are skipped by the corpus test |
| P11 | The next unparsed markers of the filter's diagnostics: a trailing `.mkv` without a source (most of them, anime), `PDTV`, `DSR`, `DVDRip` | Probed 2026-11-05 with Radarr 6.4.4 and Sonarr 4.0.20 (round 5 of `GAP_SHAPES`, 136 new titles per *arr; every earlier entry byte-identical). **`.mkv`**: with no source and nothing behind it the *arr reads the extension, Radarr as WEB-DL, Sonarr as HDTV, at the title's resolution (480p to 576p: `WEBDL-480p`, `SDTV`) or 720p without one, codecs and `[v2]` or checksum brackets changing nothing; `x264` alone stays `SDTV`; `.mp4`, `.avi` change nothing in Sonarr (Radarr reads a bare `Movie.mp4` as `SDTV`, not claimed). **SD TV**: `PDTV`, `DSR`, `SDTV`, `TVRip` (with `WS`, `GERMAN`, `HEVC`, beside `HDTV`) are `SDTV`, at 720p and 1080p `HDTV-<res>`, at 576p `SDTV`; `HR.WS.PDTV` is `HDTV-720p` but `HR.PDTV` `SDTV`; `DSRip` is `Unknown`; beside `WEB-DL` Sonarr reads WEB-DL. **DVD**: `DVD`, `DVDRip`, `DVDRiP`, `DVD-Rip`, `DVD.Rip` are `DVD` at every resolution (Radarr resolution 0, Sonarr 480; Radarr reads `DVD-Rip` as `Unknown`, so it stays unknown there), also beside `PAL`, `NTSC`, `HDTV`, `BluRay`, `REMUX` in Sonarr, but WEB-DL beside `WEB-DL`. Radarr cannot parse the `S01E05` shapes (no movie), so its answers come from the anime, dated and earlier movie shapes |
| P12 | Does a first release replace a file that is a PROPER, and what does "Propers and Repacks" change? | Probed 2026-11-12 with Radarr 6.4.4 and Sonarr 4.0.20 (`release-filter-probe/revision/probe.sh`: a real 1080p file named `…PROPER.1080p.BluRay…` per *arr, which both store as `Bluray-1080p`, `revision.version` 2; a Newznab mock; the *arr's own interactive search read back). With `preferAndUpgrade` and with `doNotUpgrade`: a first release of the same quality is rejected in both, "Existing file on disk is of equal or higher revision: v2", although its custom format score is 500 against the file's 0; a `PROPER` and a `REPACK` of the same quality (both version 2) are accepted. With `doNotPrefer`: the first release with the score is accepted, the one without it rejected for its score. A lower quality is rejected for the quality in every setting |
| P13 | Does Sonarr read an absolute episode number between dots or underscores (`Show.-.05.German`)? | Probed 2026-11-30 with Radarr 6.4.4 and Sonarr 4.0.20 (round 6 of `GAP_SHAPES`, 48 new titles per *arr; every earlier entry byte-identical). `.-.05`, `.-.05v2`, `.-.105`, `_-_05_` and `[Group].Show.-.05.[…]` are single episodes, as the spaced ` - 05` is; a language word *after* the number is read (`German`, `French`, `[ESP-ENG]`; `MULTi` is `Unknown`), one before it (`Show.German.-.05`) or between underscores (`_German_`) is not; `.-.5.` (one digit) is no episode at all |
| P14 | Has Radarr 7.0.3 (the probe ran 6.4.4) changed the language or quality parser? | Probed 2026-11-30 (the probe now pins Radarr 7.0.3; every earlier entry of both *arr byte-identical, so no quality, group, language or format answer changed). The only difference: `LanguageSpecification` lists `Irish` (id 58), and Radarr reads the words `irish` and `gaeilge` as Irish (`Irish-Gaelic`, `Irish.German` in title order), not `GLE`, `Gaelic`, `Irishman`, `IrishTown` or a group named `Irish` (18 + 14 new titles per *arr). Sonarr 4.0.20 reads none of them |
| P15 | How do the two *arr read underscores in a quality, and which group do they name behind a word such as `MSubs-` or a tail like `-GRP-FTP`? | Probed 2026-12-01 (round 7 of `GAP_SHAPES`, about 120 new titles per *arr, Radarr 7.0.3 and Sonarr 4.0.20, every earlier entry byte-identical; four group formats added at the end of the probe's list). **Underscores**: both turn `_` into a space before they read a quality, so `Show_-_05_1080p_WEB-DL_AAC2.0_H.264-GRP` is `WEBDL-1080p`, `_HDTV_` and `_480p_x264_GRP` read as with dots; `WEB_DL`, `WEB_Rip` and `DTS_HD` are read as with dashes; the only difference is `Blu_Ray` (Radarr Blu-ray, Sonarr no source: `HDTV-1080p`). **Groups**: Sonarr and Radarr read `H264-GRP-FTP` as `GRP-FTP`, `x264-GRP-Raws (VOSTFR, …)` as `GRP-Raws`, `MSubs-GRP` as `GRP`, `-GRP-NLsubs-Retail` as `Retail`, and no group in a title ending in `WEB-DL` or with the group in front without brackets (`Erai-raws Show - 05 1080p …`, `SubsPlease Show - 05 …`). Every group in the corpus is one word of the title or two joined by a dash |
| P16 | Do the supported versions read names alike, and does the filter read them as they do? | Probed 2026-12-26 through `/parse` of Radarr 5.0.3, 5.14.0, 5.28.0, 6.0.4, 6.4.4, 7.0.3 and 7.1.2 and Sonarr 4.0.0, 4.0.5, 4.0.9, 4.0.15, 4.0.19 and 4.0.20, with about 240 000 new names: random ones, every pair of known tags, and ones made to be difficult (years, editions and websites in the name, odd groups and numbers, Unicode damage). **The versions** read the quality of 2 to 8 % of them differently, always by the words of §5.1; the group by the lists of known groups and, since Radarr 5.28, by language words; the end of a movie's name around brackets, rows of years and `Encore`; the languages nearly everywhere before Radarr 5.27.5 and Sonarr 4.0.10. **The table of markers** the filter used until then was sure of 3 438 qualities in 11 029 random names, and 111 of those were wrong (a Blu-ray with `XviD` is 480p, `BDLight` a Blu-ray, `HDTVRip` nothing, a German disc a remux); 5 940 of the 9 357 names all versions read alike it left unknown. It also took `[Group] Name S2 - 05` for a season pack, missed `REAL`, and expected `A.Movie` where Radarr puts `A Movie`. **The port** gave no wrong answer in any of them, for quality, revision, group, simple title, edition, year, episodes and languages from every version on, and for the corpus's 49 custom formats. Recorded: 1 000 names per *arr in `tests/fixtures/filter-versions.json`, the output of `release-filter-probe/versions/probe.sh` beside it |
| P17 | Does a PROPER or REPACK replace a file that meets the cutoff, and what does "Propers and Repacks" change? | Probed 2026-12-26 with Radarr 6.4.4 and Sonarr 4.0.20 (`release-filter-probe/revision/probe.sh`: beside P12's PROPER file a first-release file per *arr, each asked with `cutoffFormatScore` above the file's score and at it; the two *arr agree). With `preferAndUpgrade`, a `PROPER` and a `REPACK` of the file's own quality are accepted at the cutoff, also with the file's own score; a first release, a better quality (`PROPER` too) and a lower one are rejected, "Existing file meets cutoff". A `REPACK` by another group than the file's is rejected for that ("Release is a repack for a different release group"). With `doNotUpgrade` the `PROPER` is still accepted in a search, the `REPACK` not ("Repack downloading is disabled"). With `doNotPrefer` nothing is accepted at the cutoff. Beside a file that is a PROPER (version 2) only a higher revision is accepted (`REAL.PROPER`), not another `PROPER` |
| P18 | Which season and episode does Sonarr ask for when a series has scene numbering or an alternate title with a season? | Probed 2026-12-26 with Sonarr 4.0.20 (`release-filter-probe/scene/probe.sh`: made-up series written into its database, a Torznab mock that records the requests, no internet). **The scene's**: TVDB's S01E03 that the scene has as S02E01 is asked as `tvdbid&season=2&ep=1`, S02E01 (scene S03E01) as `season=3&ep=1`; a season search asks once per scene season; an anime's `season`/`ep` searches do the same. Without scene numbers it asks its own. **An alternate title** with `seasonNumber` 2 and `sceneSeasonNumber` 5 and the series' own name makes S02E01 `season=5&ep=1` in place of `season=2`; with another name it is searched by text (`q=<title>&season=…`) beside the id search. Its `seasonNumber` is the scene's season where the episode has one, and TVDB's with `sceneOrigin` `tvdb`. The release `Splitshow.S02E01…` in the search of S01E03 is mapped to S01E03 and accepted, although TVDB's S02E01 has a file. `/api/v3/episode` and `/api/v3/series` give all of these numbers |
| P19 | How do the *arr judge a release's size? | Probed 2026-12-26 with the 13 versions of P16 (`release-filter-probe/limits/probe.sh`: a Newznab mock and a library written into each *arr's database, the answers read back from RSS and searches). All agree: **limit = round(MB per minute × 1 048 576) × minutes**. Truncating instead, or rounding only the whole limit, contradicts them at some of the probed edges. Equal is taken, size 0 is taken, a minimum or maximum of 0 or none is no limit, and `Unknown` has its own definition. **Radarr** counts a movie of runtime 0 as 110 minutes. **Sonarr** adds up the runtimes of all episodes of the release, an episode without one counts the series'; with none at all it counts 45 minutes for each episode aired within 24 hours of the season's first, and otherwise refuses the release ("Runtime of all episodes is 0"). `S00E01` and `S01E01.Special` are checked like any episode, an anime `- 01 OVA` or `- 01 Special` not at all. The maximum size of the indexer settings refuses anything larger, whatever the item |
| P20 | How do the *arr read the terms of release profiles? | Same probe. A term is text looked for in the full title (extension included) in any case, letter by letter (`KÖLN` is `köln`, `straße` is not `STRASSE`). With two slashes it is a regular expression, in the case written unless it ends in `/i`; `m`, `s` and `x` are accepted, `g` or a pattern that does not compile makes the *arr refuse every release of the item with an error; text around the slashes is accepted too. One slash is text. Blank terms are refused on saving since Radarr 5.14 and Sonarr 4.0.15. Tags must share one with the item, none means all; the indexer must be the entry asked; disabled profiles count for nothing. RSS and searches judge alike |
| P21 | What do the *arr make of `language` attributes on a MULTi release? | Probed 2026-12-26 with Radarr 5.0.3, 6.4.4, 7.1.2 and Sonarr 4.0.0, 4.0.15, 4.0.20 (`release-filter-probe/multi/probe.sh`: a Japanese movie and series, Newznab and Torznab, a search and RSS; all alike). Without attributes MULTi is the original language alone. Attributes replace it, one language each: `Japanese` and `French` are both, `French` is French without the original. `Original` is no name they know: beside `French` it is dropped. Radarr drops `Flemish` as well |

## 14. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | Default `filter_upgrades` on? It hides greyed-out releases from interactive search | On, but only matters once `filter_mode` is switched from `off` |
| D2 | Walk upstream pages for searches (§3.2) or only filter short pages? | Walk: otherwise popular titles with full pages are never filtered, and it costs no extra queries |
| D3 | Remove RSS releases that match no library item? | Not in v1; needs title matching for every release and is the riskiest rule |

## 15. Milestones

| | Delivers | Exit criterion |
|---|---|---|
| F0 | Probe script and recorded corpus (titles, qualities, groups, custom formats, enums, paging) | **Done 2026-10-25**: P2–P6 answered in §13 (`sh docs/specs/release-filter-probe/probe.sh`, about 3 min; output in `release-filter-probe/probe-output.txt`) |
| F1 **[built]** | Quality parser and custom-format engine with unit and corpus tests | **Met 2026-10-25**: zero disagreements; quality known for 280 of 385 Radarr and 202 of 313 Sonarr titles, 70 % and 80 % of the format answers definite |
| F2 **[built]** | Judge (R1–R3), settings (and their section in the instance settings), proxy integration with `log`/`on`, paging rules, counters | **Met 2026-10-25**: `tests/filter_proxy.rs` passes; bench budgets of §10 met (the cold-page budget revised, §10) |
| F3 **[built]** | Report endpoint, release filter page, flow stage *Working*, README (the settings section came with F2) | Web tests pass; the page is in the e2e audit route list |
| F4 | Optional audit: compare a sample of removals against the *arr's `/parse` in the background and show disagreements | — |
| F5 **[built]** | Size limits and release profiles (§4.4, §4.5) | **Met 2026-12-26**: zero disagreements with the recorded answers of 13 versions (`tests/filter_limits.rs`) |
| F6 **[built]** | Language, indexer-flag, release-type, edition and year conditions (§6.5); .NET pattern translation and refused lookbehinds (§6.4) | **Met 2026-10-25**: zero disagreements on the re-recorded corpus; languages known for 596 of 600 Radarr and 556 of 556 Sonarr titles with a library item; no condition type of the probe's formats stays *unknown* by type |
| F7 **[built]** | Parser gaps of the filter's diagnostics (§5.2, §5.4, §13 P10): `[Group]` in front, sizes as resolutions, sources without a resolution, `x264`, `UHD`, service names, discs without a codec, clean-up words and extensions behind the group; the simple title of `(YYYY)`, extensions and a group in front | **Met 2026-11-02**: zero disagreements on the re-recorded corpus (2 513 Radarr and 2 804 Sonarr titles) |
| F8 **[built]** | Parser gaps of the filter's diagnostics, round 2 (§5.2, §13 P11): a trailing `.mkv` read per *arr, SD TV markers, DVD | **Met 2026-11-05**: zero disagreements on the re-recorded corpus (2 649 Radarr and 2 940 Sonarr titles) |
| F9 **[built]** | Parser gaps of the filter's diagnostics, round 3 (§6.5, §13 P13): an absolute episode number between dots or underscores ends the text Sonarr reads languages from | **Met 2026-11-30**: zero disagreements on the re-recorded corpus (2 697 Radarr and 2 988 Sonarr titles) |
| F10 **[built]** | Radarr 7.0.3 (§13 P14): the Irish language and its words | **Met 2026-11-30**: zero disagreements on the re-recorded corpus (2 729 Radarr and 3 020 Sonarr titles, Radarr 7.0.3). The probe now runs Radarr 7.0.3 |
| F11 **[built]** | Parser gaps of the filter's diagnostics, round 4 (§5.4, §13 P15): underscores split words, and a group format no possible group matches fails | **Met 2026-12-01**: zero disagreements on the re-recorded corpus (2 853 Radarr and 3 142 Sonarr titles) |
| F12 **[built]** | The *arr's own rules in place of the table of markers (§5), sure only where every version from the instance's on agrees (§5.1, §13 P16); simple title, groups, episodes and editions ported too; languages beside absolute numbers (§6.5) | **Met 2026-12-26**: zero disagreements with 13 versions, on the 2 000 recorded names and on all others of P16 |
