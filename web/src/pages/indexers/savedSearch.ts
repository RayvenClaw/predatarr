/**
 * The manual search remembers itself for the browser tab: the form, the narrowing filter, the sort,
 * how many rows are shown and the last request. Opening a stream and coming back (or any other
 * page and back) finds the page as it was; the last request is simply run again, which the server
 * answers from its search cache, so the release links in the answer are fresh.
 */
import type { SearchIn } from "./SearchPage";

const KEY = "predatarr.manual-search.v1";
const MAX_TEXT = 256;
const MAX_LIST = 200;

export type Saved = {
  q: string;
  kind: SearchIn["kind"];
  season: string;
  ep: string;
  chosen: string[];
  categories: string[];
  filter: string;
  sort: string;
  shown: number;
  /** The last search that was run; null until one was. */
  request: SearchIn | null;
};

const KINDS = ["search", "movie", "tv"] as const;

const isText = (v: unknown, max = MAX_TEXT): v is string =>
  typeof v === "string" && v.length <= max;
const isTexts = (v: unknown): v is string[] =>
  Array.isArray(v) && v.length <= MAX_LIST && v.every((x) => isText(x, 32));
const isNumbers = (v: unknown): v is number[] =>
  Array.isArray(v) && v.length <= MAX_LIST && v.every((x) => Number.isInteger(x));
const isKind = (v: unknown): v is SearchIn["kind"] => KINDS.some((k) => k === v);

/** A stored request, if every field has the right type; anything else is dropped. */
function request(v: unknown): SearchIn | null {
  if (typeof v !== "object" || v === null) return null;
  const r = v as Record<string, unknown>;
  if (!isText(r.q) || r.q.trim() === "" || !isKind(r.kind)) return null;
  if (!isNumbers(r.categories) || !isNumbers(r.indexers)) return null;
  const out: SearchIn = { q: r.q, kind: r.kind, categories: r.categories, indexers: r.indexers };
  if (Number.isInteger(r.season)) out.season = r.season as number;
  if (Number.isInteger(r.ep)) out.ep = r.ep as number;
  return out;
}

export function loadSaved(): Saved | null {
  try {
    const raw = sessionStorage.getItem(KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as Record<string, unknown>;
    if (typeof v !== "object" || v === null) return null;
    if (!isText(v.q) || !isKind(v.kind) || !isText(v.season, 8) || !isText(v.ep, 8)) return null;
    if (!isTexts(v.chosen) || !isTexts(v.categories) || !isText(v.filter) || !isText(v.sort, 16)) {
      return null;
    }
    if (!Number.isInteger(v.shown) || (v.shown as number) < 1 || (v.shown as number) > 100_000) {
      return null;
    }
    return {
      q: v.q,
      kind: v.kind,
      season: v.season,
      ep: v.ep,
      chosen: v.chosen,
      categories: v.categories,
      filter: v.filter,
      sort: v.sort,
      shown: v.shown as number,
      request: request(v.request),
    };
  } catch {
    return null;
  }
}

export function saveSaved(s: Saved): void {
  try {
    sessionStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    // Storage full or blocked: the page just forgets, as it did before.
  }
}
