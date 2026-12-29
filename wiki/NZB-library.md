The library under **Media → NZB library** keeps the releases you found. **Download to this server** fetches one from Usenet. Once it is there, you can [watch it](https://github.com/RayvenClaw/predatarr/wiki/Player) and save its files.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/nzb-library-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/nzb-library-light.webp" alt="The NZB library: saved releases in folders, with posters, sizes and a Watch button" width="100%">
</picture>

## Filling it

- **Download to this server** on a release in the [manual search](https://github.com/RayvenClaw/predatarr/wiki/Indexers#manual-search) adds it and downloads it.
- **Add your own NZB** takes one from a file, pasted text or an address.
- **Search all NZBs** also finds the NZBs that manual searches fetched before, with the pictures loaded for them.

An entry that is not on the server is only its NZB. **Download** fetches the release, and **NZB file** saves the NZB for your own downloader.

The copies are encrypted and as large as the release. Set `PREDATARR_OFFLINE_PATH` in `.env` to put them on another disk, in a folder that uid `65532` can write to. **Remove from this server** frees the space and keeps the entry.

## Working with it

It behaves like a file browser.

| To | Do this |
|---|---|
| pick several | Ctrl or Shift and click |
| open | Double click |
| move | Drag onto a folder, **Move**, or Ctrl+X and Ctrl+V |
| rename | F2 |
| delete | Delete |
| go up a folder | Alt+Up |
| take back a move | **Undo** |

A right click opens a row's menu. **Suggest names** tidies up names, and an entry can have a poster: a picture, or a frame of the film.

## When Usenet loses a release

Usenet does not keep everything forever. What is on the server stays. For the other entries predatarr can check now and then whether they are still there, and find a replacement for one that is not.

## Sharing it

A [viewer](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in#users-and-viewers) can watch what is on the server and nothing else.
