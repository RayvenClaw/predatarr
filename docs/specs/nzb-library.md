# NZB Library

A release found with the manual search can be kept. The stream page has a **Save NZB** button; the
new **NZB Library** page lists what was saved and can watch, download, rename and delete it. Watching
a saved release needs neither a search nor the indexer, and spends none of its grabs. An entry can have
a **poster**: an uploaded image, or a frame of the film, which its row shows.

## Decisions

| Question | Decision |
| --- | --- |
| What is stored | The NZB exactly as the indexer delivered it, in the database (table `nzb_library`). Nothing is rewritten, so a download is the indexer's file byte for byte. |
| Who sees it | Everybody who signs in: every principal is an admin in v1 and the library is shared, like the indexers. A stream stays private to whoever started it. |
| Saving needs what | A stream session whose NZB arrived and parsed. The button appears then, not only at `ready`: a release that fails the player (a codec, a missing article on one provider) can still be worth keeping. |
| Saving twice | The same NZB (SHA-256 of its bytes) is one entry. A second save answers with that entry; it does not rename it. |
| Name | The release title from the search, without a `{{key}}`. Rename changes only this name; it is what the download's file name is built from. The player's resume position hangs on the release name inside the stream, so a rename keeps it. |
| Limit | 5000 entries; the 5001st save answers 409 `library_full`. An NZB is at most 32 MiB (`nzb::MAX_NZB_BYTES`). |
| Indexer | Its name is copied as plain text. Deleting the indexer leaves the entry alone, and no key ties the two. |
| Backups | Snapshots keep the table: unlike a cache it cannot be fetched again (the indexer may have dropped the release). |
| Folders | Every entry sits in exactly one folder (table `nzb_folder`); an entry never sits at the top level. A save lands in **Unsorted**, and saving a known NZB again leaves it where it was put. |
| Unsorted | Row 1, a folder like the others: it can be renamed, get an icon and hold folders. It stays at the top level and cannot be deleted, so a save always has a place to land. |
| Depth | Four folders inside each other at most, counting the outermost. Moving a folder counts what it holds: a folder with one level inside it goes on level 3 at most. |
| Folder limit | 1000 folders; the next answers 409 `folders_full`. Names as for an entry, and two folders may share one: the id is what counts, so a drag never fails on a name. |
| Deleting a folder | Takes the folders inside it. The NZBs in them go to Unsorted in the same transaction: deleting a folder never deletes a saved release. The confirmation says how many. |
| Folder icon | One of three: the plain folder, an icon of [Lucide](https://lucide.dev) by name (ISC licence), or an uploaded image. Setting one replaces the other. |
| Uploaded image | PNG, JPEG, GIF or WebP, 1 MiB at most, told by its first bytes and served back with that type, so SVG (which can run a script) never comes in. The browser shrinks a larger file to 256 px first. It is not decoded on the server: no image parser runs on what a user uploads. The file is not sealed: it holds no key, like the plain `name`. |
| Poster | At most one per entry, in a table of its own (`nzb_poster`, migration 0063): adding columns ahead of `body_enc` would mean rewriting every sealed body. It goes with its entry. Same rules as a folder's image: the four types, told by the first bytes, 1 MiB at most, not decoded on the server, not sealed. Snapshots keep it. |
| Poster size | The browser re-encodes every poster, whatever its size, to WebP (JPEG where the browser cannot write WebP) with a longest side of 720 px. A list shows up to 200 at once, so one phone photo per row must not mean megabytes, and the server decodes nothing to make thumbnails. An animated GIF stops moving. |
| Poster shape | The row shows 48 x 72 px, cut to 2:3 from the middle of the picture. A frame is wider than that; the dialog shows both the whole frame and the cut. The whole picture stays stored and shows in the poster dialog. |
| Which frame | The one on screen, from the browser's own `<video>`: the server holds no decoder for most of what it streams, and the browser needs no second copy of the film. It is drawn on a canvas, which works because the media is same-origin. |
| When a frame is offered | While paused, by a button inside the player, so it also shows in full screen: for any stream whose NZB arrived. And on **Stop and go back**, as a question, only for an entry in the library with no poster yet. An entry with a poster, or a release not saved, leaves at once: trying out releases must not ask every time. |
| A frame of a release not saved yet | Taking it saves the NZB too: a poster needs an entry to belong to. The dialog says so. |
| A black frame | Refused with a message: it is also what a browser may hand back when it will not give the picture. On stopping, the question is simply skipped. |

## Secrets

An NZB can hold the key of an encrypted archive (`<meta type="password">`), and the title's `{{key}}`
can too. streaming.md §18.1 kept those in memory only; saving a release is what the user asks for
instead, so both are stored, sealed:

- `body_enc` is XChaCha20-Poly1305 (`SecretKey::encrypt`) over the zlib-compressed NZB, with the AAD
  `nzb_library:<digest hex>:body`, so one entry's blob cannot be moved onto another.
- `password_enc` is the title's key, sealed the same way with `…:password`; `NULL` when there is none.
- Neither is ever selected for a list, returned as a field, or logged. The AI API's `/nzb-library`
  gets ids, indexer names, sizes and dates only: release names stay out of logs, error details, the
  audit log and diagnostics, like a stream's. A folder's name can name a film just as well, so the same
  goes for it: `/nzb-library` lists each folder's id, parent and whether it has an icon or an image. A
poster can show a film just as well, and a URL names only ids and a digest: `/nzb-library` says only
whether an entry has one (`poster`).

Download hands the file to the signed-in admin, so the key goes with it: the NZB's own `<meta>` as
it stands, and a title key as the `Name{{key}}.nzb` file name that SABnzbd and NZBGet read. A key with
characters that cannot go in a header's file name safely (anything but ASCII letters, digits, `.`, `_`,
`-`) is left out of the file name.

