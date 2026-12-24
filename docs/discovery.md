# Upcoming titles

predatarr can look for what is announced and add it before it is out: anime from AniList, series from TVmaze,
films from Wikidata.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/upcoming-dark.webp">
    <img src="screenshots/upcoming-light.webp" alt="The Upcoming page: announced anime with covers, start dates and what adding each one would do" width="100%">
  </picture>
</p>

## Rules

**Discover → Discovery** holds the rules. Each belongs to one catalog, picks titles by format, genre,
popularity, country and more, and sends them to one Sonarr or Radarr with the folder, quality profile and tags
you choose. A rule does one of two things:

- **Propose** (the default): matching titles wait on **Discover → Upcoming**, and you tick the ones to add.
- **Add**: they are added by themselves, within a limit per run and per day (*Settings* on the same page).

The preview shows what a rule would pick before you save it. Automatic checks are off until you switch them
on; **Check now** on the Upcoming page works either way.

A sequel of a series you have becomes "monitor the new season" instead of a new series. predatarr only adds
and monitors. It never deletes or unmonitors anything in Sonarr or Radarr.

## How titles are matched

An anime is mapped to its TheTVDB series or TMDB film by the ARM service and two public id lists, or by hand. A
film that only one list knows is proposed, never added by itself. Announced titles without a match wait
under *Waiting for a mapping* and are tried again.

## What it talks to

These services are free and need no key. If your network only lets known hosts out, allow these over https:

| Host | Used for |
|---|---|
| `graphql.anilist.co` | Upcoming anime |
| `arm.haglund.dev` | From AniList to TheTVDB and TMDB |
| `raw.githubusercontent.com` | Id lists (Kometa Anime-IDs, Fribb anime-lists) |
| `s4.anilist.co` | Covers, fetched by predatarr and not by your browser |
| `api.tvmaze.com`, `static.tvmaze.com` | Upcoming series and their covers, only with a series rule |
| `query.wikidata.org` | Upcoming films, only with a movies rule |
| `image.tmdb.org` | Film posters (found through your Radarr), fetched by predatarr too |

Specifications: [anime](specs/anime-discovery.md), [series and movies](specs/discovery-catalogs.md).
