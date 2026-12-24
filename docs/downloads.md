# The download queue

Radarr and Sonarr sometimes leave a finished download lying in their queue ("Not an upgrade for existing
movie file"), or keep one that failed or stopped moving. predatarr checks each of them against the item's
[target](targets.md) and says what to do about it.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/downloads-dark.webp">
    <img src="screenshots/downloads-light.webp" alt="The Downloads page: a stalled download to remove, a finished one to import because it has the wanted audio language, and a failed one to remove" width="100%">
  </picture>
</p>

It is off until you switch it on per instance: **Instances → the instance → Settings → Download manager**.

- **Propose** is the way to start: each action waits on the **Downloads** page for you to approve or dismiss.
- **Automatic** acts by itself, at most 25 times a day unless you change that. Each kind of action can be
  decided its own way, for example failed downloads by itself but imports only with your approval.

## What it does

**Imports** a finished download Radarr or Sonarr would not take, but only when predatarr can show that the
file is better and loses nothing: language, a quality the profile allows, custom-format score. The languages
of a download are read from the release's name, and its subtitles are not known before the import.

**Removes** downloads that failed or stalled (no progress for a day), and finished ones that are no upgrade.
Off by default: removing what cannot be imported, what merely stands still, and downloads still running that
would be no upgrade. The replacement is left to predatarr's own [hunt](hunting.md), under its limits.

**Asks** about an episode whose release name counts differently from Sonarr (`S01E21` for what Sonarr lists as
`S01E08`). Both numbers are shown. Approving can also remember the numbering for the series.

Everything is checked again right before it happens. predatarr cannot delete movies, series or library files.
But an import replaces the item's current file the way any upgrade does (the recycle bin of Radarr or Sonarr
applies), and removing a download also removes it, with its data, from the download client unless you switch
that off.

Below the proposals, the page lists the whole queue: what is moving, what waits and why, and what stopped.
A dismissed proposal does not come back unless you undo that under *Past actions*.

## Before anything is downloaded

Two switches under **Settings → Release filter** refuse a release at the moment Radarr or Sonarr want to fetch
it, for indexers that go [through predatarr](indexers.md). Both are off by default and act only when sure:

- **Refuse grabs that cannot improve the item.**
- **Check a Usenet release's audio before it is downloaded**: predatarr reads the start of the video from your
  Usenet providers and refuses a release whose tracks lack the language its item wants.

A third is for all instances: **Settings → Connections → Usenet providers → Check Usenet releases before
Sonarr and Radarr get them** reports a clearly incomplete release as gone, so they take the next one.

## Link the download client

With a SABnzbd or NZBGet saved under **Settings → Connections → Download clients**, an instance can be linked to
it (on its Overview). The queue then says what the client is doing: paused, out of disk space, or how far
down its list a download is. While the client is paused or full, no automatic searches go out. predatarr only
reads the client's queue.

## Quality claims

Some releases promise more than they hold: a name that says 720p, a file that is DVD quality. **Downloads →
Quality claims** collects what each finished download claimed and what the file turned out to be, by release
group and indexer. It only shows the evidence; nothing is filtered by it.

The rules in full: [specs/queue-automation.md](specs/queue-automation.md).
