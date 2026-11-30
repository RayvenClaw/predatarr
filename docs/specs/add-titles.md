# Add titles from predatarr

Status: built. Code: `src/http/routes/lookup.rs`, `web/src/pages/add/`.

## What it is for

A new movie or series used to be added in Radarr's or Sonarr's own page, then found in predatarr
after a sync. This page does it from predatarr: search by name, see the poster and facts, add the
title to the instance you choose, and start a search for releases. predatarr keeps no title data
of its own. The *arr stays the library; predatarr only drives it.

## Where the information comes from

Radarr's `GET /movie/lookup` and Sonarr's `GET /series/lookup` (their metadata proxy) answer a name
or `tmdb:`, `tvdb:`, `imdb:` term with the title, year, overview, runtime, genres, studio or
network, rating, seasons and `images`. A resource with `id: null` is not in that instance's
library, one with an id is.

`GET /api/v1/lookup?term=&kind=` asks every **enabled** instance of the kind at once and merges the
answers: one entry per title (a film by its TMDB id, a series by its TVDB id), each naming every
asked instance and whether it has the title (`arr_id`, and `library_id` once predatarr's library has
synced it). An instance that fails is named in `problems`; the others still answer. One search a
second (the discovery drawer's gate).

## Posters

The lookup's poster is an address on `image.tmdb.org` (Radarr) or `artworks.thetvdb.com` (Sonarr).
`GET /api/v1/lookup/cover?u=` fetches it for the browser, and refuses anything else: not https, a
port, credentials, a query, `..`, a name that is not an image, any other host. A film's TMDB poster
is cut to `w342`. The answer is cached by the browser for a day.

## Adding

`POST /api/v1/lookup/add` takes the instance, the title's TMDB id (film) or TVDB id (series), a root
folder and quality profile the instance lists (`GET /discovery/{radarr|sonarr}/{id}/options`),
tags (`a-z0-9-`, at most five), and per kind: a film's minimum availability; a series' monitor,
series type and season folders. `search_on_add` makes the instance search at once. It reuses the
discovery code's `add_body` and `add`, so a title added here and one added by a rule are the same
request. A title the instance has already is answered `added: false`; a 5xx or timeout is reported
as the instance's error, not retried (the title may exist now: searching again shows it). Audit
action `title.add`; the instance's library is synced right after.

## Searching

`POST /api/v1/lookup/search` sends `MoviesSearch` or `SeriesSearch` for a title predatarr's library
holds (so the id cannot start a search for anything else). Audit action `title.search`. "Find
releases" opens the manual search with the title and its id (`{TmdbId:…}`, `{TvdbId:…}`), which
starts at once.

## Limits and safety

Search text 2–200 characters without control characters. Read-only API keys are refused every write.
Instance errors reach the user as the generic codes of the other instance routes; the *arr's text is
logged at info only.
