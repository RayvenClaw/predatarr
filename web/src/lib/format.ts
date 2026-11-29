/** Display helpers: dates, durations, sizes and human labels for API codes. */

const dateTimeFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
const dateFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
// English like every sentence these sit in; "just now" and "never" are too.
const relFmt = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const countFmt = new Intl.NumberFormat();

/** The latest second a JavaScript `Date` holds; `Intl` throws on anything past it. */
const MAX_DATE_SECONDS = 8.64e12;

/**
 * The server stores "ignore forever" as a far-future second (i64::MAX / 2). Anything past the
 * year 9999 is that sentinel, not a date.
 */
export const isForever = (unix: number) => unix >= 253_402_300_800;

const datable = (unix: number | null | undefined): unix is number =>
  !!unix && Math.abs(unix) <= MAX_DATE_SECONDS;

export function formatDateTime(unix: number | null | undefined): string {
  return datable(unix) ? dateTimeFmt.format(new Date(unix * 1000)) : NO_VALUE;
}

export function formatDate(unix: number | null | undefined): string {
  return datable(unix) ? dateFmt.format(new Date(unix * 1000)) : NO_VALUE;
}

const calendarFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeZone: "UTC" });

/** A date with no time of day, which the *arr sends as midnight UTC: the same day everywhere. */
export function formatCalendarDate(unix: number | null | undefined): string {
  return datable(unix) ? calendarFmt.format(new Date(unix * 1000)) : NO_VALUE;
}

const STEPS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 86400],
  ["month", 30 * 86400],
  ["week", 7 * 86400],
  ["day", 86400],
  ["hour", 3600],
  ["minute", 60],
];

/**
 * "3 hours ago", "in 5 minutes". Close to `now` the sign says nothing, as the shared clock lags up
 * to 30 s behind the time a fresh answer carries (lib/clock.ts): `upcoming` says which it is, a
 * time still to come or one that has been. `now` is injectable for tests.
 */
export function formatRelative(
  unix: number | null | undefined,
  now = Date.now() / 1000,
  upcoming = false,
): string {
  if (!unix) return "never";
  const diff = unix - now;
  const abs = Math.abs(diff);
  if (abs < 45) return upcoming ? "in a moment" : "just now";
  for (const [unit, secs] of STEPS) {
    if (abs >= secs) return relFmt.format(Math.round(diff / secs), unit);
  }
  return relFmt.format(Math.round(diff / 60), "minute");
}

/** 90 → "1 min 30 s", 86400 → "1 day". */
/** What a table cell or tile shows for a value there is none of. */
export const NO_VALUE = "—";

/** `S01E02`, or `S01` for a whole season. */
export function formatEpisode(season: number, episode?: number | null): string {
  const se = `S${String(season).padStart(2, "0")}`;
  return episode == null ? se : `${se}E${String(episode).padStart(2, "0")}`;
}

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
  return parts.slice(0, 2).join(" ") || "0 s";
}

export function formatBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  // A value that rounds up to 1024 of a unit reads as 1.0 of the next one.
  while ((v >= 1024 || (i > 0 && v.toFixed(1) === "1024.0")) && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

/** A response time: 640 → "640 ms", 1234 → "1.2 s", 61000 → "61 s"; null → "—". */
export function formatMs(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms)) return NO_VALUE;
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const s = ms / 1000;
  return `${s < 10 ? Math.round(s * 10) / 10 : Math.round(s)} s`;
}

/** A share as a whole percent; "—" when there is nothing to divide. */
export function formatShare(part: number, whole: number): string {
  if (!(whole > 0)) return NO_VALUE;
  return `${Math.round((part / whole) * 100)}%`;
}

/** 12345 → "12,345" in the browser's locale. */
export const formatCount = (n: number) => countFmt.format(n);

