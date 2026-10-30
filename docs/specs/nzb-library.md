# NZB Library

A release found with the manual search can be kept. The stream page has a **Save NZB** button; the
new **NZB Library** page lists what was saved and can watch, download, rename and delete it. Watching
a saved release needs neither a search nor the indexer, and spends none of its grabs.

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

## Secrets

An NZB can hold the key of an encrypted archive (`<meta type="password">`), and the title's `{{key}}`
can too. streaming.md §18.1 kept those in memory only; saving a release is what the user asks for
instead, so both are stored, sealed:

- `body_enc` is XChaCha20-Poly1305 (`SecretKey::encrypt`) over the zlib-compressed NZB, with the AAD
  `nzb_library:<digest hex>:body`, so one entry's blob cannot be moved onto another.
- `password_enc` is the title's key, sealed the same way with `…:password`; `NULL` when there is none.
- Neither is ever selected for a list, returned as a field, or logged. The AI API's `/nzb-library`
  gets ids, indexer names, sizes and dates only: release names stay out of logs, error details, the
  audit log and diagnostics, like a stream's.

Download hands the file to the signed-in admin, so the key goes with it: the NZB's own `<meta>` as
it stands, and a title key as the `Name{{key}}.nzb` file name that SABnzbd and NZBGet read. A key with
characters that cannot go in a header's file name safely (anything but ASCII letters, digits, `.`, `_`,
`-`) is left out of the file name.

## API

All under `/api/v1`, all need a principal.

| Route | What |
| --- | --- |
| `POST /stream/{id}/save` | Saves the stream's NZB. 201 with the entry, 200 when it was already saved, 404 for a stream that is gone or someone else's, 409 `not_ready` before the NZB arrived, 409 `library_full`. |
| `GET /nzb-library` | Every entry, newest first, as `NzbEntry`. Filtering and sorting happen in the browser (5000 rows at most). |
| `PATCH /nzb-library/{id}` | `{ "name": … }`: 1–255 characters after trimming, no control characters. |
| `DELETE /nzb-library/{id}` | 204. A stream already running from it plays on. |
| `GET /nzb-library/{id}/download` | The NZB as an attachment (`application/x-nzb`, `no-store`). |
| `POST /nzb-library/{id}/stream` | Starts or joins a stream, as `POST /stream` does, and stamps `last_played_at`. |

`StreamInfo` gains `saveable` (the session holds an NZB) and `library_id` (the entry with this NZB, if
any). `library_id` is read from the database on each answer, so a deleted entry shows the button again.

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
- `/nzb-library` (sidebar, under Manual search): a filter, a sort, and one row per entry with Watch,
  Download, Rename and Delete (with a confirmation).
- `/watch/:id?from=library`: the back link and the texts name the library instead of the search, and
  the "getting the release file from the indexer" step is left out.

## Audit

`nzb_library.save`, `nzb_library.rename`, `nzb_library.delete` with the entry id as target. The release
name stays out of the audit log.

## Tests

`tests/nzb_library_api.rs` runs the real chain (mock Newznab, mock news server behind TLS, search token,
session): save, duplicate save, play after the indexer is gone with no further grab, download byte
for byte, title key in the file name, rename, delete, auth, input limits, the 5001st entry, sealed
storage. `web/src/pages/nzb-library/NzbLibrary.test.tsx` and `WatchPage.test.tsx` cover the GUI.
