predatarr can look for what is announced and add it before it is out: anime from AniList, series from TVmaze, films from Wikidata.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/upcoming-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/upcoming-light.webp" alt="The Upcoming page: announced anime with covers, start dates and what adding each one would do" width="100%">
</picture>

## Make a rule

**Discover → Discovery.** A rule belongs to one catalog, picks titles by format, genre, popularity, country and more, and sends them to one Sonarr or Radarr with the folder, profile and tags you choose. The preview shows what it would pick.

| A rule can | What happens |
|---|---|
| **Propose** (default) | Titles wait on **Discover → Upcoming**, and you tick the ones to add |
| **Add** | They are added by themselves, within a limit per run and per day |

Automatic checks are off until you switch them on. **Check now** on the Upcoming page works either way.

A sequel of a series you have becomes "monitor the new season" instead of a new series. predatarr never deletes or unmonitors anything.

Announced anime without a known TheTVDB or TMDB entry wait under *Waiting for a mapping* and are tried again. You can also map one by hand.

## If your network only lets known hosts out

Allow these over https. None needs a key.

| Host | Used for |
|---|---|
| `graphql.anilist.co`, `s4.anilist.co` | Anime and their covers |
| `arm.haglund.dev`, `raw.githubusercontent.com` | Matching anime to TheTVDB and TMDB |
| `api.tvmaze.com`, `static.tvmaze.com` | Series and their covers |
| `query.wikidata.org` | Films |
| `image.tmdb.org` | Film posters |
