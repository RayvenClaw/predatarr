/**
 * The order of a release's videos and of a folder's entries, for "Previous", "Next" and "Play next"
 * (docs/specs/streaming.md §30). Season and episode numbers come first, then natural name order, so
 * `E2` comes before `E10` and a pack plays as the series does.
 */
import { baseName, kindOf, type Entry } from "./files";

const SAMPLE = /(^|[^a-z0-9])sample([^a-z0-9]|$)/i;

/** Season and episode out of a name, when it carries them. */
export function episodeOf(name: string): { season: number; episode: number } | null {
  const base = baseName(name);
  const sxe = /s(\d{1,3})[ ._-]?e(\d{1,4})/i.exec(base);
  if (sxe) return { season: Number(sxe[1]), episode: Number(sxe[2]) };
  const x = /(?:^|[^a-z0-9])(\d{1,2})x(\d{2,4})(?:[^a-z0-9]|$)/i.exec(base);
  if (x) return { season: Number(x[1]), episode: Number(x[2]) };
  const e = /(?:^|[^a-z0-9])(?:e|ep|episode)[ ._-]?(\d{1,4})(?:[^a-z0-9]|$)/i.exec(base);
  return e ? { season: 0, episode: Number(e[1]) } : null;
}

const natural = (a: string, b: string) =>
  a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });

/** Orders names: episodes by season and number, then everything by natural name order. */
export function compareNames(a: string, b: string): number {
  const x = episodeOf(a);
  const y = episodeOf(b);
  if (x && y && (x.season !== y.season || x.episode !== y.episode)) {
    return x.season - y.season || x.episode - y.episode;
  }
  if (x && !y) return -1;
  if (!x && y) return 1;
  return natural(baseName(a), baseName(b)) || natural(a, b);
}

/** The videos of a release in playing order. Samples are left out when there is something else. */
export function videosInOrder(entries: readonly Entry[]): Entry[] {
  const videos = entries.filter((e) => kindOf(e) === "video");
  const real = videos.filter((e) => !SAMPLE.test(baseName(e.name)));
  return (real.length > 0 ? real : videos).sort(
    (a, b) => compareNames(a.name, b.name) || a.id - b.id,
  );
}

/** A short label for a video in a list of several: `S01E03`, or its name. */
export function labelOf(name: string): string {
  const ep = episodeOf(name);
  if (!ep) return baseName(name);
  const pad = (n: number) => String(n).padStart(2, "0");
  return ep.season > 0 ? `S${pad(ep.season)}E${pad(ep.episode)}` : `E${pad(ep.episode)}`;
}

/**
 * Where the video playing now sits in `order`. The stream names it by the file's name; the list
 * names it by its path, so a path that ends the same way counts when exactly one does.
 */
export function positionOf(order: readonly Entry[], playing: string | null | undefined): number {
  if (!playing) return -1;
  const exact = order.findIndex((e) => e.name === playing);
  if (exact >= 0) return exact;
  const base = baseName(playing);
  const same = order.flatMap((e, i) => (baseName(e.name) === base ? [i] : []));
  return same.length === 1 ? (same[0] ?? -1) : -1;
}

/** The entries of one library folder in playing order, each with the id the library knows it by. */
export function inFolder<T extends { name: string; id: number }>(entries: readonly T[]): T[] {
  return [...entries].sort((a, b) => compareNames(a.name, b.name) || a.id - b.id);
}

const KEY = "predatarr.watch.autoplay";

/** Whether the next video plays by itself when one ends; on unless the viewer turned it off. */
export function loadAutoplay(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    return true;
  }
}

export function saveAutoplay(on: boolean) {
  try {
    localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    // Storage full or blocked: the setting lasts until the page closes.
  }
}
