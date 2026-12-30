# Hunting

predatarr looks for better files by itself, a few at a time. It never grabs a release: it asks Radarr or
Sonarr to search, and they choose with their own profiles.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/history-dark.webp">
    <img src="screenshots/history-light.webp" alt="The History page: findings falling over a month, searches per day, and how many items a hunt fixed" width="100%">
  </picture>
</p>

## What a hunt does

Every 15 minutes, for each instance:

1. **Read** what changed in Radarr or Sonarr, and judge it against the [target](targets.md).
2. **Choose** missing items and upgrades, up to the limits below.
3. **Ask** for a search. When half of a season has the same problem, that is one search for the season.
4. **Follow** what is grabbed until it is imported, and judge the new file.

The limits are set per instance (**Instances → the instance → Settings → Hunting**):

| Setting | Default |
|---|---|
| Searches per hour, per day | 20 and 200 |
| Upgrades per day | 50, counted when a release was really brought in |
| Missing items and upgrades per cycle | 5 and 5 |
| Pause hunting at this many queued items | 10 |
| Wait after a search | 7 days, doubling with each search that finds nothing, up to 60 days |
| When something comes out | First search after 6 hours, then every 2 hours for a day while it is missing |
| Attempts before giving up | 3, then a rest of 30 days |

An attempt is a download that failed, never arrived or did not fix the item. A search that finds nothing
only makes the next wait longer. **Hunt now** on a finding goes out at once, whatever the wait.

## What goes first

- **What is likely to work.** predatarr learns from its past searches of a season, a series, and titles with
  the same target and original language. Upgrades that rarely work share 20 % of a day's searches. This
  starts once 200 searches and 5 fixes are on record.
- **What improves most**: resolution, then custom-format score, then the number of problems.
- **The rest of a series that is mostly done** goes before the start of another.

**Upgrades → Activity** lists every search and what came of it.

## When something comes out

Releases turn up in the hours after an episode airs or a movie gets its digital or physical release. So a date
that passes ends the wait an earlier search left, however long, and the item is searched again 6 hours later. While
it is still missing it is searched every 2 hours for a day. These searches do not make the next wait longer, and
take at most half of a cycle's missing items while others wait. After that the usual waits apply.

- A file you already have is not searched every 2 hours. It gets the one new search, as a better release may be out.
- A cinema date does not count, and an item that was given up or is in an upgrade loop stays so.
- An episode counts as missing from the next cycle after it airs, not only from the next full sync.

The times are under **Settings → Hunting → Retries** (press **Show all settings**), where you can also switch this
off. An item's details show when it is searched.

## Quiet hours

Per instance (**Settings → Hunting → Schedule**) the hunt can be limited to a window, or kept out of one:
only between 01:00 and 07:00, or never between 18:00 and 23:00 on weekdays. Outside the window predatarr
still syncs, follows running searches and looks after the download queue, but sends no new searches or
rescans. A hunt you start yourself still goes out, under the usual limits. Pick your time zone by
city, and the window keeps its hours when the clocks change. Without one it goes by a fixed offset from UTC.

## Is a fix out there?

An item's details have a **Check for releases** button. It asks Radarr or Sonarr which releases they find
(their interactive search) and judges them against the item's target. The check downloads nothing. The answer is
one of these:

| Answer | Meaning |
|---|---|
| A fix is out there | The best release is shown, with its indexer. **Take this release** downloads it, or a search can bring it. |
| Radarr rejects every release that would fix this | The reasons are listed. They usually name the profile setting to change. |
| Nothing better is out there, No releases found | Nothing to gain at the moment. |
| Cannot tell | The release names do not say which languages they carry. |

**Take this release** has Radarr or Sonarr download the release shown, without another search. It is there for
half an hour after the check, as long as they remember what they found, and only for a release they accept.

A check asks your indexers like a search does, so it counts as one and runs only when you ask. Hunts use a
result for three days: they skip items where nothing usable was found and take those with a fix first.

## Languages nobody released

A target can ask for a language a title never got. Searching for it again and again spends your indexers'
budget on an upgrade that cannot happen, so predatarr leaves such items out of the hunt. This needs the
[release filter](release-filter.md) (recording is enough) and [language titles](language-titles.md), which is
where the evidence comes from.

No public source can say that a dub was never made ([the ones checked](specs/dub-availability.md)). So
predatarr goes by what it sees itself, per season: the tracks on your disk, every release that passes through
its indexer proxy, and searches that worked but did not bring the language. After searches on three separate
days without a release in any wanted language, the item shows **No release in the wanted language exists** and
is skipped, unless its quality or subtitles still need a search.

A single release in any feed ends this at once. Otherwise predatarr looks again after 60 days. A title's page
in the Library shows what is known per season and lets you overrule it. "Not found" means not on your
indexers: the dub may exist elsewhere.

Titles that no hunt searches, such as unmonitored ones, are looked up by predatarr itself, 48 a day by default.
Each costs queries on every indexer. **Settings → Hunting → Titles looked up per day** changes that, and 0
switches it off.

## Upgrade loops

Sometimes a release says "German" and brings only a commentary track, or its name is misread. It is grabbed,
imported, the item still misses its target, and the next search grabs the same kind of release again.

After three imports without a fix predatarr stops searching the item for 60 days. Its details say why, for
example *"3 imports did not fix it: each still lacked German audio (the files had English audio), all from
the group OWLET, all via one indexer"*, and what to look at: a group whose releases are mislabelled, a missing
[language format](radarr-sonarr.md#language-formats), or the profile's cutoff. The group's releases of that
title are left out for 30 days. **Reset** or **Hunt now** search the item at once.

## Why stuck

**Upgrades → Why stuck** sorts every open finding by the one reason it is still open: in progress, waiting for
its next search, given up, a setting in Radarr or Sonarr in the way, no release in the language, a long shot,
and so on. Pick a reason to see its movies and series, and the one thing that helps against it.

## Does it work?

**Upgrades → History** charts findings, searches, hunt results and queue actions for a week, a month, three
months or a year. Counts are recorded from the first sync on. Under the charts:

- **Files meeting their target**: the share over time, per instance and target.
- **Outcomes**: how many findings were fixed and by what, the median time to a fix, searches per fix, the
  targets that spend the most searches, and which indexers' releases fixed something.
- **Backlog forecast**: how long the open findings will take at the pace of the last 30 days, and what holds
  them back: a search limit, a batch size, your indexers' limits or the waiting time. A table shows what
  changing one setting would do. It is an estimate and changes nothing.

The rules in full: [SPEC §5](SPEC.md).
