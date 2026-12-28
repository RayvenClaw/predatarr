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
| `POST /nzb-library/move` | `{ "entries": […], "folders": […], "target": … }` (`null`: the top level, folders only). 204. One transaction: all of them move, or none. 400 with nothing named, 404 when one of them or the target is gone, 409 as for one folder. |
| `POST /nzb-library/delete` | `{ "entries": […], "folders": […] }`. 204. One transaction; what is gone already is skipped. An NZB in a deleted folder goes to Unsorted unless `entries` names it. 409 `folder_unsorted`, and nothing is deleted. |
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
- `/nzb-library` (sidebar, under Manual search) works like a file browser: a folder tree, and for the folder
  shown its path, a filter, a sort, and one list with the folders inside it first and a row per entry after
  them. An entry's row has Watch, Download and a menu with the rest; a folder's row says what it holds,
  the folders inside included. `?folder=<id>` keeps the place across a visit to the player;
  `?folder=top` is the top level, which holds folders only, and Unsorted is what shows without it. The
  filter searches every folder, each match naming where it sits, because a filter that misses what sits in
  another folder looks like a lost release.
- **Picking.** A click on a row picks it, Ctrl (or Cmd) adds or drops one, Shift picks up to it, and each row
  has a checkbox. A tap adds or drops, because a finger has no Ctrl key. Only what the list shows can be
  picked: another folder or a filter drops the rest, so nothing out of sight is moved or deleted. Unsorted
  cannot be picked, because it neither moves nor goes away. The line above the list says what is picked and
  what it weighs, and has Move, Cut, Suggest names and Delete. It stays on screen, and is as high with
  nothing picked, so the first click moves no row.
- **Opening.** A double click or Enter opens a folder or starts an entry; a folder's name is a link too.
- **Keys**, unless a field, a menu or a dialog has them: the arrows, Home and End (with Shift: a range), Space,
  Ctrl+A, Ctrl+X, Ctrl+V, Ctrl+Z, F2 (rename), Delete, Escape, Alt+Up (one folder up).
- **Right click** opens the row's menu at the pointer; on a row picked with others, a menu for all of them.
  With Shift the browser's own menu comes.
- **Dragging** is the browser's own (no library). A picked row takes the whole selection along, any other row
  goes alone, and a label with the name or the count hangs on the pointer. It goes onto a folder in the
  tree, a folder's row, or a step of the path; folders also onto *Library*, the top. The tree stays beside a
  long list, and a closed folder in it opens while a drag rests on it. A target that cannot take all of it
  shows the browser's no-drop cursor, by the same check the server runs.
- **Moving without dragging**, for a keyboard and a touch screen: *Move* shows the folder tree and can make a new
  folder on the way; Cut in one folder and Paste in another do the same.
- Every move is one request, shows at once, and comes back with the server's reason if it is refused. A message
  offers **Undo**, which puts each item back where it was.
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
with the folder id. A selection writes one line, `nzb_library.move_many` or `nzb_library.delete_many`, with the counts only.
Release and folder names stay out of the audit log.

## Tests

`tests/nzb_library_api.rs` runs the real chain (mock Newznab, mock news server behind TLS, search token,
session): save, duplicate save, play after the indexer is gone with no further grab, download byte
for byte, title key in the file name, rename, delete, auth, input limits, the 5001st entry, sealed
storage, folders, their limits and images, posters, and a selection that moves as a whole or not at all. `web/src/pages/nzb-library/NzbLibrary.test.tsx`,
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
  `checked_at`, `checked_articles` and `missing_articles`. Each row's More menu has "Check it is still there".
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

## Replacing an entry (2026-11-09)

The availability check says when a saved NZB is `partial` or `expired`; "Replace…" (it opens "Find a replacement"; shown
on such rows) finds another copy and swaps it in.

- `POST /api/v1/nzb-library/{id}/replacement-search` starts a manual search of every enabled
  indexer (the same machinery, limits and request log as `/search`, so no name is logged) for the
  entry's film or episode: the title and `S01E02` (or the year) read from the entry's name with
  `suggest::read`. 400 when the name says neither (rename it first). 202 `{id}`.
- `POST /api/v1/nzb-library/{id}/replacements` `{search}` lists (at most 20) the search's Usenet
  releases with a link whose `suggest::item_key` is the entry's, newest first: row, title, indexer,
  size, date. The titles go only to the owner's GUI.
