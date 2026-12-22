# Film series

Status: built. Code: `src/http/routes/collections.rs`, `web/src/pages/film-series/`.

## What it is for

Someone who has the first and third part of a trilogy usually wants the second. **Discover → Film
series** lists every film series with a part in the library and one missing, shows all its parts with
their posters, and adds a missing one. Radarr has a page for collections too; here a part is added the
way the parts beside it were, so the same target judges it.

## Where the parts come from

Radarr's `GET /api/v3/collection` (probed on 6.4.4) lists each collection one of its films belongs to,
with all its films from TMDB: id, title, year, status, poster, whether Radarr excludes it, and the root
folder, quality profile, minimum availability and `monitored` of the collection. predatarr asks nobody
else.

The answer is kept in memory for ten minutes per instance: it is some megabytes and hardly changes.
What is in the library is read from predatarr's own tables at every request, so an added part leaves
the list with the sync that follows the add. If Radarr does not answer, what it last said is used and
the page names it.

## What counts as missing

- A film no asked Radarr has in its library. A film that is there without a file is not missing: Radarr
  looks for it already. It is shown as "No file yet".
- With several Radarrs a part in any of them is there; the instance filter looks at one alone.
- Films a Radarr excludes are never offered.
- Films not out yet (`tba`, `announced`; without a status, a later year or none) count only with
  `upcoming`.
- A series with nothing in the library, or nothing missing, is not listed.

## Adding a part

The dialog of [Add a title](add-titles.md), `POST /lookup/add`, started with the root folder, profile
and availability of the collection and the tags **every** part in that Radarr carries. Tags matter
because they decide the target; one that only some parts have says nothing about the next. Everything
but the tags can be changed before adding.

A series Radarr monitors is marked: Radarr adds its missing films by itself.

## API

`GET /api/v1/collections`: `instance`, `q` (the series' name or a film's), `upcoming`, `sort`
(`missing`: fewest missing first, the default; `title`), `offset`, `limit` (1–100). Not in the AI API, since
it asks Radarr.

## Tests

`src/http/routes/collections.rs` (odd records, what is out, common tags), `tests/collections_api.rs`
(one question to Radarr for many requests, merging, exclusions, presets, a silent Radarr) and
`web/src/pages/film-series/FilmSeriesPage.test.tsx`.
