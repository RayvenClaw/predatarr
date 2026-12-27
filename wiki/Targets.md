A target says what a good file has. It is the most important thing you set in predatarr.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/target-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/target-light.webp" alt="The target editor: German audio, or else the original language with German subtitles, beside a live preview" width="100%">
</picture>

## Make one

**Upgrades → Targets → New target.**

A target holds up to eight **alternatives**. Each asks for audio languages, subtitle languages, or both, and a file is fine as soon as **one** of them passes. Put the one you like best on top.

| Setting | What it does |
|---|---|
| Any of / All of | One of the languages is enough, or the file needs every one |
| Original language | Stands for the language the title was made in |
| Source | Whether subtitles count inside the file, beside it, or either |
| Forced subtitles | Not counted unless you say so |
| SDH subtitles | Counted unless you say otherwise |
| **Keep hunting until** | When a file is good enough to stop, see below |
| Minimum resolution, Minimum custom-format score | Below that, the file falls short |
| Use the \*arr's cutoff | Falls short while Radarr or Sonarr say the quality cutoff is not met |
| Reject CAM, telesync and screener releases | On in a new target |
| Undetermined audio | What a track without a language label counts as |
| Hunting for this target | Search for missing files, quality, audio or subtitles differently from the rest of the instance |

The **live preview** judges your library by what you typed before you save. It says which items would newly need fixing and what a round of searches costs.

## Accept, or keep looking?

Say your alternatives are *German audio*, then *original audio with German subtitles*.

| Keep hunting until | A file with only the subtitles |
|---|---|
| Any alternative passes | is done |
| Alternative 1 passes | is kept, but the hunt goes on for the dub |

The first is right when both are fine for you. The second is right when subtitles are a stopgap. It costs more searches.

## Assign it

**Instances → the instance → Assignments.**

- The **default target** applies to everything no rule below matches.
- A **tag rule** gives items with a Radarr or Sonarr tag another target, or skips them. The first rule that matches wins.
- On Sonarr, a **series type** (standard, daily, anime) can have its own target.

Items without a target are not judged and not hunted.

## Share one

**Export** saves a target as a small file, and **Import preset** reads one. The file holds only the rules, nothing about your install. An imported target is assigned to nothing, and never overwrites one of the same name.

Ready-made examples are in the [Recipes](https://github.com/RayvenClaw/predatarr/wiki/Recipes).
