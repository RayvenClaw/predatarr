import { describe, expect, it, vi } from "vitest";
import {
  backoff,
  ERR,
  EV,
  MEDIA_TRIES,
  Plan,
  Recovery,
  retryable,
  SEGMENT_TRIES,
  patientLoadPolicy,
  type Engine,
  type Status,
} from "./recovery";

type Handler = (event: string, data: never) => void;

/** An hls.js engine that records what it was asked and lets the test raise its events. */
function fakeEngine(levels = 1) {
  const handlers = new Map<string, Set<Handler>>();
  const media = { currentTime: 1234.5 } as HTMLMediaElement;
  const engine = {
    levels: Array.from({ length: levels }, () => ({ fragmentError: 7 })),
    url: "http://x/api/v1/stream/s1/master.m3u8",
    media,
    on: (e: string, fn: Handler) => {
      const set = handlers.get(e) ?? new Set();
      set.add(fn);
      handlers.set(e, set);
    },
    off: (e: string, fn: Handler) => void handlers.get(e)?.delete(fn),
    startLoad: vi.fn(),
    loadSource: vi.fn(),
    recoverMediaError: vi.fn(),
    swapAudioCodec: vi.fn(),
  };
  const emit = (e: string, data: object) => {
    for (const fn of handlers.get(e) ?? []) fn(e, data as never);
    return data;
  };
  const listeners = (e: string) => handlers.get(e)?.size ?? 0;
  return { engine: engine satisfies Engine, emit, listeners };
}

/** A recovery whose timers run when the test says so. */
function setup(levels = 1) {
  const f = fakeEngine(levels);
  const statuses: Status[] = [];
  const check = vi.fn();
  const timers: { fn: () => void; ms: number }[] = [];
  const r = new Recovery(
    (s) => statuses.push(s),
    check,
    (fn, ms) => {
      timers.push({ fn, ms });
      return 0 as unknown as ReturnType<typeof setTimeout>;
    },
  );
  r.watch(f.engine);
  const runTimers = () => timers.splice(0).forEach((t) => t.fn());
  return { ...f, r, statuses, check, timers, runTimers };
}

const fatal = (type: string, details: string, code?: number) => ({
  type,
  details,
  fatal: true,
  ...(code === undefined ? {} : { response: { code } }),
});

describe("load policy", () => {
  it("gives a segment Usenet-length waits and many tries", () => {
    const p = patientLoadPolicy().fragLoadPolicy.default;
    expect(p.maxTimeToFirstByteMs).toBeGreaterThanOrEqual(60_000);
    expect(p.errorRetry?.maxNumRetry).toBe(SEGMENT_TRIES);
    // 30 tries, 1 s doubling up to 8 s: several minutes, far beyond a provider's minute-long pause.
    let total = 0;
    for (let n = 0; n < SEGMENT_TRIES; n++) total += Math.min(1000 * 2 ** n, 8000);
    expect(total).toBeGreaterThan(3 * 60_000);
  });

  it("tries a 502 and a timeout again, a 404 not", () => {
    const retry = patientLoadPolicy().fragLoadPolicy.default.errorRetry;
    const should = retry?.shouldRetry;
    if (!retry || !should) throw new Error("no retry hook");
    expect(should(retry, 3, false, { url: "u", code: 502 }, false)).toBe(true);
    expect(should(retry, 3, true, undefined, false)).toBe(true);
    expect(should(retry, 3, false, { url: "u", code: 0 }, false)).toBe(true);
    expect(should(retry, 3, false, { url: "u", code: 404 }, false)).toBe(false);
    expect(should(retry, SEGMENT_TRIES, false, { url: "u", code: 502 }, true)).toBe(false);
  });

  it("knows which answers pass", () => {
    expect(retryable(409, false)).toBe(true);
    expect(retryable(429, false)).toBe(true);
    expect(retryable(503, false)).toBe(true);
    expect(retryable(401, false)).toBe(false);
    expect(retryable(400, false)).toBe(false);
  });
});

describe("plan", () => {
  it("reloads after a growing pause, capped at 30 s", () => {
    const p = new Plan();
    const delays = Array.from({ length: 7 }, () => p.next({ type: ERR.NETWORK, fatal: true }));
    expect(delays.map((s) => s.kind === "reload" && s.delayMs)).toEqual([
      2000, 4000, 8000, 16000, 30000, 30000, 30000,
    ]);
    expect(backoff(1)).toBe(2000);
  });

  it("asks about the session when the stream is not found", () => {
    expect(new Plan().next({ type: ERR.NETWORK, fatal: true, code: 404 }).kind).toBe(
      "checkSession",
    );
  });

  it("recovers media, swaps the audio codec once, and gives up without progress", () => {
    const p = new Plan();
    const steps = Array.from({ length: MEDIA_TRIES + 1 }, () =>
      p.next({ type: ERR.MEDIA, fatal: true }),
    );
    expect(steps[0]).toEqual({ kind: "recoverMedia", swapAudio: false, delayMs: 0 });
    expect(steps[1]).toEqual({ kind: "recoverMedia", swapAudio: true, delayMs: 0 });
    expect(
      steps.slice(2, MEDIA_TRIES).every((s) => s.kind === "recoverMedia" && !s.swapAudio),
    ).toBe(true);
    expect(steps[MEDIA_TRIES]).toEqual({ kind: "giveUp" });
  });

  it("starts counting again after progress, but never swaps twice", () => {
    const p = new Plan();
    p.next({ type: ERR.MEDIA, fatal: true });
    p.next({ type: ERR.MEDIA, fatal: true });
    p.progress();
    p.next({ type: ERR.MEDIA, fatal: true });
    const second = p.next({ type: ERR.MEDIA, fatal: true });
    expect(second).toEqual({ kind: "recoverMedia", swapAudio: false, delayMs: 0 });
    for (let i = 0; i < 20; i++) p.next({ type: ERR.NETWORK, fatal: true });
    p.progress();
    expect(p.next({ type: ERR.NETWORK, fatal: true })).toEqual({ kind: "reload", delayMs: 2000 });
  });
});

