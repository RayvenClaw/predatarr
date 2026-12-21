# GUI design

How the web GUI in `web/src` looks and behaves, and the rules a change must keep. Tokens live in `web/src/styles.css`; shared components in `web/src/components/` (`ui/` holds the base set, one file per family, behind one `index.ts`; its shared classes are in `ui.module.css`). `web/src/components/discipline.test.ts` and `tokens.test.ts` enforce the limits marked (test).

## Principles

1. **Dense, calm, utilitarian.** Tone before border: hairlines are faint and only where two same-tone areas touch or on controls; flat fills, no gradients except functional scroll shadows. Plain copy: no marketing language, no exclamation marks.
2. **Navigate by intent.** The sidebar lists seven tasks (Dashboard, Media, Upgrades, Downloads, Discover, Indexing, Setup), defined in `app/nav.ts`. A task of several pages is a disclosure button; the one holding the current page starts open and the others stay folded, with the count of what waits inside. A new page goes under the task it serves, not at the top level.
3. **One primary action per view.** One filled button; everything else is secondary or ghost.
4. **Labels are verbs and outcomes.** "Test connection", "Save target", not "Submit" or "OK".
5. **Say what failed and how to fix it.** Error text names the cause (unreachable, 401, TLS, wrong URL base) and the next step. Generic text only where the backend gives no detail.
6. **Show the effect before it happens.** Changes that affect downloads show a summary first; destructive actions ask, or offer undo.
7. **Explain this app's own concepts where they appear.** Short help beside the concept (`PageHelp`, `HelpTerms`, field hints). Link to docs only if the page exists in `docs/`.
8. **Every screen has all its states:** loading, empty, error, success. A failed save keeps the user's input.
9. **Colour is never the only signal.** A status carries an icon and text as well as a tone.
10. **Keyboard first.** Visible focus, semantic HTML, the quick-jump palette (`QuickJump`) for navigation.

## Tokens

### Colour

Warm paper neutrals (Stone) plus one deep teal accent, and the semantic tones. The palette is called Stone and Teal: regions are told apart by tone (page, section, card) before they are by a border, and the accent is never an app's colour (the Radarr and Sonarr marks are neutral tiles told apart by their icons). Each tone has a foreground (`--ok`, `--warn`, `--danger`, `--info`, `--neutral`) and a tinted background (`--*-bg`). Dark is the default under `prefers-color-scheme: dark`; `data-theme` on `<html>` forces light or dark. Contrast (WCAG AA 4.5:1 text, 3:1 control edges) is asserted for every theme in `tokens.test.ts` (test).

| Role | Tokens |
|---|---|
| Surfaces | `--bg`, `--sidebar-bg`, `--surface`, `--surface-2`, `--surface-hover` |
| Edges | `--border`, `--border-strong`, `--border-control` (inputs, 3:1) |
| Text | `--text`, `--text-muted` |
| Accent | `--accent`, `--accent-hover`, `--accent-contrast`, `--accent-soft`, `--accent-text` |
| Status | `--ok`, `--warn`, `--danger`, `--info`, `--neutral` and `-bg` |

Use tokens in every stylesheet. Chart series (`--viz-1..3`), the brand tile (`--brand`) and the apps' marks (`--kind-radarr`, `--kind-sonarr`) are tokens too. Literal colours remain only in the video player's overlay and white on those tiles.

### Type

Geist (variable, self-hosted) for text, Geist Mono for URLs, keys, regex, release titles and logs. Tabular numerals are on for the whole page.

| Token | Size | Use |
|---|---|---|
| `--fs-xs` | 0.75rem | captions, table meta; the floor (test) |
| `--fs-sm` | 0.8125rem | dense tables, hints |
| `--fs-md` | 0.875rem | body |
| `--fs-lg` | 1rem | subheadings |
| `--fs-xl` | 1.25rem | card titles |
| `--fs-2xl` | 1.625rem | page titles |
| `--fs-3xl` | 2rem | big numbers (tiles) |

No `font-size` below 0.75rem (test); sizes come from the scale, `em` inside text, or the player's own variables (test).

### Space, shape, elevation, motion

