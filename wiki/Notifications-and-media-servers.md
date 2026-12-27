Both are under **Settings → Connections**.

## Notifications

predatarr sends word by [ntfy](https://ntfy.sh), a webhook or email. Each channel picks its own events, and none is on by default. **Test** sends one at once.

Good ones to start with:

- a snapshot failed, or the disk is nearly full
- an instance or indexer refused its key
- a proposal waits on Downloads, if you use the [download queue](https://github.com/RayvenClaw/predatarr/wiki/Download-queue) on *Propose*
- a certificate or a paid account runs out

A message never names a release, title, provider, user or address, because it leaves your network. The same news within a minute becomes one message, and comes again after ten minutes at the earliest.

Links in messages need [`PREDATARR_PUBLIC_ORIGIN`](https://github.com/RayvenClaw/predatarr/wiki/Configuration). How a webhook is signed, for checking it yourself, is in the [documentation](https://github.com/RayvenClaw/predatarr/blob/main/docs/connections.md#notifications).

## Jellyfin, Emby and Plex

After a file was replaced, media servers often go on showing the old audio and subtitles until their next scan. A server added here is told to look at that title again. Titles are matched by their TMDB, TVDB or IMDb id.

## Download clients

With a SABnzbd or NZBGet added here:

- a release from the [manual search](https://github.com/RayvenClaw/predatarr/wiki/Indexers#manual-search) or the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library) can be sent to it
- an instance can be [linked to it](https://github.com/RayvenClaw/predatarr/wiki/Download-queue#link-the-download-client), so that hunting waits while it is paused or full

The hunt itself never sends anything there. Radarr and Sonarr choose and download as always.
