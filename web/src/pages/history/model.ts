/** Pure helpers for the History page: ranges, axis maths and the headline summary. */
import type { HistoryDay } from "../../api/queries";

export const RANGES = [7, 30, 90, 365] as const;
export const DEFAULT_RANGE = 30;

export interface HistoryFilters {
  days: number;
  instance: number | null;
}

export function parseHistory(sp: URLSearchParams): HistoryFilters {
  const days = Number(sp.get("days"));
  const inst = Number(sp.get("instance"));
  return {
    days: (RANGES as readonly number[]).includes(days) ? days : DEFAULT_RANGE,
    instance: Number.isSafeInteger(inst) && inst > 0 ? inst : null,
  };
}

export function writeHistory(f: HistoryFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  sp.delete("days");
  sp.delete("instance");
  if (f.days !== DEFAULT_RANGE) sp.set("days", String(f.days));
  if (f.instance !== null) sp.set("instance", String(f.instance));
  return sp;
}

/** The smallest whole 1, 2, 5 × 10ⁿ at or above `v` (at least 1). */
export function niceStep(v: number): number {
  if (!(v > 1)) return 1;
  const pow = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 5, 10]) if (m * pow >= v) return m * pow;
  return 10 * pow;
}

/** Whole-number axis values from 0 up to cover `max`, about `count` steps. */
export function ticks(max: number, count = 4): number[] {
  const step = niceStep(max / count);
  const steps = Math.max(1, Math.ceil(max / step));
  return Array.from({ length: steps + 1 }, (_, i) => step * i);
}

/** 999 → "999", 1200 → "1.2K", 2_000_000 → "2M". */
export function compact(n: number): string {
  const abs = Math.abs(n);
  if (abs < 1000) return String(Math.round(n * 10) / 10);
  const [div, unit] = abs >= 1_000_000 ? [1_000_000, "M"] : [1000, "K"];
  return `${Math.round((n / div) * 10) / 10}${unit}`;
}

const dayFmt = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  timeZone: "UTC",
});
const dayLongFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeZone: "UTC" });

/** "2026-10-19" → "Oct 19". Days are UTC dates, not instants. */
export function dayLabel(date: string, long = false): string {
  const d = new Date(`${date}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return date;
  return (long ? dayLongFmt : dayFmt).format(d);
}

/** Indexes to label on a time axis: the last one, then every `step` back. */
export function labelIndexes(count: number, fit: number): number[] {
  if (count <= 0) return [];
  const step = Math.max(1, Math.ceil(count / Math.max(1, fit)));
  const out: number[] = [];
  for (let i = count - 1; i >= 0; i -= step) out.unshift(i);
  return out;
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