/** 1 → "1 hunt", 3 → "3 hunts"; `many` for irregular plurals. */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${formatCount(n)} ${n === 1 ? one : many}`;
}

export const STATUS_LABEL: Record<string, string> = {
  ok: "Meets target",
  violation: "Below target",
  missing: "No file",
  unknown: "Can't tell",
  excluded: "Skipped",
  ignored: "Ignored",
};
export const STATUSES = ["violation", "missing", "unknown", "ok", "ignored", "excluded"] as const;

export const KIND_LABEL: Record<string, string> = {
  audio: "Audio",
  subtitle: "Subtitles",
  quality: "Quality",
  missing: "No file",
};
export const KINDS = ["audio", "subtitle", "quality", "missing"] as const;

/** An item's hunt states, as `/items?hunt_state=` takes them (`db::items::HUNT_STATES`). */
export const HUNT_STATES = [
  "idle",
  "queued",
  "dispatched",
  "searched",
  "grabbed",
  "imported",
  "resolved",
  "cooldown",
  "stalled",
  "exhausted",
  "looping",
] as const;

export const HUNT_STATE_LABEL: Record<string, string> = {
  idle: "Idle",
  queued: "Queued",
  dispatched: "Search sent",
  searched: "Searched",
  grabbed: "Grabbed",
  imported: "Imported",
  resolved: "Resolved",
  cooldown: "Cooldown",
  stalled: "Stalled",
  exhausted: "Given up",
  looping: "Upgrade loop",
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
  BazarrSearch: "Subtitle search (Bazarr)",
  ReleaseCheck: "Release check",
  SeasonSearch: "Season search",
  RescanMovie: "Rescan movie",
  RescanSeries: "Rescan series",
};

/** Why predatarr proposed or ran a queue action. */
export const QUEUE_REASON_LABEL: Record<string, string> = {
  better_download: "Import a better download",
  arr_upgrade: "Import the *arr's own upgrade it matched by id only",
  failed: "Remove a failed download",
  stalled: "Remove a stalled download",
  unimportable: "Remove a download that can't be imported",
  not_upgrade: "Remove a download the *arr calls no upgrade",
  pending_not_upgrade: "Remove a download that would be no upgrade",
  no_progress: "Remove a download that made no progress",
  manual_import: "Import a download anyway (you chose it)",
  manual_remove: "Remove a download (you chose it)",
};

/** What the *arr itself says holds a finished download back (`QueueEntry.arr_block`). */
export const QUEUE_ARR_BLOCK_LABEL: Record<string, string> = {
  not_upgrade: "The *arr says it is no upgrade",
  matched_by_id: "Matched by id only: the *arr wants a manual import",
  other: "The *arr can't import it",
};

export const QUEUE_STATES = [
  "proposed",
  "approved",
  "executing",
  "done",
  "failed",
  "dismissed",
  "expired",
] as const;

export const QUEUE_STATE_LABEL: Record<string, string> = {
  proposed: "To review",
  approved: "Approved",
  executing: "Running",
  done: "Done",
  failed: "Failed",
  dismissed: "Dismissed",
  expired: "No longer applies",
};

export const QUEUE_CLASS_LABEL: Record<string, string> = {
  healthy: "Downloading",
  failed: "Failed",
  stalled: "Stalled",
  import_wait: "Waiting for import",
};

/** What predatarr noted about a download it looked at (or a verdict block code). */
export const QUEUE_NOTE_LABEL: Record<string, string> = {
  waiting: "Giving the *arr time to import it",
  no_download_id: "The *arr gave no download id",
  no_files: "No importable files found",
  listing_failed: "Could not list the files",
  rejected_by_arr: "The *arr rejected it for a reason predatarr won't override",
  outside_download: "File is outside the download folder",
  other_download: "File belongs to another download",
  not_matched: "Not matched to what the *arr downloaded",
  name_mismatch:
    "Matched by id only, and its name is none of the series' or movie's titles: check it by hand, or add the name as a language title",
  item_unknown: "Not in the synced library yet",
  item_unreadable: "Stored file data is unreadable",
  no_target: "The item has no target",
  current_meets_target: "The current file already meets the target",
  current_unverified: "The current file has no media info to compare",
  loses_language: "Would lose a wanted language",
  lower_quality: "Would lower the quality",
  quality_not_allowed: "Quality not allowed by the profile",
  lower_custom_format_score: "Lower custom format score",
  known_violation: "Breaks the target",
  language_unverified: "Languages can't be verified",
  no_improvement: "Not better than the current file",
  arr_would_upgrade:
    "Not better for the target, but the *arr counts it as an upgrade: import or remove it by hand",
  import_off: "Better, but importing better downloads is switched off",
  dismissed: "You dismissed predatarr's proposal for it",
};

/** Why an action ended without doing its job (`ActionOut.error`). */
export const QUEUE_RESULT_LABEL: Record<string, string> = {
  no_longer_better: "The download no longer beats the current file",
  no_longer_applies: "No longer applies",
  no_longer_unimportable: "It became importable",
  gone_from_queue: "It left the queue",
  dismissal_undone: "You took the dismissal back",
  nothing_to_import: "No file of it could be imported",
  no_download_id: "The *arr gave no download id",
  instance_unreachable: "Could not reach the instance",
  instance_error: "The instance answered with an error",
  instance_invalid_response: "The import did not change the library",
  instance_auth_failed: "The instance rejected the API key",
  internal: "Internal error",
  instance_redirected: "The instance answered with a redirect",
  instance_response_too_large: "The instance sent a response that is too large",
  unsupported_version: "The instance's version is not supported",
  request_forbidden: "The instance refused the request",
};

export const QUEUE_IMPROVE_LABEL: Record<string, string> = {
  fills_missing: "fills a missing file",
  audio_language: "has the wanted audio language",
  subtitles: "has the wanted subtitles",
  preferred_alternative: "reaches an alternative the hunt keeps searching for",
  quality: "has higher quality",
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

/** A release in the wanted language exists, but the item's profile refuses it (dub-availability §4.1). */
const DUB_REFUSED: Record<string, string> = {
  dub_refused_quality: "Wanted language exists, but the profile does not allow its quality",
  dub_refused_score: "Wanted language exists, but its format score is below the profile's minimum",
  dub_refused_upgrade: "Wanted language exists, but the profile does not count it as an upgrade",
};

export const BLOCKED_LABEL: Record<string, string> = {
  upgrades_disabled: "Upgrades disabled in the profile",
  profile_ignores_language: "Profile does not score the language",
  cutoff_below_target: "Profile cutoff below the target",
  extras_not_imported: "Extra files are not imported",
  media_info_off: "The *arr does not analyse video files",
  propers_preferred: "The *arr keeps PROPER and REPACK files",
  file_revision: "The file is a PROPER or REPACK",
  profile_language_rejects: "Profile language rejects the wanted one",
  no_dub: "No release in the wanted language exists",
  ...DUB_REFUSED,
};

export const WARNING_LABEL: Record<string, string> = {
  no_dub: "No release in the wanted language exists; hunted anyway",
  ...Object.fromEntries(Object.entries(DUB_REFUSED).map(([k, v]) => [k, `${v}; hunted anyway`])),
  extras_not_imported:
    'External subtitles are invisible: turn on "Import Extra Files" in Media Management and list your subtitle extensions (e.g. srt).',
  media_info_missing: "The file has no media info yet; a rescan in the *arr may fill it in.",
  media_info_off:
    'The *arr does not analyse video files, so no file gets media info and a rescan cannot help: turn on "Analyse video files" in Media Management (Show Advanced), then rescan the library.',
  propers_preferred:
    'While "Propers and Repacks" is preferred, the *arr never replaces a PROPER or REPACK with a first release of the same quality, whatever its language or score. Set it to "Do not Prefer" in Media Management to let language upgrades through.',
  file_revision:
    'The file is a PROPER or REPACK, and the *arr replaces one only with a release marked the same or of a better quality: a first release in the wanted language is refused. Set "Propers and Repacks" to "Do not Prefer" in its Media Management to let it through (the button below does that).',
  subtitles_unclear:
    "Only unclear subtitle data decides this: a subtitle track without a language label, or external files not read yet. The target's Unclear subtitles setting says how it counts.",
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
  internal: "An internal error stopped this. See the Logs page.",
};

/** What to try for a failure code from a connection test or a sync; none for a code with no cure. */
export const CONNECTION_FIX: Record<string, string> = {
  instance_unreachable:
    "Check the address and port, that the *arr is running, and the certificate if the address starts with https. From inside Docker, use the container's name, not localhost.",
  instance_auth_failed: "Copy the key again from Settings → General → API Key in the *arr.",
  instance_redirected:
    "Use the address the redirect leads to, often the https one or one with the URL base.",
  instance_error:
    "Check that the address includes the *arr's URL base (Settings → General → URL Base), and read the *arr's own log.",
  instance_invalid_response:
    "The address may lead to something other than the *arr, such as a proxy's page. Open it in a browser to see.",
  unsupported_version: "Update the *arr, then test again.",
};

export const connectionFix = (code: string | null | undefined) =>
  code ? CONNECTION_FIX[code] : undefined;

export function syncErrorText(code: string | null | undefined): string {
  if (!code) return "The last sync failed.";
  return SYNC_ERROR_LABEL[code] ?? `The last sync failed (${code}).`;
}

/** A stored error that is the *arr's own message or one of the codes above. */
export const arrErrorText = (text: string) => SYNC_ERROR_LABEL[text] ?? text;

/** A refused connection test's text, when the *arr sent no message of its own. */
export function testErrorText(code: string | null | undefined): string {
  if (!code) return "The connection test failed.";
  return SYNC_ERROR_LABEL[code] ?? `The connection test failed (${code}).`;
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
  if (!key) return NO_VALUE;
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

/** Why the last attempt on an item ended without a fix. */
export const HUNT_NOTE_LABEL: Record<string, string> = {
  bazarr_unreachable: "Bazarr could not be reached. Ask again once it is back.",
  bazarr_unknown_item: "Bazarr does not know this item yet.",
  bazarr_profile_mismatch:
    "Bazarr's language profile for this item has none of the wanted subtitle languages.",
  bazarr_no_subtitle: "Bazarr found no subtitle.",
  bazarr_not_visible:
    "Bazarr downloaded a subtitle, but the *arr does not list it. For Radarr, turn on Import Extra Files in Media Management.",
  bazarr_auth_failed: "Bazarr rejected the API key.",
  bazarr_redirected: "Bazarr answered with a redirect. Use the final URL.",
  bazarr_error: "Bazarr answered with an error.",
  bazarr_response_too_large: "Bazarr sent a response that is too large.",
  bazarr_invalid_response: "Bazarr sent a response predatarr does not understand.",
};

/** A typed note set inside a sentence that ends itself: without its own closing full stops. */
export const inSentence = (text: string) => text.replace(/[.\s]+$/, "");
