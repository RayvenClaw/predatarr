predatarr looks for better files by itself, a few at a time. It never grabs a release: it asks Radarr or Sonarr to search, and they choose.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/history-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/history-light.webp" alt="The History page: findings falling over a month, searches per day, and how many items a hunt fixed" width="100%">
</picture>

## Limits

Set per instance under **Instances → the instance → Settings → Hunting**. A cycle runs every 15 minutes.

| Setting | Default |
|---|---|
| Searches per hour, per day | 20 and 200 |
| Upgrades per day | 50, counted when a release was really brought in |
| Missing items and upgrades per cycle | 5 and 5 |
| Pause hunting at this many queued items | 10 |
| Wait after a search | 7 days, doubling with each search that finds nothing, up to 60 days |
| When something comes out | First search after 6 hours, then every 2 hours for a day while it is missing |
| Attempts before giving up | 3, then a rest of 30 days |

An attempt is a download that failed, never arrived or did not fix the item. A search that finds nothing only makes the next wait longer.

The date that counts is an episode's air date, or a movie's digital or physical release. When it passes, it also ends the wait of an earlier search. A file you already have gets one new search, not one every 2 hours.

> [!TIP]
> Start with the defaults and look at **Upgrades → History** after a few weeks. The *Backlog forecast* says how long the rest will take, what holds it back, and what changing one setting would do.

## What goes first

- **What is likely to work.** predatarr learns from its past searches. Upgrades that rarely work share 20 % of a day's searches. This starts once 200 searches and 5 fixes are on record.
- **What improves most**: resolution, then custom-format score, then the number of problems.
- **The rest of a series that is mostly done**, before the start of another.

When half of a season has the same problem, one search covers the season.

## Quiet hours

**Settings → Hunting → Schedule** limits the hunt to a window or keeps it out of one, such as only between 01:00 and 07:00. Pick your time zone by city, and the window keeps its hours when the clocks change. Outside the window predatarr still syncs and follows downloads. A hunt you start yourself still goes out.

## Is a fix out there?

**Check for releases** in an item's details asks Radarr or Sonarr what they find and judges it, without downloading. If they accept one that fixes the item, **Take this release** downloads it, for half an hour after the check.

| Answer | Meaning |
|---|---|
| A fix is out there | A search can bring it. The best release is shown. |
| Radarr rejects every release that would fix this | The reasons are listed. They usually name the profile setting to change. |
| Nothing better is out there, No releases found | Nothing to gain at the moment |
| Cannot tell | The release names do not say their languages |

A check costs your indexers as much as a search, so it runs only when you ask.

## Languages nobody released

Searching again and again for a dub that was never made wastes your indexers' limits. predatarr skips an item when searches on three separate days showed no release in any wanted language. It looks again after 60 days, and a single release in any feed ends the pause at once.

This needs your indexers to go [through predatarr](https://github.com/RayvenClaw/predatarr/wiki/Indexers), with the [release filter](https://github.com/RayvenClaw/predatarr/wiki/Release-filter) (recording is enough) and [language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles) on. A title's page in the Library shows what is known per season and lets you overrule it. "Not found" means not on your indexers.

## Upgrade loops

Some releases say "German" and bring only a commentary track. They are grabbed, imported, still wrong, and grabbed again. After three imports without a fix, predatarr stops searching the item for 60 days, says why, and leaves that release group out for the title for 30 days. **Reset** or **Hunt now** starts it again.

## Does it work?

| Page | What it shows |
|---|---|
| Upgrades → Activity | Every search and what came of it |
| Upgrades → Why stuck | [Why findings are still open](https://github.com/RayvenClaw/predatarr/wiki/Why-is-it-not-fixed) |
| Upgrades → History | Files meeting their target over time, what fixed them, and the forecast |
