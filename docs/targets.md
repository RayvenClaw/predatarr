# Targets and findings

A target says what a good file has. predatarr compares every movie and episode with the target that
applies to it. Whatever falls short is a finding, and findings are what it hunts.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/target-dark.webp">
    <img src="screenshots/target-light.webp" alt="The target editor: German audio, or else the original language with German subtitles, beside a live preview of the items that fall short" width="100%">
  </picture>
</p>

## Make a target

**Upgrades → Targets → New target.**

A target holds up to eight **alternatives**, and a file is fine as soon as one of them passes. Each
asks for audio languages, subtitle languages, or both. The one in the picture reads: *German audio, or
else the original language with German subtitles*. Put the one you like best on top.

| Part | What it does |
|---|---|
| Any of / All of | One of the languages is enough, or the file needs every one of them. |
| Original language | Stands for the language the title was made in, as Radarr or Sonarr report it. If they are wrong, correct it on the title's page. |
| Source, Forced, SDH | Which subtitles count: in the file, beside it, or either. Forced ones do not count unless you say so, those for deaf viewers do. |
| Keep hunting until | *Any alternative passes*, or a better one: a file that passes only a later alternative is then kept, but the hunt goes on. |
| Minimum resolution, Minimum custom-format score | Below that, the file falls short. |
| No language at all | Remove every alternative: files in any language pass, and only the quality counts. For music and books. |
| Use the \*arr's cutoff | It falls short while Radarr or Sonarr say its quality cutoff is not met. |
| Reject CAM, telesync and screener releases | On in a new target. |
| Undetermined audio, Unclear subtitles | What a track without a language label counts as. |
| Hunting for this target | Search for missing files, quality, audio or subtitles differently from the rest of the instance. |

The **live preview** beside the form judges your library by what you typed, before you save it. It says
which items would newly need fixing, which no longer would, and what one round of searches costs.

**Export** and **Import preset** share targets as small files. They hold nothing about your install.

## Assign it

**Instances → the instance → Assignments.** Pick a default target. Then add others for a tag in Radarr or
Sonarr, or for a type of series (standard, daily, anime). The first tag that matches wins, and a tag can
also leave its items out.

## Findings

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/findings-dark.webp">
    <img src="screenshots/findings-light.webp" alt="The Findings page: movies and episodes below their target, with what is missing, the languages in the file, its quality and how far the hunt has come" width="100%">
  </picture>
</p>

**Upgrades → Findings** lists every item with its status:

| Status | Meaning |
|---|---|
| Below target | It has a file, but the file lacks an audio or subtitle language, or quality. |
| No file | Radarr or Sonarr monitor it and have no file yet. |
| Can't tell | The languages in the file are not known yet. predatarr asks for a rescan. |
| Meets target | Nothing to do. |
| Ignored | You chose to leave it alone. |
| Skipped | Unmonitored, not released yet, left out by a tag, or without a target. |

Open a row to see why it falls short, rule by rule, and what was tried. From there you can:

- **hunt it now**, or [check whether a fix is out there](hunting.md#is-a-fix-out-there);
- **ignore** it, for a while or for good, or a whole series with its future episodes;
- **accept the file** as it is, or stop hunting one kind of problem for it, such as its subtitles;
- say which language **audio without a label** is in, for a movie, a series or one season.

Filters can be saved as views, and a view can be pinned to the sidebar or the dashboard.

## Where the languages come from

From the tracks in the file, as Radarr and Sonarr read them (their *Analyse video files* setting must be
on). The release name counts only when no track says its language, and the finding then says so.

Some things those programs do not report, so predatarr cannot tell them apart:

- a commentary track counts as audio in its language;
- regional variants count as their language, such as Brazilian and European Portuguese;
- a forced subtitle track inside the file counts as a full one.

Subtitle files beside a movie are seen only if Radarr imports them (Media Management, *Import Extra
Files*). predatarr [can switch that on for you](radarr-sonarr.md#subtitle-files-beside-a-movie).

The rules in full: [SPEC §4](SPEC.md).
