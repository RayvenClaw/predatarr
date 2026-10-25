# *arr settings: what predatarr manages in Radarr and Sonarr

Status: built (2026-10-25): all five features below are implemented and on main. Not run: the real-*arr e2e tests the feature specs list (they need the shared `compose.test.yaml` stack); the probe covered the *arr side. Companion to [SPEC.md](../SPEC.md). The umbrella for five feature
specs; each has its own document and milestone, built in this order:

| # | Spec | What predatarr does in the *arr | Writes |
|---|---|---|---|
| 1 | [arr-webhook.md](arr-webhook.md) | Adds one `Webhook (predatarr)` connection, so imports, grabs and file changes reach predatarr in seconds | one notification entry |
| 2 | [arr-language-formats.md](arr-language-formats.md) | Creates language custom formats and scores them in the profiles whose items want that language | custom formats it owns, their scores, a raised cutoff score |
| 3 | [arr-extra-files.md](arr-extra-files.md) | A **Fix this** button that turns on *Import Extra Files* and lists the subtitle extensions | two fields of media management |
| 4 | [arr-delay-profiles.md](arr-delay-profiles.md) | A delay profile for the tags that select a non-English target, bypassed by the language score of 2 | delay profiles it owns |
| 5 | [arr-health.md](arr-health.md) | Reads the *arr's own health checks and shows them where a hunt's problems are shown | nothing |

The probe in [arr-settings-probe/](arr-settings-probe/) (`sh docs/specs/arr-settings-probe/probe.sh`,
about 10 min, Docker only) ran these against the pinned e2e images, Radarr 6.4.4.10685 and Sonarr
4.0.20.3014; its output is [probe-output.txt](arr-settings-probe/probe-output.txt), and each spec quotes the
findings it rests on (marked **P:**).

## 1. Why predatarr writes into the *arr at all

SPEC §6.2 already knows when an *arr setting stops a hunt from ever succeeding (`profile_ignores_language`,
`extras_not_imported`, …) and tells the user what to click. The index sync showed that predatarr can own
entries in an *arr safely: a narrow allowlist, entries it can prove are its own, a preview, and nothing
switched on by an upgrade or a restore. These five features apply the same model to the settings that
decide whether a language hunt can work. They never take a decision away from the *arr: it still parses,
scores, grabs and imports (SPEC §6.3 stands).

## 2. Rules every feature follows

| Rule | What it means |
|---|---|
| **Off until switched on** | A new setting starts `off` (no write, ever). An upgrade, a restore from backup or a new instance never switches a write on; a restore never switches one off either (as for index sync, indexer-proxy.md §6.4). |
| **Look before writing** | Every feature that writes has a preview that lists exactly what would change, field by field. `propose` computes the plan on every sync and waits for **Apply**; `auto` applies it by itself. |
| **Own entries are provable** | predatarr changes or deletes an *arr entry only when it can prove it made it: the name ends in ` (predatarr)` **and** a second, feature-specific property holds (webhook: its URL is this instance's hook URL; custom format: one Language specification of the language it is named for; delay profile: only predatarr's own tag). Anything that fails the test is listed as *not managed* and left alone. |
| **User-owned fields** | The few fields predatarr changes in something it does not own (a profile's custom-format score of predatarr's format, a raised `cutoffFormatScore`, two media-management fields) are changed on the freshly read object, sent back whole (**P:** a partial `PUT` is refused with 400), and the value they had before is stored, so switching the feature off can put it back if nobody changed it since. |
| **The guard knows each write** | `ArrClient`'s request guard gets an explicit allowlist per feature: method, exact path shape (numeric ids, no query), and for profiles the rule that only the score of predatarr's own formats and the cutoff score may differ from what was read. Today's guard refuses any POST/PUT path containing `file`, which also catches `qualityprofile` and `delayprofile`: those exact paths become allowed exceptions, everything else stays refused. |
| **Audit** | Every create, update and delete in an *arr is an audit event: instance, feature, entry name and *arr id, fields changed; never a secret. |
| **One address per instance** | The webhook (and any later callback) reaches predatarr at the address the instance already uses for the indexer proxy (`indexer_sync.proxy_url`, "the address the *arr reaches predatarr at"). It is edited in one place and shown in both. |
| **Polling stays** | Nothing here replaces the existing reads. A webhook only makes predatarr look sooner; if one stops arriving, the history poll still finds everything. |
| **Errors** | The *arr's validation messages are shown to the admin (they name the field), capped at 500 characters and scrubbed like log lines (no key, no `user:pass@`). |

## 3. What it is not

Not a Recyclarr or TRaSH-sync replacement: no quality definitions (sizes), no naming, no release
profiles, no import lists. No writes to items (movies, series, episodes): tagging thousands of items is
the user's call. No deleting anything predatarr did not create.

## 4. Order and dependencies

1 is independent. 2 is the one with the most effect and the most risk. 3 is independent and tiny. 4
needs 2 (or the user's own language formats, which the preflight already finds) for its bypass score. 5
is read-only; the webhook's health events (1) refresh it at once, but it works without them.
