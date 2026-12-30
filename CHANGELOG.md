# Changelog

All notable changes are listed here, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions are the release tags
(`vMAJOR.MINOR.PATCH`). What came before this file is in the commit history.

## [Unreleased]

## [7.1.0] - 2026-12-30

### Added

- **Lidarr, Readarr, Chaptarr and Whisparr (2 and 3)** beside Radarr and Sonarr. predatarr reads their library, shows
  what is missing or below the quality profile, and has them search for it with the same limits, schedule and retries. The
  indexers, their cache and limits, the webhook, the download queue (failed and stalled downloads), the library, the
  notifications and the Android app work with them too. What goes by languages and release names stays with Radarr and
  Sonarr ([docs](docs/more-apps.md), [spec](docs/specs/more-apps.md)).
- A target may ask for no language: files in any language meet it, and only the quality is judged.
- Adding an app under the wrong type is refused with a message that says so.
- Searches follow release dates. When an episode airs or a movie gets its digital or physical release, the wait of an
  earlier search ends: the item is searched 6 hours later and, while it is missing, every 2 hours for a day. Until now an
  empty search shortly before could keep it waiting for weeks. On by default, under Settings, Hunting, Retries
  ([docs](docs/hunting.md#when-something-comes-out)).
- **Check for new versions**: predatarr can ask GitHub once a day whether a newer version is out, and then shows an arrow
  beside its name. Off by default; switch it on under Settings, System, Updates. It never updates itself
  ([docs](docs/upgrading.md#hear-of-new-versions)).
- **What's new**: a window with what changed, which opens once after an update and needs no internet. In the Android app it
  is under *Settings → Updates* ([spec](docs/specs/updates.md)).

### Fixed

- An episode that aired counted as unreleased until the next full sync, up to a day later. It is missing, and searched, from
  the next hunt cycle on. A movie whose release date passes is read again at once.
- A decision that Radarr or Sonarr cannot take at the moment, because it is busy, restarting or not answering, is tried
  again instead of failing: imports and removals from *Downloads* and titles approved under *Upcoming*, up to ten times
  within about three hours. The next one waits until the *arr answers again, an import that takes long is followed until it is
  done, and nothing is sent twice when only the answer got lost ([spec](docs/specs/queue-automation.md)).
- Approved imports and removals past *Actions per scan* run half a minute later, not at the next hunt cycle.

## [7.0.0] - 2026-12-29

### Added

- A notification that could not be sent, because the network, the receiver or a VPN was away, is sent again up to four
  times within about two and a half hours. Until now it was lost, often the one that told of the outage
  ([spec](docs/specs/notifications.md)).
- **Take this release**: when *Check for releases* finds one that fixes the item and that Radarr or Sonarr accepts, one
  press downloads it, without another search. In the browser and in the Android app
  ([docs](docs/hunting.md#is-a-fix-out-there)).
- A notification for good news: items that a hunt or Bazarr brought up to their target. Choose it per channel under
  Settings, Connections ([spec](docs/specs/notifications.md)).

### Changed

- Faster on large libraries. With 200,000 items, planning a hunt cycle takes 1.1 s instead of 4.5 s, and judging a new
  import 0.18 s instead of 0.5 s ([SPEC §7.7](docs/SPEC.md)). Large reads of the database no longer wait for one another.
- The manual search reads the languages and the group of a release as Radarr and Sonarr do. `GER`, `PL` or `ITA.ENG`
  now count as languages, and `VFF` is found under French too. Compared with 5,882 recorded answers of both apps,
  languages agree in 99 % instead of 92 %, groups in 95 % instead of 90 %
  ([spec §8.7](docs/specs/indexer-proxy.md)).

### Fixed

- With more than 20 finished downloads waiting in Radarr's or Sonarr's queue, those after the twentieth were never
  judged while the first ones stayed. They now take turns ([spec §5](docs/specs/queue-automation.md)).
- Automatic imports and removals could exceed *Automatic actions per day* when more were approved than one scan runs.
- A failed download that Radarr or Sonarr replaced at once counted as a failed attempt, and the new download was not
  followed ([spec §5.4](docs/SPEC.md)).
- A Bazarr that stopped answering while it looked for a subtitle counted as one that found none, which used up an
  attempt ([spec](docs/specs/bazarr.md)).
- In the Android app, *Start it again* and *Try again* in the player left most buttons of the app greyed out until it was
  restarted, and a restarted stream began at the start of the film.
- Text, buttons and lines that did not line up, in the browser and in the Android app: tables start where their card's
  title does, buttons are level with the titles and rows they belong to, an activity's time stays beside its instance on
  a phone, and in the app all pages have the same margins and dividers start where the words do.

### Removed

- **Streaming from Usenet.** Nothing plays, opens or shows files straight from Usenet any more, in the browser, in the
  Android app or through the API: several indexers forbid it. Releases, their videos, pictures and other files can still
  be downloaded, and what was downloaded to the server can be watched ([docs](docs/player.md)). What this changes:
  - The play button of the manual search is now **Download to this server**. The release appears in the NZB library and
    can be watched once it is there. *Play your own NZB* is now *Add your own NZB*.
  - A saved NZB that is not on the server has a **Download** button instead of **Watch**. Viewers see only what can be
    watched.
  - Gone: *Try another copy*, *Save NZB* in the player, the *Playable only* filter, and the guide to connections per
    stream.
  - API: `POST /stream`, `POST /stream/nzb`, `POST /stream/{id}/another`, `POST /stream/{id}/save`,
    `POST /kept-nzbs/{key}/stream` and `GET /usenet/guide` are gone. `POST /nzb-library` and `POST /nzb-library/own` add
    an entry. `POST /nzb-library/{id}/stream` answers 409 `not_downloaded` unless the release is on the server.
- *Identify as Sonarr* on an indexer (in the Android app *Call itself Sonarr*). predatarr names itself to every indexer
  now, so one that lets only Sonarr in will refuse it. A backup that holds the setting can still be restored
  ([spec §9.1](docs/specs/indexer-proxy.md)).

## [6.7.0] - 2026-12-28

### Added

- The Android app shows only what you want to see: hide parts of its home page, such as *Continue watching*, hide pages
  you do not use, such as *Moments*, and choose the page it opens with ([docs](docs/android.md#show-only-what-you-use)).

### Fixed

- In the Android app, *Search the library* and *Latest in the library* on the home page opened the NZB library or the
  moments if that tab was open last.
- Films with DTS sound could play with silent stretches where the browser needs the sound converted, because the server
  lacked two tables of the format. It has them now ([spec §26](docs/specs/streaming.md)).

## [6.6.0] - 2026-12-28

The server is the same as in 6.5.1. What is new is in the Android app.

### Added

- The Android app has every page of the web interface now: the NZB library with moments and storage, targets, discovery
  rules, film series, indexers with their statistics and request log, the release filter, language titles, all settings
  of an instance, connections, users and keys, backups, the system and the logs. Adding a passkey, Google Cast and
  signing in as a viewer still need the browser ([docs](docs/android.md)).
- The Android app has a player of its own, with audio tracks, subtitles, chapters, moments, shaders and a picture in the
  corner of the screen.

## [6.5.1] - 2026-12-28

The same as 6.5.0, whose container image was never published: one of its checks needed more free disk than GitHub gives
it. The image of this version has everything listed under 6.5.0.

## [6.5.0] - 2026-12-28

### Added

- An app for Android 10 and newer, as an APK with every release from this one on. It connects to your own predatarr and
  shows what falls short and why, approves or dismisses downloads, browses the library, adds titles and searches the
  indexers. Notifications come without Google ([docs](docs/android.md)).

### Fixed

- A search Radarr or Sonarr did not finish, because it failed or they were restarted, counted as one that found
  nothing, so its titles waited twice as long for the next one each time. They now wait the normal time
  ([spec §5.4](docs/SPEC.md)).
- After **Find a replacement** gave a saved NZB another release, the entry still said it was on this server,
  though the copy was of the old release. The old copy is now deleted and the new release downloaded in its place
  ([spec](docs/specs/nzb-library.md)).
- For a download with several episodes in one file, Downloads listed the same reasons once per episode, such as
  "audio language, quality, audio language, quality".

## [6.4.0] - 2026-12-27

### Added

- Quiet hours and the snapshot schedule take a time zone, such as Europe/Berlin, and keep their hours when the
  clocks change. Until now they had a fixed offset from UTC and were an hour off for half the year. A saved offset
  stays as it is until you pick a time zone ([docs](docs/hunting.md#quiet-hours)).
- The backup VPN also takes over when the first one's server still answers but has no internet behind it. To tell,
  predatarr opens an empty connection to `1.1.1.1` and `9.9.9.9` through the VPN, only after a connection through it
  failed, and only for a VPN with a backup or one that is a backup ([spec §7.11](docs/SPEC.md)).
- What MULTi means can be set per indexer (Indexers → Edit), such as the original language and French. Radarr and
  Sonarr took a MULTi release for the original language alone; now they read the languages set, so it scores,
  passes the release filter and counts as a fix ([docs](docs/indexers.md#what-multi-means),
  [spec §5.13](docs/specs/indexer-proxy.md)).

### Fixed

- For a series the scene numbers otherwise than TVDB, the check for languages nobody released took the
  scene's season for Sonarr's. It could stop hunting a season nobody had searched, and miss a dub that came
  out. What it learned about those series is forgotten once and learned again; your own marks stay
  ([spec §3](docs/specs/dub-availability.md)).
- The release filter and that check looked up the episode of such a release by the wrong number, so they were
  often unsure of its language, or took it from another episode's title
  ([spec §6.5](docs/specs/release-filter.md)).
- A new release of such a series set back the waiting time of the wrong episode.

## [6.3.0] - 2026-12-26

### Added

- The release filter removes releases whose size Radarr or Sonarr would refuse (their limits per quality and
  minute, and their largest size) and those a release profile refuses by its required or ignored words. The
  report counts both, and the tester shows the sizes taken and what each release profile says. They apply to
  every instance whose filter already runs, from its next library sync
  ([spec §4.4, §4.5](docs/specs/release-filter.md)).
- A WireGuard or OpenVPN connection can have a backup VPN, of either kind, that takes over while the first does
  not answer and hands back once it does. With both down, still nothing goes out directly
  ([spec §7.11](docs/SPEC.md)).
- The release filter can judge an RSS release that surely names one library item by that item's profile, and a
  movie's by its file, instead of by every profile in use. It needs language titles. At first it only records
  what that would remove as well ([spec §3.1](docs/specs/release-filter.md)).

### Changed

- The NZB library works like a file browser. Folders and NZBs share one list; several are picked with Ctrl, Shift or
  their checkboxes and are then moved, dragged, cut and pasted, or deleted together. There is a right-click menu, keys
  such as F2 and Delete, a top level to go up to, and Undo after a move. The folder tree stays in view beside a long
  list ([docs](docs/player.md#the-nzb-library)).

### Fixed

- The folders inside a folder of the NZB library were drawn as picture tiles with a magnifier for a pointer.
- For a series the scene numbers otherwise than TVDB, the release filter compared the releases of a search
  with the file of another episode and could remove a wanted one. It now knows the numbers Sonarr searches
  each episode by. Every Sonarr is synced in full once after the update to read them
  ([spec §3.1](docs/specs/release-filter.md)).
- The release filter removed every PROPER and REPACK for a file that already meets its cutoff, although Radarr
  and Sonarr still take one of the file's own quality. It keeps them now, unless "Propers and Repacks" is
  "Do not Prefer" ([spec §4.3](docs/specs/release-filter.md)).

## [6.2.0] - 2026-12-26

### Changed

- The Unraid template moved to [RayvenClaw/unraid-ca](https://github.com/RayvenClaw/unraid-ca), with the
  templates of other apps.
- The release filter reads names by Radarr's and Sonarr's own rules instead of a small table of markers,
  and counts as sure only what the version in use and every later one read alike. Fewer releases stay
  unsure: of the names recorded for its tests it knows the quality of 93 % (82 % before), the release group
  of 96 % (76 %) and for movies the languages of 99 % (90 %). The reasons it gives for the rest have new
  names ([spec §5](docs/specs/release-filter.md)).
- The release filter and the dub check know the languages of anime releases with an absolute episode
  number (`[Group] Name - 05 [German]`), unless the title of one of the series' episodes names the same
  language ([spec §6.5](docs/specs/release-filter.md)).

### Fixed

- The release filter was sure of a wrong quality for some names and could remove releases Radarr or Sonarr
  would have taken, among them `BDLight`, `HDTVRip`, Blu-rays with `XviD` in the name and German discs.
- An anime episode named `[Group] Name S2 - 05` is read as that episode, no longer as the whole second
  season. The refusal of grabs that are no upgrade judged it as a season pack.
- A video in a damaged compressed archive ends at the damage with an error wherever it is read from. Read on
  behind it, it could return made-up data.
- Posters and backdrops show for a Radarr or Sonarr that is opened under a URL base (`/radarr`); there were
  none at all. With Radarr 7 a cover follows a change of its image again.
- A download that waited its turn or was paused for longer than a day is no longer taken for a stalled one
  the moment it starts. With automatic removal it was removed and blocklisted while it looked for its first
  peers. Only time in which its client works on it counts now
  ([spec §5](docs/specs/queue-automation.md)).
- Asking for a rescan of a whole season, or a series whose files Sonarr never analysed, sends one rescan of
  the series instead of one per episode, a cycle apart, which kept the disk and the hunt busy for hours.
- A season with more episodes to upgrade than "Upgrades per day" allows is searched episode by episode. As
  one search it never fitted the limit and was never searched at all.
- External subtitles that Radarr or Sonarr could not list for a moment stay as last known, instead of making
  files that have them count as lacking them until the next sync.
- External subtitles of a Sonarr that runs on Windows are found.
- A sync of a Sonarr whose target looks for external subtitles no longer writes every episode again and has
  the release filter read the whole library after it.
- A search for an episode by the show's title names the episode to an indexer without TV search, which
  answered with the newest episodes of the show; also in the manual search. A daily show is searched by its
  date there ([spec §5.6](docs/specs/indexer-proxy.md)).
- An indexer that offers its searches without listing what they take, as Newznab's documentation shows it, is
  searched; only its feed was read.
- Radarr and Sonarr can be reached under a URL base that contains the word "file" or "editor".

## [6.1.1] - 2026-12-25

The same program as 6.1.0, built again.

## [6.1.0] - 2026-12-25

### Added

- A template for Unraid's Community Apps ([guide](docs/unraid.md)).

### Changed

- Encrypted connections use a key exchange that later quantum computers cannot undo wherever the other
  side offers it too (TLS 1.3 with X25519MLKEM768). The cryptography now comes from `aws-lc-rs` in
  place of `ring`, which only the WireGuard library still uses; stored secrets, certificates and
  passkeys stay valid.

## [6.0.0] - 2026-12-25

### Added

- An indexer that only lets Sonarr in can be told predatarr is Sonarr (Indexers → Edit → Identify as
  Sonarr, off by default) ([spec §9.1](docs/specs/indexer-proxy.md)).
- A series' page in the Library points out episodes that differ from the rest of their season in
  quality, release group or audio languages ([spec §3a](docs/specs/library-browser.md)).
- Film series (Discover → Film series): the parts missing from the film series in your library, each
  added with the folder, profile and tags of the parts you have ([spec](docs/specs/film-series.md)).
- Moments: save a spot in a video with a note from the player. Saved spots are pins on the seek bar and
  listed under Media → Moments, from where one press plays the video from there
  ([spec](docs/specs/moments.md)).
- Storage (Media → Storage): what fills the disks, by title, quality, target and instance, the size per
  hour of video, and which titles are far larger than others of their quality
  ([spec](docs/specs/storage.md)).
- A title's page in the Library hunts it (a movie, a series or one season), searches its releases and
  names the target that judges it ([spec](docs/specs/library-browser.md)).
- Check a Usenet release's audio before it is downloaded (an instance's settings → Release filter, off
  by default): the start of the video is read from your Usenet providers, and a release whose tracks
  surely lack the language its item wants is refused, unless its quality is an upgrade
  ([spec §5.8.1](docs/specs/indexer-proxy.md)).
- Downloads: a finished episode Sonarr holds back because the release's name numbers it differently is
  proposed for import with both numbers shown, and the numbering can be remembered for the series
  ([spec §12](docs/specs/queue-automation.md)).
- Findings: filter by why an item is blocked, with the count of each reason (More filters → Blocked).
- Upgrades are hunted by chance of success: past searches of the season, the series and titles with the
  same target and original language decide the order, and upgrades that rarely work out share 20 % of a
  day's searches ([spec §5.2.1](docs/SPEC.md); Instance → Settings, `hunt_by_chance` and
  `long_shot_share`). On by default, once 200 searches and 5 fixes are on record.
- Why stuck: every open finding under the one reason it is still open, by movie and series, with the one
  action that helps ([spec §7.12.1](docs/SPEC.md)).
- The language of audio without a language tag can be set once for a movie, a series or a season
  ([spec §4.4.1](docs/SPEC.md)).
- The target editor says what saving changes: which items newly need fixing, which no longer do, and
  what one round of searches over them costs.
- Saved views in Findings, pinned to the sidebar or the dashboard ([spec §9.2.1](docs/SPEC.md)).
- Viewers: users who can watch the NZB library and nothing else ([spec §8.1.2](docs/SPEC.md)).
- Target presets: export one target or all as a small file with no id, instance or key, and import one
  (Targets). A name that is taken is saved under a free one; nothing is assigned
  ([spec](docs/specs/target-presets.md)).
- Media servers: Jellyfin, Emby and Plex are told to look at a title again after an import of a hunt
  replaced its file (Settings → Connections), found by TMDB, TVDB or IMDb id
  ([spec](docs/specs/media-servers.md)).
- "Files meeting their target" on History: the share of files that meet their target over time, per
  instance and target, with marks where a target changed or a new version took over
  ([spec](docs/specs/compliance-trend.md)). Per target it starts at this version.
- Add a title: search a movie or series by name through Radarr's and Sonarr's own metadata, with
  posters and facts, add it to the instance you choose and start a search, without opening either
  ([spec](docs/specs/add-titles.md)).
- The Settings overview: every group and card in one place, a finder that knows other names for
  each setting ("2fa", "wireguard") and leads to the settings of other pages, and the cards in
  Go to. The Database group moved into Data and backups.
- A picture of the moment under the pointer on the watch page's seek bar, made in the browser from
  one keyframe ([spec §44](docs/specs/streaming.md)).
- Passkeys (WebAuthn): add your device under Settings → Account and sign in with its fingerprint,
  face or PIN instead of the password ([spec §8.1](docs/SPEC.md)). Needs predatarr opened under a
  name, not an IP address.
- An optional end date for the paid account of an indexer or Usenet provider, with a reminder 14
  and 3 days before it and once it has passed ([spec](docs/specs/notifications.md)).
- "What each indexer alone brought" on the indexer statistics: the releases Radarr and Sonarr
  downloaded per indexer, and how many of them another indexer offered too
  ([spec §8.3.1](docs/specs/indexer-proxy.md)).
- Picture shaders on the watch page, off by default: Anime4K (modes A, B, C, a light A and line
  effects), AMD FSR 1.0 and CAS sharpening, and debanding, run on the viewer's GPU with WebGL2
  ([spec §41](docs/specs/streaming.md)).
- A copy of the database before an upgrade changes its schema, and `predatarr restore`.
- `GET /api/v1/ready`, a system status with background jobs, free disk space, a weekly database check
  and one list of what is wrong (also on the Dashboard and in the AI API).
- Downloadable logs, warnings kept across restarts and a log level that changes without a restart.
- User management (Settings and `predatarr user list|rename|delete`), API key expiry and read-only
  keys, and a device and address for each session.
- A renewed TLS certificate is loaded without a restart; `predatarr rekey` and
  `PREDATARR_SECRET_KEY_PREVIOUS` replace the secret key.
- The release version and commit are built in and shown; the image is built for amd64
  with an SBOM and provenance; `compose.deploy.yaml` takes `PREDATARR_IMAGE`.
- User documentation in [docs/](docs/), a page for each topic, with pictures.

### Changed

- Releases are tested, built and published by GitHub Actions: the image is `ghcr.io/<owner>/<repository>`, and
  nothing has to be set up for it. The variables `REGISTRY`, `IMAGE_NAME` and `REGISTRY_USER` and the secret
  `REGISTRY_TOKEN` of the repository send it elsewhere ([development](docs/development.md#releases)).
- The image carries the license texts of everything in it (`/licenses`, and Settings → Status → License).
- Older scheduled snapshots and older copies made before an upgrade no longer hold the NZBs kept from
  manual searches, usually most of the file; the newest of each keeps everything
  ([backups](docs/backups.md)).
- History's Indexers table and the upgrade loops name the real indexer of a grab instead of the shared
  predatarr entry, for past grabs too where the download is on record.
- Streaming starts, seeks and fills its buffer much faster, and downloads each article once instead of
  up to twice: the volumes of a RAR release are read at once, a segment's articles are asked for
  together, the next segments are fetched ahead, one slow connection no longer holds up the film, and
  the player starts once instead of three times ([spec §45](docs/specs/streaming.md)).
- On a phone: the phone layout also when it lies on its side (it had the desktop's sidebar over a
  third of the screen); Findings and the download queue scroll with the page instead of in a box
  inside it; a long form opens without the keyboard over it; "Skip intro" no longer covers the
  player's Audio button; user names and hosts are not capitalised ([spec §9.3](docs/SPEC.md)).
- Search all NZBs uses most of a wide screen. Its gallery shows one tile per NZB, opens all
  pictures of the upload together, and keeps its frame and buttons the same size for every picture.
- `predatarr serve` refuses to start twice on one data directory.
- A release run takes about half as long: the image is built and smoke-tested while the Rust and
  web gates run, the Rust build cache stays below its limit between runs, and tests copy one
  migrated database instead of migrating their own.

### Security

- Restoring a configuration file no longer changes the server, port or user name of a Usenet provider
  that exists here: a changed file could send its stored password to another server
  ([spec](docs/specs/config-transfer.md)).
- A picture posted in a release can no longer make predatarr allocate gigabytes by claiming a huge canvas
  (GIF) or carrying a colour profile that inflates without end (PNG).
- Image subtitles that draw the same large picture thousands of times can no longer keep the server busy
  for minutes ([spec §25](docs/specs/streaming.md)).
- A media server's answer is cut off at 8 MiB as it arrives, not after it was read whole.
- Streams and their cast links end when the API key they were started with is revoked, or the user is
  deleted, renamed, given another role or a new password, turns two-factor on or has a session revoked.
  Signing out leaves them running ([spec §27](docs/specs/streaming.md)).
- Behind an identity proxy, deleting or renaming a viewer no longer makes that person an admin
  ([spec §8.1.2](docs/SPEC.md)).
- Subtitles, book contents and sound tracks built to be slow to read can no longer keep the server busy for
  minutes: tags without an end, thousands of field names, endless chapter lists, or millions of tiny sound frames.
- At most 200 client keys, as many as a configuration restore takes.
- A user name may be an e-mail address and up to 256 characters long, so a person an identity proxy names by address can be made a
  viewer; before, they could only be an admin ([spec §8.1.2](docs/SPEC.md)).

### Fixed

- `compose.deploy.yaml` passes every variable in `.env` on to predatarr. Until now a new secret key could
  not be brought in as [described](docs/backups.md#changing-the-secret-key), because the previous key never
  arrived.
- The command in [Upgrading](docs/upgrading.md#roll-back) that archives the data volume finds the volume of a
  Compose install. It used to archive a new, empty one.
- The log follows its end again. On a phone it stopped by itself as soon as the page opened, on a desktop
  after the first line longer than its row; "Kept across restarts" did not open at its newest line.
- No column is cut between a tablet and a wide screen: Findings gives up its last columns one by one and
  the download queue becomes cards where they hid what did not fit, a title's page puts its details under
  the episodes in a smaller window, and the NZB library keeps room for the names. "Last searched" shows
  "14 minutes ago" whole at every width.
- A search's page in the request log keeps the column that says why a release was left out in view. On a
  laptop, long release names pushed it past the edge of its card.
- Fields side by side stand on one line whatever their labels, and the target editor's have one width: its
  second column was so narrow on a wide screen that the choices in it were cut.
- "What uses the space" (Settings → Data and backups) shares its width between its columns. The last one ran
  a word or two to a line, and on a phone the table stuck out of its card.
- A name without a space breaks across lines on every screen, not on a phone alone. It made the dashboard, an
  instance's page and a title's page wider than their window.
- Why stuck follows a hunt, an action and a sync at once, instead of showing old reasons until it was opened
  again.
- A dialog opens with the cursor in its first field, and the second step of two-factor sign-in in the code's.
  The arrow keys in the search of "Search all NZBs" move its cursor, not the picture shown.
- Add a title: Back and Forward bring the search back into the box with its results, and an instance without
  a root folder or quality profile says so instead of "Loading…".
- The audit log names what was done to the NZB library in words, and one of a thing is singular everywhere.
- Tick boxes and radio buttons have one size. A Windows contrast theme shows which tab and page is open.
- Voice control finds "Run now", "Try again", "Hunt now", "Allow again" and "Use this" by the words on them.
- Adding or renaming a user takes the whole name: the field stopped at 64 characters, though names may
  have 256. The dialog has a ✕ and asks before typed input is lost.
- The rows of a manual search no longer show through the table's headings while it scrolls, and the
  table no longer moves when the first release is chosen.
- The NZB library keeps Watch, Download and More in view on a tablet and in a small window; they stood
  outside the table's box.
- Things that belong on one line stand on one line: the text of a table row and its buttons, the
  headings of Findings, tags beside a card's title, the ✕ of a dialog and its title, links beside text
  on a phone, the counts of the dashboard. The request log no longer cuts "All instances", and Export
  stands at the same place in every target.
- The watch page's sentences are no longer set in the typeface for code.
- On a phone no page can be zoomed out past the screen's edge any more: a release name, path or tag
  without a space, or a long name in a dropdown, made its page wider than the phone. Film series did
  it with any name.
- A download whose release no kept search answer names no longer has every kept answer read again each
  minute for ten minutes, which kept a slow disk busy.
- A stream no longer gets stuck where articles are missing at the start of a segment: it goes on at the next
  picture that is there ([spec §8.2](docs/specs/streaming.md)).
- Looking up which other indexers had a downloaded release no longer reads every kept release name into
  memory, which took one to two seconds per download on a busy install.
- A release whose pictures could not be loaded is logged once, not twice.
- Movie searches no longer send Radarr releases of another film: the release's year and season marker now
  count before the id an indexer attaches, and discs of extras are left out
  ([spec §5.7](docs/specs/indexer-proxy.md)).
- A grab for a film is refused when Radarr's own lookup says the release is another film of the same year that
  the indexer gave this one's id ([spec §5.7.1](docs/specs/indexer-proxy.md)).
- A release under a later season's title from IMDb or Wikidata ("Star Voyage II - 04") is no longer renamed to
  the series' own title without its season, which made it an episode of season one.
- Finished downloads named by a known title with the year one off, a part's number inside, or a stray
  letter in front are imported instead of removed as unimportable.
- The release group behind a repost ("-GRP-xpost") is read as GRP, not xpost, so a group left out after an
  upgrade loop is the right one.
