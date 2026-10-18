/** InstanceSettings controls and their ranges (SPEC §5.5, mirrored from src/settings.rs). */
import type { Schemas } from "../../api/client";

export type Settings = Schemas["InstanceSettings"];
export type SettingKey = keyof Settings;

const MIN = 60;
const HOUR = 3600;
const DAY = 86400;

export type Spec =
  | { key: SettingKey; kind: "duration"; label: string; hint: string; min: number; max: number }
  | {
      key: SettingKey;
      kind: "int" | "float";
      label: string;
      hint: string;
      min: number;
      max: number;
      step?: number;
    }
  | { key: SettingKey; kind: "bool"; label: string; hint: string }
  | { key: SettingKey; kind: "enum"; label: string; hint: string; options: [string, string][] };

export const SETTING_GROUPS: { title: string; description: string; specs: Spec[] }[] = [
  {
    title: "Sync",
    description: "How often predatarr reads the library.",
    specs: [
      {
        key: "full_sync_interval",
        kind: "duration",
        label: "Full sync every",
        hint: "1 hour – 7 days",
        min: HOUR,
        max: 7 * DAY,
      },
      {
        key: "monitored_only",
        kind: "bool",
        label: "Only monitored items",
        hint: "Unmonitored items count as excluded.",
      },
      {
        key: "skip_unreleased",
        kind: "bool",
        label: "Skip unreleased items",
        hint: "Items not yet available count as excluded.",
      },
      {
        key: "http_concurrency",
        kind: "int",
        label: "Parallel requests to the *arr",
        hint: "1 – 16",
        min: 1,
        max: 16,
      },
    ],
  },
  {
    title: "Hunting",
    description: "Searches are dispatched by the hunt engine (arrives in a later release).",
    specs: [
      {
        key: "cycle_interval",
        kind: "duration",
        label: "Hunt cycle every",
        hint: "5 minutes – 24 hours",
        min: 5 * MIN,
        max: DAY,
      },
      {
        key: "batch_missing",
        kind: "int",
        label: "Missing items per cycle",
        hint: "0 – 100 (0 disables)",
        min: 0,
        max: 100,
      },
      {
        key: "batch_upgrade",
        kind: "int",
        label: "Upgrades per cycle",
        hint: "0 – 100 (0 disables)",
        min: 0,
        max: 100,
      },
      {
        key: "hourly_search_cap",
        kind: "int",
        label: "Searches per hour",
        hint: "1 – 1000",
        min: 1,
        max: 1000,
      },
      {
        key: "daily_search_cap",
        kind: "int",
        label: "Searches per day",
        hint: "1 – 10 000",
        min: 1,
        max: 10000,
      },
      {
        key: "daily_upgrade_cap",
        kind: "int",
        label: "Upgrades per day",
        hint: "1 – 10 000 items the cycle may upgrade per 24 h (biggest improvement first; missing items and manual hunts don't count)",
        min: 1,
        max: 10000,
      },
      {
        key: "max_queue",
        kind: "int",
        label: "Pause while the queue holds",
        hint: "0 – 1000 items (0 disables the gate)",
        min: 0,
        max: 1000,
      },
      {
        key: "order",
        kind: "enum",
        label: "Search order",
        hint: "Which items a cycle picks first.",
        options: [
          ["least_recently_searched", "Least recently searched"],
          ["random", "Random"],
          ["newest", "Newest first"],
          ["oldest", "Oldest first"],
        ],
      },
      { key: "hunt_missing", kind: "bool", label: "Hunt missing files", hint: "" },
      { key: "hunt_quality", kind: "bool", label: "Hunt quality upgrades", hint: "" },
      { key: "hunt_audio", kind: "bool", label: "Hunt audio language", hint: "" },
      {
        key: "subtitle_fix",
        kind: "enum",
        label: "Subtitle-only findings",
        hint: "Searching re-downloads the whole file, so it is opt-in.",
        options: [
          ["report", "Report only"],
          ["search", "Search for a new release"],
        ],
      },
    ],
  },
  {
    title: "Retries",
    description: "What happens after a search.",
    specs: [
      {
        key: "item_cooldown",
        kind: "duration",
        label: "Wait after a search",
        hint: "1 hour – 365 days",
        min: HOUR,
        max: 365 * DAY,
      },
      {
        key: "max_attempts",
        kind: "int",
        label: "Attempts before giving up",
        hint: "1 – 20",
        min: 1,
        max: 20,
      },
      {
        key: "exhausted_retry_after",
        kind: "duration",
        label: "Retry exhausted items after",
        hint: "0 (never) – 365 days",
        min: 0,
        max: 365 * DAY,
      },
      {
        key: "import_timeout",
        kind: "duration",
        label: "Import timeout",
        hint: "1 hour – 30 days",
        min: HOUR,
        max: 30 * DAY,
      },
      {
        key: "season_pack_threshold",
        kind: "float",
        label: "Season pack threshold",
        hint: "0.1 – 1.0: share of a season's episodes that triggers a season search",
        min: 0.1,
        max: 1,
        step: 0.05,
      },
    ],
  },
];

export const UNITS = [
  ["minutes", MIN],
  ["hours", HOUR],
  ["days", DAY],
] as const;
export type Unit = (typeof UNITS)[number][0];

/** The largest unit that represents `seconds` exactly (minutes at least). */
export function bestUnit(seconds: number): Unit {
  if (seconds > 0 && seconds % DAY === 0) return "days";
  if (seconds > 0 && seconds % HOUR === 0) return "hours";
  return "minutes";
}

export function unitSeconds(unit: Unit): number {
  return UNITS.find(([u]) => u === unit)?.[1] ?? MIN;
}

/** An error message, or null when `value` is inside the spec's range. */
export function rangeError(spec: Spec, value: unknown): string | null {
  if (spec.kind === "bool" || spec.kind === "enum") return null;
  if (typeof value !== "number" || !Number.isFinite(value)) return "Enter a number.";
  if (spec.kind !== "float" && !Number.isInteger(value)) return "Enter a whole number.";
  if (value < spec.min || value > spec.max) return `Must be ${spec.hint.split(":")[0]}.`;
  return null;
}
