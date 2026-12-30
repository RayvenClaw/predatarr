# New versions and "What's new"

Status: built (2026-12-30). Companion to [SPEC.md](../SPEC.md) §7.5.

Two things that belong together: an optional check whether a newer predatarr is out, and a window with what a version
changed. predatarr never downloads or installs a version; the image stays the user's to update.

## 1. The check

Off until someone switches it on (Settings → System → **Updates**, `update_check.enabled`, migration 0147). An install
that never does contacts nobody for it.

| | |
|---|---|
| Asks | `GET https://api.github.com/repos/RayvenClaw/predatarr/releases?per_page=30`, fixed in the code |
| Sends | nothing but the request: GitHub sees the address it comes from and `User-Agent: predatarr/<version>` |
| When | once a day (`last_run_at + 86 400 s`), an hour after a failure; at once when it is switched on in the GUI or the app; whenever *Check now* is pressed, also while it is off |
| Route | direct, like discovery: no saved proxy is used |
| Limits | https with verification, no redirects, 45 s, 4 MiB |

- Drafts, pre-releases and tags that are not `vX.Y.Z` are left out. At most 20 versions newer than the running one are
  kept, notes cut at 20 000 bytes on a line's end.
- The link of a release is made from its version number, never taken from the answer.
- What was found is filtered by the running version again on every read, so it is gone the moment the update is in.
- A failure keeps what was known and stores a code: `unreachable`, `rate_limited` (403 or 429: GitHub allows 60 questions
  an hour per address) or `unexpected_answer`. The log has the details.
- Switching the check off forgets what it found.
- A build that is no release (no `PREDATARR_VERSION` at build time) has no place among the versions: nothing counts as
  newer, and the card says so.
- While the check is on it is a job of the status page (`updates`). The switch is part of the configuration backup
  (`update_check`).

**Rejected:** on by default (a self-hosted server should not call out unasked), updating itself (it would need the
Docker socket), and a notification channel event (the button is in view on every page).

## 2. What's new

| Part | Comes from |
|---|---|
| The installed version | `CHANGELOG.md`, built into the binary, so it needs no network and works with the check off |
| Newer versions | the notes of the GitHub releases the check found |

It opens:

- **once after an update**, by itself, with every version since the user last looked. `user.news_seen` holds the version
  they closed it at, so it is once per person, not per browser. Someone who never closed it is told of the last update
  (`version_seen`) if their account is older than that update. Not on the watch page, and not for viewers, API keys or
  sign-ins through a proxy, which have no account here;
- from the arrow beside the brand, which is there only while a newer version is out;
- from Settings → System → Updates, at any time.

Going back to an older version is no news.

The notes are Markdown and come from outside. The web interface builds elements from a small subset (headings, lists,
paragraphs, code, bold, italics, links) and never HTML; only `https:` links open, and one without a host leads to the
file of that version in the repository.

The Android app shows the same under **Settings → Updates**, and a line on its start page when a newer version is out
or the server was updated. It signs in with a key, so it keeps the version it has shown on the phone. It also offers the
release page when a version newer than the app itself is known.

## 3. API

| Endpoint | |
|---|---|
| `GET /system/updates` | the running version, whether the check is on, the newest version if newer, the last check, `unseen` |
| `PUT /system/updates` | `{enabled}`; audited as `update_check_changed` |
| `POST /system/updates/check` | asks now; a failure answers 200 with `last_error` |
| `GET /system/updates/notes` | `available` and `installed`, newest first, with Markdown notes |
| `POST /system/updates/seen` | the signed-in user has seen what is new |

## 4. What a release has to keep to

The window reads `## [X.Y.Z] - YYYY-MM-DD` headings of `CHANGELOG.md`; a test fails when one does not read. A tag whose
changelog still says *Unreleased* shows the version before it.

Tests: `src/updates.rs`, `tests/updates_api.rs`, `web/src/app/News.test.tsx`, `web/src/pages/updates/Markdown.test.tsx`,
and `RulesTest` and `ScreenTest` of the app.
