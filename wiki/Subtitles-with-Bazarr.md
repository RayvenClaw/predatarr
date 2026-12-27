When only a subtitle is missing, a search would download the whole file again. So by default such findings are only reported. With [Bazarr](https://www.bazarr.media), predatarr can ask for just the subtitle.

## Set it up

1. Connect it: **Instances → the instance → Overview → Bazarr**, with its address and API key.
2. Under **Settings → Hunting**, set *Subtitle-only findings* to **Download the subtitle with Bazarr**. You can also set this for one [target](https://github.com/RayvenClaw/predatarr/wiki/Targets) only.

predatarr asks Bazarr for the language the target wants, waits until it is there, lets Radarr or Sonarr see the new file, and judges the item again.

## If it does nothing

| Check | Why |
|---|---|
| Is the language in the item's language profile in Bazarr? | Bazarr fetches only those. The item says so if not. |
| Does Radarr import extra files? | Otherwise it never lists the new subtitle. [Preflight can switch it on.](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#subtitle-files-beside-a-movie) |
| Does the target count subtitles beside the file? | *Embedded only* never accepts what Bazarr downloads. |
| Are today's requests used up? | The limits are 5 per cycle and 50 per day, because subtitle providers cap downloads. |

These requests cost no indexer searches. predatarr cannot change Bazarr's settings or delete anything there.
