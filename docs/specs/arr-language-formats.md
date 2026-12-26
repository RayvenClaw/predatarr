# Language custom formats: make the *arr want the language the target wants

Status: built (2026-10-25) through F2, except the e2e of §10. Feature 2 of [arr-settings.md](arr-settings.md), whose shared rules
apply. Probe findings (**P:**) are from [arr-settings-probe/probe-output.txt](arr-settings-probe/probe-output.txt).

## 1. Goal

The preflight (SPEC §6.2) marks an audio finding `blocked: profile_ignores_language` when the item's quality
profile has no custom format that scores the wanted language above 0, or when its "Upgrade Until Custom
Format Score" is already reached. Such a finding is never hunted: the *arr would grab an English release
as readily as a German one, and would not import a German one over an English file. Today predatarr shows
what to click. This feature does the clicking:

- one managed custom format per wanted language, `German Audio (predatarr)`: a single required Language
  specification;
- a positive score for it in exactly the profiles whose items want that language, by the language's rank
  in the target (§3.4): German + English, German, English scores German 1000 and English 100;
- the profile's `cutoffFormatScore` raised to the score of the target's weakest preferred alternative when
  it is lower (otherwise the *arr stops upgrading at score 0);
- in Radarr, the profile's own `language` set to *Any* where it would reject the wanted language;
- optionally, "Upgrades Allowed" switched on in those profiles.

Then the *arr ranks the wanted language first by itself, a German release counts as an upgrade over an
English file, the finding is no longer blocked, and the hunt can fix it.

This changes how the *arr ranks every release in the touched profiles. So it starts in `propose`: the plan
is shown as a profile × language preview and nothing is written until **Apply**.

Not goals: a Recyclarr/TRaSH replacement (no other formats, no quality definitions); scoring subtitles (the
*arr cannot see a subtitle from a release name); changing a profile's qualities, its cutoff quality, or a
score of a format predatarr does not own.

## 2. Design decisions

| Decision | Why | Rejected |
|---|---|---|
| One format per language, shared by all profiles | **P:** a new format appears in every profile at once with score 0, so a format is cheap and only the score decides; one per language keeps the name provable | One format per (profile, language) |
| Only the wanted language, by name | **P:** `German.DL` parses as `[German, English]` and matches a German format; a plain title parses as English | Scoring "not English" (negated specs): penalises every release the parser gets wrong |
| Leave profiles that already score the language | A user's own German format (TRaSH's "German DL", say) already does the job; a second one would add its score on top | Replacing the user's format |
| Raise `cutoffFormatScore`, never lower it | **P:** the default "Any" profile has `cutoffFormatScore` 0: a file at 0 already meets it, so nothing scores as an upgrade | Leaving the cutoff (the feature would do nothing on default profiles) |
| Radarr's profile `language` set to *Any* by default in the plan | **P:** Radarr's default profiles use `language: Original`, and a German release for an English film is then rejected outright ("Original Language (English) is wanted, but found German"), whatever its score. Without this the feature does nothing for most German households. Sonarr 4 has no profile language (**P:**) | Leaving it: every German release stays rejected |
| `upgradeAllowed` only with its own switch | **P:** the default profiles ship with `upgradeAllowed: false`. Switching it on lets the *arr replace files for *every* reason, not only language: the user decides | Switching it on silently |
| Remember what a profile field held before | Switching the feature off can put back exactly what predatarr changed, and nothing that changed since | Leaving changes behind; resetting to defaults |

## 3. Which languages, which profiles

1. **Targets in use**: the instance's default target and tag overrides (SPEC §4.1) that resolve at least one
   item.
2. **Wanted languages** of a target: the concrete audio codes of its `accept` alternatives (`any_of` and
   `all_of`). With `upgrade_until = N`, only alternatives 1–N (the preferred ones). `$original` is not a
   language and is skipped (§12 D1). A code with no *arr language of that meaning (**P:** Radarr knows 60,
   Sonarr 48 languages) is reported and skipped.
3. **Profile × language rows**: a row for every (profile, language) where at least one item on that profile
   resolves to a target wanting the language: the same rows as the preflight matrix (`PreflightReport`).
