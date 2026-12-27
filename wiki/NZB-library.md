**Save NZB** in the [player](https://github.com/RayvenClaw/predatarr/wiki/Streaming) keeps a release under **Media → NZB library**. Watching it again needs no search and none of the indexer's downloads.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/nzb-library-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/nzb-library-light.webp" alt="The NZB library: saved releases in folders, with posters, sizes and a Watch button" width="100%">
</picture>

**Play your own NZB** opens one from a file, pasted text or an address.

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

## Keeping it watchable

Usenet does not keep everything forever.

- predatarr can check now and then whether entries are still there, and find a replacement for one that is not.
- **Keep on this server** downloads an entry, encrypted, so that it plays even when Usenet has lost it. These copies are large. Set `PREDATARR_OFFLINE_PATH` in `.env` to put them on another disk, in a folder that uid `65532` can write to.

## Sharing it

A [viewer](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in#users-and-viewers) can watch this library and nothing else.
