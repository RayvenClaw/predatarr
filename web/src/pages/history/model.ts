/** Pure helpers for the History page: ranges, axis maths and the headline summary. */
import type { HistoryDay } from "../../api/queries";
import { formatShare } from "../../lib/format";

export const RANGES = [7, 30, 90, 365] as const;
export const DEFAULT_RANGE = 30;
/** The hourly view's ranges; the server keeps hourly counts for a fortnight and offers a week. */
export const HOUR_RANGES = [24, 72, 168] as const;
export const DEFAULT_HOURS = 24;

export interface HistoryFilters {
  days: number;
  /** Set for the hourly view, which then ignores `days`. */
  hours: number | null;
  instance: number | null;
  /** The charts, or the table of every value in them (their text alternative). */
  view: "chart" | "table";
}

export function parseHistory(sp: URLSearchParams): HistoryFilters {
  const days = Number(sp.get("days"));
  const inst = Number(sp.get("instance"));
  const hours = Number(sp.get("hours"));
  return {
    hours: (HOUR_RANGES as readonly number[]).includes(hours) ? hours : null,
    days: (RANGES as readonly number[]).includes(days) ? days : DEFAULT_RANGE,
    instance: Number.isSafeInteger(inst) && inst > 0 ? inst : null,
    view: sp.get("view") === "table" ? "table" : "chart",
  };
}

export function writeHistory(f: HistoryFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  sp.delete("days");
  sp.delete("hours");
  sp.delete("instance");
  sp.delete("view");
  if (f.hours !== null) sp.set("hours", String(f.hours));
  else if (f.days !== DEFAULT_RANGE) sp.set("days", String(f.days));
  if (f.instance !== null) sp.set("instance", String(f.instance));
  if (f.view === "table") sp.set("view", "table");
  return sp;
}

export interface Summary {
  /** Violations plus missing items on the last day with counts. */
  attentionNow: number | null;
  /** The same on the first day with counts in the range. */
  attentionThen: number | null;
  /** The first day with counts, when a later one exists to compare with; null otherwise. */
  attentionSince: string | null;
  searches: number;
  checked: number;
  fixed: number;
  /** fixed / checked, null when nothing was checked. */
  fixRate: number | null;
  imports: number;
  removals: number;
  failedHunts: number;
}

/** A rate the server worked out (0.42) as a whole percent ("42%"), like `formatShare`. */
export const formatRate = (rate: number) => formatShare(rate, 1);

/** Whole days an hourly range reaches into, for the day-based outcomes beside it. */
export const daysOf = (f: Pick<HistoryFilters, "days" | "hours">) =>
  f.hours === null ? f.days : Math.ceil(f.hours / 24);

export const attention = (d: HistoryDay) =>
  d.findings ? d.findings.violation + d.findings.missing : null;

export function summarize(days: readonly HistoryDay[]): Summary {
  const counted = days.filter((d) => d.findings);
  const first = counted[0];
  const last = counted.at(-1);
  const sum = (f: (d: HistoryDay) => number) => days.reduce((a, d) => a + f(d), 0);
  const checked = sum((d) => d.checked);
  const fixed = sum((d) => d.fixed);
  return {
    attentionNow: last ? attention(last) : null,
    attentionThen: first ? attention(first) : null,
    attentionSince: first && last && first !== last ? first.date : null,
    searches: sum((d) => d.searches),
    checked,
    fixed,
    fixRate: checked > 0 ? fixed / checked : null,
    imports: sum((d) => d.imports),
    removals: sum((d) => d.removals),
    failedHunts: sum((d) => d.failed_hunts),
  };
}
