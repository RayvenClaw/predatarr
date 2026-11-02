/**
 * The playback position per release, kept in localStorage (docs/specs/streaming.md §12.5), under
 * the server's opaque `resume_key`: a release name never stays behind in the browser.
 */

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

/** The saved position in seconds, if there is one worth offering. */
export function loadPosition(release: string): number | null {
  const e = read()[release];
  return e && Number.isFinite(e.t) && e.t >= MIN_SECONDS ? e.t : null;
}

/** Remembers `seconds` of `duration`; clears the entry near the start or the end. */
export function savePosition(release: string, seconds: number, duration: number, now: number) {
  const store = new Map(Object.entries(read()));
  if (seconds < MIN_SECONDS || (duration > 0 && seconds > duration - END_MARGIN)) {
    store.delete(release);
  } else {
    store.set(release, { t: Math.floor(seconds), at: now });
  }
  const keep = [...store.entries()].sort((a, b) => b[1].at - a[1].at).slice(0, MAX_ENTRIES);
  try {
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries(keep)));
  } catch {
    // Storage full or blocked: resuming is a convenience.
  }
}

/** `1:02:03` or `41:12`. */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}
