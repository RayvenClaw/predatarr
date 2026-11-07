/** Pure helpers for the History page: ranges, axis maths and the headline summary. */
import type { HistoryDay } from "../../api/queries";
import { formatCount, formatDuration, formatShare, plural } from "../../lib/format";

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

const HOUR_MS = 3_600_000;

/**
 * Whole UTC days an hourly range reaches into at `now` (ms), for the day-based outcomes beside
 * it. The range ends with the current hour, like the server's `last_hours`, so 24 hours touch
 * two days unless it is the first hour of one.
 */
export const daysOf = (f: Pick<HistoryFilters, "days" | "hours">, now: number) => {
  if (f.hours === null) return f.days;
  const last = Math.floor(now / HOUR_MS);
  return Math.floor(last / 24) - Math.floor((last - f.hours + 1) / 24) + 1;
};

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

/** A forecast's length in the words it deserves: it is no more exact than this. */
export function formatDays(days: number): string {
  if (days < 1) return "Under a day";
  if (days < 60) return plural(Math.round(days), "day");
  if (days < 730) return `${Math.round(days / 30.4)} months`;
  return `${Math.round(days / 365)} years`;
}

export const LIMIT_LABEL: Record<string, string> = {
  daily_search_cap: "Daily search limit",
  hourly_search_cap: "Hourly search limit",
  batch: "Batch sizes",
  daily_upgrade_cap: "Daily upgrade limit",
  indexers: "Indexer limits",
  pace: "Recent pace",
  cooldown: "Cooldown",
  none: "Nothing",
};

const LEVER_LABEL: Record<string, string> = {
  ...LIMIT_LABEL,
  batch: "Batch sizes together",
  cycle_interval: "Time between cycles",
  item_cooldown: "Cooldown",
};

export const formatLever = (setting: string) => LEVER_LABEL[setting] ?? setting;

/** A lever's value: the two time settings are seconds. */
export const formatSetting = (setting: string, value: number) =>
  setting === "cycle_interval" || setting === "item_cooldown"
    ? formatDuration(value)
    : formatCount(value);

/** Would a person read the two as the same? Days that round alike are no change. */
export function sameEstimate(
  a: { round_days?: number | null; clear_days?: number | null },
  b: { round_days?: number | null; clear_days?: number | null },
) {
  const shown = (d?: number | null) => (d == null ? null : formatDays(d));
  return shown(a.round_days) === shown(b.round_days) && shown(a.clear_days) === shown(b.clear_days);
}

/** The reasons findings stay out of the estimate, each only when it applies. */
export function heldNotes(held: {
  blocked: number;
  ignored: number;
  given_up: number;
  looping: number;
  in_progress: number;
  no_release: number;
  not_hunted: number;
  batch_off: number;
}) {
  const notes: [number, string][] = [
    [held.blocked, "blocked"],
    [held.ignored, "ignored"],
    [held.given_up, "given up"],
    [held.looping, "in an upgrade loop"],
    [held.in_progress, "being searched or downloaded"],
    [held.no_release, "with no usable release"],
    [held.not_hunted, "of a kind this instance does not hunt"],
    [held.batch_off, "with a batch size of 0"],
  ];
  return notes.filter(([count]) => count > 0).map(([count, why]) => `${formatCount(count)} ${why}`);
}
