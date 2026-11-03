# predatarr — feature spec: series and movie discovery

Draft 0.1 · 2026-11-01 · status: implemented · extends [anime-discovery.md](anime-discovery.md)

Discovery covers three catalogs. Each rule belongs to one, and each candidate too: a rule only ever sees
candidates of its own catalog, so an anime rule cannot pick up a drama, and a series rule cannot pick up anime.

| Catalog | Source | Goes to | Added by | Sonarr type |
|---|---|---|---|---|
| Anime | AniList (anime-discovery.md) | Sonarr or Radarr | ARM and the id lists | `anime` |
| Series | TVmaze | Sonarr | the TVDB id TVmaze lists | `standard` |
| Movies | Wikidata | Radarr | the TMDB id Wikidata lists | |

## 1. Principles

The anime principles stand: predatarr only adds and monitors, never adds on a title match, and proposes by
default. A series TVmaze lists without a TVDB id waits as "not mapped yet"; picking a series by hand works
as for anime. Moving a title between catalogs is not possible: its catalog comes from its source.

Each source is asked only while an enabled rule wants its catalog, and a failing one costs only its catalog
(`partial`). Anime that TVmaze lists (genre `Anime`, or Japanese animation) and anime films on Wikidata
(wd:Q20650540) are dropped there: AniList has them, and one title must not be two candidates.

## 2. Candidates

One table, keyed by one number, because a decision, a mapping and the GUI's routes all hang off it. Anime keeps
its AniList id; a season of a series is `2^41 + show × 10000 + season` (yearly shows number seasons by the year), a film `2^46 + TMDB id`. A candidate is
one season of a series, like an AniList entry. A later season is a sequel: `library_only` then monitors it when
the series is in Sonarr and skips it otherwise.

## 3. Sources

Measured from a disposable container on 2026-11-01. Neither needs a key, so predatarr stores no third-party
secret, as before.

| Source | Request | Measured | Use |
|---|---|---|---|
| TVmaze | `GET https://api.tvmaze.com/schedule/full`, cached by them 24 h | 12 MB, 1.2 s, 6052 episodes to 2028; 334 season premieres, 121 of them new series | TVDB id on 57 %, language on 99 %, genres on 62 %, country on 71 % |
| Wikidata | `GET https://query.wikidata.org/sparql` | 3–7 s against their 60 s limit, with the order forced (below); 387 films for a year | TMDB id on all by construction, genres on 82 %, language on 90 %; `sitelinks` stands in for popularity |

TMDB would be the fuller film source, but needs an API key per install, which anime-discovery.md §3.3 rejected
for the same reason. Radarr's own `api.radarr.video` lists popular films, not upcoming ones, and is not a
public API. Wikidata lists fewer films than TMDB, mostly the ones with an article, which suits a rule asking
for what is worth adding.

Wikidata's images are not posters: of the 269 films listed for a year, none had a poster property and four
an image (measured 2026-11-03). A film's poster therefore comes from Radarr's own lookup
(`/movie/lookup?term=tmdb:<id>`, no key of ours), whose `poster` image names a file on `image.tmdb.org`. It is
asked for when the cover is first requested, not during a run, so only films somebody looks at cost a
lookup: one at a time through the first enabled Radarr, 342 px wide (`w342`), and the address is kept on the
candidate (a refresh keeps it). A film Radarr names no poster for, or no Radarr to ask, shows the empty
cover, and is not asked about again for an hour (two minutes after a failed lookup).

The film query must stay well under that limit, because a client gets 60 s of query time a minute: a query
that takes most of it, retried after a timeout, ends in a 429. Filtering on the date and then joining left the
optimizer to run the film joins on everything released in the window, and a year took 21–54 s or a 504 after
65 s. Splitting the window into quarters or `hint:rangeSafe` alone did not help (still 504). What does is
choosing the dated items with a TMDB id in a `WITH` block (1–2 s) and keeping that order with
`hint:optimizer "None"`. Two steps, ids and then `VALUES`, were as fast but are two requests.

A wait a 429 names of up to 5 minutes (30 s when it names none) is sat out, twice at most, because asking early
risks a ban; longer ones end the ask. Since runs are a day apart, a failed series or movie source is then asked
again every hour, alone: AniList and the mapping services are left out, no run is recorded, and the daily
schedule stays. The source's health decides this, so a restart keeps the retry.

Wikimedia's User-Agent policy asks for a contact, so set `PREDATARR_CONTACT`. Their 2026 limits give a compliant
client 200 requests a minute against 10 for an unidentified one; the page does not say whether the query service
counts.

## 4. Rules

`catalog` (`anime` by default, so older rules keep working) decides the destination and the vocabulary:

| | Anime | Series | Movies |
|---|---|---|---|
| Destination | Sonarr or Radarr | Sonarr | Radarr |
| `match.genres` | AniList's | TVmaze's | a fixed 18, reduced from Wikidata's thousands |
| `match.sources` | source material | show type (`Scripted`, `Reality`, …) | not used |
| `match.tags`, `match.formats` | yes | not used | not used |
| `match.languages` | names; unknown passes | same | same |
| `match.min_popularity` | AniList list entries | TVmaze weight, 0–100 | number of wikis |

## 5. Hosts

If your egress is firewalled, allow `api.tvmaze.com` and `static.tvmaze.com` (covers) for series, and
`query.wikidata.org` for movies, with `image.tmdb.org` for their posters. `PREDATARR_CONTACT` goes into the User-Agent to Wikidata, as for titles.