- `POST /api/v1/nzb-library/{id}/replace` `{search, row}` fetches that release's NZB (a manual grab)
  and runs the grab completeness check (indexer-proxy §5.8); clearly incomplete is 409 `incomplete`,
  an NZB another entry already holds 409 `already_saved`, an indexer that delivers nothing usable 502.
  Otherwise the sealed body, its digest, the password from the title, sizes, file count, indexer
  and post date are swapped in one write; the availability starts over and the recorded start
  (`nzb_start`) goes, since it describes other files. Kept: id, name, folder, poster, saved
  subtitles, and so places and watched marks (keyed by the film or episode, streaming.md §43, and by
  the entry id). An offline copy is of the old NZB, so its files are deleted and the entry is queued
  again for the new one; a download of the old NZB still running then stops and leaves nothing.
  Audited as `nzb_library.replace` with the entry id only.
- The dialog lists the releases with "Use this" each, and "Take the best", which tries the first
  three in order until one is accepted.

Tests: `tests/stream_api.rs`
(`a_saved_nzb_whose_articles_are_gone_is_replaced_by_another_release_of_the_film`: incomplete
refused, complete swapped, the offline copy made again, the entry plays from the new NZB, nothing
named in the audit),
`nzb_replace` unit test (search text), `NzbLibrary.test.tsx`. Not verified against real indexers
and providers; a release whose name parses differently from the entry's is not listed.

## Suggestions: names, folders, posters

Entries are named after the release (`The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP`) and sit in
Unsorted, so a library of a few hundred means a lot of renaming and moving by hand. predatarr proposes
the work and the user chooses it: nothing is renamed, moved or given a poster on its own.

- **Reading a name** (`src/suggest.rs`). The title is whatever stands before the first marker: a year, a
  season and episode (`S01E02`, `S01`, `1x02`, a date), a resolution, a source, a codec, a language tag
  or a release flag. A leading `[Group]`, a `{{key}}` and a file extension are dropped; dots and
  underscores become spaces. The quality is read by the filter's title parser (`filter::quality`, as
  Radarr reads it), without the extension of a file, which Radarr would count. A year or an episode
  makes it a movie or a series; a name with neither is left alone, because a guess would rename the
  wrong thing.
- **The clean name.** A movie: `Title (2019) 2160p BluRay`. A series: `Title S01E02 1080p WEB-DL`, `S01`
  for a season pack, `2024-05-12` for a dated show. The quality part is left out when the parser is not
  sure of it. The proposal reads back as itself (a clean name is never proposed again).
- **The folder.** A series gets one folder named by its title, created when applied. An existing folder
  whose name has the same letters and digits (case and punctuation ignored) is used instead, the
  shallowest first, so folders the user made are never doubled. Movies stay where they are by default:
  one folder for a single film is clutter, and a flat Unsorted is what the user had; the rule *One folder
  per year* files them as `Movies 2019`. Only entries still in **Unsorted** are filed: an entry the user
  put in a folder stays there.
- **The poster.** An entry with no poster takes the cover of the Library page's title when one matches:
  the same letters and digits, and for a movie the same year (when both are known), the lowest title id if
  several instances hold it. The cover is the one predatarr already cached from the *arr (`library_title`,
  `media::images`); it is stored as the entry's poster like an upload (type by first bytes, 1 MiB at most).
  An entry with no match keeps the frame poster path (a frame of the film from the player).
- **GUI.** *Suggest names* in the page header opens a list of what would change, each row with a checkbox
  (old name struck through, the proposal, the folder, "Poster from the library"); options choose which kinds
  apply and what happens to movies. *Suggest* on a row opens the same dialog for that entry. *Apply*
  sends the chosen ids; the server works the proposal out again, so the client never supplies a name.
- **API.** `POST /nzb-library/suggest {ids?, movie_folders?}` answers `items` (only entries with something to
  change), `recognised` and `new_folders`, and changes nothing. `POST /nzb-library/suggest/apply {ids,
  movie_folders?, rename, folders, posters}` answers the counts `renamed`, `moved`, `folders_created`,
  `posters`, `skipped` (a full folder limit, a cover that is gone).
