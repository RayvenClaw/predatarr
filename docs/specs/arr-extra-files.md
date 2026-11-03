# Extra files: a "Fix this" button for Radarr's subtitle import

Status: built (2026-10-25), except the e2e line of §6. Feature 3 of [arr-settings.md](arr-settings.md), whose shared rules
apply. Probe findings (**P:**) are from [arr-settings-probe/probe-output.txt](arr-settings-probe/probe-output.txt).

## 1. Goal

Radarr lists a subtitle file next to a movie (`GET /api/v3/extrafile`) only when **Import Extra Files** is on
and the file's extension is in **Extra File Extensions** (Settings → Media Management). predatarr reads
external subtitles of movies from that list (SPEC §3.1), so with the setting off:

- the preflight warns `extras_not_imported` for every target that accepts external subtitles, and such
  findings stay violations although the `.srt` is on disk;
- the Bazarr flow ([bazarr.md](bazarr.md)) fetches a subtitle, and then reports that "Bazarr downloaded it
  but the *arr does not list it", the most common Bazarr setup failure.

**P:** both apps ship with `importExtraFiles: false` and `extraFileExtensions: "srt"`. The README tells the
user to change it by hand. This feature puts a **Fix this** button on the warning: one `PUT
/api/v3/config/mediamanagement/{id}` that turns the switch on and makes sure a subtitle extension is listed,
and changes nothing else.

Sonarr is out of scope: predatarr reads Sonarr's subtitles from the episode folder listing, so the setting
does not affect what predatarr sees (the preflight already treats Sonarr as fine).

## 2. What the fix changes

From a fresh `GET /api/v3/config/mediamanagement`:

| Field | Before | After |
|---|---|---|
| `importExtraFiles` | `false` | `true` |
| `extraFileExtensions` | no subtitle extension listed (`SUBTITLE_EXTENSIONS`: srt, ass, ssa, sub, idx, sup, vtt) | `srt` appended, the user's entries kept in their order (`nfo` → `nfo,srt`) |

If a subtitle extension is already listed, the list is left as it is; if the switch is already on, it is left.
Nothing else in the object changes: predatarr sends back the whole object it just read (**P:** a body with only
`id` and the two fields is refused with 400 "'Minimum Free Space When Importing' must be greater than or equal
to '100'", so a partial write would not even work; a whole object changed in two fields → 202, and only those two
fields read back changed).

## 3. Flow

1. The preflight warning *extras_not_imported* on the Preflight tab shows **Fix this in Radarr**. So does the
   Bazarr card of a Radarr instance, with the warning's text, because subtitles Bazarr fetches stay invisible
   until the fix is in.
2. The dialog shows the two fields, before and after, read live from Radarr. **Apply** sends the values it
   showed as `expected`.
3. predatarr reads the object again. If either field differs from `expected` (someone changed it meanwhile),
   it answers `409 changed` with the new values and the dialog shows them. Otherwise it `PUT`s the object with
   the two fields changed, records the change (`arr_change`, object `mediamanagement`, feature `extra_files`),
   writes an audit event, re-reads the metadata cache and re-evaluates the instance.
4. Subtitles already on disk appear as Radarr picks them up (its next rescan of the movie; predatarr's own
   extra-file refresh and the Bazarr flow already ask for one where they need it). The fix does not rescan the
   library.
5. **Undo** (shown while a recorded change exists): puts back each field whose current value is still what
   predatarr set, and says which ones it left.

There is no mode and nothing automatic: it is one write, by a person, after seeing it.

## 4. Safety

- Guard allowlist: `PUT /api/v3/config/mediamanagement/{digits}`, no query. The applier refuses to send a body
  that differs from the object it read in anything but the two fields.
- The extension appended is the constant `srt`; nothing from a request body reaches the *arr.
- **P:** Radarr does not validate the extension list (`srt,../x,sub` was accepted), so predatarr never writes
  anything but its constant and the user's own entries back.
- Audit: `extra_files_fixed` / `extra_files_undone` with before and after.

## 5. HTTP API (`/api/v1`, session cookie or `X-Api-Key`)

| Endpoint | |
|---|---|
| `GET /instances/{id}/extra-files` | `{applies, ok, import_extra_files, extra_file_extensions, proposed?: {import_extra_files, extra_file_extensions}, undo?: {changed_at, fields}}`, read live from the *arr; `applies` is false for Sonarr |
| `POST /instances/{id}/extra-files/fix` | `{expected: {import_extra_files, extra_file_extensions}}` → the new state; `409 changed` with the current values; `409 not_applicable` for Sonarr |
| `POST /instances/{id}/extra-files/undo` | restores what still holds; reports what it left |

## 6. Tests

| Where | What |
|---|---|
| unit | the extension merge: empty list, `nfo`, `srt` already there, `SRT` in upper case, `.srt` with a dot, spaces, duplicates, a list at the *arr's length limit |
| `tests/extra_files_api.rs` (mock *arr) | fix sends the whole object with only the two fields changed; `409 changed` when the *arr's value moved; Sonarr → `not_applicable`; undo restores only unchanged fields; audit rows; the preflight warning is gone after the fix |
| e2e (real Radarr) | after the fix Radarr reads back `importExtraFiles: true` and the old list plus `srt`, everything else unchanged |

## 7. Probe results

- Media management fields (Radarr): `autoRenameFolders autoUnmonitorPreviouslyDownloadedMovies chmodFolder
  chownGroup copyUsingHardlinks createEmptyMovieFolders deleteEmptyFolders downloadPropersAndRepacks
  enableMediaInfo extraFileExtensions fileDate id importExtraFiles minimumFreeSpaceWhenImporting
  pathsDefaultStatic recycleBin recycleBinCleanupDays rescanAfterRefresh scriptImportPath setPermissionsLinux
  skipFreeSpaceCheckWhenImporting useScriptImport`; Sonarr has its own variants of the movie ones.
- Defaults: `importExtraFiles=false`, `extraFileExtensions='srt'`.
- `PUT /config/mediamanagement/{id}` with the whole object, two fields changed → 202, exactly those two
  changed. With only `id` and the two fields → 400 and nothing changed. An odd list → 202 (not validated).

## 8. Milestone

| | Delivers | Exit criterion |
|---|---|---|
| X1 | API, guard rule, the Preflight warning's button, undo, tests, README line replaced | `tests/extra_files_api.rs` passes; on real Radarr only the two fields change |
