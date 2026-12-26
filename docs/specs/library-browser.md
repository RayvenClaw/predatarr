# Library browser

Every movie and series of every Radarr and Sonarr instance in one place: a grid of covers that
can be searched, filtered and sorted, and a page per title with what the *arr knows about it, its
seasons, episodes and files. Read-only: predatarr shows the library, the *arr stays where it is
changed (each page links to the title in its *arr).

## 1. Where the data comes from

The full sync (SPEC §5.1) already reads every movie (`/api/v3/movie`), series (`/api/v3/series`),
episode and episode file. It now also keeps what the browser shows of them, at no extra request:

| Table           | One row per                     | Written by                                |
|-----------------|---------------------------------|-------------------------------------------|
| `library_title` | movie or series of an instance  | full sync; single-title refetch           |
| `library_file`  | movie file or episode file      | full sync; single-title refetch           |
| `item`          | movie or episode (the hunt's)   | unchanged: the browser reads episodes here |

`library_title` holds the columns the grid filters and sorts by (title, year, status, genres,
profile, size, file and wanted counts, rating, release and added dates, cover versions) and a JSON
`detail_json` with the rest (overview, ids, studio or network, certification, runtime, ratings per
source, seasons with their counts, alternate titles, tags, path). `library_file` holds each file's
path, size, quality, languages and media info (codecs, channels, resolution, run time, dynamic
range), release group and date added.

Like the hunt's `item` rows, a row is written only when it reads different from the stored one,
so the hourly sync of an unchanged library writes nothing. Titles the *arr no longer lists are
deleted with their files; the files of a series whose episodes could not be read this time stay.

The single-title refetch (a webhook, a history event touching a file, the page's Refresh) stores
that title and its files the same way and stamps `refreshed_at`. A page shows `fresh_at`: the later
of the instance's last full sync and the title's own refresh.

Every field only the browser reads is parsed leniently (`arr::models::TitleInfo`, the media info
extensions): a value of an unexpected type reads as absent, so no *arr version can get a record
skipped that the hunt needs. Texts are trimmed and capped (overview 4000 characters, short texts
128, paths 1024); ids, URLs and slugs are checked against their shape before they are kept.

## 2. API

All behind a session (or API key), like every other `/api/v1` route.

| Route                                    | What it does |
|------------------------------------------|--------------|
| `GET /library`                           | A page of titles. Filters: `instance`, `media` (`movie`/`series`), `q`, `monitored`, `status` (comma list), `genre`, `files` (`complete`, `missing`, `none`), `profile`. `sort` = `title`, `added`, `year`, `released`, `size`, `rating`, `-` reverses; `match` puts titles that start with `q` first, then by title, and has no reverse. `offset`, `limit` (1–500). Answers `total`. |
| `GET /library/facets`                    | Counts over the whole library for the filter menus: per instance, status, genre, quality profile; monitored and missing totals. |
| `GET /library/formats`                   | File counts per video codec, HDR type, resolution, audio codec and container, for each instance and in total (`?instance=` for one; 404 for an unknown one). See §5a. |
| `GET /library/{id}`                      | One title: everything above, its seasons, episodes (from `item`, with the finding status), files, the profile and tag names, the targets that judge it, the *arr page URL. |
| `GET /library/{id}/images/{cover}`       | `poster`, `fanart`, `banner` or `clearlogo`, from the image cache. |
| `POST /library/{id}/refresh`             | Ask the instance's worker to read the title again (the webhook path, with its rate limit). 409 when the instance is paused. |

`q` matches the title and every title a release may carry for it (`title_alias`: the *arr's
alternate titles, local-language titles, the user's aliases), so a German title finds the movie.
`%` and `_` are literal. Rows sort with missing values last, ties by sort title.

## 3. The GUI

`/library` shows the grid: a poster per title with its title, year, instance and a progress bar
of files on disk against files wanted (green complete, amber partial, red none). Above it a search
field, filters (type, instance, files, status, genre, monitored) and a sort menu; every choice is
in the address, so a filtered view can be bookmarked or shared and Back undoes it. Pages of 120
load as the grid scrolls (a virtualized grid: thousands of titles stay smooth).

`/library/:id` is the title's page: the fanart behind a header with the poster, title, year,
runtime, certification, studio or network, ratings, genres, status and the overview; facts (path,
profile, tags, ids with links to IMDb, TMDb and TheTVDB, the *arr page); for a movie its file, for
a series one section per season (newest first) with its episodes: number, title, air date,
monitored, the file's quality and size, and the finding status linking to Findings. Each file opens
to its media info. The page refreshes the title from the *arr when what it shows is older than ten
minutes, and on demand.

Its actions, so that nobody has to look the title up in Findings first: *Hunt now* for a movie below
its target or without a file, *Hunt series* and *Hunt season* (the season searches of Findings, with
their confirmation and count) where an episode needs one; *Search releases*, the manual search for
the title's name (and a movie's year); and the target that judges it, with a link to the instance's
assignments, where the *arr's tags decide which one applies. A title with nothing to fix offers no
hunt.

Live events (`item.updated`) invalidate the library queries, throttled like the Findings list.

The Ctrl+K palette finds titles too: from two typed characters it asks `GET /library` with
`sort=match` for the best six, listed under its findings search with their type and instance, and
offers the whole result in `/library?q=…` when more match. Enter on a fresh query stays on the same
row however fast the answer comes; the highlight follows its row when the list changes.

## 3a. Season comparison

A season's episodes usually come from one source. The title page points out the file that does not
match: a chip in the season's header ("2 episodes differ", readable while the season is closed) and a
line under the episode saying what it has and what the rest has ("quality HDTV-720p instead of
WEBDL-1080p"). It is a hint, not a finding: it changes no status and starts no hunt, because a file can
differ and still meet its target.

Compared are the quality, the release group and the set of audio languages, each on its own
(`web/src/pages/library/season.ts`):

- A value is *usual* when at least three quarters of the season's files share it, of at least four files
  whose value is known. A mixed season has no usual value, so nothing in it is marked.
- What the *arr does not know (no release group, quality `Unknown`, no media info, an untagged track) is
  neither a difference nor counted.
- Upper and lower case, the order of languages, repeated tracks and the two ISO 639-2 codes of one
  language (`ger`, `deu`) are no difference.
- A file that holds several episodes counts once; each of its episodes is marked.
- Specials are not compared: they come from anywhere.

The page already has every file, so the browser compares them and the API is unchanged. The size and the
codecs are left out: they vary within one source, or change along with what is compared.

## 4. Image cache

Covers are fetched from the *arr once per version and kept under
`<PREDATARR_DATA_DIR>/library-images/<instance id>/<m|s><arr id>-<cover>-<version>`. The version
is what the *arr appends to each cover URL and changes with the image: `lastWrite` (a time), or in
Radarr 7 `h` (a hash); `0` when it has none. Only local `/MediaCover/…` paths are fetched (the same
check as the Findings poster proxy), a URL base in front of them left out (`/radarr/MediaCover/…`),
and they are asked for at the API route `/api/v3/mediacover/…`: the `/MediaCover/…` route belongs
to the *arr's web UI and redirects an API key to `/login` when forms or basic login is on. Only JPEG, PNG and WebP bodies (by magic bytes) are stored and served, at most 5 MiB each.

- Posters: the *arr's `poster-500` copy (sharp in the grid at twice the pixel density), the
  original when the *arr has not made one. Fanart, banners and logos: the original.
- Posters are fetched ahead: 30 s after start and 20 s after each library change (a sync, a
  refetch), three at a time per instance, six *arr image requests at most overall. Other covers
  are fetched the first time a page asks for them. Concurrent requests for one file fetch it once.
- The same pass deletes files no title holds any more (old versions, removed titles) and the
  folders of deleted instances.
- A URL carrying the current version (`?v=`) is cached by the browser for good
  (`immutable`); any other answer is `no-cache` with an `ETag`. Files are written to a temporary
  name and renamed into place; a failed write only costs the next request a fetch.

## 5a. Format counts

The counts come from columns of `library_file` (migration 0091): `video_codec`, `dynamic_range`,
`resolution`, `audio_codec`, `container`, written with the file at every sync and filled for the
files already stored by the migration itself. They hold the *arr's raw values (lowercase codec and
container; the dynamic range text as it is, empty for SDR, `NULL` when the *arr has no media info;
the quality's resolution; the container is the file name's extension of one to five letters or
digits). Labels are made when the counts are read (`src/media/formats.rs`): `x265`, `h265` and
`hevc` are HEVC, `x264` and `h264` H.264, any text with `DV` is Dolby Vision, `HDR10Plus` is HDR10+,
`PQ` and `HDR` are HDR10, an empty range is SDR, no media info is `Unknown`; audio `EAC3` is
E-AC-3, `TrueHD Atmos` TrueHD, and so on; resolutions fall into 2160p, 1080p, 720p, 576p, 480p and
below. A new spelling needs a label, not a migration.

One `GROUP BY` over the covering index `library_file_formats` answers the whole library (the plan
is asserted by a test, so it never reads the file documents), and the labels are summed in Rust over
the few hundred groups. The Library page has a closed "File formats" section that asks only when
opened; the AI API serves the same counts (`/library/formats`).

Not covered: audio tracks other than the main one (the *arr reports one audio codec per file),
and the bit depth.

## 5. Tests

- `src/media/mod.rs`: records from Radarr and Sonarr JSON; odd field types never sink a record.
- `src/media/images.rs`: file names, resized paths, image sniffing.
- `tests/library_api.rs`: sync → list, search (alternate titles, literal `%`), filters, paging,
  validation, facets, series and movie detail, auth; an unchanged re-sync writes nothing; a removed
  movie is deleted with its file; covers fetched once and served from disk, versioned cache
  headers, stale files removed by the warm pass, refresh accepted.
- `web/src/pages/library/Library.test.tsx`: the grid, filters in the address, the detail page.
- `web/src/pages/library/season.test.ts`: the season comparison's rules.
- `src/media/formats.rs`, `src/db/media.rs` (covering index plan), `tests/library_api.rs` (format counts
  per instance and in total, grouping of spellings, auth, 404) and
  `web/src/pages/library/FormatsCard.test.tsx`.