4. Per row, the **desired score** of predatarr's format for that language:
   - `0` if the profile already scores the language above 0 through a format predatarr does not own (the
     row names it: "already scored by *German DL*");
   - else `formats_score` (default 1000, range 1–100 000) divided by 10 per **rank**, never below 1:
     rank 0 gets 1000, rank 1 100, rank 2 10.
   The rank comes from the target's preferred alternatives in order (`formats::ranks`): a language that is
   enough alone (`any_of`, or an `all_of` of one) ranks by the first alternative that takes it alone, and
   the languages of one `any_of` share a rank; a language wanted only together with others ranks below all
   of those. So German + English, German, English gives German rank 0 and English rank 1, and the *arr
   ranks German + English (1100) over German (1000) over English (100): each rank's score is above the sum
   of all lower ones. When several targets on one profile rank a language differently, the higher rank
   wins. Profiles in no row keep predatarr's formats at 0 (the *arr's own default for a new format).
   Rejected: one score for every wanted language (until 2026-11-05). German and English both got 1000, so
   an English file already met the cutoff and the *arr never took a German release over it, while the
   target still wanted one.
5. **Cutoff**: with `formats_raise_cutoff` (default on), a profile with a row scored above 0 gets the
   score of each target's **weakest preferred alternative** (an `all_of` scores the sum of its languages,
   an `any_of` its lowest scored one; a language scores predatarr's format plus the user's formats for it),
   the highest of them when several targets share the profile. With the target above and `upgrade_until =
   2`: min(1100, 1000) = 1000, so an English-only file (100) is upgraded and a German one is not; with
   `upgrade_until = 3` English alone is enough and the cutoff is 100. A cutoff the user set is never
   lowered; one predatarr raised earlier (recorded, unchanged since) may move down, but not below what the
   profile held before.
6. **Upgrades**: with `formats_allow_upgrades` (default off), such a profile with `upgradeAllowed: false`
   gets `true`. Off, the row stays blocked `upgrades_disabled`, as today.
7. **Profile language** (Radarr): with `formats_profile_language_any` (default on), a profile in a row whose
   `language` is neither *Any* (-1) nor the row's language gets `{id: -1, name: "Any"}`. A profile on
   *Original* where every item of the row is originally in the wanted language is left alone.

### 3.0 A new preflight reason

Independent of the mode, the preflight learns `profile_language_rejects` (Radarr): the item's profile has a
`language` that is neither *Any* nor a wanted language, and, for *Original*, the item's original language is
not a wanted one. Such an audio finding is blocked like `profile_ignores_language` (its fix text names the
setting), because no search can succeed. This makes some findings `blocked` that are hunted today without
any chance of success.

### 3.1 The managed format

| Field | Value |
|---|---|
| `name` | `<*arr language name> Audio (predatarr)`, e.g. `German Audio (predatarr)` (**P:** names are unique: "Must be unique.") |
| `includeCustomFormatWhenRenaming` | `false` |
| `specifications` | exactly one: `{name: <language>, implementation: "LanguageSpecification", negate: false, required: true, fields: [{name: "value", value: <*arr language id>}, {name: "exceptLanguage", value: false}]}` |

