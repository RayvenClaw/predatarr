/** Pure helpers for the smart indexing statistics: the URL state and the wording of origins. */
import type { AnswerCounts } from "./queries";

/** Hours back; the server keeps hourly answers a little over 30 days. */
export const ANSWER_RANGES = [24, 72, 168, 720] as const;
export const DEFAULT_ANSWER_RANGE = 24;

export interface AnswerFilters {
  hours: number;
  /** Only one instance, or one indexer; null for all. */
  instance: number | null;
  indexer: number | null;
}

function id(v: string | null): number | null {
  const n = Number(v);
  return v !== null && Number.isSafeInteger(n) && n > 0 ? n : null;
}

export function parseAnswers(sp: URLSearchParams): AnswerFilters {
  const hours = Number(sp.get("hours"));
  return {
    hours: (ANSWER_RANGES as readonly number[]).includes(hours) ? hours : DEFAULT_ANSWER_RANGE,
    instance: id(sp.get("instance")),
    indexer: id(sp.get("indexer")),
  };
}

export function writeAnswers(f: AnswerFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  for (const k of ["hours", "instance", "indexer"]) sp.delete(k);
  if (f.hours !== DEFAULT_ANSWER_RANGE) sp.set("hours", String(f.hours));
  if (f.instance !== null) sp.set("instance", String(f.instance));
  if (f.indexer !== null) sp.set("indexer", String(f.indexer));
  return sp;
}

/** "24 hours", "3 days", "7 days", "30 days". */
export function rangeLabel(hours: number): string {
  return hours < 48 ? `${hours} hours` : `${Math.round(hours / 24)} days`;
}

export const ORIGIN_TEXT: Record<string, string> = {
  hit: "From the cache",
  miss: "From the indexer",
  coalesced: "Shared indexer call",
  stale: "Older copy, indexer failed",
  error: "Error",
};

/** Answers that waited for the indexer: its own and those that shared another request's call. */
export const fromIndexer = (c: Pick<AnswerCounts, "misses" | "coalesced">) =>
  c.misses + c.coalesced;
