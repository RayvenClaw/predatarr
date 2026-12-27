A Usenet release from the [manual search](https://github.com/RayvenClaw/predatarr/wiki/Indexers#manual-search) can be played in the browser right away, without downloading it to your disk first. It is a quick way to see whether a release is what its name says.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/watch-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/watch-light.webp" alt="The player: a film with subtitles, a seek bar cut into chapters, and a picture of the scene under the pointer" width="100%">
</picture>

## Set it up

1. **Settings → Connections → Usenet providers → Add provider**: server, TLS port, login and the number of connections predatarr may use. Your provider's limit has to cover predatarr and your download client together.
2. If you have a second account, mark it as *Backup provider*. It is asked only for what the others lack.
3. Press play on a release in **Indexing → Manual search**.

## What plays

| | Plays | Does not |
|---|---|---|
| Files | MKV, WebM, MP4, MOV, MPEG-TS, M2TS, AVI, FLV | Disc images, WMV |
| Posted in | Plain and split files, RAR, 7z, ZIP, also compressed or with a password | Solid archives |
| Video | H.264, HEVC, AV1, VP9, XviD, DivX | VC-1, MPEG-2 |
| Sound | AAC, Opus, FLAC, MP3, Dolby Digital, Dolby Digital Plus, DTS | TrueHD, Vorbis |
| Subtitles | SRT, ASS, WebVTT, Blu-ray and DVD pictures | |

Your browser has to be able to play the video. **HEVC** needs Safari, or Chrome or Edge with the right graphics hardware. The page says so before it starts. Only XviD and DivX are converted by the server.

If a release cannot play, the page says why and offers **Try another copy**.

## In the player

- Choose sound and subtitles, shift their timing, or add a subtitle file of your own.
- Your place is remembered on every device, for you alone.
- **Moments** keep a spot with a note. They are listed under **Media → Moments**.
- **Play on another screen** hands the stream to a Chromecast, an Apple TV, VLC, mpv or Kodi. It has not been tried on real TVs yet.
- **Picture shaders** sharpen or upscale on your graphics card.
- **Browse files** shows what else the release holds. A season pack plays episode after episode.
- **Download video** saves the film unpacked.

**Save NZB** keeps the release in the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library). **Media → Streams** shows what is playing and how your providers are doing.

## Privacy

What you search for by hand, watch or save is never named in a log, the request log or to an [AI key](https://github.com/RayvenClaw/predatarr/wiki/API-and-keys#ai-keys).