describe("recovery", () => {
  it("takes a fatal segment error in hand: no dialog, reload at the current time", () => {
    const t = setup(2);
    const data = t.emit(EV.ERROR, fatal(ERR.NETWORK, "fragLoadError", 502));
    // Video.js's listener, which runs after this one, must not see it as fatal.
    expect(data).toMatchObject({ fatal: false });
    expect(t.statuses).toEqual(["reconnecting"]);
    expect(t.timers[0]?.ms).toBe(2000);
    expect(t.engine.startLoad).not.toHaveBeenCalled();
    t.runTimers();
    expect(t.engine.levels.map((l) => l.fragmentError)).toEqual([0, 0]);
    expect(t.engine.startLoad).toHaveBeenCalledWith(1234.5);
    // A film segment arrives: back to normal.
    t.emit(EV.FRAG_BUFFERED, { frag: { type: "main" } });
    expect(t.statuses).toEqual(["reconnecting", "ok"]);
  });

  it("keeps trying through a long pause", () => {
    const t = setup();
    for (let i = 0; i < 40; i++) {
      t.emit(EV.ERROR, fatal(ERR.NETWORK, "fragLoadTimeOut"));
      t.runTimers();
    }
    expect(t.engine.startLoad).toHaveBeenCalledTimes(40);
    expect(t.statuses).toEqual(["reconnecting"]);
  });

  it("a subtitle segment arriving is not progress", () => {
    const t = setup();
    t.emit(EV.ERROR, fatal(ERR.NETWORK, "fragLoadError", 502));
    t.emit(EV.FRAG_BUFFERED, { frag: { type: "subtitle" } });
    expect(t.statuses).toEqual(["reconnecting"]);
  });

  it("loads the manifest again when it never arrived", () => {
    const t = setup(0);
    t.emit(EV.ERROR, fatal(ERR.NETWORK, "manifestLoadError", 503));
    t.runTimers();
    expect(t.engine.loadSource).toHaveBeenCalledWith(t.engine.url);
    expect(t.engine.startLoad).not.toHaveBeenCalled();
  });

  it("asks the page to check the session on a 404", () => {
    const t = setup();
    t.emit(EV.ERROR, fatal(ERR.NETWORK, "fragLoadError", 404));
    expect(t.check).toHaveBeenCalledOnce();
    expect(t.statuses).toEqual(["reconnecting"]);
  });

  it("recovers a media error, then swaps the audio codec", () => {
    const t = setup();
    t.emit(EV.ERROR, fatal(ERR.MEDIA, "bufferAppendError"));
    t.runTimers();
    expect(t.engine.recoverMediaError).toHaveBeenCalledTimes(1);
    expect(t.engine.swapAudioCodec).not.toHaveBeenCalled();
    t.emit(EV.ERROR, fatal(ERR.MEDIA, "bufferAppendError"));
    t.runTimers();
    expect(t.engine.swapAudioCodec).toHaveBeenCalledTimes(1);
    expect(t.engine.recoverMediaError).toHaveBeenCalledTimes(2);
  });

  it("gives up on media errors without progress and lets the dialog show", () => {
    const t = setup();
    let last: object = {};
    for (let i = 0; i <= MEDIA_TRIES; i++) {
      last = t.emit(EV.ERROR, fatal(ERR.MEDIA, "bufferAppendError"));
      t.runTimers();
    }
    expect(last).toMatchObject({ fatal: true });
    expect(t.statuses.at(-1)).toBe("failed");
  });

  it("says Reconnecting while hls.js retries a segment by itself", () => {
    const t = setup();
    t.emit(EV.ERROR, { type: ERR.NETWORK, details: "fragLoadError", fatal: false });
    expect(t.statuses).toEqual(["reconnecting"]);
    expect(t.timers).toEqual([]);
  });

  it("follows a new engine and leaves the old one", () => {
    const t = setup();
    const next = fakeEngine();
    t.r.watch(next.engine);
    expect(t.listeners(EV.ERROR)).toBe(0);
    expect(next.listeners(EV.ERROR)).toBe(1);
    t.r.watch(null);
    expect(next.listeners(EV.ERROR)).toBe(0);
  });
});
