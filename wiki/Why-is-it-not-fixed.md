**Upgrades → Why stuck** sorts every open finding by the one reason it is still open. An item's own details say the same for that item. This page says what to do about each.

| Reason | What it means | What helps |
|---|---|---|
| In progress | It is being searched or downloaded | Wait |
| Waiting for its next search | It was searched, and the next try is not due yet | Nothing, or **Hunt now** |
| Next in line | It goes out when the limits allow | More [searches per day](https://github.com/RayvenClaw/predatarr/wiki/Hunting#limits), if your indexers allow it |
| A setting in Radarr or Sonarr, such as upgrades being disabled | Radarr or Sonarr would refuse the fix. Findings show this as *Blocked*. | [Preflight](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#preflight) names the setting |
| No release in the language | Nobody seems to have released it on your indexers | Overrule it on the title's page, or accept another language |
| No usable release | A release check found no fix | Try later, or ignore it |
| Long shot | Searches rarely fix this kind of problem | Leave it. A share of each day's searches goes to these. |
| Upgrade loop | Three imports did not fix it | Read which group or indexer it was. If the files are fine but unlabelled, set their audio language. |
| Given up | Its attempts are used up | Check why the downloads failed, then try again |
| Audio without a language | The file does not say its language | Say which language it is, for the title or season |
| Not hunted | Hunting is off, or this kind is only reported | The instance's hunting settings. Subtitles alone are [only reported by default](https://github.com/RayvenClaw/predatarr/wiki/Subtitles-with-Bazarr). |

## Nothing is being searched at all

Go through these in order:

1. Does the instance have a [target](https://github.com/RayvenClaw/predatarr/wiki/Targets#assign-it) and is its hunt switched on?
2. Is it outside its [quiet hours](https://github.com/RayvenClaw/predatarr/wiki/Hunting#quiet-hours)?
3. Is the queue full? Hunting pauses at 10 queued items by default.
4. Does the instance's Overview show a health warning, such as no working indexer or download client?
5. Is a linked download client paused or out of disk space?
6. Are the searches for today used up? The instance's Overview and History show it.

## It finds releases, but Radarr takes none

Use **Check for releases** on the item. The answer lists the reasons Radarr or Sonarr gave. Most often:

- the profile does not score the language, so the release is "not an upgrade". [Language formats](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#language-formats) fix that.
- the score is already at *Upgrade Until Custom Format Score*.
- the current file is a PROPER, and *Propers and Repacks* prefers those.

## It downloads the right file, but it is not imported

"Not an upgrade for existing movie file" is the usual reason. The [download queue](https://github.com/RayvenClaw/predatarr/wiki/Download-queue) can import such a file when it can show that it is better.