## API

All under `/api/v1`, all need a principal.

| Route | What |
| --- | --- |
| `POST /stream/{id}/save` | Saves the stream's NZB. 201 with the entry, 200 when it was already saved, 404 for a stream that is gone or someone else's, 409 `not_ready` before the NZB arrived, 409 `library_full`. |
| `GET /nzb-library` | Every entry, newest first, as `NzbEntry` with its `folder_id`. Filtering and sorting happen in the browser (5000 rows at most). |
| `PATCH /nzb-library/{id}` | `{ "name": … }`: 1–255 characters after trimming, no control characters. |
| `DELETE /nzb-library/{id}` | 204. A stream already running from it plays on. |
| `GET /nzb-library/{id}/download` | The NZB as an attachment (`application/x-nzb`, `no-store`). |
| `POST /nzb-library/{id}/stream` | Starts or joins a stream, as `POST /stream` does, and stamps `last_played_at`. |
| `POST /nzb-library/{id}/move` | `{ "folder_id": … }`. 404 for a missing entry or folder. |
| `PUT /nzb-library/{id}/poster` | `{ "data": … }`, the file in hex, as for a folder's image. 200 with the entry. 400 for anything but the four types, 404, 413 past 1 MiB. |
| `DELETE /nzb-library/{id}/poster` | 200 with the entry, also when it had no poster. 404 for a missing entry. |
| `GET /nzb-library/{id}/poster?v=…` | The file, `private`, cached for good when `v` is its version. `NzbEntry.poster_version` names it; a new poster gets a new URL. |
| `GET /nzb-library/folders` | Every folder by name, as `NzbFolder`. |
| `POST /nzb-library/folders` | `{ "name": …, "parent_id": … }` (`null`: the top level). 201. 404 for a missing parent, 409 `folder_too_deep` or `folders_full`. |
| `PATCH /nzb-library/folders/{id}` | `{ "name": … }`. |
| `DELETE /nzb-library/folders/{id}` | 204. 409 `folder_unsorted` for Unsorted. |
| `POST /nzb-library/folders/{id}/move` | `{ "parent_id": … }`. 409 `folder_too_deep`, `folder_into_itself` or `folder_unsorted`. |
| `PUT /nzb-library/folders/{id}/icon` | `{ "icon": … }`, a name of up to 64 ASCII letters and digits. The server does not hold the icon list; the GUI shows the plain folder for a name it does not know. |
| `DELETE /nzb-library/folders/{id}/icon` | Back to the plain folder, from an icon or an image. |
| `PUT /nzb-library/folders/{id}/image` | `{ "data": … }`, the file in hex. 400 for anything but the four types, 413 past 1 MiB. Hex in JSON keeps the CSRF guard's rule that a change is JSON without an exception, and needs no new crate; this one route takes a larger body (2 MiB). |
| `GET /nzb-library/folders/{id}/image?v=…` | The file, `private`, cached for good when `v` is its version. |

