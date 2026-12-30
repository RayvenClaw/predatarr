**predatarr finds the movies and episodes in Radarr and Sonarr that lack the audio language, subtitles or quality you want, and hunts for better files until they are right.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/dashboard-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/dashboard-light.webp" alt="The dashboard: what needs a decision, and how many files of each Radarr and Sonarr meet their target" width="100%">
</picture>

Radarr and Sonarr know whether a file is there and how good its quality is. They do not go back for the film that still has no German audio, or the season that came without subtitles. predatarr does, a few titles at a time, and checks that each new file really fixed it.

## Start here

| I want to… | Read |
|---|---|
| install it | [Installation](https://github.com/RayvenClaw/predatarr/wiki/Installation), or [Unraid](https://github.com/RayvenClaw/predatarr/wiki/Unraid) |
| set it up after the first sign-in | [First steps](https://github.com/RayvenClaw/predatarr/wiki/First-steps) |
| understand what it does before I trust it | [How predatarr works](https://github.com/RayvenClaw/predatarr/wiki/How-predatarr-works) |
| copy a setup that fits me | [Recipes](https://github.com/RayvenClaw/predatarr/wiki/Recipes): dubs, anime, MULTi releases, quiet hours and more |
| know why something is not being fixed | [Why is it not fixed?](https://github.com/RayvenClaw/predatarr/wiki/Why-is-it-not-fixed) |
| solve a problem | [Troubleshooting](https://github.com/RayvenClaw/predatarr/wiki/Troubleshooting) and the [FAQ](https://github.com/RayvenClaw/predatarr/wiki/FAQ) |

## What it can do

| | |
|---|---|
| **[Targets](https://github.com/RayvenClaw/predatarr/wiki/Targets)** | Say what a good file has, with several acceptable answers in order |
| **[Findings](https://github.com/RayvenClaw/predatarr/wiki/Findings)** | See what falls short, and why |
| **[Hunting](https://github.com/RayvenClaw/predatarr/wiki/Hunting)** | Search for fixes by itself, within limits and quiet hours |
| **[Download queue](https://github.com/RayvenClaw/predatarr/wiki/Download-queue)** | Import finished downloads that were wrongly refused, clear failed and stalled ones |
| **[Subtitles](https://github.com/RayvenClaw/predatarr/wiki/Subtitles-with-Bazarr)** | Get only the missing subtitle through Bazarr |
| **[Indexers](https://github.com/RayvenClaw/predatarr/wiki/Indexers)** | Take over from Prowlarr for Newznab and Torznab, with a cache and limits |
| **[Language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles)** | Find releases named by a translated title |
| **[Release filter](https://github.com/RayvenClaw/predatarr/wiki/Release-filter)** | Leave out what Radarr and Sonarr would reject anyway |
| **[Library](https://github.com/RayvenClaw/predatarr/wiki/Library)** and **[Upcoming titles](https://github.com/RayvenClaw/predatarr/wiki/Upcoming-titles)** | Browse everything in one place, and add what is announced |
| **[NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library)** and **[player](https://github.com/RayvenClaw/predatarr/wiki/Player)** | Download Usenet releases to the server and watch them in the browser |

## What it does not do

- It does not pick releases for the hunt. Radarr and Sonarr do, by their own profiles.
- It never deletes a movie, a series or a library file.
- For Lidarr, Readarr, Chaptarr and Whisparr it looks for missing items and low quality. What works by languages and release names is for Radarr and Sonarr.
- It does not scrape trackers, and does not support FlareSolverr.
- It cannot be opened without signing in.

---

This wiki describes **version 7.1.0**. What changed between versions is in the [changelog](https://github.com/RayvenClaw/predatarr/blob/main/CHANGELOG.md).
