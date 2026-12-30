# Download-queue automation

Status: implemented. Companion to [SPEC.md](../SPEC.md); section numbers below are
referenced from the code.

## 1. Goal

Radarr and Sonarr sometimes leave a finished download in their queue ("Manual Import
required", "Not an upgrade for existing file(s)", unmatched episode …) and sometimes keep
dead ones (failed, stalled). predatarr, per instance:

1. **imports** such a download, but only when it can verify the file is *better* than the one
   the item has now (§4);
2. **removes** stale downloads: failed, stalled, and (opt-in) finished ones that cannot be
   imported and are provably not better.

Not goals: choosing or grabbing releases (searches stay in the hunt engine), touching
anything outside the *arr queue, and deleting library files, series or movies.

## 2. Safety

- Off by default (`queue_mode = off`). `propose` lists what it would do and waits for a
  person; `auto` acts by itself, at most `queue_daily_actions` times per 24 h, then falls back
  to proposing.
- Each kind of action can be decided its own way (`queue_mode_<kind>`, §3.1): for example
  failed and no-upgrade downloads removed by themselves while imports wait for a person.
  `queue_mode = off` still stops every kind.
- The *arr client guard (`src/arr/client.rs`) admits exactly two new requests and refuses the
  rest as before:
  - `DELETE /api/v3/queue/{id}` with only `removeFromClient`, `blocklist`, `skipRedownload`
    and `changeCategory`. This removes a queue entry (and, if asked, the download client's
    copy). It cannot name a library file, `/bulk` or `deleteFiles`.
  - the `ManualImport` command, only with `importMode` auto/move/copy and files that each
    carry a `downloadId` and a path without `..`.
- predatarr never sends `deleteFiles`. An import replaces the item's current file the way any
  upgrade does: **the *arr** moves the old file to its recycle bin or deletes it, per its own
  media-management setting. That is inherent to importing a better file and is shown in the
  approval dialog.
- Removal sends `skipRedownload=true`: replacements come from predatarr's own capped hunts,
  not from an uncounted *arr search.
- Every action is judged again immediately before it runs (§5.5). Imports refetch the touched
  movie/series first and confirm afterwards that the library file really changed.
- Paths for an import are taken from the *arr's own listing of that download in the same
  scan, never from stored data or user input.

## 3. Settings (per instance, `InstanceSettings`)

| Key | Default | Meaning |
|---|---|---|
| `queue_mode` | `off` | `off`, `propose`, `auto` |
| `queue_import` | true | import verifiably better downloads |
| `queue_remove_failed` | true | remove downloads the client reports failed |
| `queue_remove_stalled` | true | remove downloads without progress for `queue_stalled_after` |
| `queue_remove_unimportable` | false | remove finished downloads that can't be imported and are provably not better |
| `queue_remove_not_upgrade` | true | remove finished downloads the *arr calls no upgrade, when predatarr finds them no better either (§5.4) |
| `queue_precheck_downloads` | false | judge downloads still in progress from the quality, languages and custom format score the *arr parsed from the release name; one verifiably no better than the item's current file gets a *remove* proposal `pending_not_upgrade` (always blocklisted). Unknown quality, item, target or file leaves it alone. When the release name names no language
(read as the *arr reads it: Radarr's simple title, Sonarr's tokens after the episode number) or
says MULTi without the indexer's multi-language setting filling it in, the *arr's `languages`
are only its stand-in (the item's original language) and are dropped: the audio is unknown, and
a lower custom format score, scored by that stand-in, proves nothing either. (Judged by
it, "DUAL", "Tri Audio" and unlabelled anime downloads would be removed as
`loses_language`.) Each scan judges again: once the download is better after all (or the *arr would upgrade to it), an open proposal expires as `no_longer_applies` |
| `queue_stalled_after` | 24 h (1 h – 30 d) | time without a byte of progress |
| `queue_blocked_after` | 6 h (1 h – 30 d) | how long a finished download waits for the *arr's own import before predatarr judges it |
| `queue_blocklist` | true | blocklist removed releases |
| `queue_remove_from_client` | true | also remove the download and its data from the download client |
| `queue_no_progress_after` | 6 h (0 or 1 h – 30 d) | warn about a download that should be moving and made no progress for this long; 0 = no warning (§5.8) |
| `queue_remove_no_progress` | false | remove such downloads (a *remove* proposal `no_progress`) after `queue_no_progress_remove_after` (§5.8) |
| `queue_no_progress_remove_after` | 3 d (1 h – 90 d) | time without progress before that removal |
| `queue_daily_actions` | 25 (1 – 1000) | automatic actions per 24 h, all kinds together (§3.1) |
| `queue_actions_per_scan` | 10 (1 – 1000) | approved actions run per scan |
| `queue_mode_import`, `queue_mode_failed`, `queue_mode_stalled`, `queue_mode_unimportable`, `queue_mode_not_upgrade`, `queue_mode_pending_not_upgrade`, `queue_mode_no_progress` | `inherit` | how that kind of action is decided (§3.1) |

### 3.1 Per kind

Each kind of action has its own mode: `inherit` (what `queue_mode` says), `propose` or `auto`.
The kinds follow the switches above: imports (`better_download` and `arr_upgrade`, switched by
`queue_import`), `failed`, `stalled`, `unimportable`, `not_upgrade`, `pending_not_upgrade`. A
kind's switch turns it off; `queue_mode = off` turns all of them off whatever their own mode.
So an instance that has only `queue_mode` set (every one before this setting) behaves as
before, and its user chooses kind by kind on the Downloads settings.

The daily limit stays one budget for all kinds, and counts only what predatarr approved itself:
actions a person approved never use it, and approved automatic actions waiting to run reserve
their place. One budget per kind was rejected: six more numbers to tune, and the limit's job is
a brake on predatarr changing the queue by itself, which is the same brake whatever the kind. A
kind switched to `auto` also covers its proposals that were already open, within the limit.

## 4. When is a download "better"? (`src/queue/verify.rs`)

Judged against the item's **target** (SPEC §4), from facts predatarr can see. A download has
no mediaInfo and no subtitles yet, so its audio counts only through the languages in its
release name (the *arr's `languages`); with no such label the audio is *unknown*, and
"assume original" is never applied to it. Unknown never counts as an improvement, and never as a
loss: where the current file passes and the download's languages are unknown the verdict is
`unverifiable` (`language_unverified`), whatever else the download improves, since it may lack
the language the current file has. A release language "Original" (Radarr's German DL: German
plus the original audio) stands for the item's original language.

Decision `better` needs at least one improvement and no block:

- Item has **no file**: the download has no known target violation (`fills_missing`).
- Item has a file that **violates** its target:
  - `audio_language` / `subtitles`: the target's accept rule fails now and passes for the
    download;
  - `preferred_alternative`: with `upgrade_until` set, the current file passes only a fallback
    alternative and the download passes a preferred one (SPEC §4.2);
  - `quality`: the download ranks strictly higher in the item's quality profile (resolution
    if unlisted), and the current file fails the target's quality rule (cutoff or minimum
    resolution) — or, when the violation is about something else (e.g. a fallback language
    alternative), the *arr still wants an upgrade: its profile allows upgrades and reports
    `qualityCutoffNotMet`. So a Bluray with the same languages replaces an HDTV file that only
    reaches a fallback alternative, even under `use_arr_cutoff: false`.
- Blocks: `loses_language` (current passes, the download verifiably doesn't, or current passes
  a preferred alternative and the download verifiably only a fallback one), `lower_quality` (download breaks
  the minimum resolution, or is lower where the quality already fails), `quality_not_allowed`
  (the profile forbids it), `lower_custom_format_score`.
- A current file that already meets its target is left alone (`current_meets_target`); one
  without mediaInfo is `unverifiable`, not worse. The *arr's profile cutoff is respected: a
  pure quality bump over a file that meets its cutoff is never imported. `loses_language`
  is named beside `current_meets_target` too: the *arr ranks quality above its language
  scores, so it replaces a German file below the cutoff quality with an English one of a
  higher quality, and only the named loss keeps `arr_upgrade` from speaking for that download.

Results: `better`, `not_better`, `unverifiable`. Only `not_better` can lead to a removal as
"unimportable"; `unverifiable` downloads stay.

**The *arr's own upgrade rules** (`arr_upgrade` on the verdict). A `not_better` download is
still kept, never removed as "no upgrade", when the *arr itself would upgrade to it, judged
with the same inputs the *arr uses: the item's quality profile and the current file's real
custom-format score and cutoff state. In the *arr's order:

1. the profile must allow upgrades (`upgradeAllowed`);
2. the file must be short of the cutoff: `qualityCutoffNotMet`, or a score below
   `cutoffFormatScore`;
3. a better quality (profile order) is an upgrade, a worse one never is;
4. at equal quality the score must rise, by at least `minUpgradeFormatScore`.

It never outweighs the target: a download that loses a wanted language or whose quality the
profile forbids is no upgrade whatever its score. `arr_upgrade` only keeps a download; it
never makes predatarr import one (`better` stays language/target based). Radarr's movie
listing carries no custom-format score, so the sync reads it per file from
`GET /api/v3/moviefile?movieFileIds=…` (100 ids per call; a failed call keeps the listing's
values and logs a warning). Sonarr's episode files include it.

## 5. The scan (`src/queue/engine.rs`)

Runs after every hunt cycle of an enabled, unpaused instance with `queue_mode != off`, and on
demand (approval, "scan now").

1. **Read** `GET /api/v3/queue` in one page of up to 2 000 entries, unknown items included: one
   snapshot, as paging a queue that changes meanwhile drops or repeats entries. Sonarr lists one
   entry per episode; entries sharing a `downloadId` form one *download* (group).
2. **Remember** (`queue_seen`): first seen, last progress (the left-to-download size shrank),
   since when its client has been working on it without a break (`active_since`), when an import
   wait began. Survives restarts.
3. **Classify** (`src/queue/classify.rs`): `failed` (client state failed), `stalled`
   (downloading/warning with no progress for `queue_stalled_after`; paused, queued and delayed
   never stall, and the time spent so does not count once it starts: a torrent client that runs three
   at a time shows the fourth, days later, as stalled while it looks for its first peers. While the
   client cannot be reached the count neither ends a download nor starts afresh), `import_wait` (completed with state importPending/importBlocked/importFailed),
   else healthy. A group is failed if any entry failed, otherwise stalled/waiting only if all are.
   For a waiting group the *arr's own reason is read from its `statusMessages` lines (not
   their file titles) into `arr_block`: `not_upgrade` when every line says the existing file is
   as good ("Not an upgrade…", "Not a Custom Format upgrade…", "Not a quality revision
   upgrade…", "…meets cutoff", "…equal or higher preference / Custom Format score"),
   `matched_by_id` when a line says the release "was matched to series/movie by ID" (the *arr
   wants a manual import), else `other`. Reason and lines are stored and shown per entry.
4. **Decide.** `failed` and `stalled` → remove (if enabled). `import_wait` for at least
   `queue_blocked_after` → list the files (`GET /api/v3/manualimport?downloadId=…`) and judge
   each:
   - the *arr's rejections must be only "not an upgrade"-type ones (upgrade / cutoff / custom
     format score); anything else (sample, unknown series, no space …) is a real obstacle
     (`rejected_by_arr`): such a file is never imported, but it is still judged, and one that
     would be better keeps the download from being removed as `unimportable`;
   - the file must lie inside the download's output path and carry the same download id;
   - it must match what was grabbed: Radarr `movie.id` among the entries' movies; Sonarr
     `series.id` among the entries' series and every mapped episode among the grabbed
     episodes;
   - the item must be in the synced library with a target (excluded or unassigned items are
     skipped), then §4 decides.
   Of several better files for the same item the best (custom format score, resolution, size)
   is chosen; files never overlap. In a `matched_by_id` download a file that is no better for
   the target but the *arr's own upgrade (§4 `arr_upgrade`: its profile's rules call it one and
   nothing wanted is lost) is chosen too, after the better ones: the *arr only waits for the
   manual import it would otherwise have done itself. As the *arr's match rests on its grab
   history alone, every file imported from such a download (better or the *arr's upgrade) must
   also be named after its movie or series: the file name or
   the download's title, after any leading `[group]` tags, starts with one of its names (the
   *arr's title, original and alternate titles, the stored aliases including manual ones; a
   manually blocked title doesn't count). A one-word name must be followed by a year, a
   season/episode mark, a quality tag, a bare number or nothing; a name's trailing year may be
   left out. A name counts whatever its length (a key of the title index stops at twelve words, a
   name here does not), and one of more than eight words also by its first eight, since releases
   cut a long title short or lose a letter of it on the way. A movie also passes when one of its names of two words or more stands right before
   the movie's own year anywhere in the name, since a collection's name or another language's
   title often comes first (`Collection.50.The.Title.2006…`, `El titulo-The Title-2026-…`); a
   one-word name does not ("Runner 2026" stands in `Blade.Runner.2026` too), nor does a series,
   whose year says less. A name of four words or more is told by them alone: there the release's
   year may be one off (`Henry.Bolton.Die.Herren.der.Haselnuss.1974` of the 1975 film), and a part's
   number may stand between the words of one side only (`Drachis.14.Der.Film.Schwarz…`). One stray
   letter may stand before a name of two words or more (`z. Often.Together.S03E14`). Otherwise the file is skipped as `name_mismatch`: neither imported nor removed, the
   download keeps that note, and adding the name as a manual alias lets it through.
   Result: some file better → *import* proposal `better_download`; else only such upgrades →
   *import* proposal `arr_upgrade` (both need `queue_import`); else, when `arr_block` is `not_upgrade`, `queue_remove_not_upgrade` is on, the
   listing has files and none of them was skipped as `rejected_by_arr`, `outside_download`,
   `other_download` or `not_matched` → *remove* proposal `not_upgrade` (unverifiable files
   don't stop it: the *arr has compared); else none better and none unverifiable and
   `queue_remove_unimportable` → *remove* proposal `unimportable`. An empty listing proves
   that only when the *arr itself says "No files found are eligible for import": a
   `matched_by_id` download predatarr has just imported lists no files while it is still queued
   (note `no_files`).
   At most 20 finished downloads are judged per scan, those never judged first, then the ones judged longest
   ago (`queue_seen.judged_at`), so a long queue is judged in turn; the others keep their note. Failures to list are noted and skipped.
   A judged download without a proposal keeps a note saying why: the verdict's own reason
   (`no_improvement`, `not_matched`, `language_unverified`…), or, where that would hide it,
   `import_off` (a better file, importing switched off), `arr_would_upgrade` (no better for
   the target, but the *arr's profile would upgrade to it and will import it itself, so
   predatarr neither imports nor removes it) or `dismissed` (the proposal
   was dismissed before and is not made again).
5. **Run** (`approved` rows, ≤ `queue_actions_per_scan` per scan). New actions of a kind in `auto`
   mode (§3.1) are created approved while the daily budget lasts, else proposed; one approved by itself
   that still waits for its turn has used its share of the budget. Before running, the action must still apply
   (still in the queue, same class, setting still on, for `not_upgrade` the *arr still says so). An *import* is judged against the stored
   library, the touched items are refetched, it is judged again, `ManualImport` (mode `auto`,
   quality/languages/flags exactly as the *arr listed them) is sent, the command is polled
   (≤ 60 s, then followed by later passes, §5.11), items are refetched, and every item's file id must have changed. The action's
   detail then records what the import did for the targets (`import_result`: items now `fixed`,
   `not_fixed`, or `unverified` when the file cannot be judged yet, e.g. no mediaInfo); only a
   fixed item's outcome is credited to the queue. When the download was a hunt's grab, the hunt's
   history read settles it as well, loop counting included (SPEC §5.4). A *remove* of
   an "unimportable" or "not_upgrade" download re-lists it first. Removal deletes every entry of the group
   (404 = already gone). The name of a download removed as `not_upgrade` or `pending_not_upgrade`
   is then left out of the proxy's answers for 30 days (indexer-proxy §5.12), since the *arr's
   blocklist stops only that upload and the same name came back from the next indexer. So is the
   name of one removed as `unimportable` with no file to import, when it reads as a whole disc or
   came as empty twice.
6. Rows whose download left the queue, or no longer fits, become `expired`. A dismissed
   download is not proposed again, until a person undoes the dismissal: the row then becomes
   `expired` (`dismissal_undone`), and the next scan judges the download afresh and may propose
   it again. An `executing` row older than 10 minutes (a crash) goes back to approved; both
   actions are idempotent.
7. **A person's own decision** on a download predatarr made no proposal for (such as
   finished downloads noted `language_unverified`, `unverifiable`, `name_mismatch` or
   `arr_would_upgrade`, which can wait for days and still count toward `max_queue`). On any
   entry without an open action:
   - *Import anyway* (finished downloads only): an `import` action `manual_import`, created
     approved with trigger `manual`. When it runs, the download is listed and judged as in step 4,
     and every file that is this download's, matched to what was grabbed, known in the library
     and not refused by the *arr for a real obstacle (sample, unknown episode …) is imported,
     whatever its verdict, one file per item (best first, as in step 4). `name_mismatch` doesn't
     stop it: the person has looked. Then the import runs as in step 5: `ManualImport`, refetch,
     file ids must change. No such file: `expired` (`nothing_to_import`).
   - *Remove*: a `remove` action `manual_remove`, approved, trigger `manual`, run with the
     instance's remove options (`queue_blocklist`, `queue_remove_from_client`,
     `skipRedownload=true`). Library files are never touched.
   - *Leave it*: the download stays in the queue and no longer counts toward the hunt's queue
     gate (`max_queue`, and `max_queue_gb` of §5.8). *Count it again* undoes it. The choice is
     kept in `queue_left` until the download leaves the queue.
   Manual actions need the instance's queue automation on (they run in its scans) and never use
   the daily limit. A dismissal never blocks them.

