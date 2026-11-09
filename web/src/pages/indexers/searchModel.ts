/**
 * What the manual search page holds besides the server's answers: the filters, the sort and the
 * page, how they become the body of `POST /search/{id}/releases` (docs/specs/indexer-proxy.md §8.7)
 * and the removable chips that name them.
 */
import type { Schemas } from "../../api/client";

export type SearchIn = Schemas["SearchIn"];
export type SearchStatus = Schemas["SearchStatus"];
export type FoundRelease = Schemas["SearchRelease"];
export type FacetValue = Schemas["FacetValue"];

export type Facets = Schemas["SearchFacets"];
export type SearchResults = Schemas["SearchPage"];
export type IndexerProgress = Schemas["IndexerProgress"];
export type ReleasesParams = Schemas["ReleasesQuery"];

export const SORT_KEYS = [
  "published",
  "title",
  "indexer",
  "protocol",
  "size",
  "grabs",
  "seeders",
  "peers",
  "files",
  "resolution",
  "source",
  "codec",
  "audio",
  "group",
  "year",
  "category",
] as const;
export type SortKey = (typeof SORT_KEYS)[number];
export type Dir = "asc" | "desc";

export const PAGE_SIZES = [25, 50, 100, 250, 500] as const;
export const DEFAULT_LIMIT = 50;
export const TEXT_MAX = 256;

/** The multi-select filters: the facet that lists them, the query parameter, the heading. */
export const LIST_FILTERS = [
  { key: "indexer", facet: "indexers", label: "Indexer" },
  { key: "protocol", facet: "protocols", label: "Protocol" },
  { key: "resolution", facet: "resolutions", label: "Resolution" },
  { key: "source", facet: "sources", label: "Source" },
  { key: "codec", facet: "codecs", label: "Codec" },
  { key: "audio", facet: "audios", label: "Audio" },
  { key: "hdr", facet: "hdrs", label: "HDR" },
  { key: "category", facet: "categories", label: "Category" },
  { key: "language", facet: "languages", label: "Language" },
  { key: "group", facet: "groups", label: "Group" },
  { key: "tag", facet: "tags", label: "Tag" },
] as const satisfies readonly { key: string; facet: keyof Facets; label: string }[];
export type ListKey = (typeof LIST_FILTERS)[number]["key"];

export type SizeUnit = "MB" | "GB";
export type PasswordFilter = "any" | "no" | "yes";

export interface Filters {
  indexer: string[];
  protocol: string[];
  resolution: string[];
  source: string[];
  codec: string[];
  audio: string[];
  hdr: string[];
  category: string[];
  language: string[];
  group: string[];
  tag: string[];
  /** Numbers as typed; empty = no limit. */
  minSize: string;
  maxSize: string;
  sizeUnit: SizeUnit;
  /** Days, as a string from the age menu; empty = any. */
  maxAge: string;
  minSeeders: string;
  minGrabs: string;
  password: PasswordFilter;
  playable: boolean;
  /** Only releases whose download costs nothing. */
  freeleech: boolean;
}

export const EMPTY_FILTERS: Filters = {
  indexer: [],
  protocol: [],
  resolution: [],
  source: [],
  codec: [],
  audio: [],
  hdr: [],
  category: [],
  language: [],
  group: [],
  tag: [],
  minSize: "",
  maxSize: "",
  sizeUnit: "MB",
  maxAge: "",
  minSeeders: "",
  minGrabs: "",
  password: "any",
  playable: false,
  freeleech: false,
};

export const AGES = [
  { value: "", label: "Any age" },
  { value: "1", label: "Last day" },
  { value: "7", label: "Last 7 days" },
  { value: "30", label: "Last 30 days" },
  { value: "365", label: "Last year" },
] as const;

/** Everything that decides which rows the table shows. */
export interface View {
  text: string;
  filters: Filters;
  sort: SortKey;
  dir: Dir;
  offset: number;
  limit: number;
}

export const DEFAULT_VIEW: View = {
  text: "",
  filters: EMPTY_FILTERS,
  sort: "published",
  dir: "desc",
  offset: 0,
  limit: DEFAULT_LIMIT,
};

