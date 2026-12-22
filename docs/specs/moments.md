# Moments

Status: built. Code: `src/db/moments.rs`, `src/http/routes/moments.rs`, `web/src/pages/watch/moments.ts`,
`web/src/pages/watch/Moments.tsx`, `web/src/pages/moments/`.

A moment is a spot in a video with an optional note. It is saved in the player, stands there as a pin on
the seek bar, and is listed with all others under **Media → Moments**, one press away.

## What it belongs to

- **A person.** Each sees and changes only their own (`owner`, the principal as the audit log names it).
  Renaming a user moves them; deleting a user or revoking an API key deletes them. A viewer
  ([SPEC §8.1.2](../SPEC.md)) keeps their own too.
- **An entry of the NZB library.** Without the NZB there is nothing to come back to, and the server keeps
  no name of a release nobody saved ([streaming §24](streaming.md)). So the first moment of an unsaved
  release saves the release as well, which the box says beforehand. Deleting the entry deletes its
  moments; the question before that says so.
- **One video of it.** A season pack holds many. The moment stores the file's name and is matched by the
  key places are kept under (film or episode, [streaming §43](streaming.md)), so it survives the entry's
  NZB being replaced by another copy, whose timing may differ a little. A release with a single video needs
  no match. The key itself is not stored: a rotated secret key would orphan every moment.

Table `moment` (0135). At most 1000 per person; a full list refuses, since what was typed by hand must not
be forgotten in silence. Not in the configuration export, which holds no users; a snapshot has it.
Notes and names are in no log and not in the AI API.

## In the player

- **Pins** on the skin's seek bar, their point at the spot. The note of the pin under the pointer (within
  8 px) shows in the skin's own preview, above the chapter and the time; dragging over it shows it too,
  on a touch screen as well. A press within reach goes to the exact spot. The pins take no pointer
  themselves: they would block dragging, above all right after a jump, when the handle stands on one.
- **A button** in the control bar opens a box with the time it was pressed at (5 s earlier or later with a
  press each, as one always presses late), a note, and the moments of this video: go there, change the note,
  delete. The film plays on. The box is part of the player, so it works in full screen.

## The way back

The list links to `/watch/library/{entry}?from=moments&moment={id}`. The watch page asks where that is
(`GET /moments/{id}`), plays the right file of a pack through the file list's routes, starts at the spot
without the question about resuming, and takes `moment` out of the address, so a reload goes on from where
the viewer is. A moment that is gone lets the film play, with a word about it.

## API

| Route | |
|---|---|
| `GET /moments` | all of the caller's, newest first |
| `GET /moments/{id}` | where it is: entry, time, the video's `resume_key` |
| `PATCH, DELETE /moments/{id}` | change the note, delete |
| `GET /stream/{id}/moments` | those in the video that plays, in playing order |
| `POST /stream/{id}/moments` | `{at_ms, note}`; 409 `not_saved` before the release is in the library, 409 `moments_full` |

`at_ms` lies within the video (one second of grace); a note is at most 200 characters without control
characters. The server takes the video from the stream, not from the caller.

## Tests

`src/db/moments.rs` (cap, deleted entry), `tests/nzb_library_api.rs` (`moments_…`, `a_moment_in_a_season_pack_…`:
real streams from a mock news server), web `Moments.test.tsx`, `MomentsPage.test.tsx`, and in Chromium
`web/e2e-mocked/moments.audit.ts` (pins, note, press, drag, box and list on a wide player and two phones).
Not verified: a real film from a real server, Safari, Firefox, a finger on a real phone.
