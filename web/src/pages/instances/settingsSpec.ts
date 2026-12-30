/** InstanceSettings controls and their ranges (SPEC §5.5, mirrored from src/settings.rs). */
import type { Schemas } from "../../api/client";
import { hasSeasons, isMain, isWorks } from "../../lib/apps";
import { formatCount, formatDuration } from "../../lib/format";

export type Settings = Schemas["InstanceSettings"];
export type SettingKey = keyof Settings;

const MIN = 60;
const HOUR = 3600;
const DAY = 86400;

export type Spec = (
  | {
      key: SettingKey;
      kind: "duration";
      label: string;
      hint: string;
      min: number;
      max: number;
      /** 0 is allowed besides min – max (it turns the setting off). */
      allowZero?: boolean;
      /** What 0 means, when that is not "never". */
      zero?: string;
    }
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
  /** A list of language codes, picked from the server's list; at least one. */
  | { key: SettingKey; kind: "languages"; label: string; hint: string }
  | {
      key: SettingKey;
      kind: "enum";
      label: string;
      hint: string;
      options: [string, string][];
    }
  /** Minutes after midnight, edited as HH:MM. */
  | {
      key: SettingKey;
      kind: "clock";
      label: string;
      hint: string;
      activeWhen?: ActiveWhen;
    }
  /** Weekday bitmask, bit 0 = Monday. */
  | {
      key: SettingKey;
      kind: "days";
      label: string;
      hint: string;
      activeWhen?: ActiveWhen;
    }
  /** An IANA time zone name; empty for a fixed offset. */
  | {
      key: SettingKey;
      kind: "zone";
      label: string;
      hint: string;
      activeWhen?: ActiveWhen;
    }
  /** Minutes east of UTC. */
  | {
      key: SettingKey;
      kind: "offset";
      label: string;
      hint: string;
      activeWhen?: ActiveWhen;
    }
) & {
  /** The kinds of instance the setting does anything on; all of them without it. */
  only?: Only;
};

/** `main`: Radarr and Sonarr. `seasons`: what has seasons. `video`: everything but music and books. */
export type Only = "radarr" | "sonarr" | "main" | "seasons" | "video";

export function onlyFits(only: Only | undefined, kind: Schemas["ArrKind"]): boolean {
  if (only === undefined) return true;
  if (only === "main") return isMain(kind);
  if (only === "seasons") return hasSeasons(kind);
  if (only === "video") return !isWorks(kind);
  return only === kind;
}

/** Whether a field matters for the (draft) settings; one that does not is shown disabled. */
type ActiveWhen = (settings: Readonly<Record<SettingKey, unknown>>) => boolean;

/** The window's times, days and zone mean nothing while hunting runs at any time. */
const windowUsed: ActiveWhen = (s) => s.window_mode !== "always";

export const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as const;
export const ALL_DAYS = 0b1111111;