`StreamInfo` gains `saveable` (the session holds an NZB), `library_id` (the entry with this NZB, if
any) and `library_poster` (that entry has a poster). The last two are read from the database on each
answer, so a deleted entry shows the button again.

## A faster start

A library play could still take over ten seconds and a search play twice that, almost all of
it before the first picture: a release of 100 RAR volumes fetches the first article of each
file, and the health check takes its own seconds. None of that answer changes: articles are immutable, so
what a release's headers say today they say for good.

So an entry keeps what its start learned, in table `nzb_start`, and the next play reads that instead of
Usenet. This is the start only: no segment of the film is stored.

| What is kept | Why |
|---|---|
| Each posted file's size, part size and yEnc name, and its first bytes | Otherwise one article per file is fetched |
| The byte ranges read from the posted files while assembling (RAR and 7z headers, the first bytes of each member) | Otherwise more articles per volume |
| The byte ranges read from the media file while opening it (Cues, `moov`, `idx1`, FLV tags), decrypted and unpacked | Otherwise the index is fetched, and for a compressed archive decoded, again |
| The measured speed | Otherwise four articles are downloaded to measure it |

- **Ranges, not parsed structures.** Every parser runs as before over the bytes it read last time, so
  all containers and archives share one mechanism, nothing needs a stored format per parser, and a
  later parser that reads something new only misses: it goes to Usenet and the row is updated.
- **What is checked on a known start.** Up to 16 `STAT`s spread over the media files, no download,
  because a takedown is the one thing that does change. Any article missing or unanswered runs the full
  check. The speed shown is the remembered one, and the GUI says so.
- **A start that fails on remembered facts starts over without them**, so a bad row can never lock an
  entry. Only the full run decides that a release cannot play.
- **Only clean starts are kept.** A start that met a gap stores nothing: zero-filled bytes must not
  become the film's index. A failed start stores nothing either.
- **When it is written.** When a stream is ready and its NZB is saved, and when Save NZB is pressed on a
  stream that is ready. A stream from the search whose NZB is already saved fills the row too. A search
  play does not read the row.
- **Secret as the NZB.** The row holds file names and decrypted headers, so it is zlib plus XChaCha with AAD
  `nzb_library:<digest hex>:start`, never selected for a list and never logged. `/ai/nzb-library` shows its
  size as `start_bytes`, and `/ai/streams*` say `remembered`.
- **Limits.** 2 MiB per posted file, 32 MiB of media index, 32 MiB in all before compression; a start that
  needs more plays normally and stores nothing. A row that does not open, or has another format version,
  is ignored and rewritten.
- It goes with its entry, and is rebuilt by the next play if lost. Backups hold it like any other row.

## Sessions

`Sessions::create` takes a future that gives a `Fetched`: the parsed `Nzb` plus an optional
`NzbSource` (the raw bytes, digest, title, title key, indexer name, counts). The session keeps the
source until it ends, so saving does not grab from the indexer a second time. Three sessions at most
run at once, so this costs at most 96 MiB. `stop` drops it, and the bytes are wiped on drop.

A stream from the library uses the key `library:<digest hex>` and indexer id 0 in the AI API. Its source
is rebuilt from the row, so an entry deleted during playback can be saved again from the same page.

## GUI

- Stream page: **Save NZB** next to "Stop and go back", in every phase once `saveable`; afterwards a
  "Saved" chip. It is not a link, because leaving the page stops the film.
- `/nzb-library` (sidebar, under Manual search): a folder list, and for the folder shown its path, its
  actions, the folders inside it as tiles, a filter, a sort, and one row per entry with Watch, Download,
  Move, Rename and Delete (with a confirmation). `?folder=<id>` keeps the place across a visit to the
  player; Unsorted is what shows without it. The filter searches every folder, each match naming where
  it sits, because a filter that misses what sits in another folder looks like a lost release.
- Moving is drag and drop, the browser's own (no library): an entry or a folder goes onto a folder in the
  list, a tile, or a step of the path, which is how it goes up the hierarchy; a folder also onto a *Top
  level* target that shows while one is dragged. A target that cannot take it says so with the browser's
  no-drop cursor, by the same check the server runs, and a move shows at once and comes back with the
  server's reason if it is refused. The Move buttons do the same from a list, for a keyboard and for touch
  screens on which holding a row does not start a drag.
