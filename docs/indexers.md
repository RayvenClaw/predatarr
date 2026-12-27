# Indexers

predatarr can stand between Radarr, Sonarr and your **Newznab and Torznab** indexers, the way Prowlarr does. It
keeps the indexers and their keys in one place, answers from a cache and asks an indexer only when it must, so
daily limits last longer. [Language titles](language-titles.md) and the [release filter](release-filter.md)
work on what passes through it.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/indexers-dark.webp">
    <img src="screenshots/indexers-light.webp" alt="The Indexers page: each indexer with its state, today's searches and downloads against its limits, and what the cache answered" width="100%">
  </picture>
</p>

It does not scrape trackers. Indexers that exist only as Prowlarr definitions (Cardigann or native ones) are not
supported, and neither is FlareSolverr. Check your list before you drop Prowlarr; you can also keep it for those.

## Set it up

1. **Indexing → Indexers → Add indexer**: name, protocol, address and API key. The key is stored encrypted
   and never shown again. *Link to every instance* covers the next step for all of them. **Import from
   Prowlarr** reads Prowlarr's list and says which indexers can move; you enter their keys.
2. **Instances** on the indexer's card links it to a Radarr or Sonarr: categories, RSS, automatic and
   interactive search, minimum seeders, priority, tags.
3. **Indexing → Index sync** puts predatarr into each of them as an indexer. Give the address they reach
   predatarr at, for example `http://predatarr:9797`, and choose a level: *Off*, *Add and remove*, or *Full*,
   which also repairs entries that were changed. **Preview** shows the plan before anything is written.

Radarr and Sonarr get **one entry per protocol**, `Torrent indexers (predatarr)` and `Usenet indexers
(predatarr)`, however many indexers are behind it. predatarr asks all of them, fits the request to what each
can take, and merges the answers. It changes or deletes only entries it made; others, such as Prowlarr's, are
listed and left alone. Later changes sync by themselves.

## What it does with a search

- **Caches.** RSS answers stay for 5 minutes, searches for an hour. Equal requests that arrive together share
  one call. A [hunt](hunting.md) clears the cached searches of its item first, so it sees what is new.
- **Hides failures.** While an indexer is down, Radarr and Sonarr get an older answer or an empty page, so they
  never put it on hold. predatarr keeps the indexer's health itself: it backs off, stops asking an indexer
  that refuses the key, and holds hunts back while none can search.
- **Protects keys.** Download links lead through predatarr, magnets too, so an indexer's key never reaches
  Radarr or Sonarr. Requests are checked and built anew, never passed on as they came.
- **Drops what does not belong**: releases of other titles that an indexer returns for an id search.
- **Checks Usenet releases** when you have a [Usenet provider](streaming.md#set-it-up): one that is clearly
  incomplete is reported as gone, so the next is taken.

## Limits

Per indexer you can set searches and downloads per day, hour or rolling 24 hours, the time between requests
and how many run at once. When a limit is spent, predatarr stops asking and serves what it has. The last fifth
of the searches is kept for RSS, so new releases are still seen. If the download limit is spent, the same
release is taken from another indexer that has it.

**Fetch RSS every … minutes** reads the feeds your instances poll once for all of them. An indexer can go
through a [proxy or VPN](connections.md#proxies-and-vpns) of its own, and an end date for a paid account
reminds you before it runs out.

## What did Sonarr get, and why?

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/request-dark.webp">
    <img src="screenshots/request-light.webp" alt="One search of the request log, release by release: which were sent on, which were filtered out and why, and which were renamed" width="100%">
  </picture>
</p>

**Indexers → Request log** lists every search, RSS poll and download that went through predatarr: who asked,
whether the cache or the indexer answered, how long it took and what failed. Each search opens to what the
instance got, release by release: sent, renamed, or filtered out and by which rule. The search field finds a
release by its title. Requests are kept for 30 days, the detail of each for 7.

**Indexer statistics** compares response times, failures and what each indexer alone brought. **Answer
statistics** does the same for predatarr's own answers.

## What MULTi means

A name like `Movie.2020.MULTi.1080p` says that a release has several languages, but not which. Radarr and Sonarr
take it for the original language alone, so it never counts as the French release you want. On an indexer where MULTi
always means the same, say so: **Indexers → Edit → MULTi means**, for example *Original language* and *French*.
Radarr and Sonarr then read those languages for each MULTi release from there, and so do their custom formats, the
[release filter](release-filter.md) and [release checks](hunting.md#is-a-fix-out-there).

Leave it empty for an international indexer, where MULTi can be any language. A language the indexer or the release
name states itself always counts first. For RSS, *Original language* needs [language titles](language-titles.md) on:
without them predatarr does not know which title a release is, and leaves it as it came.

If you set *Multi Languages* in Radarr or Sonarr for an indexer that you move here, set it here instead: there, all
indexers behind predatarr share one entry.

## Manual search

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/search-dark.webp">
    <img src="screenshots/search-light.webp" alt="Manual search: releases from all indexers in one table with age, size, resolution, codec and group, each with play and download buttons" width="100%">
  </picture>
</p>

**Indexing → Manual search** asks every indexer at once and shows the results in one table that can be
filtered and sorted. A release on several indexers says so. From a row you can:

- **play** a Usenet release [in the browser](streaming.md), without downloading it first;
- **load the pictures** posted in it;
- **download** the NZB or torrent, or send an NZB to a [download client](connections.md#download-clients).

Leave the box empty for the newest releases. `{TvdbId:81189}`, `{TmdbId:603}` and `{ImdbId:tt0133093}` search
by id. *Only cached answers* asks no indexer at all. What you search for by hand is never named in a log.

## Other tools

**Indexers → Client keys** lets tools such as cross-seed or autobrr read indexers through predatarr. Each key
opens only the indexers chosen for it and has limits of its own.

## Plain http on the same port

Radarr and Sonarr reject predatarr's own certificate by default. So the normal port also answers plain http,
but only to addresses of private networks and only for `/torznab/…`, the webhook and the health check. The
web interface and the API always need https. `PREDATARR_PLAIN_HTTP=off` turns it off, and
`PREDATARR_PLAIN_HTTP_NETS` changes the networks ([configuration](configuration.md)). The other ways are to give
their containers predatarr's certificate authority, or to set their *Certificate Validation* to *Disabled for
Local Addresses*.

## By API

| Request | What it does |
|---|---|
| `POST /api/v1/indexers`, `POST /api/v1/indexers/test` | Add an indexer; test one first |
| `PUT /api/v1/instances/{id}/indexers/{indexer_id}` | Link it to an instance |
| `PUT /api/v1/instances/{id}/indexer-sync` | Set `level` (`off`, `add_remove`, `full`) and `proxy_url`; `GET …/preview` shows the plan, `POST` applies it |
| `GET /api/v1/indexers/{id}/usage`, `GET /api/v1/indexers/requests` | Usage and the request log |
| `POST /api/v1/prowlarr/inventory` | What of a Prowlarr can move |
| `GET /api/v1/cache`, `POST /api/v1/cache/purge` | Look at the cache, empty it |

The rules in full: [specs/indexer-proxy.md](specs/indexer-proxy.md).
