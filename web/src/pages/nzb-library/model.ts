/** What the NZB Library page shows and how it narrows it (docs/specs/nzb-library.md). */
import type { Schemas } from "../../api/client";
import { plural } from "../../lib/format";
import { NZB_FILTER_KEY } from "../../lib/traces";

export type NzbEntry = Schemas["NzbEntry"];
export type NzbFolder = Schemas["NzbFolder"];

export const NZB_LIBRARY_KEY = ["nzb-library"] as const;
export const NZB_FOLDERS_KEY = ["nzb-library", "folders"] as const;

/** The server's limit on folders inside each other. */
export const MAX_DEPTH = 4;

/** The server's limit on a name, in characters. */
export const NAME_MAX = 255;

export const SORTS = [
  { value: "new", label: "Newest first" },
  { value: "played", label: "Last watched" },
  { value: "name", label: "Name" },
  { value: "size", label: "Largest first" },
] as const;
export type Sort = (typeof SORTS)[number]["value"];

/** Entries and folders on the move, each with the place it leaves. */
export interface Dragged {
  entries: { id: number; folder: number }[];
  folders: { id: number; parent: number | null }[];
}

/** A row of the list. */
export type Item =
  | { key: string; kind: "folder"; name: string; folder: NzbFolder }
  | { key: string; kind: "entry"; name: string; entry: NzbEntry };

export const folderItem = (folder: NzbFolder): Item => ({
  key: `f${folder.id}`,
  kind: "folder",
  name: folder.name,
  folder,
});
export const entryItem = (entry: NzbEntry): Item => ({
  key: `e${entry.id}`,
  kind: "entry",
  name: entry.name,
  entry,
});

export const draggedOf = (items: Item[]): Dragged => ({
  entries: items.flatMap((i) =>
    i.kind === "entry" ? [{ id: i.entry.id, folder: i.entry.folder_id }] : [],
  ),
  folders: items.flatMap((i) =>
    i.kind === "folder" ? [{ id: i.folder.id, parent: i.folder.parent_id ?? null }] : [],
  ),
});

/** "2 folders and 3 NZBs". */
export function countText({ entries, folders }: Dragged): string {
  return [
    folders.length > 0 && plural(folders.length, "folder", "folders"),
    entries.length > 0 && plural(entries.length, "NZB", "NZBs"),
  ]
    .filter(Boolean)
    .join(" and ");
}

/** The one item by its name, several by their count. */
export const itemsText = (items: Item[]) =>
  items.length === 1 && items[0] ? items[0].name : countText(draggedOf(items));

/** Moves that put `d` back where it was: one for each place something came from. */
export function movesBack(d: Dragged): { what: Dragged; target: number | null }[] {
  const from = new Set([...d.folders.map((f) => f.parent), ...d.entries.map((e) => e.folder)]);
  return [...from].map((target) => ({
    target,
    what: {
      entries: d.entries.filter((e) => e.folder === target),
      folders: d.folders.filter((f) => f.parent === target),
    },
  }));
}

const byId = (folders: NzbFolder[], id: number | null | undefined) =>
  folders.find((f) => f.id === id);

/** The folders from the top down to `id`, itself included. */
export function pathTo(folders: NzbFolder[], id: number): NzbFolder[] {
  const path: NzbFolder[] = [];
  let at = byId(folders, id);
  while (at && !path.includes(at)) {
    path.unshift(at);
    at = byId(folders, at.parent_id);
  }
  return path;
}

export const childrenOf = (folders: NzbFolder[], parent: number | null) =>
  folders.filter((f) => f.parent_id === parent);

/** `id` and every folder inside it. */
export function subtree(folders: NzbFolder[], id: number): number[] {
  return [id, ...childrenOf(folders, id).flatMap((f) => subtree(folders, f.id))];
}

/** Levels under `id`, counting itself. */
function height(folders: NzbFolder[], id: number): number {
  return 1 + Math.max(0, ...childrenOf(folders, id).map((f) => height(folders, f.id)));
}

/**
 * Whether a folder can go inside `target` (at the top with `null`), as the server decides it. Where it
 * sits already does not count: nothing would happen.
 */
export function fits(folders: NzbFolder[], id: number, target: number | null): boolean {
  const folder = byId(folders, id);
  if (!folder || folder.is_default || folder.parent_id === target) return false;
  if (target === null) return true;
  if (subtree(folders, id).includes(target)) return false;
  return pathTo(folders, target).length + height(folders, id) <= MAX_DEPTH;
}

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

/** Whether `name` holds every word of `filter`, in any order, ignoring case. No words: yes. */
export function named(name: string, filter: string): boolean {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  const lower = name.toLowerCase();
  return words.every((w) => lower.includes(w));
}

/**
 * Entries matching `filter` (every word, in any order, ignoring case), sorted by `sort`. Done here on
 * purpose: the words are parts of release names, and a query string ends up in a proxy's log. The
 * server caps the list at 5000 entries.
 */
export function arrange(entries: NzbEntry[], filter: string, sort: Sort): NzbEntry[] {
  const kept = filter.trim() ? entries.filter((e) => named(e.name, filter)) : entries;
  const by: Record<Sort, (a: NzbEntry, b: NzbEntry) => number> = {
    new: (a, b) => b.saved_at - a.saved_at,
    played: (a, b) => (b.last_played_at ?? 0) - (a.last_played_at ?? 0),
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => b.posted_bytes - a.posted_bytes,
  };
  return [...kept].sort(by[sort]);
}

/**
 * The address that starts a stream of an entry, so a reload or a bookmark works. The folder and the
 * sort go along, for the way back; the filter stays out of the address.
 */
export function watchAddress(id: number, from: { pathname: string; search: string }): string {
  const back = from.search ? `?back=${encodeURIComponent(`${from.pathname}${from.search}`)}` : "";
  return `/watch/library/${id}${back}`;
}

/**
 * The page a stream started here goes back to, from the link it was opened with: the library's own
 * address with plain parameters and nothing else, so that a crafted link cannot lead elsewhere.
 */
export function libraryPlace(back: string | null): string {
  const own = /^\/nzb-library(?:\?[a-z]+=[a-z0-9]+(?:&[a-z]+=[a-z0-9]+)*)?$/;
  return back && back.length <= 64 && own.test(back) ? back : "/nzb-library";
}
