Radarr and Sonarr know a film by one title, usually the English one. A release named by its German title is not found, or not recognised. For indexers that go [through predatarr](https://github.com/RayvenClaw/predatarr/wiki/Indexers), it fixes both.

- **It searches by the other titles too**, umlauts written both ways.
- **It renames what comes back.** `Postkarten.an.niemanden.2015.German.DL.2160p…` reaches Radarr as `Postcards.to.Nobody.2015.German.DL.2160p…`. The rest of the name stays as it was.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/request-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/request-light.webp" alt="The request log showing releases that were renamed from their German title" width="100%">
</picture>

## Switch it on

1. **Instances → the instance → Settings → Language titles.** Pick the languages, the best one first.
2. Leave *Releases named by a title in these languages* at **Only record what would change**.
3. After a few days, look at **Indexing → Language titles**. Block a title that is wrong, or add your own.
4. Switch to **Rename to the \*arr's title**.

The extra searches count against your indexers' limits, and stop when one is nearly out. *Extra searches per search* sets how many, from 0 to 6.

## Where the titles come from

| Source | What it sends |
|---|---|
| Radarr and Sonarr | Nothing |
| The IMDb dataset, a weekly download of about 0.5 GB that is read and not stored | Nothing about your library |
| Wikidata, off by default | The public ids of titles nothing else resolved |
| Your own titles | Nothing |

The IMDb dataset may be used for personal, non-commercial purposes only. For Wikidata, set [`PREDATARR_CONTACT`](https://github.com/RayvenClaw/predatarr/wiki/Configuration), because Wikimedia asks for a contact.