/** 75 → "01:15". */
export function clockText(minutes: number): string {
  const m = Number.isFinite(minutes) ? Math.min(Math.max(Math.trunc(minutes), 0), 1439) : 0;
  return `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
}

/** "01:15" → 75; NaN when it is not a time of day. */
export function parseClock(text: string): number {
  const m = /^(\d{1,2}):(\d{2})$/.exec(text.trim());
  if (!m) return NaN;
  const h = Number(m[1]);
  const min = Number(m[2]);
  return h < 24 && min < 60 ? h * 60 + min : NaN;
}

/** 120 → "UTC+02:00", -330 → "UTC−05:30". */
export function offsetText(minutes: number): string {
  const sign = minutes < 0 ? "−" : "+";
  const abs = Math.abs(minutes);
  return `UTC${sign}${String(Math.floor(abs / 60)).padStart(2, "0")}:${String(abs % 60).padStart(2, "0")}`;
}

/** "+02:00", "-5", "5:30" → minutes; NaN when unreadable. */
export function parseOffset(text: string): number {
  const m = /^\s*(?:UTC)?([+\-−]?)(\d{1,2})(?::?(\d{2}))?\s*$/i.exec(text);
  if (!m) return NaN;
  const minutes = Number(m[2]) * 60 + Number(m[3] ?? 0);
  return m[1] === "-" || m[1] === "−" ? -minutes : minutes;
}

/**
 * Fine-tuning most people never change: shown only with "Show all settings", or while the field
 * differs from what is saved or holds an error.
 */
export const ADVANCED_KEYS: ReadonlySet<SettingKey> = new Set<SettingKey>([
  "http_concurrency",
  "batch_missing",
  "batch_upgrade",
  "max_queue",
  "max_queue_gb",
  "health_gate",
  "download_client_gate",
  "import_gate",
  "client_gate",
  "rearm_on_config_change",
  "order",
  "series_stragglers_first",
  "hunt_by_chance",
  "long_shot_share",
  "use_release_checks",
  "release_check_valid_for",
  "bazarr_batch",
  "bazarr_daily_cap",
  "bazarr_wait",
  "item_cooldown",
  "cooldown_growth",
  "cooldown_max",
  "release_timing",
  "release_wait",
  "release_retry",
  "release_retry_for",
  "max_attempts",
  "exhausted_retry_after",
  "dub_search_days",
  "dub_retry_after",
  "import_timeout",
  "season_pack_threshold",
  "queue_not_upgrade_trust_arr",
  "queue_precheck_downloads",
  "queue_stalled_after",
  "queue_no_progress_remove_after",
  "queue_blocked_after",
  "queue_blocklist",
  "queue_remove_from_client",
  "queue_actions_per_scan",
  "titles_max_extra_queries",
  "titles_wikidata",
  "formats_score",
  "formats_allow_upgrades",
]);

/** A feature of an instance. One with a `switch` can be turned off as a whole. */
export interface SettingSection {
  id: "sync" | "hunting" | "queue" | "titles" | "filter" | "formats" | "delay";
  title: string;
  summary: string;
  /** The kinds of instance that have it. */
  only?: Only;
  /** What turning it off does, shown while it is off. */
  offNote?: string;
  switch?: {
    key: SettingKey;
    label: string;
    isOn: (value: unknown) => boolean;
    on: unknown;
    off: unknown;
  };
}

export const SETTING_SECTIONS: SettingSection[] = [
  {
    id: "sync",
    title: "Library sync",
    summary: "How predatarr reads the library. Always on: everything else builds on it.",
  },
  {
    id: "hunting",
    title: "Hunting",
    summary: "Searches the *arr for missing items and upgrades, when, and how often to retry.",
    offNote:
      "Hunting is off: no searches, rescans or subtitle downloads are sent for this instance, not even manual ones. Syncing and the download queue carry on.",
    switch: {
      key: "hunting_enabled",
      label: "Hunt for missing items and upgrades",
      isOn: (v) => v === true,
      on: true,
      off: false,
    },
  },
  {
    id: "queue",
    title: "Download manager",
    summary: "Imports better finished downloads and clears out stuck or useless ones.",
    offNote: "The download manager is off: predatarr does not touch this instance's queue.",
    switch: {
      key: "queue_mode",
      label: "Manage the download queue",
      isOn: (v) => v !== "off",
      // Proposing changes nothing without a person's approval, so it is the safe way in.
      on: "propose",
      off: "off",
    },
  },
  {
    id: "titles",
    only: "main",
    title: "Language titles",
    summary: "Finds and renames releases named by a title in another language.",
    offNote: "Language titles are off: searches and release names are left alone.",
    switch: {
      key: "titles_enabled",
      label: "Use language titles",
      isOn: (v) => v === true,
      on: true,
      off: false,
    },
  },
  {
    id: "filter",
    only: "main",
    title: "Release filter",
    summary: "Drops releases this instance would reject anyway before the proxy answers.",
    offNote: "The release filter is off: the proxy passes every release on.",
    switch: {
      key: "filter_mode",
      label: "Filter releases",
      isOn: (v) => v !== "off",
      // Recording changes nothing the *arr sees, so it is the safe way in.
      on: "log",
      off: "off",
    },
  },
  {
    id: "formats",
    only: "main",
    title: "Language formats",
    summary:
      "Adds a custom format for each language your targets want to the *arr, and scores it in the profiles that need it.",
    offNote:
      "Language formats are off: predatarr changes nothing more in the *arr's profiles. What it already wrote stays there; remove it on the Preflight tab, which also shows what predatarr would do.",
    switch: {
      key: "formats_mode",
      label: "Manage language formats",
      isOn: (v) => v !== "off",
      // Proposing writes nothing until the plan is applied, so it is the safe way in.
      on: "propose",
      off: "off",
    },
  },
  {
    id: "delay",
    only: "main",
    title: "Delay for the wanted language",
    summary:
      "Makes the *arr wait before grabbing an English release for items that want another language; a release that scores that language goes at once.",
    offNote:
      "The delay profile is off: predatarr changes nothing more in the *arr's delay profiles. What it already wrote stays there; Remove on the Preflight tab takes it back.",
    switch: {
      key: "delay_mode",
      label: "Manage the delay profile",
      isOn: (v) => v !== "off",
      on: "propose",
      off: "off",
    },
  },
];

/** How one kind of queue action is decided (`ReasonMode`). */
const REASON_MODE_OPTIONS: [string, string][] = [
  ["inherit", "Like Mode"],
  ["propose", "Propose (you approve)"],
  ["auto", "Automatic"],
];

export const SETTING_GROUPS: {
  section: SettingSection["id"];
  title: string;
  description: string;
  only?: Only;
  specs: Spec[];
}[] = [
  {
    section: "sync",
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
        hint: "Unmonitored items are skipped.",
      },
      {
        key: "skip_unreleased",
        kind: "bool",
        label: "Skip unreleased items",
        hint: "Items not yet available are skipped.",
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
    section: "hunting",
    title: "Searches",
    description: "How many searches predatarr asks the *arr for, and in what order.",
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
        hint: `1 – ${formatCount(1000)}`,
        min: 1,
        max: 1000,
      },
      {
        key: "daily_search_cap",
        kind: "int",
        label: "Searches per day",
        hint: `1 – ${formatCount(10_000)}`,
        min: 1,
        max: 10000,
      },
      {
        key: "daily_upgrade_cap",
        kind: "int",
        label: "Upgrades per day",
        hint: `1 – ${formatCount(10_000)} real upgrades per 24 h: releases the cycle's searches brought in for items that have a file, imported or still downloading. Searches that download nothing don't count, nor do missing items and manual hunts.`,
        min: 1,
        max: 10000,
      },
      {
        key: "max_queue",
        kind: "int",
        label: "Pause hunting at this many queued items",
        hint: `0 – ${formatCount(1000)}; 0 never pauses`,
        min: 0,
        max: 1000,
      },
      {
        key: "max_queue_gb",
        kind: "int",
        label: "Pause hunting at this much left to download (GiB)",
        hint: `0 – ${formatCount(100_000)} GiB; 0 never pauses. Counts the bytes still to download in the queue, where the setting above counts entries. Downloads you left alone on Downloads don't count.`,
        min: 0,
        max: 100000,
      },
      {
        key: "health_gate",
        kind: "bool",
        label: "Pause while the *arr says it cannot search",
        hint: "Its health check “No indexers available with Automatic Search” holds automatic searches back; your own hunts still go out.",
      },
      {
        key: "download_client_gate",
        kind: "bool",
        label: "Pause while no download client works",
        hint: "Its health checks “No download client is available” and “All download clients are unavailable” hold automatic searches back, so no attempt is spent on a grab that has nowhere to go; your own hunts still go out.",
      },
      {
        key: "import_gate",
        kind: "bool",
        label: "Pause while the *arr cannot import",
        hint: "A missing root folder or mount, a wrong remote path mapping or import handling off hold automatic searches back. Off by default: one missing folder of several would stop all hunting.",
      },
      {
        key: "client_gate",
        kind: "bool",
        label: "Pause while the download client is paused or full",
        hint: "Needs a download client linked under Download client queue.",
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
      {
        key: "series_stragglers_first",
        kind: "bool",
        only: "seasons",
        label: "Fix the rest of mostly done series first",
        hint: "When most of a series already meets its target, its remaining episodes are searched before upgrades of other series.",
      },
      {
        key: "hunt_by_chance",
        kind: "bool",
        label: "Hunt by chance of success",
        hint: "Upgrades go in the order past searches worked: first of the season, then the series, then titles with the same target and original language. Starts once 200 searches and 5 fixes are on record.",
      },
      {
        key: "long_shot_share",
        kind: "int",
        label: "Share for long shots (%)",
        hint: "0 – 100 percent of a day's searches, at least 24 a day, for upgrades less than half as likely as the average. 0 never searches them, 100 sets no limit.",
        min: 0,
        max: 100,
      },
      {
        key: "use_release_checks",
        kind: "bool",
        label: "Let release checks steer hunts",
        hint: "Skip items where a check found nothing the *arr could use, and search items with a downloadable fix first. Checks are made from an item's details.",
      },
      {
        key: "release_check_valid_for",
        kind: "duration",
        label: "A release check stays valid for",
        hint: "1 hour – 30 days",
        min: HOUR,
        max: 30 * DAY,
      },
      {
        key: "hunt_missing",
        kind: "bool",
        label: "Hunt missing files",
        hint: "",
      },
      {
        key: "hunt_quality",
        kind: "bool",
        label: "Hunt quality upgrades",
        hint: "",
      },
      {
        key: "hunt_audio",
        only: "video",
        kind: "bool",
        label: "Hunt audio language",
        hint: "",
      },
      {
        key: "subtitle_fix",
        only: "video",
        kind: "enum",
        label: "Subtitle-only findings",
        hint: "Searching re-downloads the whole file, so it is opt-in. Bazarr fetches just the subtitle: connect it on the Overview tab first.",
        options: [
          ["report", "Report only"],
          ["search", "Search for a new release"],
          ["bazarr", "Download the subtitle with Bazarr"],
        ],
      },
      {
        key: "bazarr_batch",
        only: "main",
        kind: "int",
        label: "Bazarr requests per cycle",
        hint: "0 – 50 (0 disables)",
        min: 0,
        max: 50,
      },
      {
        key: "bazarr_daily_cap",
        only: "main",
        kind: "int",
        label: "Bazarr requests per day",
        hint: `1 – ${formatCount(1000)}. Subtitle providers limit downloads per day.`,
        min: 1,
        max: 1000,
      },
      {
        key: "bazarr_wait",
        only: "main",
        kind: "duration",
        label: "Wait for Bazarr up to",
        hint: "1 minute – 1 hour per request before giving up",
        min: MIN,
        max: HOUR,
      },
    ],
  },
  {
    section: "hunting",
    title: "Schedule",
    description:
      "Keep hunting out of busy hours, or restrict it to a night window. Outside the window predatarr still syncs and tracks searches that are running, but sends no new automatic searches or rescans; a hunt you start yourself still goes out (the search caps apply).",
    specs: [
      {
        key: "window_mode",
        kind: "enum",
        label: "Hunting window",
        hint: "",
        options: [
          ["always", "Hunt at any time"],
          ["only_within", "Hunt only inside the window"],
          ["never_within", "Quiet hours: never hunt inside the window"],
        ],
      },
      {
        key: "window_start",
        kind: "clock",
        label: "Window starts",
        hint: "Local time",
        activeWhen: windowUsed,
      },
      {
        key: "window_end",
        kind: "clock",
        label: "Window ends",
        hint: "An earlier time than the start means after midnight",
        activeWhen: windowUsed,
      },
      {
        key: "window_days",
        kind: "days",
        label: "Days",
        hint: "The day the window starts on",
        activeWhen: windowUsed,
      },
      {
        key: "window_time_zone",
        kind: "zone",
        label: "Your time zone",
        hint: "Type a city or region. The window follows its daylight saving time.",
        activeWhen: windowUsed,
      },
      {
        key: "window_utc_offset",
        kind: "offset",
        label: "Fixed UTC offset",
        hint: "Used without a time zone, e.g. +02:00 or -05:00. The same all year.",
        activeWhen: (s) => windowUsed(s) && s.window_time_zone === "",
      },
    ],
  },
  {
    section: "hunting",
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
        key: "cooldown_growth",
        kind: "bool",
        label: "Wait longer after each search that finds nothing",
        hint: "Each search in a row without a grab doubles the next wait, up to the longest wait below. A grab, an import, a changed file or target, your own hunt or a new release of the title starts over.",
      },
      {
        key: "cooldown_max",
        kind: "duration",
        label: "Longest wait",
        hint: "1 – 365 days",
        min: DAY,
        max: 365 * DAY,
      },
      {
        key: "release_timing",
        kind: "bool",
        label: "Search again when something comes out",
        hint: "An episode's air date, a movie's digital or physical release and the release date of an album or a book end the wait of an earlier search. Something still missing is then searched every few hours for a while.",
      },
      {
        key: "release_wait",
        kind: "duration",
        label: "First search after a release",
        hint: "0 – 7 days after the date, so that releases have time to turn up",
        min: 0,
        max: 7 * DAY,
        zero: "at once",
      },
      {
        key: "release_retry",
        kind: "duration",
        label: "Then search again every",
        hint: "1 – 24 hours, only while the file is missing. Uses the search limits.",
        min: HOUR,
        max: DAY,
      },
      {
        key: "release_retry_for",
        kind: "duration",
        label: "Keep that up for",
        hint: "0 (one search only) – 14 days, then the usual wait applies",
        min: 0,
        max: 14 * DAY,
        zero: "one search only",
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
        label: "Retry given-up items after",
        hint: "0 (never) – 365 days",
        min: 0,
        max: 365 * DAY,
      },
      {
        key: "rearm_on_config_change",
        kind: "bool",
        label: "Try given-up items again when the *arr's setup changes",
        hint: "A quality profile, custom format, indexer or download client that changed (seen at the next full sync) gives exhausted items and upgrade loops a fresh start. Otherwise the instance page offers it with one click.",
      },
      {
        key: "import_timeout",
        kind: "duration",
        label: "Stop waiting for an import after",
        hint: "1 hour – 30 days",
        min: HOUR,
        max: 30 * DAY,
      },
      {
        key: "season_pack_threshold",
        kind: "float",
        only: "seasons",
        label: "Search a whole season from",
        hint: "0.1 – 1.0 of its episodes, e.g. 0.5 = half",
        min: 0.1,
        max: 1,
        step: 0.05,
      },
    ],
  },
  {
    section: "hunting",
    title: "Upgrade loops",
    description:
      "An item the *arr imports again and again without fixing it (the release claims English but brings only a commentary track, a bad parse) is no longer searched for a while. The item says what the imports lacked and where they came from.",
    specs: [
      {
        key: "loop_imports",
        kind: "int",
        label: "Imports without a fix before stopping",
        hint: "0 (never stop) – 20",
        min: 0,
        max: 20,
      },
      {
        key: "loop_retry_after",
        kind: "duration",
        label: "Search such items again after",
        hint: "0 (never) – 365 days",
        min: 0,
        max: 365 * DAY,
      },
      {
        key: "loop_block_group",
        only: "main",
        kind: "bool",
        label: "Leave out the group behind a loop",
        hint: "After a loop, the proxy drops that group's releases of the same title (movie or series) for the days below. The item says which group, and you can allow it again.",
      },
      {
        key: "loop_block_days",
        only: "main",
        kind: "int",
        label: "Leave the group out for",
        hint: "1 – 365 days",
        min: 1,
        max: 365,
      },
    ],
  },
  {
    section: "hunting",
    title: "Audio languages",
    only: "main",
    description:
      "Audio in a language nobody released cannot be found, so searching for it spends indexer budget for nothing. Searches and feeds through the proxy show which languages are out there, per season, and one release ends it. This needs the release filter (recording is enough) and language titles with “Also search by these titles”. A title's page in the Library shows what is known and lets you overrule it.",
    specs: [
      {
        key: "dub_mode",
        kind: "enum",
        label: "Audio no release exists for",
        hint: "“Only warn” shows it on the item and hunts on.",
        options: [
          ["off", "Hunt everything"],
          ["log", "Only warn on the item"],
          ["on", "Leave it out of the hunt"],
        ],
      },
      {
        key: "dub_checks_per_day",
        kind: "int",
        label: "Titles looked up per day",
        hint: `0 (off) – ${formatCount(1000)}. For titles no hunt searches, unmonitored ones first. Each one costs queries on every indexer.`,
        min: 0,
        max: 1000,
      },
      {
        key: "dub_search_days",
        kind: "int",
        label: "Days of searches before a language counts as not there",
        hint: "1 – 30",
        min: 1,
        max: 30,
      },
      {
        key: "dub_retry_after",
        kind: "duration",
        label: "Look for such a language again after",
        hint: "0 (never) – 365 days",
        min: 0,
        max: 365 * DAY,
      },
    ],
  },
  {
    section: "queue",
    title: "Queue actions",
    description:
      "Import finished downloads the *arr would not, when predatarr can verify they are better, and clear out stale downloads. Removing a download takes it out of the *arr and, if enabled, out of the download client. Library files are never deleted by predatarr, but an import replaces the current file the way any upgrade does.",
    specs: [
      {
        key: "queue_mode",
        kind: "enum",
        label: "Mode",
        hint: "Propose lists what it would do for you to approve; Automatic acts within the daily limit. Each kind can differ, below.",
        options: [
          ["off", "Off"],
          ["propose", "Propose (you approve each action)"],
          ["auto", "Automatic"],
        ],
      },
      {
        key: "queue_import",
        only: "video",
        kind: "bool",
        label: "Import better downloads",
        hint: "Only files that fix the target and lose nothing, verified by predatarr.",
      },
      {
        key: "queue_remove_failed",
        kind: "bool",
        label: "Remove failed downloads",
        hint: "",
      },
      {
        key: "queue_remove_stalled",
        kind: "bool",
        label: "Remove stalled downloads",
        hint: "",
      },
      {
        key: "queue_remove_unimportable",
        only: "video",
        kind: "bool",
        label: "Remove downloads that can't be imported",
        hint: "Finished downloads the *arr won't import and that are provably not better.",
      },
      {
        key: "queue_remove_not_upgrade",
        only: "video",
        kind: "bool",
        label: "Remove downloads that are no upgrade",
        hint: "Finished downloads the *arr calls no upgrade (e.g. a lower custom format score) and predatarr finds no better.",
      },
      {
        key: "queue_not_upgrade_trust_arr",
        only: "video",
        kind: "bool",
        label: "Trust the *arr on “Not an upgrade”",
        hint: "Act on its “Not an upgrade for existing file(s)” at once, without waiting or a check of predatarr's own, and always blocklist the release. Needs “Remove downloads that are no upgrade”.",
      },
      {
        key: "queue_precheck_downloads",
        only: "video",
        kind: "bool",
        label: "Check downloads before they finish",
        hint: "Downloads still in progress that predatarr finds would be no upgrade are removed and blocklisted, so the data isn't fetched for nothing.",
      },
      {
        key: "queue_stalled_after",
        kind: "duration",
        label: "Stalled after",
        hint: "1 hour – 30 days without progress",
        min: HOUR,
        max: 30 * DAY,
      },
      {
        key: "queue_no_progress_after",
        kind: "duration",
        label: "Warn when a download makes no progress for",
        hint: "0 (no warning) or 1 hour – 30 days. Only a warning on Downloads, the navigation and the overview; nothing is removed.",
        min: HOUR,
        allowZero: true,
        max: 30 * DAY,
      },
      {
        key: "queue_remove_no_progress",
        kind: "bool",
        label: "Remove downloads that made no progress",
        hint: "Downloads still on their way that stood still for the time below, queued ones included. Stalled downloads follow the switches above.",
      },
      {
        key: "queue_no_progress_remove_after",
        kind: "duration",
        label: "Remove after no progress for",
        hint: "1 hour – 90 days",
        min: HOUR,
        max: 90 * DAY,
      },
      {
        key: "queue_blocked_after",
        only: "video",
        kind: "duration",
        label: "Act on a finished download after",
        hint: "1 hour – 30 days a finished download waits for the *arr's own import",
        min: HOUR,
        max: 30 * DAY,
      },
      {
        key: "queue_blocklist",
        kind: "bool",
        label: "Blocklist removed releases",
        hint: "So the same release isn't downloaded again.",
      },
      {
        key: "queue_remove_from_client",
        kind: "bool",
        label: "Also remove from the download client",
        hint: "Deletes the download and its data from the client.",
      },
      {
        key: "queue_daily_actions",
        kind: "int",
        label: "Automatic actions per day",
        hint: `1 – ${formatCount(1000)}, all kinds together; beyond it actions wait for your approval. What you approve doesn't count.`,
        min: 1,
        max: 1000,
      },
      {
        key: "queue_actions_per_scan",
        kind: "int",
        label: "Actions per scan",
        hint: `1 – ${formatCount(1000)}; approved actions run this many at a time, the rest on the next scan`,
        min: 1,
        max: 1000,
      },
    ],
  },
  {
    section: "queue",
    title: "Who decides each kind",
    description:
      "Let predatarr act by itself on some kinds and ask you about the rest, for example remove failed downloads by itself but ask before any import. “Like Mode” follows the Mode above. The switches above still turn a kind off, and Mode Off stops them all.",
    specs: (
      [
        ["queue_mode_import", "Imports", "video"],
        ["queue_mode_failed", "Failed downloads", undefined],
        ["queue_mode_stalled", "Stalled downloads", undefined],
        ["queue_mode_no_progress", "Downloads without progress", undefined],
        ["queue_mode_unimportable", "Downloads that can't be imported", "video"],
        ["queue_mode_not_upgrade", "Downloads that are no upgrade", "video"],
        ["queue_mode_pending_not_upgrade", "Downloads checked before they finish", "video"],
      ] as const
    ).map(([key, text, only]) => ({
      key,
      only,
      kind: "enum" as const,
      label: text,
      hint: "",
      options: REASON_MODE_OPTIONS,
    })),
  },
  {
    section: "queue",
    title: "Sending releases",
    description:
      "Lets you send a saved NZB or a search result to this instance. Normally the *arr chooses what it grabs; a pushed release skips that choice, though the *arr still applies its own profile and says why when it refuses.",
    specs: [
      {
        key: "allow_release_push",
        kind: "bool",
        label: "Allow sending releases to this instance",
        hint: "Off by default. It adds a Send button to the NZB library and the search results. The *arr fetches the NZB from predatarr, so it must be able to reach it.",
      },
    ],
  },
  {
    section: "titles",
    title: "Language titles",
    description:
      "Find and rename releases named by a title in one of your languages, for the indexers predatarr proxies. Off changes nothing.",
    specs: [
      {
        key: "titles_languages",
        kind: "languages",
        label: "Title languages",
        hint: "Which languages to keep titles in, best first: the first is searched first. The *arr lists titles without a language, so others would pile up; pick at least one.",
      },
      {
        key: "titles_rewrite",
        kind: "enum",
        label: "Releases named by a title in these languages",
        hint: "Look first: “Only record” changes nothing and fills the report on the Titles page.",
        options: [
          ["off", "Leave names alone"],
          ["log", "Only record what would change"],
          ["on", "Rename to the *arr's title"],
        ],
      },
      {
        key: "titles_expand",
        kind: "bool",
        label: "Also search by these titles",
        hint: "Extra text searches cost indexer queries; they stop when an indexer is nearly out.",
      },
      {
        key: "titles_max_extra_queries",
        kind: "int",
        label: "Extra searches per search",
        hint: "0 – 6",
        min: 0,
        max: 6,
      },
      {
        key: "titles_imdb",
        kind: "bool",
        label: "Read titles from the IMDb dataset",
        hint: "A weekly download of about 0.5 GB, filtered to your library. Nothing about your library is sent.",
      },
      {
        key: "titles_wikidata",
        kind: "bool",
        label: "Fill gaps from Wikidata",
        hint: "Sends the public IMDb, TVDB and TMDB ids of items nothing else resolved to wikidata.org.",
      },
    ],
  },
  {
    section: "filter",
    title: "Release filter",
    description:
      "Judge each release against this instance's quality profile and custom formats, for the indexers predatarr proxies. Only releases predatarr is sure the instance would reject are removed.",
    specs: [
      {
        key: "filter_mode",
        kind: "enum",
        label: "Releases the instance would reject",
        hint: "Look first: “Only record” changes nothing and fills the report on the Release filter page.",
        options: [
          ["off", "Pass them on"],
          ["log", "Only record what would be removed"],
          ["on", "Remove them"],
        ],
      },
      {
        key: "filter_upgrades",
        kind: "bool",
        label: "Also remove releases that are no upgrade",
        hint: "Judged against the item's file. Interactive searches in the *arr then no longer list them either.",
      },
      {
        key: "filter_rss_items",
        kind: "enum",
        label: "RSS releases that name a library item",
        hint: "By that item's profile (and a movie's file) instead of every profile in use. “Only record” lists what that would remove as well on the Release filter page. Needs language titles; a name that could mean another item is judged by every profile.",
        options: [
          ["off", "Judge by every profile in use"],
          ["log", "Only record what their item would reject"],
          ["on", "Judge by their item"],
        ],
      },
      {
        key: "refuse_no_upgrade_grabs",
        kind: "bool",
        label: "Refuse grabs that cannot improve the item",
        hint: "Before anything is downloaded: only when predatarr is sure the release is no better than the file (the same verdict that removes such downloads from the queue). The *arr skips it as gone. Off by default.",
      },
      {
        key: "check_grab_audio",
        kind: "bool",
        label: "Check a Usenet release's audio before it is downloaded",
        hint: "predatarr reads the start of the video from your Usenet providers and refuses a release whose audio tracks surely lack the language its item wants, unless its quality is an upgrade. What it cannot read goes through. Needs a Usenet provider. Off by default.",
      },
    ],
  },
  {
    section: "formats",
    title: "Language formats",
    description:
      "One custom format per wanted language, named “English Audio (predatarr)”, scored in the quality profiles whose items want that language. This changes how the *arr ranks every release in those profiles.",
    specs: [
      {
        key: "formats_mode",
        kind: "enum",
        label: "Changes in the *arr",
        hint: "Look first: “Propose” shows the plan on the Preflight tab and writes nothing until you apply it.",
        options: [
          ["off", "Write nothing"],
          ["propose", "Propose, apply by hand"],
          ["auto", "Apply after every sync"],
        ],
      },
      {
        key: "formats_score",
        kind: "int",
        label: "Score of the most wanted language",
        hint: `1 – ${formatCount(100_000)}. Each language the target ranks lower gets a tenth: German + English, German, English gives German ${formatCount(1000)} and English 100. Higher than your other formats' scores makes the language win.`,
        min: 1,
        max: 100_000,
      },
      {
        key: "formats_raise_cutoff",
        kind: "bool",
        label: "Raise “Upgrade Until Custom Format Score” to what the target needs",
        hint: "The score of its weakest preferred alternative. Otherwise a profile at 0 never upgrades for the language.",
      },
      {
        key: "formats_allow_upgrades",
        kind: "bool",
        label: "Switch “Upgrades Allowed” on",
        hint: "Lets the *arr replace files in those profiles for any reason, not only the language.",
      },
      {
        key: "formats_profile_language_any",
        kind: "bool",
        only: "radarr",
        label: "Set a Radarr profile's Language to Any",
        hint: "Radarr's default “Original” rejects an English release of a Japanese movie outright.",
      },
    ],
  },
  {
    section: "delay",
    title: "Delay for the wanted language",
    description:
      "One delay profile, marked with the tag “predatarr-delay”, for the assignment tags whose target wants a language other than English. A release that reaches the language's custom-format score skips the wait.",
    specs: [
      {
        key: "delay_mode",
        kind: "enum",
        label: "Changes in the *arr",
        hint: "Look first: “Propose” shows the plan on the Preflight tab and writes nothing until you apply it.",
        options: [
          ["off", "Write nothing"],
          ["propose", "Propose, apply by hand"],
          ["auto", "Apply after every sync"],
        ],
      },
      {
        key: "delay_minutes",
        kind: "int",
        label: "Minutes to wait",
        hint: `1 – ${formatCount(10_080)} (7 days). If nothing in the language comes meanwhile, the *arr takes the best release.`,
        min: 1,
        max: 10_080,
      },
      {
        key: "delay_default_profile",
        kind: "bool",
        label: "Also change the default delay profile",
        hint: "For items without an assignment tag. It applies to every such item; switching it off puts it back.",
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
  if (spec.kind === "bool" || spec.kind === "enum" || spec.kind === "zone") return null;
  if (spec.kind === "languages")
    return Array.isArray(value) && value.length > 0 ? null : "Pick at least one language.";
  if (typeof value !== "number" || !Number.isFinite(value)) {
    if (spec.kind === "clock") return "Enter a time like 18:30.";
    if (spec.kind === "offset") return "Enter an offset like +02:00.";
    return "Enter a number.";
  }
  if (spec.kind === "days")
    return value >= 1 && value <= ALL_DAYS ? null : "Pick at least one day.";
  if (spec.kind === "clock") return value >= 0 && value <= 1439 ? null : "Enter a time like 18:30.";
  if (spec.kind === "offset")
    return value >= -720 && value <= 840 ? null : "Use UTC−12:00 to UTC+14:00.";
  if (spec.kind !== "float" && !Number.isInteger(value)) return "Enter a whole number.";
  const zeroOk = spec.kind === "duration" && spec.allowZero === true;
  if ((value < spec.min || value > spec.max) && !(zeroOk && value === 0)) {
    const show = (v: number) =>
      spec.kind === "duration" ? (v === 0 ? "0" : formatDuration(v)) : v.toLocaleString();
    return `Use ${zeroOk ? "0 or " : ""}${show(spec.min)} – ${show(spec.max)}.`;
  }
  return null;
}
