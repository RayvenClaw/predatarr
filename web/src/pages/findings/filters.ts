/**
 * Findings filter state lives in the URL search params so views are shareable and
 * back/forward works. Parsing validates every value and drops what it does not know.
 */
import { HUNT_STATES, KINDS, STATUSES } from "../../lib/format";

export const SORTS = ["title", "-title", "added", "-added", "last_searched"] as const;
export type Sort = (typeof SORTS)[number];
export const SORT_LABEL: Record<Sort, string> = {
  title: "Title A–Z",
  "-title": "Title Z–A",
  added: "Oldest added",
  "-added": "Recently added",
  last_searched: "Recently searched",
};

export const LANG_FILTERS = ["audio_has", "audio_lacks", "sub_has", "sub_lacks"] as const;
export type LangFilter = (typeof LANG_FILTERS)[number];
export const LANG_FILTER_LABEL: Record<LangFilter, string> = {
  audio_has: "Audio has",
  audio_lacks: "Audio lacks",
  sub_has: "Subtitles have",
  sub_lacks: "Subtitles lack",
};

/** Why a finding can be blocked, as the server names it (src/hunt/preflight.rs). */
export const BLOCKED_REASONS = [
  "no_dub",
  "dub_refused_quality",
  "dub_refused_score",
  "dub_refused_upgrade",
  "upgrades_disabled",
  "profile_ignores_language",
  "profile_language_rejects",
  "cutoff_below_target",
] as const;

export interface Filters {
  status: string[];
  kind: string[];
  hunt_state: string[];
  instance: number | null;
  /** A Sonarr series id; only with `instance`, as the server takes it. */
  series: number | null;
  target: number | null;
  /** A file's quality as the *arr names it (`/items/qualities`). */
  quality: string | null;
  blocked: boolean | null;
  /** Only findings blocked for this reason; `blocked` is null beside it. */
  blocked_reason: string | null;
  media: "movie" | "episode" | null;
  audio_has: string | null;
  audio_lacks: string | null;
  sub_has: string | null;
  sub_lacks: string | null;
  q: string;
  sort: Sort;
  group: boolean;
  /** Only items whose status unclear subtitle data alone decides. */
  subs_unclear: boolean;
}

export const EMPTY_FILTERS: Filters = {
  status: [],
  kind: [],
  hunt_state: [],
  instance: null,
  series: null,
  target: null,
  quality: null,
  blocked: null,
  blocked_reason: null,
  media: null,
  audio_has: null,
  audio_lacks: null,
  sub_has: null,
  sub_lacks: null,
  q: "",
  sort: "title",
  group: false,
  subs_unclear: false,
};

/** Every key this module owns; others (e.g. `item`) pass through untouched. */
const KEYS = [
  "status",
  "kind",
  "hunt_state",
  "instance",
  "series",
  "target",
  "quality",
  "blocked",
  "blocked_reason",
  "media",
  ...LANG_FILTERS,
  "q",
  "sort",
  "group",
  "subs_unclear",
] as const;

const Q_MAX = 200;
/** The server's limit for `quality`, in bytes. */
const QUALITY_MAX = 64;

/** A quality name from the URL as the server takes it, or null. */
function quality(raw: string | null): string | null {
  const v = raw?.trim() ?? "";
  return v && !/\p{Cc}/u.test(v) && new TextEncoder().encode(v).length <= QUALITY_MAX ? v : null;
}

function list(raw: string | null, allowed: readonly string[]): string[] {
  if (!raw) return [];
  const seen = new Set<string>();
  for (const part of raw.split(",")) {
    const v = part.trim();
    if (allowed.includes(v)) seen.add(v);
  }
  // Canonical order keeps URLs stable.
  return allowed.filter((a) => seen.has(a));
}

const LANG_RE = /^(\$original|[a-z]{2,3}(-[A-Za-z0-9]{2,8})?)$/;

/** A positive id from the URL, or null. */
function id(raw: string | null): number | null {
  const n = Number(raw);
  return raw !== null && Number.isSafeInteger(n) && n > 0 ? n : null;
}

