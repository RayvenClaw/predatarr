# Compliance trend

Status: built (2026-12-01). Companion to [SPEC.md](../SPEC.md) §7.9 (History) and §7.12 (backlog forecast).

The History page shows how findings change and how fast hunts work. It does not answer the plain
question: **are my files getting better?** Backlog and pace can both look busy while the share of
files that meet their target stays put, because rules changed or new files keep arriving. The
compliance trend is one line for that share, per instance and per target, with a mark where a rule
changed or a new version took over.

## 1. The number

`share = ok / (ok + violation + missing)`, in percent, per day.

- **ok**: the file meets its target. **violation**: it has a file that does not. **missing**: no
  file. Both count against: the library is not what the target asks for.
- Left out: `unknown` (cannot be judged yet), `ignored` (set aside by a person or the hunt), `excluded`
  (assigned to no target). They are no verdict on the file, and counting them either way would move
  the line when nothing about the files changed. The page says so.
- A day with nothing counted has no point (a gap, never 0 %).

## 2. What is stored

- **Per instance**: `stats_snapshot` (SPEC §7.9) already holds `ok`, `violation`, `missing` per
  instance and day. Nothing new; the trend goes back as far as History does.
- **Per target**: `stats_snapshot_target (instance_id, target_id, day, ok, violation, missing)`
  (migration 0125), written with every snapshot: the last write of a day wins, and a target the
  instance no longer uses loses that day's row. The findings carry the target that judged them
  (`finding.target_id`); items assigned to none are not counted. **It starts empty**: per-target
  history exists from the first snapshot after the upgrade on. Rows older than `history_days`
  (retention) go with the instance's.
- **Versions**: `version_seen (first_seen_at, version, commit_id)` gets a row at start when the
  running version or commit differs from the newest row. The first start after the upgrade records
  the version then running, so the first mark is the install of this feature, not of the version.

## 3. Marks

A mark is a dashed vertical line on the day, listed under the chart:

| Kind | From | Label |
|---|---|---|
| `rule` | The audit trail: `target_created`, `target_updated`, `target_deleted`, `target_imported`, `assignments_updated` | "Target “X” changed", "Assignments changed". The name is the one the entry recorded then, so a deleted or renamed target keeps its old name |
| `version` | `version_seen` | "Version 4.9.0 (abcdef012345)" |

Instance settings that move statuses (`monitored_only`, …) are not marked: the audit trail does not
list them as rules, and a line that moves for a setting nobody named is the very question the chart
is for. At most 500 audit entries per answer. Marks are what changed, not why the line moved: two
changes on one day cannot be told apart.

## 4. API

`GET /api/v1/stats/compliance?days=90&instance=` (1–365 days ending today, UTC; any principal):

```
{ days: ["2026-09-03", …],
  total:     { id: null, name: "All", points: [ {ok, violation, missing} | null, … ] },
  instances: [ { id, name, points } … ],
  targets:   [ { id, name, points } … ],
  marks:     [ { at, date, kind, label } … ] }
```

`points` has one entry per day. Instance points carry forward a day without a snapshot as History
does. **Target points carry forward at most 3 days** (an instance paused or unreachable), then leave
a gap: a stale share is worse than none. With `instance`, the total and the targets are that
instance's.

## 5. GUI

History → **Files meeting their target**: the total as a line, a table of every instance and target
(now, start of range, change in points) and a button per row to draw it dashed beside the total.
The axis runs from a round floor below the lowest share to 100 %, because a library at 96–99 % is a
flat line on 0–100. Hidden in the hourly view. The marks are listed under the chart too, for
readers who cannot see the lines.

## 6. Rejected

- **A per-hour trend.** The share moves over days; an hourly line shows only sync noise.
- **One line per target in the chart.** The palette has three series colours and a library has more
  targets than that; the table lists all and the chart draws two, so no line is picked by rank.
- **Reconstructing past per-target shares from the findings history.** The findings table holds only
  the current state; inventing earlier days would draw numbers nobody recorded.
