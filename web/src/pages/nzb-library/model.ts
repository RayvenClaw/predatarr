/** What the NZB Library page shows and how it narrows it (docs/specs/nzb-library.md). */
import type { Schemas } from "../../api/client";
import { NZB_FILTER_KEY } from "../../lib/traces";

export type NzbEntry = Schemas["NzbEntry"];

export const NZB_LIBRARY_KEY = ["nzb-library"] as const;

/** The server's limit on a name, in characters. */
export const NAME_MAX = 255;

export const SORTS = [
  { value: "new", label: "Newest first" },
  { value: "played", label: "Last watched" },
  { value: "name", label: "Name" },
  { value: "size", label: "Largest first" },
] as const;
export type Sort = (typeof SORTS)[number]["value"];

/** The filter of this tab, kept while it watches a film; a sign-out forgets it. */
export function loadFilter(): string {
  try {
    return sessionStorage.getItem(NZB_FILTER_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveFilter(filter: string) {
  try {
    if (filter) sessionStorage.setItem(NZB_FILTER_KEY, filter);
    else sessionStorage.removeItem(NZB_FILTER_KEY);
  } catch {
    // Storage blocked: the filter lasts as long as the page.
  }
}

/**
 * Entries matching `filter` (every word, in any order, ignoring case), sorted by `sort`. Done here on
 * purpose: the words are parts of release names, and a query string ends up in a proxy's log. The
 * server caps the list at 5000 entries.
 */
export function arrange(entries: NzbEntry[], filter: string, sort: Sort): NzbEntry[] {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  const kept = words.length
    ? entries.filter((e) => {
        const name = e.name.toLowerCase();
        return words.every((w) => name.includes(w));
      })
    : entries;
  const by: Record<Sort, (a: NzbEntry, b: NzbEntry) => number> = {
    new: (a, b) => b.saved_at - a.saved_at,
    played: (a, b) => (b.last_played_at ?? 0) - (a.last_played_at ?? 0),
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => b.posted_bytes - a.posted_bytes,
  };
  return [...kept].sort(by[sort]);
}
