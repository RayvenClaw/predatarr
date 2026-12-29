# The player and the NZB library

The NZB library keeps releases you found. **Download to this server** fetches one from Usenet, and what is on the server
can be watched in the browser. Nothing plays straight from Usenet: a release has to be downloaded first.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/watch-dark.webp">
    <img src="screenshots/watch-light.webp" alt="The player: a film with subtitles, a seek bar cut into chapters, and a picture of the scene under the pointer" width="100%">
  </picture>
</p>

## Set it up

predatarr needs a Usenet account to download with.

1. **Settings → Connections → Usenet providers → Add provider**: server, TLS port, login and the number of
   connections predatarr may use. Your provider's limit has to cover predatarr and your download client together.
2. Mark a second account as *Backup provider* if you have one: it is asked only for what the others lack. A block
   account can get a quota.
3. Press **Download to this server** on a release in **Indexing → Manual search**. It appears under
   **Media → NZB library**, which shows how far the download is, and has a **Watch** button once it is there.

Only TLS is used, and the certificate is always checked. The copies are stored encrypted and are as large as the
release: `PREDATARR_OFFLINE_DIR` can put them on another disk ([configuration](configuration.md)). By default one person
can run one stream and the server three; that and the bandwidth are settings on the same page.

## What plays

| | Plays | Does not |
|---|---|---|
| Files | MKV, WebM, MP4, MOV, MPEG-TS and M2TS, AVI, FLV | disc images (ISO, BDMV, VIDEO_TS), WMV |
| Posted in | plain files, split files, RAR, 7z, ZIP, compressed or with a password | solid archives |
| Video | H.264, HEVC, AV1, VP9, and XviD and DivX, which the server converts | VC-1, MPEG-2 |
| Sound | AAC, Opus, FLAC, MP3, Dolby Digital, Dolby Digital Plus, DTS | TrueHD, Vorbis |
| Subtitles | SRT, ASS, WebVTT, and the pictures of Blu-ray and DVD | |

Except for XviD and DivX, video goes to your browser as it is, so the browser must be able to play it: HEVC needs
Safari, or Chrome or Edge with the right graphics hardware. The page says so before it starts. Dolby and DTS sound is
turned into FLAC where the browser has no decoder. Of DTS-HD you hear the DTS core.

The download asks your other providers for what one lacks. If parts are missing everywhere, the library says how many; the
video then has short gaps. A release that cannot play says why.

## In the player

- Sound tracks and subtitles, with your preferred languages, and the timing and looks of subtitles. You can add a
  subtitle file of your own.
- Chapters on the seek bar with a picture of the scene, and *Skip intro* where the file names one.
- Your place is remembered per film or episode, on every device, for you alone.
- **Moments** keep a spot in the video with a note. They are pins on the seek bar and are listed under
  **Media → Moments**.
- **Play on another screen** hands the stream to a Chromecast, an Apple TV, VLC, mpv or Kodi, with a link that opens this
  stream only and lasts twelve hours at most. It has not been tried on real TVs yet. If yours refuses predatarr's own
  certificate, allow casting over plain http under the Usenet providers.
- **Picture shaders** sharpen or upscale on your own graphics card, such as Anime4K or FSR.
- **Browse files** shows what else the release holds. Pictures and EPUB books open in the page, every file can be
  downloaded, and a season pack plays episode after episode.
- **Download video** saves the film as it was posted, unpacked.

**Media → Streams** shows what is playing, what ended and why, and how your providers are doing.

## The NZB library

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/nzb-library-dark.webp">
    <img src="screenshots/nzb-library-light.webp" alt="The NZB library: saved releases in folders, with posters, sizes and a Watch button" width="100%">
  </picture>
</p>

**Add your own NZB** takes one from a file, pasted text or an address, and can download it to the server at once.

- It works like a file browser: a click picks a row, Ctrl or Shift picks several, a double click opens. Drag what you
  picked onto a folder, use **Move**, or cut it and paste it in another folder (Ctrl+X, Ctrl+V). **Undo** puts it back. A
  right click opens a row's menu; F2 renames, Delete deletes, Alt+Up goes one folder up.
- Sort entries into folders, give them a poster (a picture, or a frame of the film), or let **Suggest names** tidy up.
- An entry without a copy on the server is only its NZB: **Download** fetches the release, **NZB file** saves the NZB for
  your own downloader. **Remove from this server** frees the space and keeps the entry.
- predatarr can check now and then whether entries are still on Usenet, and find a replacement for one that is not.
- **Search all NZBs** also finds every NZB a manual search fetched before, and shows the pictures loaded for it.
- **Viewers** are users who can watch what is on the server and nothing else ([accounts](accounts.md#users-and-viewers)).

The NZBs are stored encrypted, with their passwords.

## Privacy

What you search for by hand, watch or download is never named in a log, in the request log or to the
[AI key](accounts.md#ai-keys), and no name is sent to any service but the indexers you search.

The rules in full: [specs/streaming.md](specs/streaming.md), [specs/nzb-library.md](specs/nzb-library.md),
[specs/moments.md](specs/moments.md).
