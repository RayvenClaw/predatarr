Radarr and Sonarr sometimes leave a finished download in their queue, or keep one that failed or stopped moving. predatarr checks each against the item's [target](https://github.com/RayvenClaw/predatarr/wiki/Targets) and says what to do about it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/downloads-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/downloads-light.webp" alt="The Downloads page: a stalled download to remove, a finished one to import, and a failed one to remove" width="100%">
</picture>

## Switch it on

**Instances → the instance → Settings → Download manager.** It is off by default.

- **Propose** is the way to start. Each action waits on the **Downloads** page for you to approve or dismiss.
- **Automatic** acts by itself, at most 25 times a day unless you change that.

Each kind can be decided its own way, such as removing failed downloads by itself but importing only with your approval.

## What it does

| Action | When | Default |
|---|---|---|
| Import | predatarr can show that the file is better and loses nothing | on |
| Remove failed | the download failed | on |
| Remove stalled | no progress for a day | on |
| Remove finished, no upgrade | it would not improve the item | on |
| Remove what cannot be imported, stands still, or is still running but no upgrade | | off |
| Ask about an episode number | the release counts episodes differently from Sonarr | asks |

> [!WARNING]
> An import replaces the current file, like any upgrade in Radarr or Sonarr. Their recycle bin applies, so switch it on there if you want a way back. Removing a download also removes its data from the download client, unless you switch that off.

When Radarr or Sonarr is busy, restarting or not answering, an approved action is tried again by itself, for about three hours. *Past actions* shows why it waits and when the next try is.

Everything is checked again right before it happens. A dismissed proposal stays away until you undo that under *Past actions*.

## Refuse a bad release before it downloads

For indexers that go [through predatarr](https://github.com/RayvenClaw/predatarr/wiki/Indexers), two switches under **Settings → Release filter** act at the moment of the grab. Both are off by default:

- **Refuse grabs that cannot improve the item.**
- **Check a Usenet release's audio before it is downloaded.** predatarr reads the start of the video from your Usenet provider and refuses a release that lacks the wanted language.

A third applies to all instances: **Settings → Connections → Usenet providers → Check Usenet releases before Sonarr and Radarr get them** reports incomplete ones as gone, so the next is taken.

## Link the download client

Save a SABnzbd or NZBGet under **Settings → Connections → Download clients**, then link it on the instance's Overview. The queue then says when the client is paused or out of disk space, and hunting waits meanwhile.

## Quality claims

**Downloads → Quality claims** compares what each release's name promised with what the file turned out to be, by release group and indexer. It only shows the evidence.
