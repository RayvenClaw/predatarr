predatarr can stand between Radarr, Sonarr and your **Newznab and Torznab** indexers, the way Prowlarr does.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/indexers-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/indexers-light.webp" alt="The Indexers page: each indexer with its state, today's searches and downloads against its limits, and what the cache answered" width="100%">
</picture>

**Why you might want it**

- One place for indexers and their keys. The keys never reach Radarr or Sonarr.
- A cache and shared RSS, so daily limits last longer.
- [Language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles) and the [release filter](https://github.com/RayvenClaw/predatarr/wiki/Release-filter) work only on what passes through here.
- An indexer that is down no longer gets put on hold by Radarr and Sonarr.

Coming from Prowlarr? See [Moving from Prowlarr](https://github.com/RayvenClaw/predatarr/wiki/Moving-from-Prowlarr).

## Set it up

1. **Indexing → Indexers → Add indexer**: name, protocol, address and API key. Tick **Link to every instance**.
2. **Indexing → Index sync**: for each instance, enter the address at which it reaches predatarr, such as `http://predatarr:9797`, and choose a level.
3. **Preview changes** shows the plan. Then sync.

| Level | What it does in Radarr and Sonarr |
|---|---|
| Off | Nothing |
| Add and remove | Adds and removes predatarr's entries |
| Full | Also repairs entries somebody changed |

Radarr and Sonarr get one entry per protocol, `Torrent indexers (predatarr)` and `Usenet indexers (predatarr)`, however many are behind it. Entries predatarr did not make are left alone.

## If Radarr cannot connect

Radarr and Sonarr reject predatarr's own certificate. Give them the `http://` address: the normal port answers plain http from private networks, for searches and the webhook only. The web interface always needs https.

## Limits

Under **Edit** on an indexer you can set searches and downloads per hour, day or rolling 24 hours, the time between requests, and how many run at once. When a limit is spent, predatarr serves what it has. The last fifth of the searches is kept for RSS, so that new releases are still seen.

An indexer can go through its own [proxy or VPN](https://github.com/RayvenClaw/predatarr/wiki/Proxies-and-VPNs). An end date for a paid account reminds you before it runs out.

## What did Sonarr get, and why?

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/request-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/request-light.webp" alt="One search of the request log: which releases were sent on, filtered out or renamed" width="100%">
</picture>

**Indexers → Request log** lists every search, RSS poll and download. Each search opens to its releases: sent, renamed, or filtered out and by which rule.

## What MULTi means

`Movie.2020.MULTi.1080p` promises several languages without naming them. Radarr and Sonarr then count only the original language. If MULTi always means the same on an indexer, say so under **Edit → MULTi means**, such as *Original language* and *French*. Leave it empty for an international indexer.

## Manual search

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/search-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/search-light.webp" alt="Manual search: releases from all indexers in one table, each with download buttons" width="100%">
</picture>

**Indexing → Manual search** asks every indexer at once. From a result you can [download a Usenet release to the server](https://github.com/RayvenClaw/predatarr/wiki/NZB-library), load the pictures posted in it, save its NZB or torrent, or send it to a download client. `{TvdbId:81189}`, `{TmdbId:603}` and `{ImdbId:tt0133093}` search by id.

## Other tools

**Indexers → Client keys** lets tools such as cross-seed or autobrr use your indexers through predatarr, each with its own key, choice of indexers and limits.
