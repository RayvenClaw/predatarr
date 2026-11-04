/**
 * Subtitle timing and looks, kept in the browser (docs/specs/streaming.md §32). The delay belongs to
 * a release (under its opaque resume key); size, colour and position are the viewer's. The server
 * still sends plain WebVTT: ASS styling stays dropped, so nothing here comes from the file.
 */
import { useEffect } from "react";

export type Look = { size: number; color: string; background: string; lift: number };

export const DEFAULT_LOOK: Look = { size: 100, color: "white", background: "dark", lift: 0 };
export const SIZES = [75, 100, 125, 150, 200] as const;
export const COLORS: Record<string, string> = {
  white: "#ffffff",
  yellow: "#ffe94a",
  cyan: "#6fe7ff",
  green: "#8cff8c",
};
export const BACKGROUNDS: Record<string, string> = {
  dark: "rgb(0 0 0 / 0.8)",
  none: "transparent",
  solid: "rgb(0 0 0)",
};
export const LIFTS = [0, 2, 4, 6] as const;

/** The most a delay can be, either way, in seconds. */
export const MAX_DELAY = 60;
export const DELAY_STEP = 0.1;

const LOOK_KEY = "predatarr.watch.sublook.v1";
const DELAY_KEY = "predatarr.watch.subdelay.v1";
const MAX_DELAYS = 200;

const oneOf = <T extends string | number>(v: unknown, allowed: readonly T[], fallback: T): T =>
  allowed.includes(v as T) ? (v as T) : fallback;

export function loadLook(): Look {
  try {
    const v = JSON.parse(localStorage.getItem(LOOK_KEY) ?? "null") as Partial<Look> | null;
    if (typeof v !== "object" || v === null) return DEFAULT_LOOK;
    return {
      size: oneOf(v.size, SIZES, DEFAULT_LOOK.size),
      color: oneOf(v.color, Object.keys(COLORS), DEFAULT_LOOK.color),
      background: oneOf(v.background, Object.keys(BACKGROUNDS), DEFAULT_LOOK.background),
      lift: oneOf(v.lift, LIFTS, DEFAULT_LOOK.lift),
    };
  } catch {
    return DEFAULT_LOOK;
  }
}

export function saveLook(look: Look) {
  try {
    localStorage.setItem(LOOK_KEY, JSON.stringify(look));
  } catch {
    // Storage full or blocked: the look lasts until the page closes.
  }
}

/** Rounds to a tenth and keeps it within the limit. */
export const clampDelay = (s: number) =>
  Number.isFinite(s) ? Math.round(Math.max(-MAX_DELAY, Math.min(MAX_DELAY, s)) * 10) / 10 : 0;

function delays(): Record<string, number> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(DELAY_KEY) ?? "{}");
    if (typeof v !== "object" || v === null || Array.isArray(v)) return {};
    return Object.fromEntries(
      Object.entries(v).filter(
        (e): e is [string, number] => typeof e[1] === "number" && Number.isFinite(e[1]),
      ),
    );
  } catch {
    return {};
  }
}

export const loadDelay = (release: string) => clampDelay(delays()[release] ?? 0);

/** Remembers a release's delay; 0 forgets it. The newest ones stay. */
export function saveDelay(release: string, seconds: number) {
  const all = new Map(Object.entries(delays()));
  all.delete(release);
  if (seconds !== 0) all.set(release, clampDelay(seconds));
  const kept = Object.fromEntries([...all].slice(-MAX_DELAYS));
  try {
    localStorage.setItem(DELAY_KEY, JSON.stringify(kept));
  } catch {
    // Storage full or blocked.
  }
}

/** What each cue started and ended at before it was moved. */
const original = new WeakMap<object, [number, number]>();

type CueLike = { startTime: number; endTime: number; line?: number | "auto" };

/** Puts every cue of the subtitle tracks `seconds` later (earlier when negative) and `lift` lines up. */
export function shiftCues(
  tracks: Iterable<{ cues: ArrayLike<CueLike> | null }>,
  seconds: number,
  lift: number,
) {
  for (const track of tracks) {
    for (let i = 0; i < (track.cues?.length ?? 0); i++) {
      const cue = track.cues?.[i];
      if (!cue) continue;
      let base = original.get(cue);
      if (!base) {
        base = [cue.startTime, cue.endTime];
        original.set(cue, base);
      }
      const start = Math.max(0, base[0] + seconds);
      const end = Math.max(start, base[1] + seconds);
      if (cue.startTime !== start) cue.startTime = start;
      if (cue.endTime !== end) cue.endTime = end;
      const line = lift > 0 ? -(1 + lift) : "auto";
      if ("line" in cue && cue.line !== line) cue.line = line;
    }
  }
}

/** Applies the look as custom properties of the video, read by `video::cue` (Watch.module.css). */
export function applyLook(el: HTMLElement, look: Look) {
  el.style.setProperty("--cue-size", `${look.size}%`);
  el.style.setProperty("--cue-color", COLORS[look.color] ?? COLORS.white ?? "#fff");
  el.style.setProperty("--cue-bg", BACKGROUNDS[look.background] ?? "transparent");
}

/**
 * Keeps the cues of `video` moved by `delay` and lifted, and the look applied. Cues arrive with
 * each segment, so while anything is moved the tracks are looked over once a second.
 */
export function useSubtitleTuning(video: HTMLVideoElement | null, delay: number, look: Look) {
  useEffect(() => {
    if (!(video instanceof HTMLElement)) return;
    applyLook(video, look);
  }, [video, look]);
  useEffect(() => {
    if (!(video instanceof HTMLVideoElement)) return;
    const run = () =>
      shiftCues(
        Array.from(video.textTracks).filter((t) => t.kind === "subtitles" || t.kind === "captions"),
        delay,
        look.lift,
      );
    run();
    if (delay === 0 && look.lift === 0) return;
    const timer = setInterval(run, 1000);
    return () => clearInterval(timer);
  }, [video, delay, look.lift]);
}
