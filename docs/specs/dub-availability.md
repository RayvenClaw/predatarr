# Dub availability: stop hunting languages nobody released

Status: built (2026-10-31). For users: [Languages nobody released](../hunting.md#languages-nobody-released).

## 1. Goal

A target can ask for a language a title never got. A library can hold thousands of audio
violations and nothing else worth hunting, nearly all of them files that play fine and wait for a
German or English track. Every one of them is searched again and again, and each pass spends
indexer budget on an upgrade that may not exist.

predatarr should know, per title and language, whether an upgrade can happen at all, and leave the
ones that cannot out of the hunt, without losing the moment a dub does appear.

**What predatarr can really know.** It cannot prove that a dub was never made. No source says so
(§2). It can know that **no release in that language exists on your indexers**, which is the thing
a hunt needs: a dub nobody released cannot be downloaded either. Everything below is worded that
way: `no_dub` means "none found", and it is always overturned by a single release.

## 2. What the sources really offer (checked 2026-10-31)

Ground truth: the German audio on disk. A series with German on disk has a German dub, whatever a
source says.

| Source | Result | Verdict |
|---|---|---|
| **AniList** `characters.edges.voiceActors` | `null` for every anime, in any language, without a login, with or without `language:` and `sort:`. `voiceActorRoles` too. `Staff.characterMedia` still works, but no query lists staff by language and no route leads from a medium to its voices: a crawl of every staff page | Rejected |
| **Kitsu** `/anime/{id}/characters?include=voices` | Has `locale`, but it is a 2018 import. See below | Rejected |
| **IMDb** `title.akas` `attributes` = `dubbed version` | 7 066 rows of 60 million; **166** of 5.7 million German rows | Rejected: too sparse to mean anything |
| **IMDb/Wikidata German title** (already stored) | Says a title was published, not that it was dubbed: anime get German titles for subtitled releases, and many dubbed shows keep their English title | Rejected |
| **TMDB, TheTVDB** | Translations are titles and overviews, not audio; TMDB said in 2024 it has no plans for dub data. Both need a key | Rejected |
| **Deutsche Synchronkartei** | The best German source there is, but no API, and its `robots.txt` disallows `/suche` and `/json/` | Rejected: we would be scraping against its rules |
| **Jikan (MyAnimeList)** | Could not be reached from the test host; not measured. MAL's German voices are what Kitsu imported | Not used |
| **The library** (`item.audio_langs`) | Most violating series have no German on disk, some have it somewhere | Used: proof for that season only |
| **The indexers, through the proxy** | When a season has German on disk, nearly every recent search for it brought a German-named release | Used: the main signal |

Kitsu against anime series with German on disk: it names a German voice for about six in ten of
those first aired up to 2018, and for almost none from 2019 on, since it barely lists casts after
its 2018 import.

As a negative it would have blocked three of every four dubs that exist. As a positive it adds
nothing the indexers do not say, and only for titles older than 2019.

Two things the measurement overturned:

- **A title-level "yes/no" is too coarse.** Many violating episodes sit in seasons *without* German
  on disk, in series that have some. The unit has to be the season.
- **A missing file proves nothing.** A series can be dubbed with no German on disk.

## 3. Evidence

A *scope* is one season of a series, or the whole title (`season = -1`: a movie, or a search or
release that names no season, as Sonarr's anime searches do: `t=tvsearch&q=04&tvdbid=…`).

**Scene numbers (2026-12-26).** The season a search or a release names is the scene's where the series has
scene numbers, or an alternate title's own (release-filter §13 P18). Until then it was taken for the
library's: a search for the scene's season 2, which may be the end of Sonarr's season 1, counted against
Sonarr's season 2 and could take it out of the hunt, and a German release of a scene season Sonarr does not
have counted for nothing. Now both are turned into the library's seasons with `item.search_numbers`
(release-filter §3.1), narrowed by the episode when one is named:

- a language **seen** counts for every library season the numbers may mean: too many only cost searches;
- a **search** counts only for the seasons it surely asked about, so not for one Sonarr may have asked for
  by another number (an alternate title's), unless it can mean no other.

The publication times that reset an item's empty searches (SPEC §5.4) go by the same numbers. Migration
`0142` forgets what was stored for such series, and a trigger forgets their searches and refusals when the
numbers change. A person's marks stay.

| Evidence | Says | Where it comes from |
|---|---|---|
| A file has the track | The language exists for this season | `item.audio_langs`, read at evaluation |
| A release in the language was seen | It exists for this season (`-1`: for all of them) | `dub_seen`, from every proxied search and RSS poll |
| Searches that worked, on N separate days | What was not seen in them is not out there | `dub_search`, from id searches through the proxy |
| A person said so | Overrides everything, per season or for the title | `dub_override` |

The state of a language in a scope, first match wins: **marked** (a person said available or not),
**on disk**, **seen**, **none found** (enough searches, recent enough, none of them seen), **unknown**.

Only *none found* and *marked unavailable* stop a hunt. **Unknown is hunted as before**: predatarr
learns by searching, and a title it knows nothing about is never held back.

**A language in a release** is what the *arr will decide on (`filter::language`): if the *arr
would not read a release as German, a custom format will not score it and grabbing it is no
upgrade. The original language is always available.

**English is the dub most titles have, above all anime, and the *arr's parser misses most of it**:
`[Eng Dub]`, `[Dual Audio]`, `[Multi-Audio]`, `DUBBED` read as the original language. More releases
use a dub word than name English. A release whose name says dubbed, and that names no other
language, therefore counts as English on a title not originally in it. A wrong guess can only keep
an item in the hunt.

**A search counts** (one per day per scope, so a burst or a retry never adds up) only when it says
something:

- it was an id search through the proxy (the item is certain),
- at least as many of the indexers asked answered live or from cache as failed or answered from an
  old copy. A failure proves nothing about that indexer, so it is left out; it does not void what
  the others said. (Until 2026-11-09 one failure voided the search, and one indexer that was rate
  limited most of the day kept the days of a whole library at 0 or 1.)
- the instance has language titles with expansion on, or a release under its German name could not
  have been found,
- it brought at least one release that belongs to the item and that scope, so the search works
  for this title at all,
- no such release has unsure languages (a MULTi from an indexer whose setting is unknown may be
  anything), except one the *arr cannot parse anyway (`no_text`).

**Belonging** is stricter than for dropping: `ItemNames::judge` must say `Yes`, or the indexer must
attach the id. `Unclear` releases keep their place on the page but count for nothing. RSS and text
searches use the title index's `Own` verdict. So they prove only that a language exists; only id
searches can say it does not.

## 4. What a hunt does with it

`dub_mode` (`off`, `log`, `on`; default `on`):

- A violation that is **only** about audio, with no profile reason already blocking it, gets
  `blocked_reason = no_dub` when **every** preferred alternative is out of reach. An alternative
  is out of reach when `any_of` has no possible language or `all_of` has an impossible one.
  `$original`, languages the file already has and alternatives without an audio rule are always
  possible. So an anime with no German but an English dub stays hunted for English, under
  `[deu+eng] | [deu] | [eng]`.
- A quality or subtitle problem, or a missing file, keeps the item in the hunt.
- `log` adds the warning `no_dub` and blocks nothing.
- `blocked_reason` is what the hunt's selection already excludes, so no selection code changed. A
  person can still queue the item by hand, and that search counts like any other.

Because the first three days of searching have to happen, nothing is blocked right after an upgrade.

### 4.1 Seen, but the *arr refused it (built 2026-11-09)

A dub can be out there and still never be grabbed, because the item's own quality profile rejects
every release of it: a quality the profile does not allow, a custom-format score below its
minimum, or no upgrade over the file by the profile's rules. Searching again brings the same
refusal. So each release in a language that comes through the proxy is also judged against the
item's own profile by the release filter's rules (release-filter §4: R1 `quality_not_allowed`, R2
`below_min_format_score`, R3 `not_an_upgrade`; a movie's file decides R3, a season has no one file
so only R1 and R2 count there). Only a sure *no* is a refusal; a release the filter cannot judge
(unknown quality, unknown custom format, size, which v1 does not judge) counts as one the *arr may
take.

`dub_refusal` keeps, per scope and language, the profile that judged and the rule of the first
refused release, until a release that profile may take is seen (then `rule` is NULL for good).
An audio-only violation whose wanted languages are all either out of reach or seen-but-refused
gets one of three blocked reasons, under `dub_mode` `on` (a warning under `log`):

| Blocked reason | The profile's rule |
|---|---|
| `dub_refused_quality` | R1: the quality is not allowed |
| `dub_refused_score` | R2: the custom-format score is below `minFormatScore` |
| `dub_refused_upgrade` | R3: not an upgrade over the file |

The item drawer, Findings, `/items` and the AI API show it with what to change in the *arr. It
ends when something changes: a release the profile may take (any feed, RSS included), another
profile on the item, `dub_retry_after` after the refusal, or any change to the instance's profiles
or custom formats (a trigger on `arr_cache` drops the stored refusals). predatarr writes nothing
to the *arr; it only stops spending searches the profile would refuse anyway.

**Titles no hunt searches.** Evidence comes from searches, and an unmonitored title (or one whose
file already meets its target, or that sits on a cooldown) is never searched. So predatarr looks
titles up itself (`dub_checks_per_day`, default 48, 0 disables): one id search for the whole title
through the instance's combined entries, as an *arr would send it, unmonitored titles first. One
lookup speaks for every season, since each release is filed under the season it names; a title
gets `dub_search_days` of them on separate days, and another round after `dub_retry_after`. They
are spaced evenly over the day, keep to the hunt's schedule and switch, and go through the indexers'
budgets and caches. With many indexers and language titles on, one lookup costs up to some dozen
indexer queries, which is why the default is low. They show in the request log like a search of the
*arr's. At the default a library of a few thousand titles is asked through in a month or
two, unmonitored ones first; raise it to go faster.

**Coming back.**

- A release in any feed clears the state on the next flush: RSS flows through the proxy, so a new
  dub ends the block with no search spent on it. This is what makes the negative safe.
- The first release seen in a language for a scope also puts that scope's parked items back into the
  hunt at once: items exhausted, in an upgrade loop, cooling down or stalled, whose finding is missing
  or an audio violation and whose file lacks the language, are reset as by a person's reset (attempts,
  wait and empty searches of SPEC §5.4 counted afresh), so they join the normal hunt order instead of
  waiting for `exhausted_retry_after` or `loop_retry_after`. A later sighting of the same language
  changes nothing, nor does one of a language the file already has; a queued or running hunt is never
  touched.
- `none found` lasts `dub_retry_after` (default 60 days) after the last search that counted. Past
  that the scope is unknown again at the next evaluation, one search renews it, and the
  re-evaluation after it takes the rest of the season out again.

`dub_search_days` (default 3, 1–30) is how many days. Three, because each failed indexer, cache or
parser quirk is a day-sized problem, and a wrong block is worse than a few searches more. It sits
beside `max_attempts`, but counts per scope rather than per episode: three searches now settle
what took one attempt cycle per episode, for every episode, for ever.

## 5. Data model (migration `0056_dub_availability.sql`; Unix seconds UTC; STRICT)

| Table | Columns |
|---|---|
| `dub_seen` | `media_id`, `season`, `lang` (ISO 639-2/T), `first_at`, `release` (the first one, to check by hand). One row per scope and language, never updated |
| `dub_search` | `media_id`, `season`, `days`, `last_day`, `last_at` |
| `dub_check` | `media_id`, `checks`, `at`: predatarr's own lookups |
| `dub_override` | `media_id`, `season`, `lang`, `available`, `set_at` |
| `dub_refusal` (0111) | `media_id`, `season`, `lang`, `profile_id`, `rule` (NULL: a release the profile may take was seen), `release`, `at` |

All hang off `media_title`, and go with it. Observations are held in memory and written every 30
seconds in one transaction, as the other counters are. An observation already known costs a hash
probe. What changed is re-evaluated for the affected titles only, under the instance's lock.

## 6. API

- `GET /api/v1/library/{id}/dubs`: each scope with the state of the languages the title's target
  asks for, English on anything not originally in it, and any language with evidence, plus the
  settings that decided it. Unmonitored titles included.
- `PUT /api/v1/library/{id}/dubs` `{ "season": 3 | null, "lang": "deu", "available": true | false | null }`:
  mark or clear (`null`). Audit-logged, as `dub_override_set`. The title is re-evaluated at once.
- The AI API serves the same read under `/library/{id}/dubs`.

The Library's title page shows it, and the item drawer gives the blocked reason.

## 7. Security

- No new egress: only the indexers you configured are asked, no third party learns anything, no
  key is needed.
- Release names come from the indexers: at most 200 characters are stored, parameterised, and the
  GUI renders them as text.
- `lang` is checked against the language table, `season` to -1 – 10 000, and the id against the
  library. Pending observations are capped at 50 000, so a hostile feed cannot grow memory.
- The /search page never reaches the proxy path (`search_store` calls the indexers directly), so
  manual searches leave no evidence and no name behind.

## 8. Limits

- **Requires** the release filter (`log` or `on`), since its snapshot reads the languages, and
  language titles, which name RSS releases and carry the German searches. Without them nothing is
  collected and nothing is blocked.
- **Parts of a season.** The season is the smallest scope: one German episode keeps a whole season
  hunted, and three episode searches that miss can block a season whose other episodes exist. A
  season search has no such problem, and the hunt prefers one where many episodes are wanted.
- **A season the scene splits** (Sonarr's 1 is the scene's 1 and 2) is still one scope: searches for either
  half count for all of it.
- **An alternate title with a season number of its own** (`Show Next` S01 is Sonarr's season 2) makes S01
  ambiguous, so a dub of season 1 also keeps season 2 in the hunt.
- **What your indexers carry is what counts.** A dub that exists elsewhere reads as none found.
  That is correct for the hunt, and is why the wording says "found"; the title page can mark it.
- **Interactive searches in the *arr** look like hunts to the proxy and count the same. They
  ask the same indexers the same question, so that is fine.
- **Sonarr's plain title searches** (`t=search&q=<title> 04`) carry no ids, so only prove presence.
  Sonarr sends the id form as well.

## 9. Not doing

- A bundled or crowd-sourced dub list: nobody maintains one for all languages, and it would be
  out of date the day a dub lands.
- Backfilling from the request log: it is a ring of recent requests and records no languages.
- Episode-level evidence: a row per episode for little gain until §8's first limit shows up in practice.