- The whole icon library is a chunk of its own, loaded only when a folder shows one of its icons or the
  picker opens, so the page stays light for those who keep the plain folder.
- A row starts with its poster, or an empty place holding the same room, so the list does not jump. Either
  opens the poster dialog: the picture large, *Upload image* or *Replace image*, *Remove poster*, and it
  takes a file dropped on it. Images load lazily, and their URL names the version, so each is fetched once.
  The actions take two lines beside the poster: on one, a laptop's table pushes all but Watch out of sight.
- The frame dialog on the stream page: the frame, how the list will cut it, and on stopping *Keep watching*
  (the film goes on), *Stop without poster* and *Use as poster and stop*. The preview is a `data:` URL,
  because the CSP has no `blob:` for images and needs none.
- `/watch/:id?from=library`: the back link and the texts name the library instead of the search, the link returns to the folder
  and sort the stream was started from (`&back=`, which takes only the library's own address), and
  the "getting the release file from the indexer" step is left out.

## Audit

`nzb_library.save`, `nzb_library.rename`, `nzb_library.delete`, `nzb_library.move`, `nzb_library.poster`
with the entry id as target, and `nzb_library.folder_create`, `…folder_rename`, `…folder_move`, `…folder_icon`, `…folder_delete`
with the folder id. Release and folder names stay out of the audit log.

## Tests

`tests/nzb_library_api.rs` runs the real chain (mock Newznab, mock news server behind TLS, search token,
session): save, duplicate save, play after the indexer is gone with no further grab, download byte
for byte, title key in the file name, rename, delete, auth, input limits, the 5001st entry, sealed
storage, folders, their limits and images, posters. `web/src/pages/nzb-library/NzbLibrary.test.tsx`,
`image.test.ts`, `web/src/pages/watch/frame.test.ts`, `Player.test.tsx` and `WatchPage.test.tsx` cover the
GUI, and `web/e2e/nzb-folders.e2e.ts` drags in a real browser. `docs/specs/streaming-probe/poster.cjs` takes
frames of a playing film in a real Chromium, through hls.js and the real Content Security Policy.

## Availability

Is a saved NZB still on Usenet, or has it rotted? Usenet providers keep posts for a limited time, and
a saved NZB says nothing about that until someone plays it.

- **Check:** a sample of the NZB's articles is asked about with `STAT` through the stream providers'
  pools (not through the cache, so it says what the providers hold now): the first and last article
  of every file and about one in fifty of the rest, at most 60 in all, 60 ms apart so it is slow and
  light. `ok`: all there. `partial`: some are gone. `expired`: all of the sample is gone. When more
  questions go unanswered than answered (providers down) there is no verdict and nothing is stored.
  Only one check runs at a time.
- **On demand:** `POST /api/v1/nzb-library/{id}/check` answers the entry with `availability`,
  `checked_at`, `checked_articles` and `missing_articles`. The library has a Check button per row.
- **Periodic:** the setting *Check saved NZBs every … days* (Settings, Usenet; 0 = off, the default; up
  to 365). Every five minutes one entry is checked, the one checked longest ago (never-checked first),
  if its last check is older than the setting. So a library of 300 entries is gone through in about a
  day, a few STATs a minute.
- **Notification:** the kind `library_rotted` (Settings, Notifications) is raised once when an entry
  turns `partial` or `expired`, not at every check of one that is already known bad. The text names
  nothing: "N saved NZBs … can no longer be fully downloaded".
- **Age hint:** the NZB's own `date` attributes (the oldest of its files) are read when it is saved or
  first checked (`posted_at`, `age_days`). A provider can state how many days it keeps (Settings,
  Usenet, Quota button, `retention_days`, 0 = not stated); when the longest retention among enabled
  providers is shorter than the NZB's age, `beyond_retention` is true and a never-checked entry shows
  "Older than your provider keeps". Dates before 1990 or more than a day ahead are ignored.
- **Names:** like everything of the library, no name reaches a log or the AI API.
- **Proof:** `tests/stream_api.rs` (`a_saved_nzb_is_checked_against_the_providers_…`: ok, partly,
  expired with the articles cached by the stream, age and retention), unit tests for the sample, the
  verdict and the date reader, `NzbLibrary.test.tsx`. Unverified: a real provider's STAT on old posts
  (some providers answer `430` for what they still hold in cold storage), and the periodic loop over
  a real library.
