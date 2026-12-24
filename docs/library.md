# The library

Every movie and series of every Radarr and Sonarr you connected, in one place.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/library-dark.webp">
    <img src="screenshots/library-light.webp" alt="The library: a grid of posters with search, filters and sorting" width="100%">
  </picture>
</p>

**Media → Library** can be searched by any title a release may carry, the German one for example, and filtered
by type, instance, files, status and genre. The filters are part of the address, so a view can be
bookmarked. **Ctrl+K** finds a title from any page.

## A title's page

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/title-dark.webp">
    <img src="screenshots/title-light.webp" alt="A movie's page: poster and facts, its file with quality, audio and subtitles, and the target it is judged by" width="100%">
  </picture>
</p>

It shows the file, or every season and episode, with quality, codecs, audio and subtitles, and which
[target](targets.md) judges it. From here you can hunt the movie, the series or one season, or search its
releases by hand. For a series the page also says:

- which episodes **differ from the rest of their season** in quality, release group or audio languages;
- which **languages were released** at all, as far as predatarr has seen, and you can overrule that
  ([more](hunting.md#languages-nobody-released)).

## Add a title

**Discover → Add a title** searches movies and series by name, with posters, through the metadata of your own
Radarr and Sonarr. Pick one, choose the instance, folder and quality profile, and add it, with a search right
away if you like. For titles that are only announced, see [Upcoming titles](discovery.md).

## Film series

**Discover → Film series** lists the film series you have a part of and that lack another. A missing part is
added with the folder, profile and tags of the parts beside it, so the same target judges it.

## Storage

**Media → Storage** says what fills your disks: the largest titles, and the space by quality, target and
instance. It compares each title's size per hour of video with others of the same quality, so the ones that
are far larger than they need to be stand out. It changes nothing.

Specifications: [library browser](specs/library-browser.md), [adding titles](specs/add-titles.md),
[film series](specs/film-series.md), [storage](specs/storage.md).
