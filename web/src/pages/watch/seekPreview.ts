/**
 * The picture over the seek bar (docs/specs/streaming.md §44). The server cannot decode video, so
 * the browser does: for the segment under the pointer it loads the one keyframe that segment starts
 * with (`/preview/<n>.m4s`, a few hundred kB) and decodes it in a `<video>` nobody sees, through
 * Media Source. Nothing is loaded before the pointer rests, one request runs at a time, and what
 * was made is kept for the next time the pointer passes.
 */
import { baseUrl } from "../../api/client";

/** How long the pointer rests on a moment before its picture is asked for. */
export const REST_MS = 200;
/** Pictures kept: at about 15 kB each, a film's worth of hovering stays under 2 MB. */
export const KEPT = 120;
/** The picture is drawn this wide at most; the skin shows it at up to 192 CSS pixels. */
export const WIDTH = 384;
/** A picture that is not there by then is given up: the pointer has moved on. */
const DECODE_MS = 5_000;

/** What a cue of the thumbnails track says: the number of the segment it covers. */
const CUE = "seekpreview:";
export const cueText = (segment: number) => `${CUE}${segment}`;
export function cueSegment(text: string | undefined): number | null {
  if (!text?.startsWith(CUE)) return null;
  const digits = text.slice(CUE.length);
  return /^\d{1,9}$/.test(digits) ? Number(digits) : null;
}

/** Where each segment of a media playlist starts, in seconds, and where the last one ends. */
export function segmentStarts(playlist: string): number[] {
  const starts = [0];
  for (const line of playlist.split("\n")) {
    const m = /^#EXTINF:([0-9.]+)/.exec(line.trim());
    const d = m ? Number(m[1]) : NaN;
    if (Number.isFinite(d) && d > 0) starts.push((starts.at(-1) ?? 0) + d);
  }
  return starts;
}

