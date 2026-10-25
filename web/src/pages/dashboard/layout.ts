/**
 * The dashboard's own arrangement: the order of its cards, how many grid columns each spans and,
 * once someone sized it, a fixed height. Kept in this browser's storage, like the theme.
 */
import { useCallback, useMemo, useSyncExternalStore } from "react";

export interface CardLayout {
  /** `instance:<id>` or `discovery`. */
  id: string;
  /** Grid columns spanned, before the screen's own column count caps it. */
  cols: number;
  /** Fixed height in CSS pixels; absent, the card is as tall as its row. */
  height?: number;
}

export const MAX_COLS = 4;
export const MIN_HEIGHT = 160;
export const MAX_HEIGHT = 2400;
/** Dragged heights snap to this, so a card can be made the same height as its neighbour. */
export const HEIGHT_STEP = 8;
/** A card's minimum width, in rem: the grid's column size, and what its column count is told from. */
export const CARD_MIN_REM = 24;

const KEY = "predatarr.dashboard.layout";
const MAX_CARDS = 500;
const ID = /^(?:instance:[1-9]\d{0,15}|discovery)$/;

export const instanceCard = (id: number) => `instance:${id}`;

export const clamp = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n));

export function snapHeight(px: number) {
  return clamp(Math.round(px / HEIGHT_STEP) * HEIGHT_STEP, MIN_HEIGHT, MAX_HEIGHT);
}

/**
 * The stored layout, or none: whatever is not a known card with sizes in range is dropped, since
 * the storage is anyone's to edit and an older version may have written it.
 */
export function parseLayout(raw: string | null): CardLayout[] {
  if (!raw || raw.length > 100_000) return [];
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return [];
  }
  const cards = (data as { cards?: unknown } | null)?.cards;
  if (!Array.isArray(cards)) return [];
  const seen = new Set<string>();
  const out: CardLayout[] = [];
  for (const c of cards.slice(0, MAX_CARDS)) {
    if (typeof c !== "object" || c === null) continue;
    const { id, cols, height } = c as Record<string, unknown>;
    if (typeof id !== "string" || !ID.test(id) || seen.has(id)) continue;
    if (!Number.isInteger(cols) || (cols as number) < 1 || (cols as number) > MAX_COLS) continue;
    const card: CardLayout = { id, cols: cols as number };
    if (height !== undefined) {
      if (!Number.isInteger(height) || (height as number) < MIN_HEIGHT) continue;
      if ((height as number) > MAX_HEIGHT) continue;
      card.height = height as number;
    }
    seen.add(id);
    out.push(card);
  }
  return out;
}

/**
 * The cards in `ids` (the default order), arranged as `stored` says. One the layout does not
 * know yet goes right after the card it follows by default, so a new instance joins the other
 * instances instead of landing after the discovery card.
 */
export function arrange(stored: CardLayout[], ids: string[]): CardLayout[] {
  const present = new Set(ids);
  const out = stored.filter((c) => present.has(c.id));
  for (const [i, id] of ids.entries()) {
    if (out.some((c) => c.id === id)) continue;
    let at = 0;
    for (let j = i - 1; j >= 0; j--) {
      const prev = out.findIndex((c) => c.id === ids[j]);
      if (prev >= 0) {
        at = prev + 1;
        break;
      }
    }
    out.splice(at, 0, { id, cols: 1 });
  }
  return out;
}

/** `cards` with `id` moved to `index`. */
export function moveTo(cards: CardLayout[], id: string, index: number): CardLayout[] {
  const from = cards.findIndex((c) => c.id === id);
  if (from < 0) return cards;
  const to = clamp(index, 0, cards.length - 1);
  if (to === from) return cards;
  const out = cards.slice();
  out.splice(to, 0, ...out.splice(from, 1));
  return out;
}

/** `cards` with `id` sized as `patch` says; `height: undefined` lets it take its row's height. */
export function resize(
  cards: CardLayout[],
  id: string,
  patch: { cols?: number; height?: number | undefined },
): CardLayout[] {
  return cards.map((c) => {
    if (c.id !== id) return c;
    const next: CardLayout = { id, cols: clamp(patch.cols ?? c.cols, 1, MAX_COLS) };
    const height = "height" in patch ? patch.height : c.height;
    if (height !== undefined) next.height = snapHeight(height);
    return next;
  });
}

// One parse per stored string, so the snapshot stays the same object between renders.
let cachedRaw: string | null | undefined;
let cached: CardLayout[] = [];
const listeners = new Set<() => void>();

function read(): CardLayout[] {
  let raw: string | null = null;
  try {
    raw = window.localStorage.getItem(KEY);
  } catch {
    // Storage blocked: the default layout.
  }
  if (raw !== cachedRaw) {
    cachedRaw = raw;
    cached = parseLayout(raw);
  }
  return cached;
}

function write(cards: CardLayout[] | null) {
  try {
    if (cards) window.localStorage.setItem(KEY, JSON.stringify({ cards }));
    else window.localStorage.removeItem(KEY);
  } catch {
    // Not persisted: the page keeps the default layout.
  }
  listeners.forEach((l) => l());
}

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  // Another tab's change shows here too.
  const onStorage = (e: StorageEvent) => {
    if (e.key === KEY || e.key === null) onChange();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(onChange);
    window.removeEventListener("storage", onStorage);
  };
}

/** The layout of the cards in `ids`, a way to store a new one, and a way back to the default. */
export function useDashboardLayout(ids: string[]) {
  const stored = useSyncExternalStore(subscribe, read, () => cached);
  const key = ids.join(",");
  const cards = useMemo(() => arrange(stored, key ? key.split(",") : []), [stored, key]);
  const save = useCallback((next: CardLayout[]) => write(next), []);
  const reset = useCallback(() => write(null), []);
  return { cards, customized: stored.length > 0, save, reset };
}