- Spacing: `--sp-1` to `--sp-6` (4, 8, 12, 16, 24, 32 px).
- Radius: three tokens, `--radius-sm` (6px: controls, chips, inline marks), `--radius` (10px: cards and panels) and `--radius-lg` (14px: dialogs and sheets). Round shapes (`50%`, `999px`) are for dots and progress tracks only (test).
- Elevation: borders first. Two shadows: `--shadow-sm` (menus, popovers) and `--shadow-lg` (dialogs, drawers). `--ring` is the focus ring (test).
- Motion: 150ms with `--ease`; nothing longer than 300ms; honoured `prefers-reduced-motion`.
- Controls: `--control-h` 36px, `--control-h-sm` 30px; 44px and 40px on coarse pointers. Compact density (`data-density="compact"`, a choice in the Theme menu) lowers them to 32px and 26px and trims rows, cards and the page gap, for a fine pointer only.

### Icons

Lucide only, imported one by one through `components/icons.tsx` (nav, theme, status marks) or from `lucide-react` directly. No emoji, no glyphs as icons, no hand-drawn paths. `Chip` and `Alert` accept the marks `✓ ✕ ⚠ ! i – ? ↻` as strings and draw the matching icon (`StatusIcon`); any other string stays text.

## Components

| Component | File | Rule |
|---|---|---|
| Button | `ui/` | Variants `primary`, `secondary`, `ghost`, `danger`. One primary per view. `busy` shows progress and blocks double submits. |
| Field, Select, Checkbox, input | `ui/` | `Field` wires label, hint and error by id. Errors show after the first attempt, never before. |
| SecretInput | `SecretInput.tsx` | For API keys and passwords: masked, reveal toggle, input props pass through. |
| Chip, Badge, StatusIcon | `ui/`, `icons.tsx` | Tone + icon + text. |
| Table | `ui/` | Dense, sortable columns where the page needs it; becomes cards under 768px. |
| Tabs, Menu, SectionNav | own files | Keyboard-operable; roving focus. |
| Dialog, Modal, Confirm | `ui/Dialog.tsx` | Layers, not duplicates: `Dialog` is the native `<dialog>` primitive, `Modal` adds title, footer and discard guard, `Confirm` adds a trigger and a destructive confirm. |
| Loading, Skeleton, Spinner | `ui/` | `Loading` is the page-level state; `Skeleton` holds a layout; `Spinner` sits inside a button or line. |
| EmptyState, NoMatches, ErrorState, Alert | `ui/` | Say what is missing and what to do. Errors show the request id when there is one. |
| PageHeader, PageHelp, HelpTerms | `ui/` | Every page has a title and, where the page uses app-specific terms, a help block. |

### Controls beyond the basics

| Component | File | Rule |
|---|---|---|
| Switch | `Switch.tsx` | An on/off setting that applies as it flips. A native checkbox with `role="switch"`. A choice saved later with a form is a `Checkbox`. |
| Combobox | `Combobox.tsx` | A long list filtered by typing; wire it in a `Field`. For a short list use `Select`. |
| Tooltip | `Tooltip.tsx` | Text only, never something to click; the control is described by it whether or not it shows. |
| Toast | `Toast.tsx` | A result that needs no decision (a finished save). Errors stay until dismissed. Needs one `ToastProvider` above its users. |
| Stepper | `Stepper.tsx` | Ordered steps with done, in progress, waiting and failed states, each an icon plus a word for assistive tech. The watch page's stream steps use it. |
| RelatedPages | `RelatedPages.tsx` | The row on Activity, Request log, History and Logs that points to the other three. |

Switch, Combobox, Tooltip and Toast have tests but no screen uses them yet: a toggle, a long list, an icon button's hint or a background result adopts them when it needs one. Unused code is not bundled.

## Rules for changes

- Use tokens; if a value is missing, add a token rather than a literal.
- Strict TypeScript, no `any`. API types come from `api/schema.d.ts`.
- Bundle budgets (`web/scripts/bundle-budget.json`) are gates. Justify any raise in the commit.
- A screen change needs a test for the flow it touches, and passes the axe check where the screen is tested (`web/src/test/axe.ts`).