/** The segment that holds second `t`: the last one that starts at or before it. */
export function segmentAt(starts: readonly number[], t: number): number {
  let lo = 0;
  let hi = Math.max(0, starts.length - 2);
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if ((starts[mid] ?? Infinity) <= t) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

/** The newest `limit` pictures by use. */
export class Kept<T> {
  private map = new Map<number, T>();
  constructor(private limit: number) {}
  get(n: number): T | undefined {
    const hit = this.map.get(n);
    if (hit !== undefined) {
      this.map.delete(n);
      this.map.set(n, hit);
    }
    return hit;
  }
  set(n: number, value: T) {
    this.map.delete(n);
    this.map.set(n, value);
    while (this.map.size > this.limit) {
      const oldest = this.map.keys().next();
      if (oldest.done) break;
      this.map.delete(oldest.value);
    }
  }
  get size() {
    return this.map.size;
  }
}

/** Turns an init segment and a one-picture media segment into a `data:` picture. */
export interface Decoder {
  decode(init: ArrayBuffer, segment: ArrayBuffer): Promise<string>;
  dispose(): void;
}

type Source = typeof MediaSource;

/** Media Source as this browser has it; iPhones have the managed kind only. */
function mediaSource(): Source | null {
  const w = globalThis as { ManagedMediaSource?: Source; MediaSource?: Source };
  return w.ManagedMediaSource ?? w.MediaSource ?? null;
}

const mime = (codec: string) => `video/mp4; codecs="${codec}"`;

/** Whether this browser can make the pictures of a film with this video codec. */
export function canPreview(codec: string): boolean {
  try {
    return mediaSource()?.isTypeSupported(mime(codec)) ?? false;
  } catch {
    return false;
  }
}

const once = (target: EventTarget, name: string, ms: number) =>
  new Promise<void>((done, fail) => {
    const timer = setTimeout(() => {
      target.removeEventListener(name, heard);
      fail(new Error(`no ${name}`));
    }, ms);
    function heard() {
      clearTimeout(timer);
      done();
    }
    target.addEventListener(name, heard, { once: true });
  });

/** How often, and how long apart, a black picture is drawn again before it is taken for the film's. */
const REDRAWS = 5;
const REDRAW_MS = 50;

/** Whether nothing but black was drawn: every 16th pixel is looked at. */
export function isBlack(ctx: CanvasRenderingContext2D, width: number, height: number): boolean {
  const data = ctx.getImageData(0, 0, width, height).data;
  for (let i = 0; i < data.length; i += 64) {
    if ((data[i] ?? 0) > 12 || (data[i + 1] ?? 0) > 12 || (data[i + 2] ?? 0) > 12) return false;
  }
  return true;
}

type FrameVideo = HTMLVideoElement & {
  requestVideoFrameCallback?: (heard: () => void) => number;
};

/** Waits until the browser has a frame of the new place to show, where it can say so; briefly otherwise. */
function presented(video: FrameVideo): Promise<void> {
  return new Promise((done) => {
    const timer = setTimeout(done, 250);
    video.requestVideoFrameCallback?.(() => {
      clearTimeout(timer);
      done();
    });
  });
}

/** The decoder: a `<video>` outside the page with one source buffer, fed one picture at a time. */
export class MediaDecoder implements Decoder {
  private video = document.createElement("video");
  private source: MediaSource | null = null;
  private buffer: SourceBuffer | null = null;
  private url: string | null = null;
  private gone = false;

  constructor(private codec: string) {
    this.video.muted = true;
    this.video.playsInline = true;
    this.video.preload = "auto";
    // The managed source of an iPhone opens only for a video that will not go to AirPlay.
    this.video.disableRemotePlayback = true;
  }

  private async open(init: ArrayBuffer): Promise<SourceBuffer> {
    if (this.buffer) return this.buffer;
    const Kind = mediaSource();
    if (!Kind) throw new Error("no Media Source");
    const source = new Kind();
    this.source = source;
    this.url = URL.createObjectURL(source);
    this.video.src = this.url;
    await once(source, "sourceopen", DECODE_MS);
    const buffer = source.addSourceBuffer(mime(this.codec));
    buffer.appendBuffer(init);
    await once(buffer, "updateend", DECODE_MS);
    this.buffer = buffer;
    return buffer;
  }

  async decode(init: ArrayBuffer, segment: ArrayBuffer): Promise<string> {
    try {
      return await this.draw(init, segment);
    } catch (e) {
      // A source that stopped halfway is not asked again: the next picture opens a new one.
      this.close();
      throw e;
    }
  }

  private async draw(init: ArrayBuffer, segment: ArrayBuffer): Promise<string> {
    const buffer = await this.open(init);
    const video = this.video;
    // Only the picture asked for is in the buffer: the one before it goes first.
    if (buffer.buffered.length > 0) {
      buffer.remove(0, Number.MAX_SAFE_INTEGER);
      await once(buffer, "updateend", DECODE_MS);
    }
    buffer.appendBuffer(segment);
    await once(buffer, "updateend", DECODE_MS);
    if (this.gone || buffer.buffered.length === 0) throw new Error("nothing buffered");
    // One picture is all there will be, and the decoder has to hear that: an H.264 or HEVC decoder
    // holds a picture back until the ones that may be shown before it have come, so without the
    // end of the stream the seek below never ends (seen in Chrome; AV1 and VP9 hand it out at
    // once). Taking the picture away for the next one opens the source again.
    if (this.source?.readyState === "open") this.source.endOfStream();
    const from = buffer.buffered.start(0);
    const to = buffer.buffered.end(0);
    const seeked = once(video, "seeked", DECODE_MS);
    video.currentTime = from + Math.min(0.001, (to - from) / 2);
    await seeked;
    if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA)
      await once(video, "loadeddata", DECODE_MS);
    if (!video.videoWidth || !video.videoHeight) throw new Error("no picture");
    await presented(video);
    const canvas = document.createElement("canvas");
    canvas.width = Math.min(WIDTH, video.videoWidth);
    canvas.height = Math.max(1, Math.round((canvas.width * video.videoHeight) / video.videoWidth));
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("no canvas");
    // "Seeked" can come before the frame can be drawn (seen with GPU video frames: the first
    // picture came out black). A black picture is drawn again a few times before it is believed.
    for (let tries = 0; ; tries += 1) {
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
      if (tries >= REDRAWS || !isBlack(ctx, canvas.width, canvas.height)) break;
      await new Promise((done) => setTimeout(done, REDRAW_MS));
    }
    // A `data:` URL: the Content-Security-Policy has no `blob:` for pictures.
    return canvas.toDataURL("image/jpeg", 0.72);
  }

  dispose() {
    this.gone = true;
    this.close();
  }

  private close() {
    try {
      if (this.source?.readyState === "open" && this.buffer) {
        this.buffer.abort();
        this.source.removeSourceBuffer(this.buffer);
      }
    } catch {
      // Already torn down by the browser.
    }
    this.video.removeAttribute("src");
    this.video.load();
    if (this.url) URL.revokeObjectURL(this.url);
    this.source = null;
    this.buffer = null;
    this.url = null;
  }
}