/** A typed number, or null when the box is empty or not a number ≥ 0. */
export function amount(text: string): number | null {
  const t = text.trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

/**
 * A whole number the server can read: past 2^53 JSON writes "1e+20" (or null for Infinity), which
 * a u64 or i64 refuses, and the whole result list failed. Nothing is that large anyway.
 */
const whole = (n: number) => Math.min(Math.floor(n), Number.MAX_SAFE_INTEGER);

function bytesOf(text: string, unit: SizeUnit): number | null {
  const n = amount(text);
  return n === null
    ? null
    : whole(Math.round(Math.min(n, Number.MAX_SAFE_INTEGER) * 1024 ** (unit === "GB" ? 3 : 2)));
}

/** The body of the releases request for this view. */
export function releaseQuery(v: View): ReleasesParams {
  const f = v.filters;
  // One row per release: the same one on several indexers is listed once, with its copies.
  const q: ReleasesParams = {
    sort: v.sort,
    dir: v.dir,
    offset: v.offset,
    limit: v.limit,
    merge: true,
  };
  const text = v.text.trim();
  if (text) q.q = text;
  for (const { key } of LIST_FILTERS) {
    if (f[key].length) q[key] = f[key].join(",");
  }
  const min = bytesOf(f.minSize, f.sizeUnit);
  const max = bytesOf(f.maxSize, f.sizeUnit);
  if (min !== null) q.min_size = min;
  if (max !== null) q.max_size = max;
  const age = amount(f.maxAge);
  // Whole days (the server reads a u32): a part day counts as a whole one, so nothing is left out.
  if (age !== null && age > 0) q.max_age = Math.min(Math.ceil(age), 2 ** 32 - 1);
  const seeders = amount(f.minSeeders);
  if (seeders !== null) q.min_seeders = whole(seeders);
  const grabs = amount(f.minGrabs);
  if (grabs !== null) q.min_grabs = whole(grabs);
  if (f.password !== "any") q.password = f.password;
  if (f.playable) q.playable = true;
  if (f.freeleech) q.freeleech = true;
  return q;
}

/** How many filters are set (the text box excluded). */
export function activeCount(f: Filters): number {
  let n = LIST_FILTERS.reduce((sum, { key }) => sum + f[key].length, 0);
  if (amount(f.minSize) !== null) n++;
  if (amount(f.maxSize) !== null) n++;
  if (amount(f.maxAge) !== null && amount(f.maxAge) !== 0) n++;
  if (amount(f.minSeeders) !== null) n++;
  if (amount(f.minGrabs) !== null) n++;
  if (f.password !== "any") n++;
  if (f.playable) n++;
  if (f.freeleech) n++;
  return n;
}

export interface FilterChip {
  id: string;
  label: string;
  /** The view without this filter, back on the first page. */
  remove: (v: View) => View;
}

const withFilters = (v: View, patch: Partial<Filters>): View => ({
  ...v,
  offset: 0,
  filters: { ...v.filters, ...patch },
});

/** One removable chip for each filter and the text, named with the facets' own labels. */
export function filterChips(v: View, facets: Facets | undefined): FilterChip[] {
  const f = v.filters;
  const chips: FilterChip[] = [];
  const text = v.text.trim();
  if (text) {
    chips.push({
      id: "text",
      label: `Text: ${text}`,
      remove: (x) => ({ ...x, text: "", offset: 0 }),
    });
  }
  for (const { key, facet, label } of LIST_FILTERS) {
    for (const value of f[key]) {
      const shown = facets?.[facet].find((x) => x.value === value)?.label ?? value;
      chips.push({
        id: `${key}:${value}`,
        label: `${label}: ${shown}`,
        remove: (x) => withFilters(x, { [key]: x.filters[key].filter((y) => y !== value) }),
      });
    }
  }
  if (amount(f.minSize) !== null) {
    chips.push({
      id: "minSize",
      label: `Size from ${f.minSize.trim()} ${f.sizeUnit}`,
      remove: (x) => withFilters(x, { minSize: "" }),
    });
  }
  if (amount(f.maxSize) !== null) {
    chips.push({
      id: "maxSize",
      label: `Size up to ${f.maxSize.trim()} ${f.sizeUnit}`,
      remove: (x) => withFilters(x, { maxSize: "" }),
    });
  }
  const age = AGES.find((a) => a.value === f.maxAge && a.value !== "");
  if (age) {
    chips.push({ id: "maxAge", label: age.label, remove: (x) => withFilters(x, { maxAge: "" }) });
  }
  if (amount(f.minSeeders) !== null) {
    chips.push({
      id: "minSeeders",
      label: `Seeders ≥ ${f.minSeeders.trim()}`,
      remove: (x) => withFilters(x, { minSeeders: "" }),
    });
  }
  if (amount(f.minGrabs) !== null) {
    chips.push({
      id: "minGrabs",
      label: `Downloads ≥ ${f.minGrabs.trim()}`,
      remove: (x) => withFilters(x, { minGrabs: "" }),
    });
  }
  if (f.password !== "any") {
    chips.push({
      id: "password",
      label: f.password === "no" ? "Not password protected" : "Password protected",
      remove: (x) => withFilters(x, { password: "any" }),
    });
  }
  if (f.playable) {
    chips.push({
      id: "playable",
      label: "Playable only",
      remove: (x) => withFilters(x, { playable: false }),
    });
  }
  if (f.freeleech) {
    chips.push({
      id: "freeleech",
      label: "Freeleech only",
      remove: (x) => withFilters(x, { freeleech: false }),
    });
  }
  return chips;
}

/** The view with every filter and the text cleared, on the first page; sort and size stay. */
export function cleared(v: View): View {
  return { ...v, text: "", filters: EMPTY_FILTERS, offset: 0 };
}
