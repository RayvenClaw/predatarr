/**
 * The steps of a stream from the click to the first picture (docs/specs/streaming.md §19): what each
 * one is doing, how long it took and where a stream stopped. Pure, so every state can be tested.
 */
import { formatBytes, formatCount, formatDuration, formatMs, plural } from "../../lib/format";
import { videoFamily } from "./codec";
import type { StreamInfo } from "./stream";

type Progress = StreamInfo["progress"];

export type StepState = "done" | "now" | "next" | "failed";

export interface Step {
  key: string;
  label: string;
  state: StepState;
  /** What it is doing, or what it found. */
  detail: string | null;
  /** How long it took, or has taken so far; only the server's steps have a clock. */
  ms: number | null;
}

/** How far the browser's own part has come. */
export interface Browser {
  /** The codec check answered. */
  checked: boolean;
  /** Enough of the film arrived to show a picture. */
  canPlay: boolean;
}

/** From this long without any movement a stream counts as stuck rather than slow. */
export const STUCK_MS = 10_000;

const SERVER_STEPS: [string, string][] = [
  ["probing", "Looking at the files on this server"],
  ["checking", "Checking that the articles are there"],
  ["opening", "Reading the video"],
];

export function workText(p: Progress): string | null {
  const w = p.work;
  if (!w) return null;
  // A total of 0 means it could not be counted: only what is done is known then.
  const count =
    w.total > 0 ? `${formatCount(w.done)} of ${formatCount(w.total)}` : formatCount(w.done);
  switch (w.what) {
    case "files":
      return `File ${count}`;
    case "volumes":
      return `Reading RAR volume ${count}`;
    case "password":
      return "Opening the archive";
    case "contents":
      return `Looking inside the archive: ${count}`;
    case "articles":
      return `${count} articles checked`;
    case "index":
      return `${formatBytes(p.bytes_read)} of the file read`;
    default:
      return null;
  }
}

function found(key: string, info: StreamInfo): string | null {
  const p = info.progress;
  const r = info.ready;
  switch (key) {
    case "probing":
      return p.file ? `${containerName(p.file.container)}, ${packingText(p.file)}` : null;
    case "checking": {
      if (!p.checked) return null;
      const c = p.checked;
      const missing = c.missing === 0 ? "none missing" : `${formatCount(c.missing)} missing`;
      return `${formatCount(c.sampled)} checked, ${missing}`;
    }
    case "opening":
      return r
        ? `${videoFamily(r.video_codec).name}, ${r.width}×${r.height}, ${formatDuration(r.duration_ms / 1000)}`
        : null;
    default:
      return null;
  }
}

/**
 * How long the step `key` took, or has taken so far. The timeline only grows: picking another file
 * of a release opens it again, and the latest time a step began is the one that counts.
 */
function took(p: Progress, key: string): number | null {
  let i = p.timeline.length - 1;
  while (i >= 0 && p.timeline[i]?.phase !== key) i--;
  const began = p.timeline[i];
  if (!began) return null;
  return (p.timeline[i + 1]?.at_ms ?? p.elapsed_ms) - began.at_ms;
}

/** The step the stream is in; a failed one stopped in the step before `failed`. */
function current(info: StreamInfo): string {
  if (info.phase !== "failed") return info.phase;
  return info.progress.timeline.at(-2)?.phase ?? info.phase;
}

function firstSegment(p: Progress): string | null {
  if (p.segments_built > 0) return `Built in ${formatMs(p.last_build_ms)}`;
  const failed = p.segments_failed > 0 ? `, ${formatCount(p.segments_failed)} failed` : "";
  return p.segments_building > 0 ? `Building it${failed}` : failed.slice(2) || null;
}

export function stepsOf(info: StreamInfo, { browser }: { browser: Browser }): Step[] {
  const p = info.progress;
  const failed = info.phase === "failed";
  const ready = info.phase === "ready";
  const at = SERVER_STEPS.findIndex(([key]) => key === current(info));
  const steps: Step[] = SERVER_STEPS.map(([key, label], i) => {
    const running = !ready && i === at;
    const done = ready || i < at;
    return {
      key,
      label,
      state: done ? "done" : running ? (failed ? "failed" : "now") : "next",
      detail: running ? (found(key, info) ?? workText(p)) : done ? found(key, info) : null,
      ms: done || running ? took(p, key) : null,
    };
  });

  // A picture needs a segment, whatever the last answer from the server said.
  const built = p.segments_built > 0 || browser.canPlay;
  const client = (key: string, label: string, done: boolean, now: boolean, detail: string | null) =>
    steps.push({
      key,
      label,
      state: done ? "done" : ready && now ? "now" : "next",
      detail: ready ? detail : null,
      ms: null,
    });
  client("browser", "Checking what this browser can play", browser.checked, true, null);
  client("segment", "Building the first segment", built, browser.checked, firstSegment(p));
  client("picture", "Waiting for the first picture", browser.canPlay, built, null);
  return steps;
}

/** Says what a stream that stopped moving is waiting for; null while it moves. */
export function stuckNote(info: StreamInfo, canPlay: boolean): string | null {
  const p = info.progress;
  const preparing = info.phase !== "failed" && info.phase !== "ready";
  const starting = info.phase === "ready" && !canPlay && p.segments_building > 0;
  if ((!preparing && !starting) || p.quiet_ms < STUCK_MS) return null;
  return `Nothing has moved for ${formatDuration(p.quiet_ms / 1000)}. Waiting for this server's disk.`;
}

const CONTAINERS: Record<string, string> = {
  ebml: "Matroska (MKV, WebM)",
  mp4: "MP4 / MOV",
  ts: "MPEG transport stream",
  avi: "AVI",
  flv: "Flash video (FLV)",
};

export const containerName = (c: string) => CONTAINERS[c] ?? c;

export function packingText(f: NonNullable<Progress["file"]>): string {
  const volumes = plural(f.posted_files, "volume");
  const how =
    f.packing === "rar"
      ? `RAR archive, ${volumes}`
      : f.packing === "7z"
        ? `7z archive, ${volumes}`
        : f.packing === "zip"
          ? `ZIP archive, ${volumes}`
          : f.packing === "split"
            ? `split into ${formatCount(f.posted_files)} pieces`
            : "plain file";
  const flags = [f.compressed && "compressed", f.encrypted && "encrypted"].filter(Boolean);
  return [how, ...flags].join(", ");
}
