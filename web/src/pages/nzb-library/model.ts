/** What the NZB Library page shows and how it narrows it (docs/specs/nzb-library.md). */
import type { Schemas } from "../../api/client";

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

/** Entries matching `filter` (every word, in any order, ignoring case), sorted by `sort`. */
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
