# Language titles

Radarr and Sonarr search and read releases by one title, usually the English one. A release named by the German
title is then not found, or not recognised. For indexers that go [through predatarr](indexers.md), it fixes
both:

- **It searches by the other titles too.** A search by id also sends a few text searches with the item's titles
  in your languages, umlauts written both ways. They count against the indexer's limits and stop when it is
  nearly out.
- **It renames what comes back.** `Postkarten.an.niemanden.2015.German.DL.2160p…` reaches Radarr as
  `Postcards.to.Nobody.2015.German.DL.2160p…`. The rest of the name stays as it was, and so does a title that
  merely starts like another. Two items with the same title are told apart by the year.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/request-dark.webp">
    <img src="screenshots/request-light.webp" alt="The request log showing releases that were renamed from their German title" width="100%">
  </picture>
</p>

## Switch it on

**Instances → the instance → Settings → Language titles.** Pick the languages, the best one first. Renaming
starts at *Only record what would change*: look at **Indexing → Language titles** for a while, then choose
*Rename to the \*arr's title*. On that page you can also block a wrong title and add your own.

## Where the titles come from

| Source | What it needs | What it sends |
|---|---|---|
| Radarr and Sonarr themselves | nothing, read with every sync | nothing |
| The IMDb dataset `title.akas`, once a week | `datasets.imdbws.com`, about 0.5 GB, read and not stored | nothing about your library |
| Wikidata, off by default | `query.wikidata.org` | the public ids of the few items nothing else resolved |
| Your own titles and blocks | the Language titles page | nothing |

The IMDb dataset may be used for personal, non-commercial purposes only. predatarr keeps just the titles of
your library in the languages you picked. If you switch Wikidata on, set `PREDATARR_CONTACT` to an address or
URL: Wikimedia asks for one ([configuration](configuration.md)).

The rules in full: [specs/language-titles.md](specs/language-titles.md).
