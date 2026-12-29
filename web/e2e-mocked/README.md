# Mocked-API browser audits

Real Chromium (pinned Playwright image) against the built GUI with `/api/v1` answered from the
OpenAPI document (`synth.ts`) plus per-spec overrides. No server, no data. Each `*.audit.ts` walks
scenes (`scene.ts`) at 1280x800 and 390x844 (touch), light and dark, and fails on: console errors,
sideways overflow, text clipped without an ellipsis, controls under 24 px on the phone, a missing
focus ring, a dialog that does not take focus or close with Escape.

    # build the GUI once (web container), then run:
    docker run --rm -v "$PWD":/src:Z -v <pnpm volume>:/pnpm-store -v <node_modules volume>:/src/web/node_modules \
      -w /src/web predatarr-web-dev:local sh -c 'pnpm install --frozen-lockfile && pnpm exec vite build --outDir /out' ...
    sh web/e2e-mocked/run.sh <dist dir> <node_modules volume> [spec names]

Kept out of `e2e/` because the CI `ui` run there needs the real stack. Not run in CI.

`shaders.audit.ts` is different: it checks the watch page's picture shaders (docs/specs/streaming.md
§41) with WebGL2 on SwiftShader, every preset against pictures with a known answer and the player with
a canvas stream as its video, under the CSP read from `src/http/mod.rs`. Its screenshots go to
`$SHOTS`.

`chapters.audit.ts` checks the watch page's chapters (docs/specs/streaming.md §39) in the skin's own
controls: the seek bar cut at the chapter boundaries, the name over the pointer, the chapter that
plays in the control bar and its list, and that they survive hls.js emptying the text tracks for
another playlist. Its playlists are real and their segments never answer.

`moments.audit.ts` checks saved spots (docs/specs/moments.md) the same way: the pins on the seek bar, the
note over the pointer, a press and a drag on a pin, the box in the player and the list page.

`search.audit.ts` runs one manual search from the start to its filters at 390, 320 and 1280 px:
a phone gets each release as a card inside the screen's width with a sort menu, folded indexer
progress and a button that closes the filters; a desktop keeps the table. Screenshots go to `$SHOTS`.

`mobile.audit.ts` checks what a phone does that a narrow window does not: every page upright and on
its side (390, 320, 844 and 667 px wide) for sideways overflow, the bottom bar and fields iOS would
zoom into; Findings and Logs scrolling with the page; dialogs opening without the keyboard.
`phone.audit.ts` scrolls the menu and the side sheets to their end.

`zoom.audit.ts` fails when a phone could zoom a page out, that is when anything on it is wider than
the screen: every page at 390 and 320 px, with plain names and with names that have no space to break
at (`hardStrings` in `synth.ts`), then everything a page unfolds or opens at 360 px. It names the
elements that stick out. `routes.ts` lists the pages for the audits that visit them all: a new page
goes there.

`touch.audit.ts` holds a phone to what a finger needs: on every page a control is at least 40 px
high on a touch screen, a tick box 22 px and a link that stands by itself 32 px; the bottom bar
holds the page links and the menu and nothing lies under it; a card's figures stand two to a row.
It also presses every button that opens a menu, dialog or drawer on each of those pages and
measures what opened (about four minutes), and checks the phone's Findings filter row, a long
dialog's buttons and the watch page's folded details.

A phone scene's picture is taken with the window grown to the page's height: Chromium's own
full-page capture drops the touch emulation and showed a mouse's control sizes.

`align.audit.ts` measures what has to be level or in view: a table row's text against its buttons, the
headings of Findings, the sidebar's connection icon, the chosen tab's line, the NZB library's buttons
from 768 to 1100 px, Export on every target, the dashboard's and Why stuck's counts, the request
log's filters, a dialog's and the finding drawer's ✕, a table's first words under its card's
title, and an activity row on a touch screen.

`fit.audit.ts` looks between the widths the others use: every page at nine widths from 320 to 2560 px, its
folded sections open, with the clock set so that times are at their longest ("59 minutes ago"). It fails
when a page is wider than its window, a table has columns out of view (one of ten columns may scroll from
1024 to 1279 px), a heading does not stand over its column, fields side by side are not level, a choice is
cut or a word is broken in two. It reads every page with one of everything (`countsAre` in `synth.ts`) for
"1 searches", and holds the logs to their end while long lines come in.

`desk.audit.ts` covers a tablet and a desktop: seven pages of tables from 768 to 1200 px (no sideways
overflow, every row button in view), the gaps in Settings, side-by-side fields in dialogs, the
laptop sidebar and the NZB viewer.
