# predatarr

Language-aware hunting for Radarr and Sonarr: finds movies and episodes that are missing or lack
the audio language, subtitle language or quality you want, and asks the *arr to search for a fix.
See [docs/SPEC.md](docs/SPEC.md).

predatarr syncs Radarr 5+ and Sonarr 4+, evaluates every movie and episode against your targets,
explains each finding in the web GUI, and asks the *arr to search for fixes: capped (hourly/daily search
units, a daily upgrade limit), biggest improvements first (on Sonarr, the remaining episodes of a mostly
done series go first), crash-safe, and tracked from search to import. Around that it has download-queue
automation, discovery of upcoming titles, an indexer proxy with a cache, Usenet streaming, notifications
and a status page that shows what is wrong. The feature list below is not complete; the web interface
and [docs/SPEC.md](docs/SPEC.md) are.

## Run it, and read the manual

```sh
docker build -t predatarr:local .
docker compose -f compose.deploy.yaml up -d      # settings in .env, see the quickstart
```

The user documentation is in [docs/](docs/): [quickstart](docs/quickstart.md),
[configuration](docs/configuration.md) (every environment variable), [upgrading and rolling
back](docs/upgrading.md), [reverse proxy and forward auth](docs/reverse-proxy.md),
[backups](docs/backups.md) and [troubleshooting](docs/troubleshooting.md). Contributing:
[CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md). What changed:
[CHANGELOG.md](CHANGELOG.md).


## Upcoming anime, series and movies

predatarr can find what is coming and add it: anime from AniList, series from TVmaze, films from Wikidata
([spec](docs/specs/discovery-catalogs.md)). Each rule belongs to one of those catalogs and only sees its titles.

Announced anime go to Sonarr, and announced anime films to
Radarr ([spec](docs/specs/anime-discovery.md)). Each discovery rule sends either shows to a Sonarr
or films to a Radarr, and picks one of two modes:

- `propose` (default): matching shows appear on the **Upcoming** page; you tick the ones to add.
- `add`: matching shows are added automatically, within `max_adds_per_run` / `max_adds_per_day`.

