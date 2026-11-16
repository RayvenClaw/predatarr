/**
 * The manual search remembers itself for the browser tab: the form, the search the server holds, the
 * text, filters, sort and page. Opening a stream and coming back (or any other page and back) finds
 * the page as it was; when the server has forgotten the search, the saved request is run again.
 * What is kept for good (localStorage) is only the page size and the columns shown.
 */
import { MANUAL_SEARCH_KEY } from "../../lib/traces";
import { COLUMN_KEYS, DEFAULT_COLUMNS, FIXED } from "./searchColumns";
import {
  DEFAULT_LIMIT,
  EMPTY_FILTERS,
  LIST_FILTERS,
  PAGE_SIZES,
  SORT_KEYS,
  TEXT_MAX,
  type Dir,
  type Filters,
  type SearchIn,
  type SortKey,
  type View,
} from "./searchModel";

const KEY = MANUAL_SEARCH_KEY;
const PREFS_KEY = "predatarr.manual-search.prefs.v1";
const MAX_LIST = 200;

export type Saved = {
  q: string;
  kind: SearchIn["kind"];
  season: string;
  ep: string;
  chosen: string[];
  categories: string[];
  /** Search the cached answers only. */
  cacheOnly: boolean;
  /** The last search that was started; null until one was. */
  request: SearchIn | null;
  /** The server's id of it, while it may still know it. */
  searchId: string | null;
  text: string;
  filters: Filters;
  sort: SortKey;
  dir: Dir;
  offset: number;
};

const KINDS = ["search", "movie", "tv"] as const;

const isText = (v: unknown, max = TEXT_MAX): v is string =>
  typeof v === "string" && v.length <= max;
const isTexts = (v: unknown, each = 64): v is string[] =>
  Array.isArray(v) && v.length <= MAX_LIST && v.every((x) => isText(x, each));
const isNumbers = (v: unknown): v is number[] =>
  Array.isArray(v) && v.length <= MAX_LIST && v.every((x) => Number.isInteger(x));
const isKind = (v: unknown): v is SearchIn["kind"] => KINDS.some((k) => k === v);
const isSort = (v: unknown): v is SortKey => SORT_KEYS.some((k) => k === v);
const isDir = (v: unknown): v is Dir => v === "asc" || v === "desc";
const record = (v: unknown): Record<string, unknown> | null =>
  typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;

/** A stored request, if every field has the right type; anything else is dropped. */
function request(v: unknown): SearchIn | null {
  const r = record(v);
  if (!r) return null;
  if (!isText(r.q) || !isKind(r.kind)) return null;
  if (!isNumbers(r.categories) || !isNumbers(r.indexers)) return null;
  const out: SearchIn = { q: r.q, kind: r.kind, categories: r.categories, indexers: r.indexers };
  if (Number.isInteger(r.season)) out.season = r.season as number;
  if (Number.isInteger(r.ep)) out.ep = r.ep as number;
  if (r.cache_only === true) out.cache_only = true;
  return out;
}

/** Stored filters, if every field has the right type. */
function filters(v: unknown): Filters | null {
  const r = record(v);
  if (!r) return null;
  const out: Filters = { ...EMPTY_FILTERS };
  for (const { key } of LIST_FILTERS) {
    // A tab saved before tags existed has none: that is no filter, not a broken save.
    if (key === "tag" && r[key] === undefined) continue;
    if (!isTexts(r[key])) return null;
    out[key] = r[key];
  }
  for (const key of ["minSize", "maxSize", "maxAge", "minSeeders", "minGrabs"] as const) {
    if (!isText(r[key], 16)) return null;
    out[key] = r[key];
  }
  if (r.sizeUnit !== "MB" && r.sizeUnit !== "GB") return null;
  out.sizeUnit = r.sizeUnit;
  if (r.password !== "any" && r.password !== "no" && r.password !== "yes") return null;
  out.password = r.password;
  if (typeof r.playable !== "boolean") return null;
  out.playable = r.playable;
  out.freeleech = r.freeleech === true;
  return out;
}

export function loadSaved(): Saved | null {
  try {
    const raw = sessionStorage.getItem(KEY);
    if (!raw) return null;
    const v = record(JSON.parse(raw));
    if (!v) return null;
    if (!isText(v.q) || !isKind(v.kind) || !isText(v.season, 8) || !isText(v.ep, 8)) return null;
    if (!isTexts(v.chosen, 32) || !isTexts(v.categories, 32) || !isText(v.text)) return null;
    if (!isSort(v.sort) || !isDir(v.dir)) return null;
    if (!Number.isInteger(v.offset) || (v.offset as number) < 0) return null;
    if (
      v.searchId !== null &&
      !(typeof v.searchId === "string" && /^[0-9a-f]{1,64}$/.test(v.searchId))
    ) {
      return null;
    }
    const f = filters(v.filters);
    if (!f) return null;
    return {
      q: v.q,
      kind: v.kind,
      season: v.season,
      ep: v.ep,
      chosen: v.chosen,
      categories: v.categories,
      // A tab saved before the option existed searched the indexers.
      cacheOnly: v.cacheOnly === true,
      request: request(v.request),
      searchId: v.searchId as string | null,
      text: v.text,
      filters: f,
      sort: v.sort,
      dir: v.dir,
      offset: v.offset as number,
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

const SCROLL_KEY = "predatarr.manual-search.scroll.v1";

/** How far the page was scrolled when it was left, so coming back finds the same rows. */
export function saveScroll(y: number): void {
  try {
    sessionStorage.setItem(SCROLL_KEY, String(Math.max(0, Math.round(y))));
  } catch {
    // Not kept: the page starts at the top, as before.
  }
}

/** The scroll position saved by saveScroll, once; null when there is none. */
export function takeScroll(): number | null {
  try {
    const raw = sessionStorage.getItem(SCROLL_KEY);
    sessionStorage.removeItem(SCROLL_KEY);
    const y = Number(raw);
    return raw !== null && Number.isFinite(y) && y >= 0 && y < 1e7 ? y : null;
  } catch {
    return null;
  }
}

/** The kept settings: how many rows a page has and which columns show. */
export interface Prefs {
  limit: number;
  columns: string[];
}

export const DEFAULT_PREFS: Prefs = { limit: DEFAULT_LIMIT, columns: [...DEFAULT_COLUMNS] };

export function loadPrefs(): Prefs {
  try {
    const v = record(JSON.parse(localStorage.getItem(PREFS_KEY) ?? "null"));
    if (!v) return DEFAULT_PREFS;
    const limit = PAGE_SIZES.find((n) => n === v.limit) ?? DEFAULT_LIMIT;
    const cols = isTexts(v.columns, 32) ? v.columns.filter((c) => COLUMN_KEYS.includes(c)) : null;
    // Title and the actions are always there, whatever was stored.
    const columns = cols
      ? COLUMN_KEYS.filter((c) => cols.includes(c) || (FIXED as readonly string[]).includes(c))
      : [...DEFAULT_COLUMNS];
    return { limit, columns };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function savePrefs(p: Prefs): void {
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(p));
  } catch {
    // Not kept; the defaults come back next time.
  }
}

/** The parts of a view that are remembered with the tab. */
export const viewOf = (s: Saved, limit: number): View => ({
  text: s.text,
  filters: s.filters,
  sort: s.sort,
  dir: s.dir,
  offset: s.offset,
  limit,
});
