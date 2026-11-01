# Delay profiles: wait for the wanted language before grabbing another

Status: built (2026-10-25), except the e2e of §6, which is also what settles D1. Feature 4 of [arr-settings.md](arr-settings.md), whose shared rules
apply. Needs the language score of [arr-language-formats.md](arr-language-formats.md) (or the user's own
language formats). Probe findings (**P:**) are from [arr-settings-probe/probe-output.txt](arr-settings-probe/probe-output.txt).

## 1. Goal

German releases often appear hours or days after the English ones. Without a delay the *arr grabs the first
acceptable release, usually English; predatarr then finds an `audio` violation, spends a search, and the
*arr downloads the whole film again when the German release turns up. A delay profile makes the *arr wait
before grabbing; its "bypass if above custom format score" lets a release that already scores the wanted
language through at once. So for items whose target wants a non-English language:

- an English release waits `delay_minutes`;
- a German release (scored by the language format) is grabbed immediately;
- if nothing German comes within the delay, the best release is grabbed as before, and the hunt's upgrade
  path still applies.

Not goals: delays for items whose target is English (they keep the user's default delay profile), protocol
preferences, writing tags onto items.

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| Use the tags that already select a target | Target assignment is "default target + tag → target" (SPEC §4.1); those tags already mark which items want which language, and delay profiles select by tag | Tagging items: a write to every movie and series, against the user's own tagging |
| One managed delay profile per instance, marked by a tag | **P:** delay profiles have no name (`enableUsenet enableTorrent preferredProtocol usenetDelay torrentDelay bypassIfHighestQuality bypassIfAboveCustomFormatScore minimumCustomFormatScore order tags id`). predatarr proves ownership by a marker tag `predatarr-delay` in the profile's tags; no item carries it | Remembering the id only: a restored *arr database would hand predatarr someone else's profile |
| The default delay profile only with its own switch | **P:** a profile without tags cannot be created ("'Tags' must not be empty"); the untagged default (`order` 2147483647) is the user's and applies to every item | Changing it silently |
| Skip a tag another delay profile already lists | Two profiles on one tag make the result depend on their order | Taking the tag over |
| `bypassIfHighestQuality: false` | An English release in the profile's best quality would otherwise skip the wait, which defeats it | Copying the default profile's `true` |

## 3. Desired state

1. **Language tags**: the instance's assignment tags whose target wants an audio language other than English
   (the wanted languages of [arr-language-formats.md](arr-language-formats.md) §3, step 2).
2. **Bypass score**: the lowest positive score of a format that scores one of those languages in the profiles
   of the tagged items: predatarr's `formats_score` when its formats are applied, else the user's own language
   format scores the preflight found. No such score: the plan is blocked `no_language_score` (a delay
   without a bypass would hold German releases too).
3. **The managed profile**:

| Field | Value |
|---|---|
| `tags` | the language tags not listed by another delay profile, plus the marker tag `predatarr-delay` (created when missing, like index sync's tags) |
| `usenetDelay`, `torrentDelay` | `delay_minutes` (setting, 1 – 10 080, default 360); download links outlast it ([indexer proxy §5.2](indexer-proxy.md)) |
| `enableUsenet`, `enableTorrent`, `preferredProtocol` | copied from the user's default delay profile, so protocol choices stay the user's |
| `bypassIfHighestQuality` | `false` |
| `bypassIfAboveCustomFormatScore`, `minimumCustomFormatScore` | `true`, the bypass score |
| `order` | as the *arr assigns it on create (**P:** a new tagged profile gets order 1, ahead of the default) |

4. **The default target** (items without an assignment tag): only with `delay_default_profile` (default off),
   the user's default delay profile gets the same delay, bypass and score; the old values are recorded in
   `arr_change` (object `delayprofile:<id>`) and put back on removal when still unchanged. With the switch
   off and a default target that wants a non-English language, the preview says that untagged items are not
   covered.

No language tags and the switch off: nothing to manage; an existing managed profile is deleted.

## 4. Modes, plan, apply

`delay_mode`: `off` (default) | `propose` | `auto`, exactly as `formats_mode` (Apply with a plan hash, `409
plan_changed`; `auto` after each sync; switching off asks Remove or Keep).

Plan from one read of `GET /api/v3/delayprofile` and `GET /api/v3/tag`: `create`, `update` (tags, delays,
bypass, protocol fields drifted), `delete` (nothing to manage, or a second profile carrying the marker),
`change_default`, `restore_default`. Apply: create the marker tag if needed, then `POST`/`PUT
/api/v3/delayprofile[/{id}]` with the whole object, `DELETE /api/v3/delayprofile/{id}`.

A delay profile is predatarr's if its tags contain the marker tag's id. Anything else is never changed,
except the default profile under §3 step 4.

Guard allowlist: `POST /api/v3/delayprofile`, `PUT` and `DELETE /api/v3/delayprofile/{digits}`. The
applier refuses to `PUT` a profile without the marker unless it is the default profile and
`delay_default_profile` is on, and then only the four fields of §3 step 4 may differ from what it read.

## 5. Data model, API, GUI

- Table `arr_delay` (`instance_id` PK, `last_applied_at`, `last_error`, `updated_at`): how the last write
  went. A failed write stays until one works, or until an apply finds nothing to write. The profile itself
  is found by its marker tag on every read, so no id is stored. Default-profile changes in `arr_change`.
- Settings in `InstanceSettings`: `delay_mode`, `delay_minutes`, `delay_default_profile`. A restore keeps the
  local `delay_mode`.
- `GET /instances/{id}/delay` → `{mode, minutes, default_profile, plan_hash, in_sync, blocked?, bypass_score?,
  action, changes, tags: [{label, target, covered, why_not?}], default_uncovered, left, managed,
  last_applied_at?, last_error?}`; `managed` says, live from the read, that something of predatarr's is in
  the *arr, whatever the mode;
  `POST /instances/{id}/delay/apply {plan_hash}`; `POST /instances/{id}/delay/remove`. Audit-logged.
- GUI: Settings tab, section *Delay for the wanted language*: mode, minutes, the default-profile switch.
  The plan (tags covered and why others are not, the bypass score, the changes) with Apply and Remove is on
  the Preflight tab, below the language formats it depends on, with the last failed write. Saving the section
  switched off while `managed` asks Keep or Remove (the settings save first, then the delay goes before the
  formats, whose score it depends on); a read that fails asks too.

## 6. Tests

| Where | What |
|---|---|
| unit | planner: tags from assignments; English-only targets skipped; tag used by another profile skipped; marker test; bypass score from predatarr's or the user's formats; `no_language_score`; default profile only with the switch, restore only when unchanged |
| `tests/delay_api.rs` (mock *arr) | apply creates the marker tag and the profile with the whole body; drift repaired in `auto`; remove deletes only the marked profile and restores the default; guard refuses a write to an unmarked profile |
| e2e (real Radarr, mock Torznab indexer) | after apply, a German release found by RSS sync for a tagged movie is grabbed at once while an English one waits in the queue with status `delay` |

## 7. Probe results

- Default delay profile in both apps: `{enableUsenet: true, enableTorrent: true, preferredProtocol: usenet,
  usenetDelay: 0, torrentDelay: 0, bypassIfHighestQuality: true, bypassIfAboveCustomFormatScore: false,
  minimumCustomFormatScore: 0, order: 2147483647, tags: []}`.
- `POST /delayprofile` with a tag → 201, read back as sent with `order: 1`. Without tags → 400 "'Tags' must
  not be empty".
- An English release pushed for a movie carrying the tag waits: rejection "Waiting for better quality
  release", queue status `delay`.
- A German DL release pushed afterwards (score 100, the bypass score) was **not** grabbed through the push
  API: "Release containing at least one matching movie is already pending, delaying pushed release". The push
  path treats a pending release differently from RSS sync, so the bypass is to be verified by the e2e test of
  §6 through a real RSS sync before D1 ships.

## 8. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | Does the bypass grab a German release while an English one is pending (RSS path)? | Verify in the e2e first; if not, the feature only shortens the time an English release blocks, and the default `delay_minutes` should be smaller |
| D2 | Default delay of 6 h? | Yes; German releases of new films often arrive within hours, of older ones days later, when the upgrade path takes over |

## 9. Milestone

| | Delivers | Exit criterion |
|---|---|---|
| D1 | Planner, applier, guard rules, settings, API, GUI section, tests, README | `tests/delay_api.rs` passes and the e2e of §6 shows the bypass |
