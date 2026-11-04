/**
 * Image subtitles (docs/specs/streaming.md §25): PGS and VobSub pictures the server decoded, asked
 * for per stretch of the film around the playing time, and the cue that shows at a time.
 */
import { api, unwrap, type Schemas } from "../../api/client";

export type PictureSegment = Schemas["PictureSegmentOut"];
export type PictureCue = Schemas["PictureCue"];

/** How far ahead of the playing time the next stretch is asked for. */
export const AHEAD_MS = 5_000;
/** An answer that came back incomplete is asked again after this. */
export const RETRY_MS = 3_000;
/** Stretches kept; the farthest from the playing time go first. */
export const KEEP = 12;

export type Loaded = PictureSegment & { at: number };

/** Whether `ms` lies in a stretch already here (an incomplete one only while it is fresh). */
export function covered(loaded: readonly Loaded[], ms: number, now: number): boolean {
  return loaded.some(
    (s) => ms >= s.from_ms && ms < s.to_ms && (s.complete || now - s.at < RETRY_MS),
  );
}

/** Adds a stretch, replacing an older answer for it, and keeps the nearest `KEEP`. */
export function merge(loaded: readonly Loaded[], next: Loaded, ms: number): Loaded[] {
  const rest = loaded.filter((s) => s.from_ms !== next.from_ms);
  const distance = (s: Loaded) => (ms < s.from_ms ? s.from_ms - ms : Math.max(0, ms - s.to_ms));
  return [...rest, next].sort((a, b) => distance(a) - distance(b)).slice(0, KEEP);
}

/**
 * The cue showing at `ms`: the last one that started, while it lasts. One without an end lasts
 * until the next cue, which may be a clearing one with no pictures.
 */
export function cueAt(loaded: readonly Loaded[], ms: number): PictureCue | null {
  let best: PictureCue | null = null;
  for (const s of loaded) {
    for (const c of s.cues) {
      if (c.start_ms <= ms && (!best || c.start_ms >= best.start_ms)) best = c;
    }
  }
  if (!best || best.pictures.length === 0) return null;
  return best.end_ms != null && ms >= best.end_ms ? null : best;
}

export function fetchPictures(id: string, k: number, at: number, signal?: AbortSignal) {
  return unwrap(
    api.GET("/api/v1/stream/{id}/pictures/{k}", {
      params: { path: { id, k }, query: { at: Math.max(0, Math.floor(at)) } },
      signal,
    }),
  );
}