### 5.8 No progress

Downloads that have not moved for hours would look healthy, because a download only counts as
*stalled* when it is downloading and `queue_stalled_after` (a day) has passed.

A download **should be moving** when every entry of it has the status `downloading`, `warning` or
`queued` and bytes left; paused (on purpose), delayed, finished and failed ones never count. The
bytes left come from the scan (§5 step 2: `last_progress_at` moves when they shrink). One that stood
still for `queue_no_progress_after` and is not yet stalled (class `healthy`) is **without progress**:
the Downloads table marks it with a "No progress" chip (the entries carry `no_progress`), the
summary counts it, the navigation's Downloads count adds the number of such downloads to the
proposals, and the AI API's overview lists "N without progress" among the instance's problems
(`/queue/pending` carries `no_progress`). It is only a warning; the setting's 0 switches it off. A
`queue_no_progress` notification is raised once when a download crosses the time (the text names
nothing). The warning needs the queue scan, so it exists only while `queue_mode` is not `off`.

With `queue_remove_no_progress` (off by default) such a download is proposed for removal, reason
`no_progress`, after `queue_no_progress_remove_after`, and decided like any removal (its own
`queue_mode_no_progress`, §3.1): removed from the queue with `queue_blocklist` and
`queue_remove_from_client`, `skipRedownload=true`. It no longer applies the moment the download
moves again. A *stalled* download keeps its own rule (`queue_remove_stalled`); this one is for the
rest, which is why queued downloads are covered too. Paused ones are never touched.

