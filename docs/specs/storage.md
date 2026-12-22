# Storage

Status: built. Code: `src/media/storage.rs`, `src/http/routes/storage.rs`, `web/src/pages/storage/`.

## What it is for

A disk fills up, and the *arr says how large each title is but not which of them is larger than it
needs to be. The page **Media → Storage** adds up every file predatarr knows of: the largest movies
and series, the space per quality, target and instance, and how a title compares with others like it.
It only reads; a smaller release is searched for on the title's own page.

## Where the numbers come from

The sync already stores every file (`library_file`, [library browser](library-browser.md)). Migration
0134 adds its `size`, `quality` and `run_seconds` as columns, filled for the files already stored, and
widens the index `library_file_title` to cover them, so the sums never parse a file's JSON.

- **Length** is the run time of the *arr's media info (`1:58:22`, `47:12`). Anything else, under a
  minute or over two days, is no length: the file counts in every sum but not in the rate.
- **Per hour** is the bytes of the files with a length over their hours. It is the fair measure across
  a film and a series, which size alone is not.
- **Usual** is the median rate of all files of the same type (movie or episode) and quality, times the
  title's length. It needs five such files. The median, because a few huge files would lift an average
  to their own level. `times_usual` is the title's size over that, `extra_bytes` what it takes above it.
- **Target** is the one that judges the title. Assignments go by tag and series type, so all episodes
  of a series share it.

A file two instances both list (one folder in two Radarrs, or hard links) counts once for each: the
*arr gives no way to tell.

## API

`GET /api/v1/library/storage`, also in the read-only AI API. Filters `instance`, `media`, `quality`,
`target` (`0`: titles no target judges), `q`; `sort` = `size`, `rate`, `extra`; `offset`, `limit`
(1–200). `instances`, `qualities` and `targets` each leave their own filter out, so a list never
shrinks to the choice made in it.

The added-up titles are kept in memory until the library or a finding changes (`http::counts`, at most
30 s), so paging and filtering cost no query over the files.

## Tests

`src/media/storage.rs` (lengths, rates, medians), `src/db/media.rs` (query plans), `tests/storage_api.rs`
(sums, filters, paging, what a sync stores, the migration against the Rust reading of a length) and
`web/src/pages/storage/StoragePage.test.tsx`.
