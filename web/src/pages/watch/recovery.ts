/**
 * The player gets back on its feet by itself (docs/specs/streaming.md §12.8). A Usenet provider can
 * pause for a minute, and a segment the server cannot build yet answers 502 `segment_failed`;
 * hls.js's own retries (six tries over about half a minute) run out long before that, and Video.js
 * then shows its error dialog over a film that stays stopped until the page is reloaded.
 *
 * Two layers:
 * - **Load policy.** Segment loads wait and retry for Usenet lengths of time (`patientLoadPolicy`),
 *   so a pause of a minute or two never reaches the fatal stage at all.
 * - **Recovery.** A fatal error that still comes is taken in hand (`Recovery`): a network error
 *   loads again at the current time after a growing pause, for as long as the stream lives; a media
 *   error asks hls.js to rebuild its media buffers, swapping the audio codec once on the second
 *   try, and gives up only after several tries with no progress in between. A missing stream (404,
 *   401) asks the page to check the session: when it has ended, the page says so and the player
 *   goes away.
 *
 * Subtitle fragments count towards the same error budget in hls.js (the server always answers them
 * 200, see §10), so the generous budget covers them too.
 *
 * Event and error names are hls.js's string values, written out so this module and its tests need
 * no hls.js import (it comes with the Video.js adapter, not as our own dependency).
 */
import type { HlsSource } from "@videojs/react/media/hlsjs-video";

/** hls.js `Events` values this module listens to. */
export const EV = {
  ERROR: "hlsError",
  FRAG_BUFFERED: "hlsFragBuffered",
} as const;

/** hls.js `ErrorTypes` values. */
export const ERR = {
  NETWORK: "networkError",
  MEDIA: "mediaError",
  MUX: "muxError",
  KEY: "keySystemError",
  OTHER: "otherError",
} as const;

// hls.js's own config types, reached through the adapter's (hls.js is not our direct dependency).
type HlsConfig = NonNullable<NonNullable<HlsSource["engine"]>["hlsJs"]>;
type LoaderConfig = NonNullable<HlsConfig["fragLoadPolicy"]>["default"];
/** hls.js's `RetryConfig`, with its optional `shouldRetry` hook. */
export type RetryConfig = NonNullable<LoaderConfig["errorRetry"]>;

/** Tries of one segment before hls.js calls it fatal: with the 8 s cap about four minutes. */
export const SEGMENT_TRIES = 30;
const FIRST_RETRY_MS = 1_000;
const MAX_RETRY_MS = 8_000;

/**
 * Whether a failed load is worth trying again: timeouts, network failures (status 0) and server
 * errors are; 4xx are not (404/401 mean the stream or the login is gone, 400 a bad request).
 * 409 `not_ready` and 429 are passing states of the server, so they are tried again too.
 */
export function retryable(code: number | undefined, isTimeout: boolean): boolean {
  if (isTimeout) return true;
  if (code === undefined || code === 0) return true;
  if (code === 409 || code === 429) return true;
  return code < 400 || code >= 500;
}

const shouldRetry: RetryConfig["shouldRetry"] = (config, count, isTimeout, response) =>
  !!config && count < config.maxNumRetry && retryable(response?.code, isTimeout);

const retry = (): RetryConfig => ({
  maxNumRetry: SEGMENT_TRIES,
  retryDelayMs: FIRST_RETRY_MS,
  maxRetryDelayMs: MAX_RETRY_MS,
  shouldRetry,
});

/**
 * hls.js load policies for Usenet: a segment can take tens of seconds to build from a slow or
 * pausing provider, so the first byte may take up to a minute and the whole load three.
 */
export function patientLoadPolicy(): {
  fragLoadPolicy: { default: LoaderConfig };
  playlistLoadPolicy: { default: LoaderConfig };
  manifestLoadPolicy: { default: LoaderConfig };
} {
  const segment: LoaderConfig = {
    maxTimeToFirstByteMs: 60_000,
    maxLoadTimeMs: 180_000,
    timeoutRetry: retry(),
    errorRetry: retry(),
  };
  // Playlists come from memory on the server: quick, but the server may be restarting.
  const playlist: LoaderConfig = {
    maxTimeToFirstByteMs: 20_000,
    maxLoadTimeMs: 30_000,
    timeoutRetry: { ...retry(), maxNumRetry: 6 },
    errorRetry: { ...retry(), maxNumRetry: 6 },
  };
  return {
    fragLoadPolicy: { default: segment },
    playlistLoadPolicy: { default: playlist },
    manifestLoadPolicy: { default: playlist },
  };
}

/** What a fatal error leads to. */
export type Step =
  | { kind: "reload"; delayMs: number }
  | { kind: "recoverMedia"; swapAudio: boolean; delayMs: number }
  | { kind: "checkSession"; delayMs: number }
  | { kind: "giveUp" };

/** The error as hls.js reports it, reduced to what decides the next step. */
export type Fault = { type: string; fatal: boolean; code?: number | undefined };

/** Media rebuilds without progress before the player stops trying. */
export const MEDIA_TRIES = 6;
const RELOAD_FIRST_MS = 2_000;
const RELOAD_MAX_MS = 30_000;