- **Names stay out.** The answers carry names (they are the user's data); the audit log
  (`nzb_library.suggest_apply`) and the AI API hold counts only.
- **Proof.** Unit tests for the reader (`src/suggest.rs`), `tests/nzb_suggest.rs` (preview changes nothing,
  apply, reuse of a folder, an own folder left alone, a second preview empty, a poster from a seeded
  library title and cover, input checks, auth), `NzbLibrary.test.tsx`. Unverified: a real library of
  hundreds of odd names (anime absolute numbering, `[Group]` names, non-English titles are read only as far
  as the rules above go).

## Sending a release on

Until now this was a non-goal: predatarr did not hand releases to anything, because the *arr chooses what
it grabs (SPEC §6.3) and the NZB library already keeps NZBs sealed in the database. The user now sends
releases on by hand all day, so it is built, **opt-in and off by default**: nothing happens, and no button
shows anywhere, until a download client is set up or an instance allows the push. It is for one release the
user picked, never for the hunt.

| Question | Decision |
| --- | --- |
| Where to | A **download client** (SABnzbd, NZBGet) under Settings, Connections, *Download clients*; or **Sonarr or Radarr** through their release push, for an instance whose setting *Allow sending releases to this instance* is on (Download manager tab; default off; a restore from a backup never switches it on) |
| Download client settings | Name, kind, address, plain-http opt-in, NZBGet's user name, the API key (SABnzbd) or password (NZBGet), a category, an optional saved proxy, on or off. At most 5 |
| The key | Sealed in the database (XChaCha, AAD `download_client:<id>`), typed, never returned or shown again, rotated by `predatarr rekey`. Changing the address, user name or proxy asks for it again: a stored key never goes to a new place |
| The address | The indexers' rules: https, or http only with the explicit opt-in; no login in the URL; no query or fragment; link-local, unspecified and multicast literals refused (`validate_base_url`); the shared client refuses names that resolve to such addresses, never follows a redirect (`redirected`), verifies TLS (`unreachable`), and goes through the chosen proxy or, if that cannot be used, nowhere |
| Test | *Test* asks SABnzbd for its version and a queue (which needs the key: `version` alone proves nothing) and NZBGet for its version, without adding anything |
| How a file goes | SABnzbd: `mode=addfile` (multipart upload) with the category; NZBGet: JSON-RPC `append` with HTTP basic auth, the file in base64. The file is named `Name{{key}}.nzb` when the release has a key of safe characters, the way both clients read a password |
| What is said back | Fixed words per code (`timeout`, `unreachable`, `auth_failed`, `rejected`, `redirected`, `server_error`, `protocol`, `proxy_unusable`, `unreadable`); the client's own text is never shown or stored: it can echo a key. The last send and its code are kept per client (`last_sent_at`, `last_error`) |
| The *arr push | `POST /api/v3/release/push` with the title (`Name{{key}}`), `downloadUrl`, protocol `Usenet`, `publishDate` (the NZB's own date, else now), `size` and `indexer: "predatarr"`. The *arr parses the title, matches a series or movie it knows, applies its profile and rules, and grabs when it approves. The answer is shown as it is: approved, or the *arr's reasons. A refusal is not an error |
| Why it is risky | It skips "the *arr chooses" (SPEC §6.3): the release was picked by a person, not by the *arr's search. The dialog says so, the setting is per instance, and the title is what the *arr parses: a name it cannot read (`Unnamed release`) is refused by the *arr. Rename or use *Suggest* first |
| How the *arr gets the file | From predatarr, at `<origin>/torznab/nzb/<instance>/<entry>-<exp>-<tag>`: a capability link for one entry and one instance, 8 days (past the longest delay profile, as the *arr's own links), HMAC-tagged (`nzb-push`), compared in constant time, every failure the same 404 and counted in a lockout, and cut from the request log. It serves the NZB only. The `<origin>` is `PREDATARR_PUBLIC_ORIGIN`, else the address the page was opened at, and the dialog lets the user type the one the *arr reaches predatarr at (http or https, no login, link-local refused) |
| A search result | To a client: fetched through the indexer's grab budget exactly as Play does, sent, and not kept. To an *arr: fetched, **kept in the library (Unsorted)** like Save NZB, then pushed from there, because the *arr must fetch it from predatarr. The same NZB again is the same entry. A torrent result cannot be sent (no client takes it here) |
| A saved entry | Sent from its row (*Send*), the NZB read from the sealed body, nothing else changes |
| Writing the NZB to a server folder | **Not built, not needed**: the library already stores NZBs sealed in the database, and a folder watched by a client would hold the same bytes in clear (with their key in the file name) on the disk. The download client's API and the push are the two ways out |
| Audit and logs | `nzb_library.send` and `search.send` (with the entry id when there is one), `download_client_created`, `…updated`, `…deleted`: target kind and id, whether it worked, the code. No release, folder, client or category name, no address, no key, no title. The AI API's `/download-clients` has kind, on/off, https, whether a proxy and a category are set, the last send and its code, and the count of instances with the push on |
| Where the buttons are | *Send* on an NZB library row and as a small button on a Usenet search result, only when `GET /send-targets` lists a client or an instance. Both open one dialog: the target (clients, then instances), for an instance the warning above and the address field, and the answer |
| Backups and export | The config export lists each download client's name, kind, category and on/off, never its address, login or key, and a restore creates none (the key is a secret) and only gives an existing one its category and switch back: see config-transfer.md. `allow_release_push` is part of an instance's exported settings, but a restore never switches it on. The sealed rows are in database snapshots like the other sealed secrets, and the snapshot scrub is unchanged |

API (all need a principal; the keys and passwords are write-only):

| Route | What |
| --- | --- |
| `GET, POST /download-clients`, `PUT, DELETE /download-clients/{id}` | The clients. 409 `name_taken`; 400 `api_key_required` when the key is missing or must be typed again |
| `POST /download-clients/{id}/test` | `{ok, code, message}` |
| `GET /send-targets` | `{clients, arrs, origin}`: enabled clients, instances that allow the push, and the address the *arr would be told |
| `POST /nzb-library/{id}/send` | `{target: {kind: "client", id} \| {kind: "arr", id, origin?}}` answers `{ok, code, message, approved, rejections, entry_id}`. 409 `client_disabled` or `push_disabled` before anything is read |
| `POST /search/send` | The same with `{indexer, token}` of a search result; a push saves the NZB first (409 `library_full`) |
| `GET /torznab/nzb/{instance}/{token}` | What the *arr fetches; no login, the link is the credential |

Proof: `tests/send_to.rs` (mock SABnzbd, NZBGet, a mock Radarr release push and Newznab indexer: the key
sealed and never returned, the address rules, a redirect not followed, multipart upload and the key in the
file name, basic auth and base64, the *arr's verdict and reasons, the link opening once and only for its
instance, forged links, audit without names, a search result to a client and to an *arr through the library,
auth on every route), unit tests for the file names, categories and answers, `DownloadClientsCard.test.tsx`,
`NzbLibrary.test.tsx`. **Unverified:** a real SABnzbd, NZBGet, Sonarr or Radarr (the mocks follow their
documented APIs: SABnzbd's `addfile`, NZBGet's `append`, the *arr's `ReleaseResource`), whether an *arr behind
a TLS-intercepting proxy can fetch the link, and how Sonarr words its rejections.

## Searching everything stored (2026-11-12)

The library is not all the NZBs predatarr holds: every NZB a manual search fetched is kept as well
(indexer-proxy.md §8.8), and until now nothing showed those. A small **Search all NZBs** button at the
top right of `/nzb-library` opens one list of both, to find by name and to watch or download.

- **Filters.** Beside the name words: a *Show* select (everything, library entries, from searches) and a
  *With pictures* checkbox that keeps only rows that have cached pictures. All three combine and stay in
  the browser.
- **What it lists.** The library's entries of every folder, and the kept NZBs, newest first. A kept NZB
  that was saved to the library shows once, as its entry (the two hold the same NZB, by its SHA-256): the
  entry has the folder, the poster and the place. A library row names its folder, which leads there; a
  kept one names its indexer.
- **Pictures.** Every NZB whose pictures the manual search loaded (indexer-proxy.md §8.8) is listed with
  them under its row, as the cache holds them (no download); a saved one shows them on its library row.
  `GET /kept-nzbs` carries `images` per NZB. A kept NZB with pictures but no description (kept before
  descriptions existed, never used since) is described from its kept copy when the list is asked for
  (50 per call, the indexer is not asked), so none with pictures is missing.
- **Searching.** Every word typed must be in the name, in any order, whatever the case: the rule of the
  page's filter, and done in the browser for the same reason (the words are parts of release names, and
  an address ends up in a proxy's log). The 50 newest matches are drawn; more words find the rest. The
  button also shows with an empty library, since kept NZBs can exist without one.
- **Watch.** A library entry opens `/watch/library/<id>` as its row does. A kept NZB starts with
  `POST /kept-nzbs/{key}/stream` and opens `/watch/<stream>?from=library`: no search, no indexer, no
  grab. It is an ordinary stream from there on, so **Save NZB** puts it in the library. One stream per
  kept NZB and user (session key `kept:<key>`); it does not join a stream of the same release started
  from the search, so the per-user limit answers that case.
- **Offline copies** (2026-12-22). `PUT /nzb-library/{id}/offline` downloads an entry to the server,
  `DELETE` removes the copy; each entry carries `offline` (state, articles, missing, bytes, error). The
  copy is the decoded articles of every file but `.par2`, one sealed file each (XChaCha with the secret
  key, AAD `offline:<dir>/<file>`) under `PREDATARR_OFFLINE_DIR` (default `<data dir>/offline`), with
  keyed names for the directory and the files. The article fetcher reads them before asking a provider,
  so playing, archives, subtitles and the file browser work from disk unchanged; an article that is
  absent or does not open is asked of the providers. **An entry whose copy is done plays without a
  provider** (2026-12-22): none has to be set up, a broken one or its proxy does not matter, and a
  whole copy opens no connection to Usenet, not for the check of the articles either. The repair files
  it leaves out are never read. Only an article that is missing or damaged on disk is asked for, if
  there is a provider; without one it is a gap. A provider is needed to make the copy. One entry
  downloads at a time, 8 articles at once at prefetch priority, counted against quotas and bandwidth
  caps; it goes on after a restart and stops while 2 GiB of the disk are still free. `rekey` makes the
  copies unreadable: the next start deletes them and marks the entries `files_missing`. Deleting an
  entry deletes its copy; a directory without an entry is deleted at start, except when the library is
  empty. Two installations must not share one directory.
- **Gallery** (2026-12-21). One tile per NZB the filters leave, with its first picture or *No pictures*,
  indexer and size; *With pictures* hides the latter. 60 tiles are drawn and 60 more as the end comes
  near (or by **Show more**), without a cap. The viewer shows one NZB's pictures and steps to the next
  or previous one without end: past the last comes the first (buttons, arrow keys, swipe). **Gallery**
  returns to the tile of the NZB looked at last.
- **Save without watching.** `POST /kept-nzbs/{key}/save` puts the kept NZB in the library from its kept
  copy (201 with the entry; 200 with the existing entry when the same NZB is already saved; 409
  `library_full`), no stream and no indexer request. The gallery viewer offers it for a kept NZB as
  **Save to library**; the entry then replaces the kept row in the list and the viewer follows the
  picture to its new place. After leaving for the player and coming back, the dialog reopens with its
  words, filters, view and open picture (kept in memory for that history entry, once).
- **Download.** The entry's download, or `GET /kept-nzbs/{key}/download`: the NZB as the indexer
  delivered it, named by the title with a `{{key}}` where downloaders read it.
- **API.** `GET /kept-nzbs` answers at most the 5000 newest (`key`, `name`, `indexer`, `indexer_id`,
  `files`, `posted_bytes`, `nzb_bytes`, `kept_at`, `library_id`). A key that is not 64 lower-case hex
  digits, or names nothing kept, is a 404. Every route needs a session or an API key like the library's.
- **Not built:** deleting or renaming a kept NZB (they are "kept for good", and go with their indexer),
  moving one into a folder without playing it, and searching inside NZBs (file names).

Proof: `tests/search_images.rs::kept_nzbs_are_listed_by_name_played_and_handed_out_without_the_indexer`
(mock Newznab, TLS news mock: names without the key, nothing in the clear in the database, the download's
file name, a stream that joins and saves to the library, `library_id`, bad keys, a row from before the
description, the indexer's deletion), `tests/rekey.rs`, `Find.test.tsx`. **Unverified:** a real indexer
and provider, a real film played from a kept NZB in a browser.
