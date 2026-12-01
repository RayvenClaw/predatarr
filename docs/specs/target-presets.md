# Target presets

Status: built (2026-12-01). Companion to [SPEC.md](../SPEC.md) §4 (targets) and §7.5 (API).

A target is a set of rules ("German dub, or original audio with German subtitles; prefer 5.1;
at least 1080p"). People who run predatarr tend to build the same few. A preset is one or more
targets as a small file: export it, send it, import it on another install.

## 1. The file

```json
{
  "format": "predatarr-target-preset",
  "version": 1,
  "targets": [ { "name": "German dub", "accept": [ … ], "quality": { … }, … } ]
}
```

`targets` holds 1–20 `TargetDef`s, exactly the object `POST /targets` takes (SPEC §4.1).

**What is not in it.** No id, no `used_by`, no `updated_at`, no instance, no assignment, no tag, no
URL, no key. That is by construction: `TargetDef` has no such field, and both the export and the
import use it with `deny_unknown_fields`, so a file can neither leak an install nor carry one in. A
test lists every key of an export and fails on a name that is not part of a definition.

## 2. Export

`GET /api/v1/targets/export?ids=1,2` → the file. Without `ids`, every target. 1–20 targets: more is
`400` ("choose which"). An id that does not exist is `404`. Any signed-in principal may export,
like `GET /targets`.

GUI: Targets → **Export** on a target (file `predatarr-preset-<name>.json`), and **Export all**
while there are at most 20.

## 3. Import

`POST /api/v1/targets/import` with the file.

| Rule | Why |
|---|---|
| `format` and `version` must match; a newer `version` is refused, never half read | A file from a later predatarr may mean more than this one understands |
| Every entry passes `TargetDef::validate`, the check a saved target passes | A shared file is untrusted input |
| **All or none.** One invalid entry refuses the file: the answer is `200` with `imported: false` and the `error` of each bad entry | Half an import is hard to undo; naming the entry lets the sender fix the file |
| A name that is taken (by a stored target, or by an earlier entry of the file, ignoring case) is saved as `name (2)`, `name (3)` …, cut so the name stays within 64 characters; `saved_as` says so | Importing is not overwriting: the same file imported twice must not replace what was tuned since |
| Nothing is assigned to an instance | Taking in rules must not change what any instance hunts |
| The 200-target cap holds for the whole file, checked in the write's transaction | As for `POST /targets` |
| Audit `target_imported` per target, with its saved name | |
| Fields a file leaves out stay as the file leaves them. `undetermined_subtitles` and `reject_low_sources` get no default on import | A preset is the sender's rules, not today's defaults. A target made before those settings existed exports without them and keeps its older meaning |

The request cap of the API (64 KiB) applies; 20 targets fit with room to spare.

GUI: Targets → **Import preset**: pick a file, see its targets and their number of alternatives,
import. The result lists what was created (linked) and what was renamed, or what is wrong.

## 4. Rejected

- **Importing replaces a target of the same name.** One careless click would overwrite a tuned
  target, and `used_by` would change what instances hunt without anyone saying so.
- **Exporting with assignments.** They name instances and tags, which are install details; and a
  preset that sets what an instance hunts is a configuration restore (SPEC, config transfer), not a
  way to share a rule.
- **A signed or hosted preset catalogue.** A file in a chat or an issue is enough, and nothing leaves
  the host.
