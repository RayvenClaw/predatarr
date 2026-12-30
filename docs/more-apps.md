# Music, books and Whisparr

Beside [Radarr and Sonarr](radarr-sonarr.md), predatarr also works with

| App | What it looks after |
|---|---|
| Lidarr | Albums |
| Readarr, and forks that kept its API | Books |
| Chaptarr | Books, ebooks and audiobooks each by their own quality profile |
| Whisparr 2 | Scenes |
| Whisparr 3 | Movies and scenes |

It reads their library, shows what is missing or below the cutoff of the quality profile, and has them search for it
within your limits. It never deletes a file.

## Set it up

1. **Instances → Add instance**: choose the app, and give its address and API key (*Settings → General* there). Whisparr 2
   and 3 are two choices, as they are two different apps.
2. **Targets → New target**: these apps do not say which language a file has, so for music and books only the quality
   counts, whatever the target says about languages. To make one just for them, remove its alternative: it then
   reads *Any language*.
3. Assign the target on the instance's **Assignments** tab. The hunt begins with it.

An album counts as missing until all of its tracks are there, as Lidarr itself sees it.

## What works

| | Lidarr | Readarr, Chaptarr | Whisparr |
|---|---|---|---|
| Missing and below the cutoff, with limits, quiet hours and retries | yes | yes | yes |
| Search again when something comes out | yes | yes | yes |
| Hunt a whole artist, author or site | each album | each book | by year (Whisparr 2) |
| Check for releases, and take one | yes | yes | yes |
| Audio and subtitle languages | no | no | yes |
| Library, notifications, webhook | yes | yes | yes |
| Failed and stalled downloads | yes | yes | yes |
| Import of better downloads | no | no | yes |
| Indexers of predatarr | yes | yes | yes |

Language titles, the release filter, language formats, the delay profile, Bazarr and *Upcoming* are for Radarr and Sonarr
only.

## Indexers

An indexer linked to one of these apps gives it its own categories: the 3000s for Lidarr, the 7000s, 3030
(audiobooks) and 8010 for books, the 6000s for Whisparr. You can choose others on the link. An indexer that has none
of them is not put into the app.

Lidarr and Readarr can ask for artist and album, or author and title. An indexer that does not know such searches is
asked by text.

How it is built: [specification](specs/more-apps.md).
