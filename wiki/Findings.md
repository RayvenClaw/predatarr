**Upgrades → Findings** lists every movie and episode with how it compares with its [target](https://github.com/RayvenClaw/predatarr/wiki/Targets).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/findings-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/findings-light.webp" alt="The Findings page: what is missing, the languages in each file, its quality and how far the hunt has come" width="100%">
</picture>

| Status | Meaning |
|---|---|
| Below target | The file lacks an audio or subtitle language, or quality |
| No file | Monitored in Radarr or Sonarr, and nothing there yet |
| Can't tell | The languages in the file are not known yet. predatarr asks for a rescan. |
| Meets target | Nothing to do |
| Ignored | You chose to leave it alone |
| Skipped | Unmonitored, not released yet, left out by a tag, or without a target |

## What you can do with one

Open a row to see why it falls short, rule by rule, and what was tried. From there:

- **Hunt now** searches at once, whatever the waiting time.
- **Check for releases** asks what is out there, [without downloading anything](https://github.com/RayvenClaw/predatarr/wiki/Hunting#is-a-fix-out-there).
- **Ignore** leaves it alone, for a while or for good. A whole series can be ignored with its future episodes.
- **Accept this file** as it is, until it is replaced. Or stop hunting just one kind of problem, such as its subtitles.
- **Set the audio language** for files whose tracks carry no label, for a movie, a series or one season.

Filters can be saved as views and pinned to the sidebar or the dashboard.

## Where the languages come from

From the tracks in the file, as Radarr and Sonarr read them. *Analyse video files* must be on there, under Media Management. The release name counts only when no track says its language, and the finding then says so.

Radarr and Sonarr do not report everything, so predatarr cannot tell these apart:

- A commentary track counts as audio in its language.
- Regional variants count as their language, such as Brazilian and European Portuguese.
- A forced subtitle track inside the file counts as a full one.

**A wrong original language** can be corrected on the title's page in the [Library](https://github.com/RayvenClaw/predatarr/wiki/Library). It is kept in predatarr and never written to Radarr or Sonarr.