export function parseFilters(sp: URLSearchParams): Filters {
  const instance = id(sp.get("instance"));
  const blocked = sp.get("blocked");
  const reason = BLOCKED_REASONS.find((r) => r === sp.get("blocked_reason")) ?? null;
  const media = sp.get("media");
  const sort = sp.get("sort");
  const lang = (k: LangFilter) => {
    const v = sp.get(k)?.trim().toLowerCase() ?? "";
    return LANG_RE.test(v) && v !== "$original" ? v : null;
  };
  return {
    status: list(sp.get("status"), STATUSES),
    kind: list(sp.get("kind"), KINDS),
    hunt_state: list(sp.get("hunt_state"), HUNT_STATES),
    instance,
    series: instance === null ? null : id(sp.get("series")),
    target: id(sp.get("target")),
    quality: quality(sp.get("quality")),
    blocked: reason ? null : blocked === "true" ? true : blocked === "false" ? false : null,
    blocked_reason: reason,
    media: media === "movie" || media === "episode" ? media : null,
    audio_has: lang("audio_has"),
    audio_lacks: lang("audio_lacks"),
    sub_has: lang("sub_has"),
    sub_lacks: lang("sub_lacks"),
    q: (sp.get("q") ?? "").slice(0, Q_MAX),
    sort: SORTS.find((s) => s === sort) ?? "title",
    group: sp.get("group") === "series",
    subs_unclear: sp.get("subs_unclear") === "true",
  };
}

/** `base` with the filter keys replaced by `f`; defaults are left out of the URL. */
export function writeFilters(f: Filters, base = new URLSearchParams()): URLSearchParams {
  const sp = new URLSearchParams(base);
  for (const k of KEYS) sp.delete(k);
  if (f.status.length) sp.set("status", f.status.join(","));
  if (f.kind.length) sp.set("kind", f.kind.join(","));
  if (f.hunt_state.length) sp.set("hunt_state", f.hunt_state.join(","));
  if (f.instance !== null) sp.set("instance", String(f.instance));
  if (f.instance !== null && f.series !== null) sp.set("series", String(f.series));
  if (f.target !== null) sp.set("target", String(f.target));
  if (f.quality !== null) sp.set("quality", f.quality);
  if (f.blocked !== null) sp.set("blocked", String(f.blocked));
  if (f.blocked_reason) sp.set("blocked_reason", f.blocked_reason);
  if (f.media) sp.set("media", f.media);
  for (const k of LANG_FILTERS) {
    const v = f[k];
    if (v) sp.set(k, v);
  }
  if (f.q.trim()) sp.set("q", f.q.slice(0, Q_MAX));
  if (f.sort !== "title") sp.set("sort", f.sort);
  if (f.group) sp.set("group", "series");
  if (f.subs_unclear) sp.set("subs_unclear", "true");
  return sp;
}

export interface ItemQuery {
  status?: string;
  kind?: string;
  hunt_state?: string;
  instance?: number;
  series?: number;
  target?: number;
  quality?: string;
  blocked?: boolean;
  blocked_reason?: string;
  media?: string;
  audio_has?: string;
  audio_lacks?: string;
  sub_has?: string;
  sub_lacks?: string;
  q?: string;
  sort?: string;
  subs_unclear?: boolean;
}

/** The `/items` and `/items/facets` query for these filters. */
export function toQuery(f: Filters): ItemQuery {
  const q: ItemQuery = {};
  if (f.status.length) q.status = f.status.join(",");
  if (f.kind.length) q.kind = f.kind.join(",");
  if (f.hunt_state.length) q.hunt_state = f.hunt_state.join(",");
  if (f.instance !== null) q.instance = f.instance;
  if (f.instance !== null && f.series !== null) q.series = f.series;
  if (f.target !== null) q.target = f.target;
  if (f.quality !== null) q.quality = f.quality;
  if (f.blocked !== null) q.blocked = f.blocked;
  if (f.blocked_reason) q.blocked_reason = f.blocked_reason;
  if (f.media) q.media = f.media;
  for (const k of LANG_FILTERS) {
    const v = f[k];
    if (v) q[k] = v;
  }
  if (f.q.trim()) q.q = f.q.trim();
  if (f.sort !== "title") q.sort = f.sort;
  if (f.subs_unclear) q.subs_unclear = true;
  return q;
}

/** No filters, in the same view: sort and grouping are how the list is shown, not filters. */
export function clearFilters(f: Filters): Filters {
  return { ...EMPTY_FILTERS, sort: f.sort, group: f.group };
}

export function activeFilterCount(f: Filters): number {
  return (
    f.status.length +
    f.kind.length +
    f.hunt_state.length +
    (f.instance !== null ? 1 : 0) +
    (f.instance !== null && f.series !== null ? 1 : 0) +
    (f.target !== null ? 1 : 0) +
    (f.quality !== null ? 1 : 0) +
    (f.blocked !== null ? 1 : 0) +
    (f.blocked_reason ? 1 : 0) +
    (f.media ? 1 : 0) +
    LANG_FILTERS.filter((k) => f[k]).length +
    (f.q.trim() ? 1 : 0) +
    (f.subs_unclear ? 1 : 0)
  );
}

/** Only the first quick view is on, the one the navigation opens: what is still to fix. */
export const isNeedsFixing = (f: Filters) =>
  f.status.join() === "violation,missing" && activeFilterCount(f) === 2;