Sequels of series already in Sonarr become "monitor the new season" instead of a new series. A
film is mapped to its TMDB movie (by ARM, or the Fribb list, or picked by hand from Radarr's lookup)
and added as a monitored movie; under "only sequels of shows I have" a film of a franchise in any
Sonarr matches. A film only one offline list knows is proposed, never added on its own.
predatarr only adds and monitors; it never deletes or unmonitors anything in Sonarr or Radarr.

Discovery uses free, keyless APIs. If your egress is firewalled, allow exactly these HTTPS hosts:

| Host | Used for |
|---|---|
| `graphql.anilist.co` | Upcoming shows (primary) |
| `arm.haglund.dev` | AniList → TheTVDB (shows) and TMDB (films) mapping |
| `raw.githubusercontent.com` | Offline mapping lists (Kometa Anime-IDs, Fribb anime-lists) |
| `s4.anilist.co` | Cover images, proxied through predatarr |
| `api.tvmaze.com`, `static.tvmaze.com` | Upcoming series and their covers, only with a series rule |
| `query.wikidata.org` | Upcoming films, only with a movies rule |
| `image.tmdb.org` | Film posters (found through your Radarr's lookup), proxied through predatarr |

## Download queue automation

Per instance (Settings → Download queue; off by default) predatarr can watch the *arr download
queue ([spec](docs/specs/queue-automation.md)):

- **Import** a finished download the *arr would not import ("Not an upgrade…"), but only when
  predatarr verifies against the item's target that the file is better and loses nothing
  (language, quality the profile allows, custom format score). Subtitles and mediaInfo of a
  download are unknown, so audio fixes rely on the release name's language tags.
- **Remove** failed and stalled downloads, and (opt-in) finished ones that can't be imported
  and are provably not better. Removal leaves the replacement to predatarr's own capped hunts.

`propose` (the recommended start) lists each action on the **Downloads** page for you to
approve; `auto` acts by itself, at most `queue_daily_actions` times a day. Every action is checked
again right before it runs. predatarr never sends `deleteFiles` and cannot remove movies,
series or files, but an import replaces the item's current file the way any upgrade does (the
*arr's recycle bin setting applies), and removing a download can also remove it, with its data,
from the download client.

## Subtitles through Bazarr

A finding that only lacks a subtitle can't be fixed by an *arr search without re-downloading the
whole file, so it is only reported by default. If you run [Bazarr](https://www.bazarr.media),
connect it to an instance (Instance → Overview → Bazarr: URL and API key) and choose **Download the
subtitle with Bazarr** for subtitle-only findings ([spec](docs/specs/bazarr.md)). predatarr then
asks Bazarr for exactly the language the target wants, follows the request until Bazarr has it,
lets the *arr see the new file (Radarr is asked to rescan the movie) and re-evaluates the item.

- It costs no *arr searches. Its own limits are `bazarr_batch` per cycle and `bazarr_daily_cap` per
  day, because subtitle providers cap downloads. The schedule window applies; a hunt you start
  yourself still goes out.
- It only works for languages in the item's Bazarr language profile. Otherwise the item shows
  "Bazarr's language profile … has none of the wanted subtitle languages" and counts a failed attempt.
- Radarr must list the subtitle: **Import Extra Files** on in Media Management, with `srt` listed.
  Otherwise the item shows that Bazarr downloaded it but the *arr does not list it. The Preflight tab's
  warning has a **Fix this in Radarr** button that changes exactly those two fields after showing them
  ([spec](docs/specs/arr-extra-files.md)), and **Undo the fix** puts them back.
- predatarr only reads item state from Bazarr and asks it for single subtitles. It cannot change
  Bazarr's settings or delete anything there. The API key is stored encrypted, like the *arr's.
  Use `https`, or enable plain HTTP only for a Bazarr on the same host or Docker network.

## Webhook: hear about imports at once

predatarr reads what changed in Radarr and Sonarr from their history, at every hunt cycle (15 min
by default), and sees a newly added movie or series only at the next full sync. Switch on the
webhook (Instance → Overview → Webhook) and predatarr adds one connection, **Webhook (predatarr)**,
to the *arr's Settings → Connect ([spec](docs/specs/arr-webhook.md)). The *arr then calls predatarr
when it grabs, imports, renames or deletes something, or adds a movie or series, and predatarr reads
that change from the *arr's API right away: a finding an import fixed closes within seconds, a new
movie appears in Findings at once, and queue automation looks at a fresh grab immediately.

- It needs the address the *arr reaches predatarr at (the same one index sync uses, e.g.
  `http://predatarr:9797`). The *arr tests the connection while saving it, so predatarr must be
  reachable there; plain http works from private networks, like the indexer proxy.
- The *arr signs in with HTTP Basic: user `predatarr`, a random per-instance secret predatarr keeps
  encrypted and never shows (**Rotate secret** makes a new one). The call only wakes predatarr: what
  changed is always read back from the *arr, never taken from the call.
- predatarr changes or removes only its own connection (its name, address and user prove it);
  switching the webhook off removes it. Polling keeps running, so nothing is lost if a call is.

## Language formats: make the *arr want the language

A German release only wins in Radarr and Sonarr when a custom format scores it, and is only imported
over an English file when the profile's "Upgrade Until Custom Format Score" leaves room for it. The
Preflight tab shows each profile where that is missing (`profile_ignores_language`), and Radarr's
default profile language *Original*, which rejects a German release of an English film outright
(`profile_language_rejects`). With **Language formats** (Instance → Settings; off by default)
predatarr fixes that itself ([spec](docs/specs/arr-language-formats.md)):

- one custom format per wanted language, `German Audio (predatarr)`, scored (`formats_score`, default
  1000) in exactly the profiles whose items want it; a profile that already scores the language through
  a format of yours is left alone;
- the profile's "Upgrade Until Custom Format Score" raised to that score, on Radarr a profile language
  that rejects the wanted one set to *Any*, and (only with its own switch) "Upgrades Allowed" on.

Start with **Propose**: the Preflight tab lists every change, profile by profile, and nothing is written
until you press Apply. **Auto** applies the plan after every sync. predatarr changes only its own formats
and those few profile fields, sends each profile back whole, and records what a field held before:
**Remove predatarr's formats** deletes its formats and puts back each field nobody changed since.

## Delay profiles: wait for the wanted language

German releases often turn up hours after the English ones. Without a delay the *arr grabs the English
one, and predatarr later spends a search and a second download on the German. With **Delay for the
wanted language** (Instance → Settings; off by default) predatarr keeps one delay profile in the *arr
([spec](docs/specs/arr-delay-profiles.md)): for the assignment tags whose target wants a language other
than English it makes the *arr wait `delay_minutes` (default 6 h) before grabbing, and lets a release
through at once when it already reaches the language's custom-format score (from the language formats
above, or your own). If nothing in the language comes meanwhile, the best release is grabbed as before.

- The profile is marked with the tag `predatarr-delay` (no item carries it), so predatarr never changes
  a delay profile of yours, and skips a tag another delay profile already lists.
- Items without an assignment tag use the *arr's default delay profile, which stays yours unless you
  switch on **Also change the default delay profile**; switching it off puts its fields back.
- Like the language formats: **Propose** shows the plan on the Preflight tab and writes nothing until
  you apply it; **Auto** applies it after every sync; **Remove predatarr's delay** takes it back.

## Health: what the *arr itself says is wrong

predatarr reads Radarr's and Sonarr's own health checks (System → Status, `GET /api/v3/health`) after
every sync and hunt cycle, and at once when the webhook reports a change ([spec](docs/specs/arr-health.md)).
Nothing is written to the *arr. Each check is shown on the instance's Overview with what it breaks for
predatarr (searches, downloads or imports) and its wiki link; the Dashboard card and the AI API's
problems name them too.

While the *arr reports **IndexerSearchCheck** ("No indexers available with Automatic Search enabled"),
predatarr sends no automatic searches: they would all come back empty and count as failed attempts. A
hunt you start yourself still goes out. Settings → Hunting → "Pause while the *arr says it cannot search"
switches this off.

## Is a fix out there?

An item's details have a **Check for releases** button. It asks Radarr or Sonarr which releases they
find for the item (the interactive search) and judges them against the item's target, the way queue
automation judges a download. It reports `fixable`, `rejected` (a fix exists but the *arr refuses
every one, with the reasons, which usually name the profile setting to change), `nothing_better`,
`no_releases` or `unverifiable`, and shows the best fixing release with its indexer. Nothing is
grabbed or downloaded.

A check queries your indexers like a search, so it counts as one search toward the hourly and daily
caps and runs only when you ask. Hunts use a recent result (default 3 days, per instance): items
where nothing usable was found are skipped, items with a grabbable fix are searched first
(`use_release_checks`).

## Dubs that do not exist

A target can ask for a language a title never got, and searching for it again and again spends
your indexers' budget on an upgrade that cannot happen. predatarr keeps such items out of the hunt
(`dub_mode`, on by default, under Instance → Settings; it needs the release filter and language
titles, which is where the evidence comes from).

No public source can say that a dub was never made: AniList, Kitsu, IMDb, TMDB and TheTVDB were
checked and none is good enough ([the numbers](docs/specs/dub-availability.md)).
So predatarr works from what it sees itself, per season: audio tracks on disk, every release that
passes through its indexer proxy, and searches that worked but did not bring a language. Unmonitored
titles are never hunted, so it looks titles up itself, those first (`dub_checks_per_day`, default
48; each costs queries on every indexer, and they keep to the hunt's schedule). All languages count,
and for anime so do the words the *arr cannot read: `Eng Dub`, `Dual Audio`, `Multi-Audio`. After
searches on `dub_search_days` separate days (default 3) with no release in any wanted language, the
item shows **No release in the wanted language exists** and is skipped, unless a quality or
subtitle problem still needs a search. So an anime with no German dub but an English one stays
hunted for English.

A single release in any feed ends this at once: new dubs need no search to be noticed. Otherwise
predatarr looks again after `dub_retry_after` (default 60 days). A title's page in the Library shows
what is known per season and lets you overrule it either way. "Not found" means not on your
indexers: that is the question that matters for a hunt, though the dub may exist elsewhere.

## Upgrade loops

Sometimes a release says "German" but brings only a commentary track, or the *arr misreads its
name: it is grabbed, imported, and the item still misses its target, and the next search grabs the
same kind of release again. predatarr records what every hunt's import brought (release name,
group, indexer, and what the item still lacked after it). After `loop_imports` imports without a
fix (default 3; 0 never stops) it stops searching the item for `loop_retry_after` (default 60
days; 0 = until you reset it), both under Instance → Settings → Upgrade loops.

The item's details then say why, for example *"3 imports did not fix it: each still lacked German
audio (the files had English audio), all from the group FLUX, all via one indexer"*, and what to look
at: a group whose releases are mislabelled (score it down with a custom format), a missing language
format, or the profile's cutoff. Findings can be filtered by the hunt state **Upgrade loop**, the
History page's Outcomes table counts loops per target, and the AI API lists them as a problem.
**Reset** or **Hunt now** search such an item at once.

## Indexers: replacing Prowlarr

predatarr can stand between Radarr/Sonarr and your **Newznab/Torznab** indexers
([spec](docs/specs/indexer-proxy.md)): it keeps the indexer list and keys once, adds itself to each *arr
as an indexer, answers the *arr's searches from a cache, and fetches from the real indexer only when it
must. It does not scrape trackers: indexers that exist only as Prowlarr definitions (Cardigann or native)
are not supported, so check your list before dropping Prowlarr (the spec's §11 and §12.9).

1. **Add the indexer**: `POST /api/v1/indexers` with name, protocol (`usenet` or `torrent`), URL, API path
   (default `/api`) and API key. The key is write-only and stored encrypted. `POST /api/v1/indexers/test`
   fetches its capabilities.
2. **Link it to an instance** (`PUT /api/v1/instances/{id}/indexers/{indexer_id}`, optionally with category
   ids, RSS/automatic/interactive switches, minimum seeders and priority).
3. **Let predatarr put it into the *arr**: `PUT /api/v1/instances/{id}/indexer-sync` with
   `{"level": "add_remove" | "full", "proxy_url": "http://predatarr:9797"}`, where `proxy_url` is the
   address the *arr reaches predatarr at. `GET …/indexer-sync/preview` shows the plan, `POST …/indexer-sync`
   applies it. Levels: `off` writes nothing; `add_remove` creates and deletes; `full` also repairs entries
   that drifted. The *arr gets **one entry per protocol**, `Torrent indexers (predatarr)` and
   `Usenet indexers (predatarr)`, however many indexers are linked: a search is one request from the *arr,
   and predatarr asks every linked indexer behind it, fitting the request to what each can take (an indexer
   without id search is asked by the library's title) and merging the answers. Link settings the one entry
   cannot hold (categories, minimum seeders, RSS on or off) are applied per indexer by predatarr. Entries
   from older versions (`<indexer> (predatarr)`, one per indexer) are replaced once the shared entry is
   saved. predatarr changes or deletes an *arr entry **only** if its name ends in ` (predatarr)` and it
   points at its own proxy URL for this instance; everything else, such as Prowlarr's entries, is listed as
   unmanaged and left alone. A sync that would delete most entries needs `confirm_deletes`.
4. Changes sync by themselves a few seconds later, and a drift check runs every few hours.
5. **Per indexer** (`POST/PUT /api/v1/indexers`): `queries_per_day`, `grabs_per_day`, `min_interval_ms`,
   `max_concurrent` and an optional `proxy_id`, a proxy saved under Settings → Connections.
   Usenet indexers cap API hits and downloads per day: predatarr counts them per UTC day, stops asking when
   a limit is spent (cached answers keep being served, and the *arr is told when to come back), holds a
   hunt back while every linked indexer has used its day, and keeps a downloaded NZB for 10 minutes so a
   retried grab is not a second grab. `GET /api/v1/indexers/{id}/usage` has the numbers.
6. **Tags**: a link can name tags; sync creates them in the instance and puts them on the shared entry
   (all links' tags together, or none if a link has none).
7. **From Prowlarr**: the Indexers page's *Import from Prowlarr* button (`POST /api/v1/prowlarr/inventory`) reads Prowlarr's list
   and says which indexers are generic Newznab/Torznab (they can move; you enter their keys) and which are
   Cardigann or native (they cannot). Prowlarr's own entries in your instances are never touched.
8. **Backup**: `GET/POST /api/v1/backup/config` also carry the indexers, their links and each instance's
   sync settings, never a key or an indexer's outbound proxy. A restore cannot recreate an indexer without
   its key (it reports it), and it never switches sync on or off: a sync that is on keeps its level and
   address and gets the saved drift check and purge setting, and one that is off stays off and gets the
   saved address too (`indexer_sync_left_off`).
9. **RSS prefetch** (per indexer, `rss_prefetch_minutes` 5–120; off by default): predatarr fetches the RSS
   feeds your instances poll on its own timer, shortly before each cached copy runs out, so every poll is
   answered from the cache and the indexer sees one fetch per feed and interval, however many instances
   poll it. Only feeds an instance polled in the last 3 hours are fetched, and none while the indexer is
   backing off or has less than a fifth of its day's queries left.
10. **Request log**: Indexers → *Request log* (`GET /api/v1/indexers/requests`) lists every search, RSS poll
    and download Radarr and Sonarr sent through predatarr, and every prefetch, newest first: which instance
    asked, the request (never a key), whether the cache, the indexer or an older copy answered, how long it
    took, the release a download fetched, and why a request failed. It keeps the newest 100 000 requests
    of the last 30 days. Each search or RSS poll opens to **what the instance got**, release by release:
    sent, filtered out (by which rule and quality profile), below a seeder minimum, renamed (from which
    title) or would be renamed, and the indexers that were not asked and why. A search field finds the
    answers that brought a release by its title ("why did Sonarr not get this one?"). This detail is kept
    for the newest 3 000 requests of the last 7 days, and the AI API serves it too
    (`/api/v1/ai/indexers/requests/arr/{id}`).

There is no FlareSolverr support: solving Cloudflare challenges needs a real browser, which does not belong
in predatarr's small, read-only image, and the Newznab/Torznab APIs predatarr talks to are not behind such
challenges (the spec's §14 D5).

What the proxy does: queries from the *arr are validated and rebuilt (never forwarded as they are); results
are cached in SQLite (RSS 5 min, searches 1 h, capabilities 24 h; an older answer is served when the indexer
fails, RSS is refreshed in the background, identical requests in flight share one call); download links are
rewritten so an indexer's key never reaches the *arr, and every grab passes predatarr, magnets too, which the
*arr only gets from its download link; a failing indexer backs off and one that refuses the
key is disabled until you fix it. Radarr and Sonarr never see an indexer fail: while it is down they get the
cached answer or an empty page, and a failed grab looks like a release that is gone, so they never back it off
or warn about it. predatarr keeps the indexer's health, and its hunts wait while no linked indexer can search. A hunt (and a release check) first clears the cached searches for its item
so it asks the indexers. `GET /api/v1/cache` and `POST /api/v1/cache/purge` show and empty the cache.

**One port, https and plain http.** Radarr and Sonarr reject predatarr's generated certificate by default,
so the normal port also answers plain http, but only to private-network peers and only for `/torznab/…`
(and the liveness probe): `PREDATARR_PLAIN_HTTP=off` turns it off, `PREDATARR_PLAIN_HTTP_NETS` changes the
networks (default loopback, RFC 1918, `fc00::/7`). The GUI, the API and logins always require https. The
alternatives are mounting predatarr's CA into the *arr's container or setting its *Certificate Validation*
to *Disabled for Local Addresses*.

## Language titles

Radarr and Sonarr search and parse by the English title, so releases named by a German title are not
found or not recognised. predatarr already sits between the *arr and your indexers, so it can fix both
with no third-party title service ([spec](docs/specs/language-titles.md)):

- **Search by the German title too.** An id search also sends a few text searches with the item's other
  titles (and their umlaut spellings), because indexers rarely tag German releases with ids. They go through
  the same cache and daily limits as any search, and stop while an indexer has under a fifth of its day left.
- **Rename what comes back.** A release whose name starts with a known title of a library item (`Der.Pate.1972.German…`)
  is renamed to the title the *arr expects (`The.Godfather.1972.German…`), the rest of the name untouched, so the
  *arr parses it. The original name is kept in a `predatarr_original_title` attribute. An id search only renames
  releases of the item it was for; two library items with one title are told apart by the year; a title that merely
  starts like another is left alone.

It is **off until you switch it on** per instance (Instances → Settings → Language titles). Then it starts in
*look-only* mode: it counts and records what it would rename and changes nothing, so you can read the report on the
**Language titles** page and then switch renaming on. Wrong titles can be blocked per item, and you can add your own.

Where the titles come from, all local to the library:

| Source | What it needs | What it sends |
|---|---|---|
| The *arr's own data (ids, alternate titles) | nothing, read with every sync | nothing |
| The IMDb `title.akas` dataset, weekly | `datasets.imdbws.com` over https, about 0.5 GB streamed, never stored | nothing about your library |
| Wikidata, **opt-in** | `query.wikidata.org` over https | the public IMDb, TVDB and TMDB ids of the few items nothing else resolved |
| Your own titles and blocks | the Language titles page | nothing |

The IMDb dataset may be used for personal, non-commercial purposes only; predatarr keeps just the
titles of your library in the languages you picked and never passes the data on. `PREDATARR_CONTACT` (an address or URL) is put into the
User-Agent of requests to Wikimedia, as their policy asks. Your own titles and blocks are in the configuration backup.

Matching is a hash probe per word boundary, so it costs microseconds: a release name is matched in about 1 µs with
10 000 library items, and a search answered from the cache takes about 60 µs.

## Release filter

Radarr and Sonarr parse and judge every release an indexer returns, and on a library hunted for upgrades most
of them are rejected: the wrong quality, too low a custom-format score, or no better than the file already
there. predatarr knows each instance's quality profiles, custom formats and files, so the proxy can drop those
releases before they reach the instance ([spec](docs/specs/release-filter.md)):

- **Quality not allowed** by the profile, **custom-format score** that cannot reach the profile's minimum, and
  (switchable) **no upgrade** of the item's file by the *arr's own rules: upgrades allowed, cutoff, quality
  order, `minUpgradeFormatScore`, propers and repacks.
- **Only when sure.** Every check answers yes, no or unknown, and only a sure "no" removes a release. The
  quality parser recognises a small set of patterns, each checked against what the real Radarr and Sonarr
  parse for 698 recorded titles; anything else is unknown and passes. A custom-format condition predatarr does
  not evaluate (language, indexer flags, edition) only ever widens the possible score. For RSS and items not in
  the library a release goes only when every quality profile in use rejects it.
- **Per instance, after the cache.** The cache keeps the indexer's answer as it came, shared by every
  instance; each instance gets its own filtered copy, and a profile change applies at the next request. A
  search answers all its pages at once, so the *arr's paging cannot stop early at a filtered page; an RSS poll
  keeps its oldest release and is never filtered to nothing (the *arr's indexer test needs a result).

It is **off until you switch it on** per instance (Instances → Settings → Release filter), and then starts by
only recording what it would remove. The **Release filter** page shows per instance what was judged and
removed per day and why, the last removals, and the conditions it could not judge. Removing non-upgrades also
hides them from the *arr's interactive search, which is why that rule has its own switch.

Custom-format patterns are the *arr's .NET regexes, run with `fancy-regex` under a backtracking limit: a
pattern that does not compile is reported, and one that runs away is switched off until the next sync. A page
of 100 new releases costs about 5 ms against 46 scored formats, the same releases again well under 1 ms.

## Quiet hours

Per instance (Settings → Schedule) the hunt can be limited to a window, or kept out of one: hunt
only between 01:00 and 07:00, or never between 18:00 and 23:00 on weekdays. Outside the window
predatarr still syncs, tracks running searches and runs queue automation; it sends no new automatic
searches or rescans. A hunt you start yourself still goes out, under the usual caps. The time zone
is a fixed offset from UTC and does not follow daylight saving time.

## History

The **History** page charts how things change over time: findings per status, searches per day,
hunt results (items checked vs no longer violating) and queue imports and removals, for 7, 30, 90
days or a year, per instance or all together. Finding counts are recorded daily from the moment
predatarr first syncs, so that chart has no data before then; the other charts use the stored
hunts and queue actions. Days are UTC. `GET /api/v1/stats/history` serves the same data.

Under the charts, **Outcomes** (`GET /api/v1/stats/outcomes`) reports what the hunts achieved: how
many findings were fixed and by what (a hunt, the download queue, or something else), the median
time to fix per kind of finding, searches per fix, which targets spend the most searches on
findings that are still open, and which indexers' grabs fixed their item. predatarr records this as
it happens, so it starts when you upgrade: the time to fix of a finding counts from the first
evaluation that saw it. A search goes to every indexer, so only grabs, not searches, can be
attributed to one.

### Backlog forecast

Are the caps set well? Under the charts, **Backlog forecast** (`GET /api/v1/stats/forecast`,
[§7.12](docs/SPEC.md)) answers per instance, going by the last 30 days whatever range is picked:
how long one round of every waiting finding takes, how long the whole backlog takes at the fixes
seen so far, and what holds it. That can be a search limit, a batch size, the upgrade limit, your
indexers' daily limits, or the cooldown, in which case a higher search limit adds little. It can
also be the recent pace: when the busiest of the last 14 days stayed far under the limits, something
else held the searches. A table shows what one changed setting would do and names the limit that
then takes over, so a change that does nothing reads as such. Findings the hunt would not search
(blocked, ignored, given up, upgrade loops, no usable release) are listed apart and not counted.
**Search budget by target** shows who spent the searches and what came of them.

It is an estimate, and it changes nothing. Past results stand in for future ones, and findings with
no release at all look like slow ones. With under 5 hunt fixes in 30 days it gives the round only.

## Backups

In the GUI, **Settings → Backup** has all of it:

- **Download configuration** saves `predatarr-config-<date>.json`: targets, instance and indexer
  settings, tag assignments, title aliases and discovery settings. It holds no API key, password or
  session, so it is safe to keep in a repository.
- **Download database snapshot** saves `predatarr-<date>.db`: everything predatarr stores except
  sessions, its own API keys and the indexer cache (it refills on its own). The *arr API keys in it
  stay encrypted under the secret key, so back up the secret key file as well (a restore from the
  snapshot needs both) and keep the two apart. Preparing the file may take up to 2 minutes on a
  large database. Each snapshot download is recorded in the audit log.
- **Scheduled snapshots** writes the same database snapshot into `/data/backups` on a schedule,
  as `predatarr-<UTC date>-<time>Z.db`, and after each one deletes the snapshots past what you
  keep. By default it runs every night at 03:17 UTC and keeps 7. The schedule is a cron expression
  (`minute hour day month weekday`, or `@daily`, `@weekly`, `@monthly`) in your time zone, given
  as an offset from UTC like the quiet hours, so daylight saving time needs a change by hand. It
  runs at most once an hour. Keep a number of snapshots, all younger than a number of days, or both;
  the newest one is never deleted. A run missed while predatarr was down happens once at the next
  start. *Take a snapshot now* writes one at once, and each stored snapshot can be downloaded or
  deleted. Only files with a snapshot's name are ever listed, served or deleted. The folder is on
  the data volume, next to the database: mount another volume at `/data/backups` (writable by the
  container's user) to keep the snapshots off that disk. The secret key file is not in them.
- **Restore a configuration** takes such a `.json` file (up to 4 MiB) and first runs it as a dry
  run: it shows what applying it would change, and what it leaves out, before anything changes.
  *Apply this backup* then applies exactly the previewed file, after a confirmation, and lists what
  changed. Targets are created or, under the same name, replaced; instances and indexers already set
  up here, matched by name, get their saved settings. Nothing is deleted, and no URL, API key,
  password or session changes. The file also holds the Usenet providers (not their passwords),
  notification channels (not their addresses), data retention, the snapshot schedule and the stream
  settings. To **rebuild a fresh install**, the preview asks for the API key of each instance and
  indexer, and the password of each Usenet provider, that the file has and this predatarr lacks:
  fill in the ones you want created (empty skips), and the restore creates them with their saved
  settings in one step. The keys are sent once, with that request, and are stored encrypted like
  any other; they are never in the file. A notification channel is never recreated (its address is
  a secret): add it in Settings → Connections. See `docs/specs/config-transfer.md`.

For scripted backups, the same API endpoints (session cookie or `X-Api-Key`):

| Endpoint | What it gives you |
|---|---|
| `GET /api/v1/backup/config` | JSON with targets, per-instance settings and tag assignments, discovery settings and rules. No API keys, password hashes or sessions, so it is safe to keep in git. |
| `POST /api/v1/backup/config[?dry_run=true]` | Applies such a file. Targets are matched by name; instances by name and kind, and only their settings and assignments change (never the URL or API key). Instances missing here are reported in `instances_skipped`; with `secrets` (`instance_keys`, `indexer_keys`, `usenet_passwords`, each by name) in the request they are created instead, and the dry run lists what lacks one in `secrets_needed`. Discovery rules are exported for reference but not restored. The file may be up to 4 MiB (every other request body is limited to 64 KiB). |
| `GET /api/v1/backup/database` | A consistent SQLite snapshot (`VACUUM INTO`), minus sessions, predatarr API keys and the indexer cache. The *arr API keys inside stay encrypted under the secret key file, so back that file up separately and keep the two apart. |
| `GET, PUT /api/v1/backup/schedule` | The snapshot schedule (`enabled`, `cron`, `utc_offset`, `keep_count`, `keep_days`), the next and last run, and the stored snapshots. |
| `POST /api/v1/backup/snapshots` | Writes a stored snapshot now, in the background (202; 409 `snapshot_running` while one is written). |
| `GET, DELETE /api/v1/backup/snapshots/{name}` | Downloads or deletes a stored snapshot. |

```sh
curl -sS --cacert ca.pem -H "X-Api-Key: $KEY" https://predatarr:9797/api/v1/backup/database -o predatarr.db
```

## AI agents

An AI agent that helps debug your installation can read it directly. **Settings → AI keys** creates
a read-only key (shown once, revocable); the agent sends it as `Authorization: Bearer <key>` to
`GET /api/v1/ai`, which lists everything it can read: an overview with the problems predatarr can
see itself, the runtime configuration, instances and their settings and sync and hunt state,
indexers and their errors, queue decisions, items, history, logs, the audit log and the database
layout, plus the GUI's dry runs (delay profile, extra-file, indexer and webhook sync plans, target
and discovery rule previews, the title matcher). The key opens nothing else, changes nothing, and never sees a stored API key or password
(the *arr, Bazarr and indexer keys are only reported as set or not; anything credential-shaped in
a log line is replaced by `[redacted]`). Details: [docs/specs/ai-api.md](docs/specs/ai-api.md).

```sh
curl -sS --cacert ca.pem -H "Authorization: Bearer $AI_KEY" https://predatarr:9797/api/v1/ai/overview
```

## Two-factor sign-in

**Settings → Two-factor sign-in** adds a code from an authenticator app after the password. Turn it on, confirm
your password, scan the QR code (or type the key), and enter the six digits the app shows. predatarr then shows
ten recovery codes, once: each signs you in a single time if you lose the app. Turning it on signs out your
other sessions. Keep the server's clock right: a code is good for about a minute around its time.

Five wrong codes in a row stop codes for that account for 15 minutes, whichever address they came from. Having
lost both the app and the recovery codes, run this on the server:

```sh
docker compose exec predatarr /predatarr user reset-2fa admin
```

API keys keep working with two-factor sign-in on. With `PREDATARR_AUTH_MODE=proxy`, second factors belong to
your proxy.

## Passkeys

**Settings → Passkeys** adds your device as a way to sign in: confirm your password (and a code, with two-factor
sign-in on), then your device asks for its fingerprint, face or PIN. From then on **Sign in with a passkey** on
the sign-in page needs no name and no password, and no code either: the device and its unlock are the two
factors. The password keeps working, so a lost device locks nobody out; remove its passkey in the same place.

Browsers allow passkeys only for a site name and only with a certificate they trust. Opened by IP address
(`https://192.168.1.10:9797`) there is no passkey button: give predatarr a name (`PREDATARR_TLS_HOSTS` or
`PREDATARR_PUBLIC_ORIGIN`) and trust its certificate (Settings → Install as an app). A passkey works under the
name it was added at.

## Notifications

**Settings → Connections → Notifications** sends word of what needs a look to [ntfy](https://ntfy.sh), a
webhook or email: items that used every search attempt, queue automation's proposals, a Usenet provider that
was paused (or is back), a failed scheduled snapshot, a locked sign-in or two-factor, and new discovery
titles waiting for approval. Each channel picks its own events; none is on by default. A minute of the same
news becomes one message with a count, and the same news comes at most every ten minutes.

A message holds fixed text, counts and the instance's own name, never a release, title, provider, user or
address, because it leaves the host. A channel's address, topic, token, password and recipients are stored
encrypted and never shown again. It is https only unless you allow plain http for a server on your own network;
email is TLS or STARTTLS (never plain text) with the certificate checked. A channel can go through a saved
proxy or VPN, and if that proxy is down nothing is sent. A webhook with a secret is signed
(`X-Predatarr-Signature: sha256=` and the HMAC-SHA256 of the timestamp, a dot and the body). *Test* sends a
message at once. See `docs/specs/notifications.md`.

## Proxies

**Settings → Connections → Proxies** saves http, https, socks5 and socks5h proxies, and WireGuard and OpenVPN
connections, and tests them: the test tunnels to `www.cloudflare.com` over verified TLS and shows the address
your requests leave from. Nothing else calls that host. Pick a saved proxy per indexer on the Indexers page. **Usenet traffic** below the list sends
every stream and video download through one proxy, and the NZB fetch too when the indexer has no proxy of its
own. `socks5h` also keeps DNS inside the proxy.

For a VPN, paste its config or choose the file: a WireGuard `.conf`, or an OpenVPN `.ovpn` with its certificates
and keys inline, plus the user and password if it asks for them. predatarr runs the VPN itself, in user space:
the container needs no `NET_ADMIN`, no `/dev/net/tun` and no sidecar, and only what you send through it takes
the tunnel. DNS goes through the tunnel too. OpenVPN needs a tun server with an AES-GCM or ChaCha20 data cipher;
SPEC §7.11 lists what is refused.

A failed proxy stops the traffic; it never goes out directly instead. A proxy in use cannot be deleted. The
login is stored encrypted and is not in the configuration backup, so after restoring onto a fresh install add
the proxies again. Proxies typed into an indexer before this feature become saved ones at the first start.

## HTTPS

The session cookie is `Secure`, so browsers on other machines need https. predatarr serves it
itself. With no certificate configured it generates one into `<data dir>/tls/` on first
start and reuses it (names: `localhost`, the bind address, the `PREDATARR_PUBLIC_ORIGIN` host and any
`PREDATARR_TLS_HOSTS`, comma-separated). Bring your own with `PREDATARR_TLS_CERT_FILE` and
`PREDATARR_TLS_KEY_FILE` (PEM; `predatarr gen-cert --out DIR HOST...` writes a pair), or set
`PREDATARR_TLS=off` behind a TLS-terminating proxy. The container healthcheck follows.
Behind a proxy also set `PREDATARR_TRUSTED_PROXIES` to its address: without it every visitor counts as the
proxy, so a few wrong passwords lock everyone out of signing in and the audit log shows only the proxy.
`PREDATARR_PUBLIC_ORIGIN` unset means the login origin check uses the request's `Host`.

The certificate is issued by a small CA predatarr keeps in `<data dir>/tls/`, which can sign only for
those names. Installing that CA on a device ends the browser warning, and is what makes a phone
willing to install the app.

### Install on a phone

predatarr is a PWA: it installs to the home screen and opens in its own window. Browsers offer that
only on a site whose certificate the device trusts, so with the generated certificate a phone needs
predatarr's CA first. Open **Settings → Install as an app** on the phone, click past the warning to
get there, and follow the steps for your device. They come down to:

- **Android**: download the certificate, then in Android's Settings search for *CA certificate* and
  install the file. Reload, then choose **Install predatarr**. Android shows a "network may be
  monitored" notice from then on; it does for any certificate a user adds.
- **iPhone, iPad**: in Safari, download the certificate, install the profile under *General → VPN &
  Device Management*, turn it on under *General → About → Certificate Trust Settings*, then Share →
  *Add to Home Screen*.

The phone must reach predatarr at an address the certificate names: `PREDATARR_TLS_HOSTS` or
`PREDATARR_PUBLIC_ORIGIN`. Adding a name the CA does not cover creates a new CA at the next start, and
devices install that one again. Compare the SHA-256 fingerprint on the page with the one in the
server's log if you want proof the download was not swapped on the way. A certificate of your own, or
a proxy with one the phone already trusts, needs none of this: the app installs straight away.

The installed app keeps no data: the service worker stores only the page shown when the server is out of
reach, so the app needs your server like the website does.

The secret key and first admin password can be given directly as `PREDATARR_SECRET_KEY` and
`PREDATARR_ADMIN_PASSWORD`, or as files via the `_FILE` variants (not both).
[compose.deploy.yaml](compose.deploy.yaml) is a hardened single-container example.

## Development

Everything runs in containers; the host needs only Docker.

| Task | Command |
|---|---|
| Rust tests | `docker compose run --rm dev cargo test` |
| Rust lint | `docker compose run --rm dev sh -c 'cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo deny check'` |
| Web tests | `docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm test'` |
| Web lint | `docker compose run --rm web sh -c 'pnpm run typecheck && pnpm run lint'` |
| Web build | `docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm run build'` |
| Regenerate API types | `docker compose run --rm dev cargo run -q --example gen_types` (after `web/src/api/openapi.json` changes; a test fails on drift) |
| Image smoke test | `docker compose -f compose.test.yaml run --rm smoke && docker compose -f compose.test.yaml down -v` |
| E2E, real Radarr + Sonarr | `docker compose -f compose.test.yaml run --rm e2e` |
| E2E, browser (after the line above) | `docker compose -f compose.test.yaml run --rm ui` |
| E2E, anime discovery (live sources, needs egress) | `docker compose -f compose.test.yaml run --rm e2e-discover` |
| Clean up the test stack | `docker compose -f compose.test.yaml down -v` |
| Full Rust gate (fmt, clippy, deny, tests) | `docker compose run --rm dev sh docker/check-rust.sh` |

The dev containers run as uid 1000. If your checkout belongs to another uid, set
`PREDATARR_DEV_UID` / `PREDATARR_DEV_GID` in the shell that runs `docker compose`.

## CI

`.github/workflows/container.yaml` runs on GitHub, only when a `v*` tag is pushed:

    git tag v1.0.0 && git push origin v1.0.0

It runs the Rust gate and the web gate, and builds and smoke-tests the image beside them. When all of that
passes, it publishes the tested image as `:v1.0.0`, `:latest` and `:sha-<commit>`, with a provenance
attestation and an SBOM.

The workflow names no owner. Where the image goes is read from the repository's *Settings → Secrets and
variables → Actions*, and none of these has to be set:

| Name | Kind | What it is | Without it |
|---|---|---|---|
| `REGISTRY` | variable | the registry's host, without `https://` | `ghcr.io`, GitHub's own registry |
| `IMAGE_NAME` | variable | the image's name there, without a tag | `<owner>/<repository>` |
| `REGISTRY_USER` | variable | who signs in | whoever pushed the tag |
| `REGISTRY_TOKEN` | secret | their password or access token | the token GitHub gives each run, for `ghcr.io` only |

Any registry but `ghcr.io` therefore needs `REGISTRY_TOKEN`: GitHub's own token is sent to no other. The
registry and the name become lower case. A value that cannot be right fails the image job before it builds
anything, and nothing is published.

If the image of the first release on `ghcr.io` cannot be pulled without signing in, make it public once: open
the package from the repository's page, then *Package settings → Change visibility*.

## License

Copyright (C) 2026 the predatarr authors

predatarr is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). It comes WITHOUT ANY WARRANTY; see the license
for details.

Code and tables taken from other projects are listed in [THIRD-PARTY.md](THIRD-PARTY.md). The image carries the
license texts of everything it contains: `/licenses` in the image, and `licenses.txt` in the GUI (Settings → Status).
