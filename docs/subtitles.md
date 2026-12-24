# Subtitles through Bazarr

A finding that only lacks a subtitle cannot be fixed by a search without downloading the whole file again. So by
default it is only reported. If you run [Bazarr](https://www.bazarr.media), predatarr can ask it for just the
subtitle.

1. Connect Bazarr to an instance: **Instances → the instance → Overview → Bazarr**, with its address and API key.
2. Choose *Download the subtitle with Bazarr* for subtitle-only findings under **Settings → Hunting**, or for one
   [target](targets.md) only.

predatarr then asks Bazarr for exactly the language the target wants, waits until Bazarr has it, lets Radarr or
Sonarr see the new file and judges the item again.

- It costs no searches. It has limits of its own, 5 requests per cycle and 50 per day, because subtitle providers
  cap downloads.
- It works only for languages in the item's Bazarr language profile. Otherwise the item says so.
- Radarr must list subtitle files. If it does not, the instance offers
  [to switch that on](radarr-sonarr.md#subtitle-files-beside-a-movie).
- predatarr only reads from Bazarr and asks for single subtitles. It cannot change Bazarr's settings or delete
  anything there. Use https, or allow plain http for a Bazarr on the same host or Docker network.

The rules in full: [specs/bazarr.md](specs/bazarr.md).
