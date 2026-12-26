/**
 * What is picked in the list, by the rules of a file browser (docs/specs/nzb-library.md): a click picks
 * one, Ctrl adds or drops one, Shift picks up to it.
 */
import { useState } from "react";

export interface Picked {
  keys: ReadonlySet<string>;
  /** Where a Shift range starts. */
  anchor: string | null;
  /** The row the arrow keys go on from. */
  cursor: string | null;
}

const NOTHING: Picked = { keys: new Set(), anchor: null, cursor: null };

export const only = (key: string): Picked => ({ keys: new Set([key]), anchor: key, cursor: key });

export function toggled(now: Picked, key: string): Picked {
  const keys = new Set(now.keys);
  if (!keys.delete(key)) keys.add(key);
  return { keys, anchor: key, cursor: key };
}

/** From the anchor to `key`, instead of what was picked. Without an anchor in the list: `key` alone. */
export function ranged(now: Picked, order: string[], key: string): Picked {
  const from = now.anchor === null ? -1 : order.indexOf(now.anchor);
  const to = order.indexOf(key);
  if (from < 0 || to < 0) return only(key);
  const keys = new Set(order.slice(Math.min(from, to), Math.max(from, to) + 1));
  return { keys, anchor: now.anchor, cursor: key };
}

/**
 * The selection of the list at `place`; another place starts with none. `order` holds the keys that can
 * be picked, top to bottom: what is no longer among them is not picked either, so nothing out of sight
 * is ever moved or deleted.
 */
export function useSelection(place: string, order: string[]) {
  const [state, setState] = useState({ place, picked: NOTHING });
  const picked = state.place === place ? state.picked : NOTHING;
  const set = (next: Picked) => setState({ place, picked: next });
  const known = new Set(order);
  return {
    keys: new Set([...picked.keys].filter((k) => known.has(k))),
    cursor: picked.cursor,
    only: (key: string) => set(only(key)),
    toggle: (key: string) => set(toggled(picked, key)),
    rangeTo: (key: string) => set(ranged(picked, order, key)),
    all: () => set({ ...picked, keys: known }),
    clear: () => set({ ...NOTHING, cursor: picked.cursor }),
  };
}
export type Selection = ReturnType<typeof useSelection>;
