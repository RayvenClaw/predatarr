/** Axis maths and day labels for the time charts. Days are UTC dates, not instants. */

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
