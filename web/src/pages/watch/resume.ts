/**
 * The playback position per release, under the server's opaque `resume_key`: a release name never
 * stays behind in the browser or on the server. localStorage (docs/specs/streaming.md §12.5) answers
 * at once and without a network; the server's copy (§24) carries it to the viewer's other devices.
 */
import { api } from "../../api/client";

const KEY = "predatarr.watch.resume.v2";
const MAX_ENTRIES = 50;
/** Not worth resuming near the start or the end. */
const MIN_SECONDS = 15;
const END_MARGIN = 30;

type Store = Record<string, { t: number; at: number }>;

function read(): Store {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    if (typeof v !== "object" || v === null || Array.isArray(v)) return {};
    // Only entries of the shape this code writes; anything else in the storage is dropped.
    return Object.fromEntries(
      Object.entries(v).filter(([, e]) => {
        const entry = e as Partial<Store[string]> | null;
        return typeof entry?.t === "number" && typeof entry.at === "number";
      }),
    );
  } catch {
    return {};
  }
}

/** What the server holds: seconds (0 = nothing to resume) and when, in Unix seconds (0 = never). */
export type SharedPosition = { seconds: number; updated_at: number };

/** The saved position in seconds, if there is one worth offering. */
export function loadPosition(release: string, shared?: SharedPosition | null): number | null {
  const e = read()[release];
  // The later of the two wins, so "finished on the TV" also clears what the phone remembers.
  const seconds =
    shared && shared.updated_at > 0 && shared.updated_at * 1000 >= (e?.at ?? 0)
      ? shared.seconds
      : e?.t;
  return seconds !== undefined && Number.isFinite(seconds) && seconds >= MIN_SECONDS
    ? seconds
    : null;
}

/** How long a viewer waits for the other devices' position before the film starts without it. */
export const SHARED_WAIT_MS = 2_000;

/** The server's position; `null` when it does not answer in time, which only loses the sharing. */
export async function fetchShared(key: string): Promise<SharedPosition | null> {
  const asked = api
    .GET("/api/v1/positions/{key}", { params: { path: { key } } })
    .then((r) => r.data ?? null)
    .catch(() => null);
  const late = new Promise<null>((done) => setTimeout(() => done(null), SHARED_WAIT_MS));
  return Promise.race([asked, late]);
}

/**
 * Tells the server; a failure only means the other devices stay a little behind. `keepalive` lets
 * the request finish after the page is gone.
 */
export function sharePosition(
  key: string,
  seconds: number,
  extra: { duration?: number; watched?: boolean; library?: number } = {},
  { keepalive = false }: { keepalive?: boolean } = {},
) {
  void api
    .PUT("/api/v1/positions/{key}", {
      params: { path: { key } },
      body: { seconds, ...extra },
      keepalive,
    })
    .catch(() => {});
}

/** A release counts as watched from here on (spec streaming.md §35). */
export const WATCHED_AT = 0.9;

/**
 * Remembers `seconds` of `duration`; clears the entry near the start or the end. Returns what was
 * kept, 0 if it was cleared.
 */
export function savePosition(
  release: string,
  seconds: number,
  duration: number,
  now: number,
): number {
  const store = new Map(Object.entries(read()));
  const clear = seconds < MIN_SECONDS || (duration > 0 && seconds > duration - END_MARGIN);
  const kept = clear ? 0 : Math.floor(seconds);
  if (clear) store.delete(release);
  else store.set(release, { t: kept, at: now });
  const keep = [...store.entries()].sort((a, b) => b[1].at - a[1].at).slice(0, MAX_ENTRIES);
  try {
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries(keep)));
  } catch {
    // Storage full or blocked: resuming is a convenience.
  }
  return kept;
}

/** `1:02:03` or `41:12`. */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}