/** A pause that doubles from 2 s up to 30 s. */
export const backoff = (attempt: number) =>
  Math.min(RELOAD_FIRST_MS * 2 ** Math.max(0, attempt - 1), RELOAD_MAX_MS);

/**
 * Decides the next step for a run of fatal errors. Pure: the counts are reset by `progress()`
 * once a segment is buffered again.
 */
export class Plan {
  network = 0;
  media = 0;
  swapped = false;

  next(f: Fault): Step {
    if (f.type === ERR.MEDIA || f.type === ERR.MUX) {
      this.media += 1;
      if (this.media > MEDIA_TRIES) return { kind: "giveUp" };
      // The second media error in a row is often audio the browser took for another codec.
      const swapAudio = this.media === 2 && !this.swapped;
      if (swapAudio) this.swapped = true;
      return {
        kind: "recoverMedia",
        swapAudio,
        delayMs: this.media <= 2 ? 0 : backoff(this.media - 2),
      };
    }
    if (f.type === ERR.KEY) return { kind: "giveUp" };
    this.network += 1;
    const delayMs = backoff(this.network);
    if (f.code === 404 || f.code === 401) return { kind: "checkSession", delayMs };
    return { kind: "reload", delayMs };
  }

  /** A segment arrived: the run of errors is over. The audio swap stays done. */
  progress() {
    this.network = 0;
    this.media = 0;
  }
}

/** The part of hls.js's `Hls` that recovery uses. */
export interface Engine {
  on(event: string, fn: (event: string, data: never) => void): void;
  off(event: string, fn: (event: string, data: never) => void): void;
  readonly levels: readonly { fragmentError: number }[];
  readonly url: string | null;
  readonly media: HTMLMediaElement | null;
  startLoad(at?: number): void;
  loadSource(url: string): void;
  recoverMediaError(): void;
  swapAudioCodec(): void;
}

/** What the viewer is told. */
export type Status = "ok" | "reconnecting" | "failed";

type ErrorData = {
  type: string;
  details: string;
  fatal: boolean;
  response?: { code: number } | undefined;
  frag?: { type?: string } | undefined;
};

/**
 * Watches one hls.js engine and recovers it. `onStatus` tells the page what to show,
 * `onCheckSession` asks it to look whether the stream still exists.
 */
export class Recovery {
  readonly plan = new Plan();
  private engine: Engine | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private status: Status = "ok";

  constructor(
    private readonly onStatus: (s: Status) => void,
    private readonly onCheckSession: () => void,
    private readonly schedule: (fn: () => void, ms: number) => ReturnType<typeof setTimeout> = (
      fn,
      ms,
    ) => setTimeout(fn, ms),
  ) {}

  /** Follows `engine` (a new one replaces the old: an audio switch makes a new engine). */
  watch(engine: Engine | null) {
    if (engine === this.engine) return;
    this.release();
    this.engine = engine;
    if (!engine) return;
    engine.on(EV.ERROR, this.onError);
    engine.on(EV.FRAG_BUFFERED, this.onBuffered);
  }

  /** Stops watching (the player is going away). */
  release() {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (this.engine) {
      this.engine.off(EV.ERROR, this.onError);
      this.engine.off(EV.FRAG_BUFFERED, this.onBuffered);
    }
    this.engine = null;
  }

  private set(s: Status) {
    if (s === this.status) return;
    this.status = s;
    this.onStatus(s);
  }

  private readonly onBuffered = (_e: string, data: never) => {
    const frag = (data as { frag?: { type?: string } }).frag;
    // Subtitle fragments come without trouble even when the film does not: only film counts.
    if (frag?.type !== undefined && frag.type !== "main" && frag.type !== "audio") return;
    this.plan.progress();
    this.set("ok");
  };

  private readonly onError = (_e: string, raw: never) => {
    const data = raw as ErrorData;
    if (!data.fatal) {
      // hls.js is already retrying a segment: say so instead of a silent spinner.
      if (data.type === ERR.NETWORK && /^frag/i.test(data.details)) this.set("reconnecting");
      return;
    }
    const step = this.plan.next({ type: data.type, fatal: true, code: data.response?.code });
    if (step.kind === "giveUp") {
      this.set("failed");
      return;
    }
    // Taken in hand: Video.js must not show its dialog for it (its listener runs after this one).
    data.fatal = false;
    this.set("reconnecting");
    if (step.kind === "checkSession") this.onCheckSession();
    this.later(step.delayMs, () => this.apply(step));
  };

  private later(ms: number, fn: () => void) {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = this.schedule(() => {
      this.timer = null;
      fn();
    }, ms);
  }

  private apply(step: Step) {
    const engine = this.engine;
    if (!engine) return;
    if (step.kind === "recoverMedia") {
      if (step.swapAudio) engine.swapAudioCodec();
      engine.recoverMediaError();
      return;
    }
    // A network error: hls.js stopped loading. Its error counts would end the next try at once.
    for (const level of engine.levels) level.fragmentError = 0;
    if (engine.levels.length === 0 && engine.url) {
      engine.loadSource(engine.url);
      return;
    }
    engine.startLoad(engine.media?.currentTime ?? -1);
  }
}