export type Loader = (url: string, signal: AbortSignal) => Promise<ArrayBuffer>;

const load: Loader = async (url, signal) => {
  const r = await fetch(url, { credentials: "same-origin", signal });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.arrayBuffer();
};

/**
 * The pictures of one stream. The slider says which segment the pointer is over (`want`) and that
 * it left (`release`); listeners hear when a picture arrived or was given up.
 */
export class Previews {
  private kept = new Kept<string>(KEPT);
  private failed = new Set<number>();
  private listeners = new Set<() => void>();
  private init: Promise<ArrayBuffer> | null = null;
  private wanted: number | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private flight: { n: number; abort: AbortController } | null = null;
  private decoding: Promise<unknown> = Promise.resolve();
  private gone = false;
  private base: string;

  constructor(
    id: string,
    private decoder: Decoder,
    private loader: Loader = load,
    private rest = REST_MS,
  ) {
    this.base = `${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}`;
  }

  subscribe = (heard: () => void) => {
    this.listeners.add(heard);
    return () => void this.listeners.delete(heard);
  };

  /** The picture of segment `n`, once it is made. */
  picture(n: number | null): string | undefined {
    return n === null ? undefined : this.kept.get(n);
  }

  /** No picture of segment `n` could be made. */
  gaveUp(n: number | null): boolean {
    return n !== null && this.failed.has(n);
  }

  /** The pointer is over segment `n`: its picture is made once the pointer has rested there. */
  want(n: number) {
    if (this.gone || this.wanted === n) return;
    this.release();
    this.wanted = n;
    if (this.kept.get(n) !== undefined || this.failed.has(n)) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.make(n);
    }, this.rest);
  }

  /** The pointer left: what was not loaded yet is not loaded. */
  release() {
    this.wanted = null;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.flight?.abort.abort();
    this.flight = null;
  }

  private tell() {
    for (const heard of this.listeners) heard();
  }

  private async make(n: number) {
    const abort = new AbortController();
    this.flight = { n, abort };
    try {
      // The video-only init segment, once for the stream; a failed load is tried again next time.
      this.init ??= this.loader(`${this.base}/init.mp4`, new AbortController().signal).catch(
        (e) => {
          this.init = null;
          throw e;
        },
      );
      const [init, segment] = await Promise.all([
        this.init,
        this.loader(`${this.base}/preview/${n}.m4s`, abort.signal),
      ]);
      // Loaded is loaded: it is decoded and kept even if the pointer has left meanwhile.
      const turn = this.decoding.then(() => {
        if (this.gone) throw new Error("gone");
        return this.decoder.decode(init, segment);
      });
      this.decoding = turn.catch(() => {});
      this.kept.set(n, await turn);
    } catch {
      // Given up by the pointer moving on is no failure; anything else is, for this stream.
      if (abort.signal.aborted || this.gone) return;
      this.failed.add(n);
    } finally {
      if (this.flight?.abort === abort) this.flight = null;
    }
    if (!this.gone) this.tell();
  }

  dispose() {
    this.gone = true;
    this.release();
    this.listeners.clear();
    this.decoder.dispose();
  }
}

/** The playlist that says where each segment starts; video only, as the previews are. */
export async function loadStarts(id: string, signal: AbortSignal): Promise<number[]> {
  const r = await fetch(`${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/index.m3u8`, {
    credentials: "same-origin",
    signal,
  });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return segmentStarts(await r.text());
}
