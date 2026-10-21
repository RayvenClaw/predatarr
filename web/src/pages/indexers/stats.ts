/** Pure helpers for the indexer statistics page: the URL state and the totals over indexers. */
import type { IndexerStats } from "./queries";

export const STATS_RANGES = [7, 30, 90, 365] as const;
export const DEFAULT_STATS_RANGE = 30;

export interface StatsFilters {
  days: number;
  /** One indexer's detail, or null for the comparison of all. */
  indexer: number | null;
}

export function parseStats(sp: URLSearchParams): StatsFilters {
  const days = Number(sp.get("days"));
  const ix = Number(sp.get("indexer"));
  return {
    days: (STATS_RANGES as readonly number[]).includes(days) ? days : DEFAULT_STATS_RANGE,
    indexer: Number.isSafeInteger(ix) && ix > 0 ? ix : null,
  };
}

export function writeStats(f: StatsFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  sp.delete("days");
  sp.delete("indexer");
  if (f.days !== DEFAULT_STATS_RANGE) sp.set("days", String(f.days));
  if (f.indexer !== null) sp.set("indexer", String(f.indexer));
  return sp;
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
