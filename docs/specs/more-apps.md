# Lidarr, Readarr, Chaptarr and Whisparr

Status: built (2026-12-30). What predatarr does for Radarr and Sonarr, done for the apps that share
their design: keep the library read, find what is missing or below the quality profile, and have the
app search for it within the limits.

Checked against Lidarr 3.1.6, Readarr 0.4.18, Chaptarr 0.9.1000, Whisparr 2.3.0 and Whisparr 3.6.5 in
containers, with a library written into their databases (they could not look titles up there):
connecting, syncing, the webhook, index sync, the searches of a hunt and the releases they took.

## 1. Kinds

| `kind` | App | Versions | API | Shape |
|---|---|---|---|---|
| `lidarr` | Lidarr | any | v1 | artists with albums |
| `readarr` | Readarr, and forks that kept its API (Bookshelf) | any | v1 | authors with books |
| `chaptarr` | Chaptarr | any | v1 | authors with books, one for each format |
| `whisparr` | Whisparr 2 | 2 | v3 | a Sonarr fork: sites with scenes, a year as the season |
| `whisparr_v3` | Whisparr 3 | 3 or newer | v3 | a Radarr fork: movies |

The two Whisparrs are different apps under one name, so each has a kind of its own. An app added under
the wrong kind is refused (`unsupported_version`), also when it speaks the other version of the API:
after a 404 predatarr asks there who it is.

Prowlarr's list of apps has a sixth, Mylar; it has another design and is left out.

## 2. Kinds in the code

`ArrKind` has all seven. `MainKind` has Radarr and Sonarr only, and what reads release names or
languages the way those two do (release filter, language titles, grab gate, lookup, discovery,
collections, Bazarr, MULTi) takes a `MainKind`. So a new kind cannot reach that code by accident: the
compiler asks for the decision. `ArrKind::reads_like` says whose library shape a kind has.

Callers write `/api/v3/…` paths everywhere. `ArrClient::url` puts in the version the app has, and the
request guard (SPEC §8) judges both versions by the same rules, so no kind can be sent a deletion.

## 3. Storage

`item.kind` stays `movie` or `episode`. An album, a book and a scene are stored as `episode`, their
artist, author or site as the series (`series_arr_id`). The kind of the instance says what they are,
and the interfaces take their words from it (`web/src/lib/apps.ts`, `ui/Apps.kt`).

| | `season` | `episode` | `air_date` |
|---|---|---|---|
| Album, book | null | null | release date |
| Scene (Whisparr 2) | the year | null | release date |

A kind of their own per app was rejected: every query that asks for episodes would have to name five
values, and forgetting one would hide items without an error.

## 4. Albums and books

`src/arr/works.rs` reads them into the shapes known from Sonarr.

- **One file per item.** An album has a file once all its tracks are there (`trackFileCount` ≥
  `totalTrackCount`). Until then it is `missing`, as in Lidarr. A book has one when it has any file: the
  app does not know how many an audiobook should have.
- The file is put together from the tracks: sizes added up, the worst quality, the lowest custom format
  score, and below the cutoff if any of them is.
- **No languages.** Neither app reports the language of a file, so the audio and subtitle rules of a
  target do not hold for these kinds. `missing` and the quality rules do. A target may ask for no
  language at all (`accept: []`), which suits them; the editor calls it *Any language*.
- Chaptarr has one book for the ebook and one for the audiobook, and a quality profile for each. The
  audiobook is named `Title (audiobook)`.

## 5. Searches

| Kind | Command | Unit of the limits |
|---|---|---|
| `lidarr` | `AlbumSearch {albumIds}` | an album |
| `readarr`, `chaptarr` | `BookSearch {bookIds}` | a book |
| `whisparr` | `EpisodeSearch`, and `SeasonSearch` for a year that is missing as a whole | as for Sonarr |
| `whisparr_v3` | `MoviesSearch` | a movie |

- Hunting an artist or author as a whole searches each of its items: there is no pack to find.
- Release dates time the searches as for episodes (SPEC §5.4.1), from `air_date`.
- A release check works; Chaptarr wraps its answer (`{"releases": […]}`).
- **Cache.** These apps search by name, in words of their own making (`Lighthouse Band` for *The
  Lighthouse Band*). No id leads from the item to the cached answers, so a hunt drops every cached search
  by a name on the indexers of the instance (indexer-proxy §7.5). It costs at most a repeated request.

### Indexers

Index sync writes the same two entries as for Radarr and Sonarr. Without categories chosen by hand an
instance gets these:

| Kind | Categories |
|---|---|
| `lidarr` | 3000s without 3030 (audiobooks) |
| `readarr`, `chaptarr` | 7000s, 3030, 8010 |
| `whisparr`, `whisparr_v3` | 6000s |

An indexer known to have none of them is left out of the entry, so *link to every instance* does not put
a movie indexer into Lidarr. The proxy passes on `t=music` (`artist`, `album`) and `t=book` (`author`,
`title`). An indexer without that mode is asked by text with the same words.

### Webhook

The same connection as in arr-webhook.md, with the events the app has. Chaptarr answers 400 with a
warning for every address in a private network, which is where predatarr is, and its answer does not say
that it is only a warning. The request is then sent once more with `forceSave=true`: warnings pass, real
errors do not.

## 6. What is off

| | Why |
|---|---|
| Release filter, language titles, grab gate, MULTi, claims | They repeat how Radarr and Sonarr read a release name; none of that was checked for these apps |
| Language formats, delay for the wanted language, the extra-files fix | They serve targets with a language |
| Bazarr | Knows Radarr and Sonarr only |
| Adding titles, Upcoming, film series | Their sources list films and series |
| Import of better downloads, removal of what is no upgrade | They compare video files. Failed and stalled downloads are cleared for every kind |

The settings of these parts are not shown for such an instance, and the API answers 409
`not_applicable`. Whisparr has languages, subtitles beside the file and download judging as its parent
app does.

## 7. Interfaces

The web interface and the Android app show the same pages for every kind. Three things differ for albums and
books: no season headings, no numbers, and no language settings. Filters and headings take their words
from the kinds that are connected, so an installation with only Radarr and Sonarr reads as before.

## 8. Migration

`instance.kind` has a `CHECK` with the list of kinds. Building the table anew is the usual way to widen
it, but every other table refers to `instance` with `ON DELETE CASCADE`, and foreign keys cannot be
switched off inside a migration's transaction. Migration 0147 therefore changes the text of the
definition (`writable_schema`), which SQLite documents for a `CHECK` that no stored row can break.
`tests/more_apps.rs` checks that nothing else changes and that rows survive.
