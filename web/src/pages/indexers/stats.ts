/**
 * Pure helpers for the indexer statistics page: the URL state, the totals over indexers and the
 * wording of the estimated limits.
 */
import { formatCount, plural, NO_VALUE } from "../../lib/format";
import type { IndexerLimit, IndexerStats } from "./queries";

export const STATS_RANGES = [7, 30, 90, 365] as const;
export const DEFAULT_STATS_RANGE = 30;
/** The hourly view's ranges; the server offers up to a week of hours. */
export const STATS_HOUR_RANGES = [24, 72, 168] as const;
export const DEFAULT_STATS_HOURS = 24;

export interface StatsFilters {
  days: number;
  /** Set for the hourly view, which then ignores `days`. */
  hours: number | null;
  /** One indexer's detail, or null for the comparison of all. */
  indexer: number | null;
}

export function parseStats(sp: URLSearchParams): StatsFilters {
  const days = Number(sp.get("days"));
  const hours = Number(sp.get("hours"));
  const ix = Number(sp.get("indexer"));
  return {
    days: (STATS_RANGES as readonly number[]).includes(days) ? days : DEFAULT_STATS_RANGE,
    hours: (STATS_HOUR_RANGES as readonly number[]).includes(hours) ? hours : null,
    indexer: Number.isSafeInteger(ix) && ix > 0 ? ix : null,
  };
}

export function writeStats(f: StatsFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  sp.delete("days");
  sp.delete("hours");
  sp.delete("indexer");
  if (f.hours !== null) sp.set("hours", String(f.hours));
  else if (f.days !== DEFAULT_STATS_RANGE) sp.set("days", String(f.days));
  if (f.indexer !== null) sp.set("indexer", String(f.indexer));
  return sp;
}

/** "the last 24 hours", "the last 30 days". */
export function rangeText(f: StatsFilters): string {
  return `the last ${f.hours !== null ? plural(f.hours, "hour") : plural(f.days, "day")}`;
}

export interface LimitText {
  /** Short, for a table cell: "≈ 2,480", "≥ 1,900", "Reached" or "—". */
  short: string;
  /** For a tile: the value and a sentence on where it comes from. */
  value: string;
  note: string;
}

/** How an estimated 24-hour limit reads (the server's numbers, spec §8.3). */
export function limitText(l: IndexerLimit, what: "searches" | "downloads"): LimitText {
  const own =
    l.configured != null ? ` predatarr's own cap is ${formatCount(l.configured)} a day.` : "";
  if (l.estimate != null) {
    const spread =
      l.low != null && l.high != null && l.low !== l.high
        ? `${formatCount(l.low)}–${formatCount(l.high)}`
        : formatCount(l.estimate);
    return {
      short: `≈ ${formatCount(l.estimate)}`,
      value: `≈ ${formatCount(l.estimate)}`,
      note: `Reached ${plural(l.hits, "time")}, after ${spread} ${what} in the 24 hours before.${own}`,
    };
  }
  if (l.hits > 0) {
    return {
      short: "Reached",
      value: "Reached",
      note: `Reached ${plural(l.hits, "time")}, too soon after statistics began to count the ${what} before.${own}`,
    };
  }
  if (l.peak_24h > 0) {
    return {
      short: `≥ ${formatCount(l.peak_24h)}`,
      value: "Not reached",
      note: `Up to ${formatCount(l.peak_24h)} ${what} in 24 hours went through.${own}`,
    };
  }
  return { short: NO_VALUE, value: NO_VALUE, note: `No ${what} yet.${own}` };
}

export interface StatsTotals {
  searches: number;
  failed: number;
  /** Mean response time of every successful search, weighted by how many each indexer made. */
  avgMs: number | null;
  queries: number;
  cacheHits: number;
  grabs: number;
}

export function totals(list: readonly IndexerStats[]): StatsTotals {
  let weighted = 0;
  let timed = 0;
  const t: StatsTotals = {
    searches: 0,
    failed: 0,
    avgMs: null,
    queries: 0,
    cacheHits: 0,
    grabs: 0,
  };
  for (const i of list) {
    t.searches += i.searches_ok + i.searches_failed;
    t.failed += i.searches_failed;
    t.queries += i.queries;
    t.cacheHits += i.cache_hits;
    t.grabs += i.grabs;
    if (i.latency.avg_ms != null && i.searches_ok > 0) {
      weighted += i.latency.avg_ms * i.searches_ok;
      timed += i.searches_ok;
    }
  }
  t.avgMs = timed > 0 ? weighted / timed : null;
  return t;
}

/** Releases per successful search answer, to one decimal; null without answers. */
export function resultsPerAnswer(i: IndexerStats): number | null {
  return i.answers > 0 ? Math.round((i.results / i.answers) * 10) / 10 : null;
}