A format is predatarr's if its name ends in ` (predatarr)` **and** it has exactly that one specification,
whose language is the one its name says. A format that fails the test is the user's: never changed or
deleted, and if it takes the name predatarr wants, the row says so ("rename *German Audio (predatarr)* in the
*arr").

## 4. Modes (per instance)

| `formats_mode` | Behaviour |
|---|---|
| `off` (default) | Writes nothing. The preflight tab shows which rows predatarr could fix, with a link to switch it on |
| `propose` | The plan is computed after every sync and shown on the preflight tab; **Apply** writes exactly the previewed plan (its hash is sent back; a plan that changed since answers `409 plan_changed` with the new one) |
| `auto` | The plan is applied after every sync when it is not empty: new wanted languages get formats, drift is repaired, obsolete formats go |

Switching from `propose`/`auto` to `off` asks whether to **remove** predatarr's formats and undo its profile
changes (§6.3) or **keep** them as they are (they stay predatarr's and are picked up again when switched on).

## 5. Plan and apply (`src/arrcfg/formats.rs`: a pure planner; `src/arrcfg/mod.rs`: the applier)

Plan, from one read of `GET /api/v3/customformat`, `GET /api/v3/qualityprofile`, `GET /api/v3/language`
(the sync's metadata cache is reused when it is under 60 s old) and the stored changes:

| Action | When |
|---|---|
| `create_format(lang)` | a wanted language has no managed format |
| `set_score(profile, format, from, to)` | a row's desired score differs from the profile's |
| `raise_cutoff(profile, from, to)` | §3 step 5 |
| `allow_upgrades(profile)` | §3 step 6 |
| `language_any(profile, from)` | §3 step 7 |
| `delete_format(id)` | a managed format whose language nobody wants any more (**P:** deleting a format also drops it from every profile) |
| `restore(profile, field, to)` | a recorded change whose reason is gone, when the field still holds what predatarr set |

Apply, in this order, stopping at the first *arr error (each step is idempotent, so the next run continues):

1. `POST /api/v3/customformat` for each create.
2. Re-read the profiles (the new formats are in them at score 0, **P:**).
3. For each profile with a change: take the freshly read profile, change only the listed fields, `PUT
   /api/v3/qualityprofile/{id}` with the **whole** object (**P:** a partial body is refused with 400 "'Name'
   must not be empty"). Record each change (`before`, `after`).
4. `DELETE /api/v3/customformat/{id}` for each delete; then restores (step 3's way).
5. Re-read the metadata and re-evaluate the instance, so findings that were blocked become hunt candidates
   at once.

The planner runs under the instance lock; apply is not limited by quiet hours (it sends no search).

### 5.1 What the guard allows

`POST /api/v3/customformat` (body name ends in ` (predatarr)`), `PUT` and `DELETE /api/v3/customformat/{digits}`,
`PUT /api/v3/qualityprofile/{digits}`. The profile `PUT` is checked in the applier against the profile it read
a moment before: only `formatItems[].score` of managed formats, `cutoffFormatScore`, `upgradeAllowed` and
`language` may differ, otherwise the write is refused before it is sent (a bug cannot rewrite a profile).

## 6. Data model (migration `0031_arr_formats.sql`, STRICT)

| Table | Columns |
|---|---|
| `arr_formats` | `instance_id` PK; `last_applied_at`, `last_result` (what the last apply did), `last_error`. Which formats are predatarr's is read from the *arr each time (§3.1), not stored |
| `arr_change` (shared with [arr-extra-files.md](arr-extra-files.md)) | `instance_id`, `object` (`profile:<id>`, `mediamanagement`), `field` (`score:<format id>`, `cutoffFormatScore`, `upgradeAllowed`, `language`, …) PK triple; `feature` (`formats`, `extra_files`), `before_json`, `after_json`, `changed_at` |

Settings (in `InstanceSettings`, validated like the others): `formats_mode` (`off`/`propose`/`auto`),
`formats_score` (1–100 000, default 1000), `formats_raise_cutoff` (default true), `formats_allow_upgrades`
(default false), `formats_profile_language_any` (default true; Radarr only). A configuration restore applies the numbers and switches but **keeps the local
`formats_mode`** (§2 of the umbrella spec).

### 6.3 Removing

`remove` (switching off with Remove, or the **Remove predatarr's formats** button) plans: delete every managed
format; restore every recorded `cutoffFormatScore`, `upgradeAllowed` and `language` whose current value is
still the recorded `after`; drop the records. A field someone changed since is left alone and listed as such.

## 7. HTTP API (`/api/v1`, session cookie or `X-Api-Key`; writes audit-logged)

| Endpoint | |
|---|---|
| `GET /instances/{id}/formats` | `{mode, score, raise_cutoff, allow_upgrades, plan_hash, rows: [{profile_id, profile_name, items, language, language_name, score_before, score_after, scored_by?, cutoff_before, cutoff_after, upgrade_allowed_before, upgrade_allowed_after, language_before?, language_after?, fixable_after, reason_after?}], formats: [{language, name, arr_id?, action}], unmanaged: [names], skipped_languages: [codes]}` |
| `POST /instances/{id}/formats/apply` | `{plan_hash}`; `409 plan_changed` with the current plan when it differs; result per action |
| `POST /instances/{id}/formats/remove` | §6.3; returns what it did and what it left |

Settings are changed with the existing `PATCH /instances/{id}` (`settings.formats_*`).

## 8. GUI

The **Preflight** tab gets a panel above the matrix, *Fix with predatarr*:

- `off`: "predatarr can fix 4 of these rows by adding a German custom format to 2 profiles", with **Turn on
  in Settings**.
- `propose`: the plan as a table (profile, language, items, score 0 → 1000, cutoff score 0 → 1000,
  upgrades, fixable after), the formats it creates or deletes, **Apply**, and a note that this changes how
  the *arr ranks every release in those profiles.
- `auto`: "Applied automatically; last change 2 h ago", with the same table read-only.
- Every row that stays blocked says why (upgrades off and `formats_allow_upgrades` off; the language is
  already scored by a user format; no *arr language for the code).

Settings tab, feature section *Language formats*: mode, score, the two switches, **Remove predatarr's
formats**.

## 9. Interplay

- **Release filter**: it scores releases with the instance's custom formats the way the *arr does, and
  judges Language conditions too. It reads predatarr's formats like any other, so it drops a release only
  where the *arr, scoring with the same formats, would refuse it as well.
- **Queue automation** compares custom-format scores as the *arr reports them; a German download now scores
  higher, which is what its "verifiably better" check wants.
- **Delay profiles** ([arr-delay-profiles.md](arr-delay-profiles.md)) use the lowest score a format gives a
  wanted language other than English as their bypass score: `formats_score` for German in the target above.
- **MULTi releases**: **P:** `MULTi` parses as English only, so such a release gets no language score. The
  *arr's per-indexer `multiLanguages` setting (**P:** in the Torznab schema) tells it what MULTi means; all of
  predatarr's indexers share one entry, so it is said per indexer and release instead (§12 D2).

## 10. Tests (all in containers, SPEC §11)

| Where | What |
|---|---|
| `src/arrcfg/formats.rs` unit tests | planner, table-driven: new language → create + score + cutoff; ranks (enough alone before only together, shared `any_of` rank) and their scores; cutoff from the weakest preferred alternative, the highest of several targets, own raise lowered but never a user's; user format already scoring → score 0 and `scored_by`; `upgrade_until` limits languages; `$original` skipped; unknown language skipped; profile in no row → 0; cutoff only raised; upgrades only with the switch; obsolete language → delete + restore; restore skipped when the field changed since; managed test (name, one spec, language matches); unmanaged name clash |
| `tests/formats_api.rs` (mock *arr) | apply sends POST format, then a full-profile PUT that differs only in the allowed fields; `plan_changed` on a stale hash; `auto` applies after a sync; `remove` deletes and restores; guard refuses a profile PUT that changes anything else; audit rows; restore keeps the local mode |
| e2e with real Radarr and Sonarr (not written yet) | apply on the e2e library: the *arr's `/api/v3/parse` of a German DL title scores the German and English format scores, the preflight row turns OK and the blocked finding becomes a violation the hunt may pick; remove deletes the format and puts the cutoff back |

## 11. Probe results

- Language specification fields: `value` (select) and `exceptLanguage` (checkbox). Options include `-2
  Original`, `0 Unknown`, `1 English`, `4 German`, `8 Japanese` (Radarr also `-1 Any`); 60 in Radarr, 48 in
  Sonarr.
- `POST /customformat` → 201; the format is at once in every profile's `formatItems` with score 0. A second
  format with the same name: 400 "Must be unique.".
- Profile fields: `cutoff cutoffFormatScore formatItems id items minFormatScore minUpgradeFormatScore name
  upgradeAllowed`, plus `language` in Radarr. The default "Any" profile: `upgradeAllowed=false`,
  `minFormatScore=0`, `cutoffFormatScore=0`, `minUpgradeFormatScore=1`.
- `PUT /qualityprofile/{id}` with the whole read-back profile, score and cutoff changed → 202, read back as
  sent. With only `id` and `formatItems` → 400.
- `GET /api/v3/parse?title=The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP`: languages `[German, English]`,
  matches the format; score 0 before scoring, 100 after. A title without a language tag: `[English]`, no
  match. `MULTi`: `[English]`, no match. Same in Sonarr.
- `DELETE /customformat/{id}` of a scored format → 200; no profile lists it afterwards.
- Radarr's default profile language is `Original`; a pushed German DL release for an English film is rejected
  "Original Language (English) is wanted, but found German" although it scores 100. Sonarr's profile has no
  `language` field.

## 12. Open decisions

| # | Question | Recommendation |
|---|---|---|
| D1 | `$original` audio: score the *arr's `Original` language (-2)? | Not in v1. "Original" is per item; for an English film it would boost English releases in a German household's profile. Revisit with per-target profiles |
| D2 | Should index sync set its entries' `multiLanguages` to the wanted languages? | Decided 2026-12-26: no. One entry stands for all indexers of a protocol, and MULTi means something else on each. It is set per indexer in predatarr and sent with each release (indexer-proxy §5.13) |
| D3 | Should `formats_profile_language_any` default to on? It widens what the profile accepts to every language | Yes: the change is listed in the preview and only applied by Apply (or `auto`, which the user chose); off, the rows stay blocked `profile_language_rejects` |

## 13. Milestones

| | Delivers | Exit criterion |
|---|---|---|
| F1 | Planner, applier, guard rules, settings, API, unit and integration tests, the preflight reason of §3.0 | `tests/formats_api.rs` passes; a mock *arr profile is changed only in the allowed fields |
| F2 | Preflight panel, settings section, README, e2e with real Radarr and Sonarr | `e2e_formats` passes: a German title scores, the row turns OK, remove restores |