### 5.9 Bytes waiting

`max_queue` (SPEC §5.3) counts entries, so ten tiny downloads and ten season packs weigh the same,
and a queue can hold terabytes under a limit of entries. `max_queue_gb`
(default 0 = off, 0 – 100 000) is the same gate in bytes: while the *arr queue still has that many
GiB to download (the sum of the entries' bytes left; finished ones add none), the cycle sends no
searches, and manual requests still go. It reads the queue itself, so it works with the download
manager off, and it leaves out the downloads a person left alone (§5.7), as `max_queue` does. Both
gates apply when both are set. The instance's `hunt.queue_bytes` is the whole queue's bytes left as
of the last check (a scan or the gate, migration 0082), shown beside the entry count on the instance
page and in the AI API's instances.

### 5.10 The download client's own queue

The *arr's queue says "downloading" both for a download that moves and for one stuck in a paused
client, a full disk, or behind a 300 GB pack. A saved download client (Settings, Download clients;
the same ones used for sending, [nzb-library](nzb-library.md#sending-a-release-on)) can be linked
to an instance (`PUT /api/v1/instances/{id}/queue-client {client_id}`, `instance.queue_client_id`,
migration 0116; deleting the client unlinks it). The instance page offers the saved client whose
host and port match one of the *arr's own download clients (`suggested_client_id`). SABnzbd
(`mode=queue`) and NZBGet (`status`, `listgroups`) are read; qBittorrent is not, since the sending
layer has no client for it.

The queue is read **read-only** at each hunt cycle and on `GET …/queue-client`: paused, speed, free
space in the download folder, bytes left and the slots in order. The last reading is kept in memory
per instance and counts for 2 h. It is used for:

- **the queue view and AI API:** each `/queue/entries` row carries `client`: `paused`, `disk_full`,
  `slot_paused`, `queued` (with its place and the bytes ahead of it), `downloading` (first in line),
  `not_in_client` or `unreachable`, matched by the *arr's download id (SABnzbd's nzo_id, NZBGet's
  NZBID);
- **a gate:** with `client_gate` (default on; without a linked client it does nothing) a paused
  client or one with under 1 GiB free while it has bytes left holds automatic searches back
  (`Gate::DownloadClient`); hunts a person starts still go out;
- **a problem and a notification:** `/system/problems` lists `download_client_held` (`paused`,
  `disk_full`), and `download_client_held` is notified when a reading starts holding.

Nothing is changed on the client; answers are capped at 4 MiB and 2000 slots, the key never shown.
Tested against a mock SABnzbd and recorded answers shaped as the clients' API documentation shows
(`src/sendto/queue.rs` tests, `tests/queue_client.rs`); not yet against a real SABnzbd or NZBGet.

### 5.11 An *arr that is busy

Radarr and Sonarr run one import at a time and are slow to take new work, or refuse it (500 with a locked database,
503, no answer), while they import, scan or restart. A decision survives that:

- **Tried again.** An approved action that meets no answer, a 5xx, 408, 425 or 429, or whose import command ended
  as failed, aborted, cancelled or orphaned, goes back to `approved` with `error` (why), `attempts` and `retry_at`: after
  30 s, 1, 2, 5, 10, 20 and 30 min, then hourly. The tenth try in vain makes it `failed` (a bit over three hours). It counts
  once against the daily limit. Each try judges the download afresh, so it can still expire. A refusal that will not
  change (4xx, an import that completed without a new file) fails at once.
- **One sign is enough.** The first busy answer ends the round; the other approved actions wait 30 s without a try spent,
  as do those past `queue_actions_per_scan`.
- **Followed, not sent twice.** What is sent is recorded first (`sent_json`: the command's id, and each item's file before).
  A scan waits 60 s for an import. After that, or when the answer was lost, the row stays `executing` or `approved` and a later
  pass asks for the command by its id, or finds it in `GET /command` by the download id. The items' files decide whether the import happened,
  also when the download has left the queue. It is sent again only if the *arr does not know the command and the files are as
  they were. Meanwhile no other import is sent. One not finished after six hours is `failed` (`import_too_slow`). A removal
  whose answer was lost is done once the download is gone.
- **Nothing overtakes it.** A download with an approved action gets no other proposal and no other action.
- **A restart.** An *arr that has just started lists no downloads. For ten minutes after a try in vain, approved actions
  whose download is missing wait instead of expiring.

Between the scans, the worker wakes when an action is due (`queue::engine::resume`): that pass reads the queue once, judges no other
download and proposes nothing. When the queue itself cannot be read, the next pass is five minutes later.
Titles approved under Upcoming are treated alike ([anime-discovery](anime-discovery.md)).

## 6. Storage (migration 0007)

- `queue_seen(instance_id, queue_id, group_key, title, status, first_seen_at, last_seen_at,
  last_progress_at, sizeleft, blocked_since, active_since, class, note, arr_block, arr_message, judged_at)`:
  replaced wholesale each scan (`arr_*` since migration 0017, `active_since` since 0138, `judged_at` since 0144).
- `queue_action(id, instance_id, group_key, queue_ids_json, title, action import|remove,
  reason better_download|arr_upgrade|failed|stalled|unimportable|not_upgrade|pending_not_upgrade|no_progress|manual_import|manual_remove, item_ids_json, detail_json, state, trigger
  auto|manual, error, created_at, updated_at, finished_at, attempts, retry_at, sent_json)` (the last three since migration
  0146, §5.11). States: `proposed → approved →
  executing → done | failed`; `dismissed`, `expired`. A unique index allows one open action per
  download and kind.
- `queue_left(instance_id, group_key, left_at)` (migration 0078): downloads a person left
  alone (§5.7); rows of downloads gone from the queue are deleted by the next scan.
- `quality_claim` (migration 0043): one row per listed file of a download (§10).

## 7. API

All need a session or `X-Api-Key`.

| Endpoint | |
|---|---|
| `GET /api/v1/queue/actions?instance=&state=&action=&reason=&before=&limit=` | actions, newest first (`state` and `reason` take comma-separated lists, `action` is `import` or `remove`); `detail` holds the *arr's messages and, per file, quality, languages, verdict, why skipped |
| `POST /api/v1/queue/actions/{id}/approve` | proposed → approved; 409 `queue_off`, `instance_paused`, `not_proposed`; audit-logged |
| `POST /api/v1/queue/actions/{id}/dismiss` | proposed → dismissed; audit-logged |
| `POST /api/v1/queue/actions/{id}/undismiss` | dismissed → expired (`dismissal_undone`), with every other dismissal of that download and kind, so it may be proposed again; 409 `not_dismissed`; audit-logged |
| `POST /api/v1/queue/entries/{instance}/{queue_id}/decide` | `{"decision": "import" \| "remove" \| "leave" \| "count"}` on the download of that queue entry (§5.7); 409 `queue_off`, `instance_paused` (import, remove), `not_finished` (import), `action_open`; 404 for an entry the last scan didn't see; audit-logged |
| `GET /api/v1/queue/pending` | the proposals waiting (`proposed`) and the downloads without progress (`no_progress`), for the navigation's badge |
| `GET /api/v1/queue/entries?instance=&class=&no_progress=&left=&q=` | what the last scan saw (`class` a comma-separated list, `left` the downloads a person left alone or the others, `q` text in the release title), its class and note, and the *arr's reason (`arr_block`, `arr_message`), the open action's reason (`open_action`) whether a person left it alone (`left`) and `no_progress` (§5.8) |
| `POST /api/v1/instances/{id}/queue/scan` | scan now (202; 409 when off or paused) |
| `GET /api/v1/queue/quality-claims?instance=&verdict=&q=&days=&before=&limit=` | the stored quality claims (§10), newest first, each with its release-name `markers` |
| `GET /api/v1/queue/quality-claims/summary?instance=&days=&limit=` | the claims grouped by `claimed → file` quality, marker, release group, indexer, and where predatarr's parser disagrees with the *arr's |

SSE event `queue.updated {instance_id}`: sent after every queue scan that read the queue (also
one an error cut short, since each scan rewrites the queue and may expire actions) and on every
approve or dismiss. Clients reload the queue on it; `scan` answers 202 before it scans, so its results
arrive with this event. Instance settings go through the existing `PATCH /instances/{id}`.

## 8. Web GUI

**Downloads** page: *Needs your decision* (cards with the evidence; Approve and Dismiss each
behind a confirmation), with "Select:" buttons that tick every proposal of one kind for the bulk
Approve / Dismiss, *In the queue* (every entry the last scan saw, with its class, note and
the *arr's reason; those needing attention by default, all or one class on request, searchable); a download without an open action offers Import anyway (finished ones),
Remove and Leave it (or Count it again) in its details, each behind a confirmation; a left download
leaves "Needs attention"), *History* (a dismissed card offers Undo dismissal).
*Scan now* on that page runs a scan of every unpaused instance with automation on (within the instance filter).
Settings → *Download queue* group on the instance page.
**Quality claims** (`/downloads/claims`, linked from the page's header): §10 on screen, the counts per verdict,
grouped by name word, quality pair, group, indexer or where predatarr's own reading differs, and the files
themselves, filtered by instance, period, result and text, all in the address.

## 9. Known limits

- A candidate's subtitles and mediaInfo are unknown until imported, so subtitle-only fixes are
  almost never verifiable and audio fixes rely on the release name's language tags.
- Stalled detection needs two scans at least `queue_stalled_after` apart; very long
  `cycle_interval`s delay it.
- Season packs: a file for an episode that was not part of the grab is never imported; the rest
  of the pack stays in the queue.

## 10. Quality claims: evidence for a "names that over-claim" filter rule

Sonarr grabs `….German.HR.WS.PDTV.XviD-…` releases, which it parses as HDTV-720p, then refuses
each file as SDTV once it has read the video. Every such grab costs a search, a download and an
indexer grab for nothing. A release-filter rule (release-filter §4.4) could drop names the *arr reads higher than their files turn out to be, but
only on evidence that the name's markers nearly always over-claim. This section gathers that
evidence; **nothing filters or decides on it**.

**Recorded** (`src/queue/claims.rs`, called from the listing in `engine.rs`): whenever a scan lists
the files of a finished download (the import check of §5, also before running an import or a
removal), each listed file whose queue entry and listing both name a quality is stored in
`quality_claim`, keyed by instance, download id and file name (a file listed again moves
`last_seen_at` and `seen_count`):

| Field | From |
|---|---|
| `release_title`, `indexer`, `protocol` | the queue entry the file belongs to (by movie or episode id, else the download's first) |
| `claimed_quality` / `_source` / `_resolution` | the queue entry's `quality`: the *arr's parse of the release name at grab time |
| `parsed_quality` | predatarr's own release-filter parser (release-filter §5) on the release title; null where it is not sure |
| `file_quality` / `_source` / `_resolution` | the listing's `quality`: the *arr's reading of the file (media info) |
| `verdict` | `lower` (file resolution below the claim), `higher`, `differs` (same resolution, another quality), `agrees` |
| `release_group`, `rejections`, `arr_block`, `item_kind`, `arr_item_id`, `file_name` | the listing and the queue's message |

Agreeing files are kept as well: a rule is only safe for a marker whose files are nearly all
`lower`, and that share needs both sides. Only downloads the *arr held back are listed, so the
sample leans towards trouble: a marker's `agrees` count is a lower bound of how often it is fine.

**Markers** are a release name's technical words: the upper-cased tokens from the first episode
(`S01E02`, `S01`, `1x02`), year or resolution token on, without that episode or year token itself
and without digit runs longer than two or tokens longer than 16 characters. `Little.Harbour.S02E01
.German.HR.WS.PDTV.XviD-TGRP` gives `GERMAN HR WS PDTV XVID TGRP`; a name without such an anchor
gives none, so a show's own words never count.

**Kept** for a year and at most 50,000 files (the retention job, like the request log's bound).

**Read** through `GET /queue/quality-claims[/summary]` (§7) and the AI API, whose overview reports
"N downloaded file(s) in 7 days were below the quality their release name claimed" per instance
(severity `info`). The summary counts files and distinct downloads per verdict for each key, most
`lower` first. A rule is worth proposing for a marker (or marker pair such as `HR` + `PDTV`) only
when its `lower` files are many, from several downloads and groups, and its `agrees` files are
none or nearly none; `parser_disagrees` shows where predatarr's own parser reads the title
differently from the *arr, which a filter rule would have to account for.


## 11. Refusing a grab that cannot improve the item (opt-in, built 2026-11-09)

The queue engine removes downloads that are surely no better than the item's file, but only once the
*arr has fetched and started them: bandwidth, disk and indexer grabs are spent first, a season pack
of hundreds of gigabytes included. Every grab passes predatarr's `/dl` link (indexer-proxy §5.4),
so the same verdict can be given there, before a byte is fetched.

`refuse_no_upgrade_grabs` (per instance, **off** by default). The release filter's rule is that
predatarr never drops what the *arr would accept (release-filter §1); this setting is the separate,
explicit choice to let predatarr refuse such grabs. With it on, a grab is refused only when every
step below is sure; any doubt lets it through:

- the link's release name is one library title's own name (the title index's `Own`, so language
  titles must be on);
- a movie, or for a series the episodes the name gives (`S01E04`, `S01E04E05`, or a whole season,
  at most 500 episodes), each of them in the library;
- predatarr's parser reads a quality that the item's profile lists, the file's quality is listed
  too, and the name carries no `PROPER`/`REPACK`/`v2` (the *arr's revision upgrade);
- every item has a file and a target, and `verify` (§4) says `not_better` and not `arr_upgrade`,
  reading the release's custom-format score as high as it can be (predatarr cannot score it as the
  *arr does, so the score never makes a release look worse) and its audio as unknown.

In practice that refuses a release when the item's file already meets its target and the *arr's
own rules (upgrades allowed, cutoff, quality order) would not call the release an upgrade even at
the best score, or when the release ranks below the file in the profile.

**The answer to the *arr is `404`**, the one a release that is gone gets (indexer-proxy §5.4, §5.5):
the *arr logs it as no longer available and tries its next release; it neither blocklists the
release nor records an indexer failure, where any other status would back the indexer off in the
*arr (§12.4 of the probe notes). Each refusal is a request-log row (`kind = grab`, `error =
grab_not_an_upgrade`), so `/indexers/requests?error=grab_not_an_upgrade` in the API and the AI API
counts and lists them; no log line names the release.

Not done: Outcomes does not count refusals separately, and the 404 has not been replayed against a
real Radarr/Sonarr for this path (it is the same answer every refused grab has given since the proxy was built).

## 12. An episode the release's name numbers otherwise (built 2026-12-22)

Finished anime downloads often wait in Sonarr's queue because their
names count episodes differently (`S01E21` for what Sonarr lists as `S01E08`, or an absolute `13`).
Sonarr knows what it grabbed and matches the file to that episode, but its import then stops with
"Episode 1x08 was unexpected considering the … folder name" and waits for a person. predatarr noted
`rejected_by_arr`, made no proposal, and *Import anyway* refused such a file too.

- **Which files.** Sonarr only: every rejection beyond "not an upgrade" ones is that message, and all
  else about the file is in order (§5.4: inside the download, matched to the grabbed episodes, a
  library item with a target). Its note is `episode_mismatch`.
- **Proposed** when the *arr would import the file by itself but for the number (it gives no "not an
  upgrade" reason, and §4 doesn't find the file worse), or §4 finds it better: an *import* proposal
  `episode_mismatch` for the episode Sonarr grabbed. It needs `queue_import` and is **never
  automatic**, whatever the modes say: only a person can tell which number is right. The card shows
  both. *Import anyway* takes such a file as well.
- **Remembered.** When the name gives one certain number (`SxxEyy`, or an absolute one) for one
  episode, approving can also keep the numbering: series, the season in the name (also of `S2 - 05`,
  which Sonarr reads as the absolute 5), Sonarr's season and the difference of the two episode
  numbers (`episode_offset`, migration 0133, at most 2 000 per instance;
  `POST /queue/actions/{id}/approve?remember=true`). A later file of that series with exactly the
  same difference is chosen like any other: `better_download` when it is better, else
  `episode_offset`, both under the import mode. Another difference is asked about again.
- **Undone** on the Downloads page (*confirmed episode numberings*, *Forget*):
  `GET /queue/episode-offsets`, `DELETE /queue/episode-offsets/{id}`. Both ways are audited. The AI
  API lists them.

Not done: choosing another episode than the one Sonarr matched. Dismiss the proposal and import it in
Sonarr for that.
