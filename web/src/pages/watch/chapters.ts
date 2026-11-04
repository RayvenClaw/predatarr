/**
 * Chapters of the film (docs/specs/streaming.md §39): which one plays, where the bar is cut, and
 * the button that skips an intro, a recap or the credits. The server names those chapters (`skip`);
 * nothing here reads the titles for meaning.
 */
import type { Schemas } from "../../api/client";

export type Chapter = Schemas["StreamChapter"];

/** The button's text per kind. */
export const SKIP_LABEL: Record<string, string> = {
  intro: "Skip intro",
  recap: "Skip recap",
  credits: "Skip credits",
};

/** The chapter that plays at `seconds` (the last one starting at or before it). */
export function chapterAt(list: readonly Chapter[], seconds: number): number {
  const ms = seconds * 1000;
  let at = -1;
  list.forEach((c, i) => {
    if (c.start_ms <= ms) at = i;
  });
  return at;
}

/**
 * The chapter to offer skipping while `seconds` plays: a skippable one that has begun and has more
 * than a second left. Hidden again for the last second, so the button is not pressed on the cut.
 */
export function skippable(list: readonly Chapter[], seconds: number): Chapter | undefined {
  const i = chapterAt(list, seconds);
  const c = list[i];
  if (!c?.skip || !SKIP_LABEL[c.skip]) return undefined;
  return seconds * 1000 < c.end_ms - 1000 ? c : undefined;
}

/** Where to seek to skip `c`, in seconds. */
export const skipTarget = (c: Chapter) => c.end_ms / 1000;

/** `m:ss` or `h:mm:ss`. */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

/** Each chapter's share of the film, in percent, for the strip's segments. */
export function shares(list: readonly Chapter[], durationMs: number): number[] {
  const total = durationMs > 0 ? durationMs : (list[list.length - 1]?.end_ms ?? 0);
  if (total <= 0) return list.map(() => 0);
  return list.map((c) => (Math.max(0, c.end_ms - c.start_ms) / total) * 100);
}
