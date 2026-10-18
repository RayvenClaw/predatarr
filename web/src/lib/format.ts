/** Display helpers: dates, durations, sizes and human labels for API codes. */

const dateTimeFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
const relFmt = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

export function formatDateTime(unix: number | null | undefined): string {
  return unix ? dateTimeFmt.format(new Date(unix * 1000)) : "—";
}

export function formatDate(unix: number | null | undefined): string {
  return unix ? dateFmt.format(new Date(unix * 1000)) : "—";
}

const STEPS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 86400],
  ["month", 30 * 86400],
  ["week", 7 * 86400],
  ["day", 86400],
  ["hour", 3600],
  ["minute", 60],
];

/** "3 hours ago", "in 5 minutes"; `now` is injectable for tests. */
export function formatRelative(unix: number | null | undefined, now = Date.now() / 1000): string {
  if (!unix) return "never";
  const diff = unix - now;
  const abs = Math.abs(diff);
  if (abs < 45) return diff < 0 ? "just now" : "in a moment";
  for (const [unit, secs] of STEPS) {
    if (abs >= secs) return relFmt.format(Math.round(diff / secs), unit);
  }
  return relFmt.format(Math.round(diff / 60), "minute");
}

/** 90 → "1 min 30 s", 86400 → "1 day". */
export function formatDuration(seconds: number): string {
  if (seconds <= 0) return "0 s";
  const parts: string[] = [];
  const d = Math.floor(seconds / 86400);
  const h = Math.floor((seconds % 86400) / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = Math.floor(seconds % 60);
  if (d) parts.push(`${d} ${d === 1 ? "day" : "days"}`);
  if (h) parts.push(`${h} h`);
  if (m) parts.push(`${m} min`);
  if (s && !d && !h) parts.push(`${s} s`);
  return parts.slice(0, 2).join(" ");
}

export function formatBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

export const formatCount = (n: number) => new Intl.NumberFormat().format(n);

export const STATUS_LABEL: Record<string, string> = {
  ok: "OK",
  violation: "Violation",
  missing: "Missing",
  unknown: "Unknown",
  excluded: "Excluded",
  ignored: "Ignored",
};
export const STATUSES = ["violation", "missing", "unknown", "ok", "ignored", "excluded"] as const;

export const KIND_LABEL: Record<string, string> = {
  audio: "Audio",
  subtitle: "Subtitles",
  quality: "Quality",
  missing: "Missing",
};
export const KINDS = ["audio", "subtitle", "quality", "missing"] as const;

export const HUNT_STATE_LABEL: Record<string, string> = {
  idle: "Idle",
  queued: "Queued",
  dispatched: "Dispatched",
  searched: "Searched",
  grabbed: "Grabbed",
  imported: "Imported",
  resolved: "Resolved",
  cooldown: "Cooldown",
  stalled: "Stalled",
  exhausted: "Exhausted",
};

/** States of a hunt record (one *arr command), as opposed to an item's hunt_state. */
export const HUNT_RECORD_STATES = [
  "dispatching",
  "dispatched",
  "completed",
  "failed",
  "aborted",
  "dispatch_failed",
  "dispatch_unknown",
] as const;

export const HUNT_RECORD_LABEL: Record<string, string> = {
  dispatching: "Sending",
  dispatched: "Running",
  completed: "Completed",
  failed: "Failed",
  aborted: "Aborted",
  dispatch_failed: "Not sent",
  dispatch_unknown: "Send unconfirmed",
};

export const COMMAND_LABEL: Record<string, string> = {
  MoviesSearch: "Movie search",
  EpisodeSearch: "Episode search",
  SeasonSearch: "Season search",
  RescanMovie: "Rescan movie",
  RescanSeries: "Rescan series",
};

export const LOG_LEVELS = ["error", "warn", "info", "debug"] as const;
const LEVEL_RANK: Record<string, number> = { error: 0, warn: 1, info: 2, debug: 3, trace: 4 };
/** Whether a line at `level` passes a minimum-level filter. */
export const levelAtLeast = (level: string, min: string) =>
  (LEVEL_RANK[level] ?? 2) <= (LEVEL_RANK[min] ?? 2);

/** Human text for a hunt cycle's error code. */
export function cycleErrorText(code: string | null | undefined): string {
  if (!code) return "The last hunt cycle failed.";
  return SYNC_ERROR_LABEL[code] ?? `The last hunt cycle failed (${code}).`;
}

export const BLOCKED_LABEL: Record<string, string> = {
  upgrades_disabled: "Upgrades disabled in the profile",
  profile_ignores_language: "Profile does not score the language",
  cutoff_below_target: "Profile cutoff below the target",
  extras_not_imported: "Extra files are not imported",
};

export const WARNING_LABEL: Record<string, string> = {
  extras_not_imported:
    'External subtitles are invisible: turn on "Import Extra Files" in Media Management and list your subtitle extensions (e.g. srt).',
  media_info_missing: "The file has no media info yet; a rescan in the *arr may fill it in.",
};

/** Human text for sync and connection error codes. */
export const SYNC_ERROR_LABEL: Record<string, string> = {
  instance_unreachable: "Could not reach the instance.",
  instance_auth_failed: "The instance rejected the API key.",
  instance_redirected: "The instance answered with a redirect. Use the final URL.",
  instance_error: "The instance answered with an error.",
  instance_response_too_large: "The instance sent a response that is too large.",
  instance_invalid_response: "The instance sent a response predatarr does not understand.",
  unsupported_version: "Unsupported version (Radarr 5+ or Sonarr 4+ required).",
  api_key_unreadable: "The stored API key cannot be decrypted. Enter it again.",
  invalid_base_url: "The stored URL is invalid. Edit the instance.",
  internal: "An internal error stopped the sync. See the server logs.",
};

export function syncErrorText(code: string | null | undefined): string {
  if (!code) return "The last sync failed.";
  return SYNC_ERROR_LABEL[code] ?? `The last sync failed (${code}).`;
}

export const PHASE_LABEL: Record<string, string> = {
  connecting: "Connecting",
  metadata: "Reading profiles and tags",
  movies: "Fetching movies",
  series: "Fetching series",
  episodes: "Fetching episodes",
  subtitles: "Fetching subtitle files",
  saving: "Saving",
};

export function label(map: Record<string, string>, key: string | null | undefined): string {
  if (!key) return "—";
  return map[key] ?? key.replace(/_/g, " ");
}

/** "Series S01E02 · Episode title" for episodes, "Title (2020)" for movies. */
export function itemTitle(item: {
  media: string;
  title: string;
  year?: number | null;
  season?: number | null;
  episode?: number | null;
  episode_title?: string | null;
}): string {
  if (item.media === "episode") {
    const se = `S${pad(item.season)}E${pad(item.episode)}`;
    return item.episode_title
      ? `${item.title} ${se} · ${item.episode_title}`
      : `${item.title} ${se}`;
  }
  return item.year ? `${item.title} (${item.year})` : item.title;
}

function pad(n: number | null | undefined): string {
  return n === null || n === undefined ? "??" : String(n).padStart(2, "0");
}
