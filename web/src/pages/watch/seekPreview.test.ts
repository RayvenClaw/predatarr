import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  KEPT,
  Kept,
  Previews,
  canPreview,
  cueSegment,
  cueText,
  segmentAt,
  segmentStarts,
  type Decoder,
  type Loader,
} from "./seekPreview";

const PLAYLIST = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:7
#EXT-X-MAP:URI="init.mp4"
#EXTINF:6.006,
seg/0.m4s
#EXTINF:4.5,
seg/1.m4s
#EXTINF:6.0,
seg/2.m4s
#EXT-X-ENDLIST
`;

describe("where the segments start", () => {
  it("reads the durations of a media playlist", () => {
    expect(segmentStarts(PLAYLIST)).toEqual([0, 6.006, 10.506, 16.506]);
    expect(segmentStarts("#EXTM3U\r\n#EXTINF:2.5,\r\nseg/0.m4s\r\n")).toEqual([0, 2.5]);
  });

  it("ignores lines that are no duration", () => {
    expect(segmentStarts("#EXTINF:abc,\n#EXTINF:-3,\n#EXTINF:0,\nnonsense")).toEqual([0]);
    expect(segmentStarts("")).toEqual([0]);
  });

  it("finds the segment that holds a moment", () => {
    const starts = segmentStarts(PLAYLIST);
    expect(segmentAt(starts, 0)).toBe(0);
    expect(segmentAt(starts, 6)).toBe(0);
    expect(segmentAt(starts, 6.006)).toBe(1);
    expect(segmentAt(starts, 10.6)).toBe(2);
    // Before the start and past the end: the first and the last segment.
    expect(segmentAt(starts, -5)).toBe(0);
    expect(segmentAt(starts, 9_999)).toBe(2);
    expect(segmentAt([0], 3)).toBe(0);
  });
});

describe("the cue of a segment", () => {
  it("names its segment and nothing else does", () => {
    expect(cueSegment(cueText(17))).toBe(17);
    for (const bad of [
      undefined,
      "",
      "17",
      "seekpreview:",
      "seekpreview:-1",
      "seekpreview:1.5",
      "seekpreview:x",
      "https://x/1.jpg",
    ]) {
      expect(cueSegment(bad)).toBeNull();
    }
  });
});

describe("the pictures kept", () => {
  it("drops the one not used for longest", () => {
    const k = new Kept<string>(2);
    k.set(1, "a");
    k.set(2, "b");
    expect(k.get(1)).toBe("a");
    k.set(3, "c");
    expect([k.get(1), k.get(2), k.get(3)]).toEqual(["a", undefined, "c"]);
    expect(k.size).toBe(2);
  });
});

describe("what this browser can preview", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("is nothing without Media Source, or without the codec", () => {
    vi.stubGlobal("MediaSource", undefined);
    vi.stubGlobal("ManagedMediaSource", undefined);
    expect(canPreview("avc1.64001f")).toBe(false);
    vi.stubGlobal("MediaSource", { isTypeSupported: (t: string) => t.includes("avc1") });
    expect(canPreview("avc1.64001f")).toBe(true);
    expect(canPreview("hvc1.2.4.L120.b0")).toBe(false);
  });

  it("uses the managed kind where that is all there is", () => {
    vi.stubGlobal("MediaSource", undefined);
    vi.stubGlobal("ManagedMediaSource", { isTypeSupported: () => true });
    expect(canPreview("avc1.64001f")).toBe(true);
  });
});

describe("the pictures of a stream", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  type Call = {
    url: string;
    signal: AbortSignal;
    done: (b: ArrayBuffer) => void;
    fail: () => void;
  };

  function rig() {
    const calls: Call[] = [];
    const loader: Loader = (url, signal) =>
      new Promise((done, fail) => {
        const call = { url, signal, done, fail: () => fail(new Error("502")) };
        calls.push(call);
        signal.addEventListener("abort", () => fail(new DOMException("aborted", "AbortError")));
      });
    const decoder = {
      decode: vi.fn(
        async (_init: ArrayBuffer, seg: ArrayBuffer) => `data:image/jpeg;n=${seg.byteLength}`,
      ),
      dispose: vi.fn(),
    } satisfies Decoder;
    const p = new Previews("abc", decoder, loader, 200);
    const heard = vi.fn();
    p.subscribe(heard);
    const of = (part: string) => calls.filter((c) => c.url.endsWith(part));
    return { p, calls, decoder, heard, of };
  }

  const settle = () => vi.advanceTimersByTimeAsync(0);

  it("asks for nothing until the pointer has rested, and then for one picture", async () => {
    const r = rig();
    r.p.want(4);
    await vi.advanceTimersByTimeAsync(199);
    expect(r.calls).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(r.calls.map((c) => c.url)).toEqual([
      "http://localhost:3000/api/v1/stream/abc/init.mp4",
      "http://localhost:3000/api/v1/stream/abc/preview/4.m4s",
    ]);
    r.of("init.mp4")[0]?.done(new ArrayBuffer(1));
    r.of("4.m4s")[0]?.done(new ArrayBuffer(40));
    await settle();
    expect(r.p.picture(4)).toBe("data:image/jpeg;n=40");
    expect(r.heard).toHaveBeenCalledTimes(1);
    expect(r.p.picture(5)).toBeUndefined();
  });

  it("loads nothing for a pointer that passes by", async () => {
    const r = rig();
    for (const n of [1, 2, 3, 4]) {
      r.p.want(n);
      await vi.advanceTimersByTimeAsync(50);
    }
    r.p.release();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(r.calls).toHaveLength(0);
  });

  it("gives up the load when the pointer moves on, and that is no failure", async () => {
    const r = rig();
    r.p.want(1);
    await vi.advanceTimersByTimeAsync(200);
    const first = r.of("1.m4s")[0];
    r.p.want(2);
    expect(first?.signal.aborted).toBe(true);
    await vi.advanceTimersByTimeAsync(200);
    expect(r.of("2.m4s")).toHaveLength(1);
    // One init segment for the stream, however many pictures.
    expect(r.of("init.mp4")).toHaveLength(1);
    expect(r.p.gaveUp(1)).toBe(false);
    r.of("init.mp4")[0]?.done(new ArrayBuffer(1));
    r.of("2.m4s")[0]?.done(new ArrayBuffer(22));
    await settle();
    expect(r.p.picture(2)).toBe("data:image/jpeg;n=22");
    // Back on the first: asked for again.
    r.p.want(1);
    await vi.advanceTimersByTimeAsync(200);
    expect(r.of("1.m4s")).toHaveLength(2);
  });

  it("keeps a picture and never loads it twice", async () => {
    const r = rig();
    r.p.want(7);
    await vi.advanceTimersByTimeAsync(200);
    r.of("init.mp4")[0]?.done(new ArrayBuffer(1));
    r.of("7.m4s")[0]?.done(new ArrayBuffer(7));
    await settle();
    r.p.release();
    r.p.want(7);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(r.of("7.m4s")).toHaveLength(1);
    expect(r.decoder.decode).toHaveBeenCalledTimes(1);
  });

  it("says so when a picture cannot be had, and does not ask again", async () => {
    const r = rig();
    r.p.want(3);
    await vi.advanceTimersByTimeAsync(200);
    r.of("init.mp4")[0]?.done(new ArrayBuffer(1));
    r.of("3.m4s")[0]?.fail();
    await settle();
    expect(r.p.gaveUp(3)).toBe(true);
    expect(r.heard).toHaveBeenCalledTimes(1);
    r.p.release();
    r.p.want(3);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(r.of("3.m4s")).toHaveLength(1);
  });

  it("tries the init segment again after it failed", async () => {
    const r = rig();
    r.p.want(1);
    await vi.advanceTimersByTimeAsync(200);
    r.of("init.mp4")[0]?.fail();
    await settle();
    expect(r.p.gaveUp(1)).toBe(true);
    r.p.want(2);
    await vi.advanceTimersByTimeAsync(200);
    expect(r.of("init.mp4")).toHaveLength(2);
  });

  it("a decoder that fails costs that picture only", async () => {
    const r = rig();
    r.decoder.decode.mockRejectedValueOnce(new Error("no picture"));
    r.p.want(1);
    await vi.advanceTimersByTimeAsync(200);
    r.of("init.mp4")[0]?.done(new ArrayBuffer(1));
    r.of("1.m4s")[0]?.done(new ArrayBuffer(1));
    await settle();
    expect(r.p.gaveUp(1)).toBe(true);
    r.p.want(2);
    await vi.advanceTimersByTimeAsync(200);
    r.of("2.m4s")[0]?.done(new ArrayBuffer(2));
    await settle();
    expect(r.p.picture(2)).toBe("data:image/jpeg;n=2");
  });

  it("stops everything when the player goes", async () => {
    const r = rig();
    r.p.want(1);
    await vi.advanceTimersByTimeAsync(200);
    const flight = r.of("1.m4s")[0];
    r.p.dispose();
    expect(flight?.signal.aborted).toBe(true);
    expect(r.decoder.dispose).toHaveBeenCalledTimes(1);
    await settle();
    expect(r.heard).not.toHaveBeenCalled();
    r.p.want(2);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(r.of("2.m4s")).toHaveLength(0);
  });

  it("keeps a bounded number of pictures", () => {
    expect(KEPT).toBeLessThanOrEqual(200);
  });
});

describe("the decoder", () => {
  /** A Media Source as Chrome has it for H.264: a lone picture comes out only once the stream ended. */
  class FakeBuffer extends EventTarget {
    ranges: [number, number][] = [];
    appended = 0;
    constructor(private source: FakeSource) {
      super();
    }
    get buffered() {
      const ranges = this.ranges;
      return {
        length: ranges.length,
        start: (i: number) => ranges[i]?.[0] ?? 0,
        end: (i: number) => ranges[i]?.[1] ?? 0,
      };
    }
    appendBuffer() {
      this.source.readyState = "open";
      this.appended += 1;
      // The first append is the init segment, which holds no picture.
      if (this.appended > 1) this.ranges = [[28, 28.04]];
      queueMicrotask(() => this.dispatchEvent(new Event("updateend")));
    }
    remove() {
      this.source.readyState = "open";
      this.ranges = [];
      queueMicrotask(() => this.dispatchEvent(new Event("updateend")));
    }
    abort() {}
  }
  class FakeSource extends EventTarget {
    static made: FakeSource[] = [];
    static isTypeSupported = () => true;
    readyState = "closed";
    ended = 0;
    buffer: FakeBuffer | null = null;
    constructor() {
      super();
      FakeSource.made.push(this);
      queueMicrotask(() => {
        this.readyState = "open";
        this.dispatchEvent(new Event("sourceopen"));
      });
    }
    addSourceBuffer() {
      this.buffer = new FakeBuffer(this);
      return this.buffer;
    }
    removeSourceBuffer() {}
    endOfStream() {
      this.ended += 1;
      this.readyState = "ended";
    }
  }

  let width = 640;
  let made: typeof import("./seekPreview");

  beforeEach(async () => {
    FakeSource.made = [];
    width = 640;
    vi.stubGlobal("ManagedMediaSource", undefined);
    vi.stubGlobal("MediaSource", FakeSource);
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:fake");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const create = document.createElement.bind(document);
    vi.spyOn(document, "createElement").mockImplementation((tag: string) => {
      const el = create(tag);
      if (tag === "video") {
        const video = el as HTMLVideoElement;
        video.load = () => {};
        Object.defineProperty(video, "videoWidth", { get: () => width });
        Object.defineProperty(video, "videoHeight", { get: () => 360 });
        Object.defineProperty(video, "readyState", { get: () => 4 });
        Object.defineProperty(video, "currentTime", {
          get: () => 0,
          set: () => {
            // The seek ends only when the decoder was told that no more pictures come.
            if (FakeSource.made.at(-1)?.readyState === "ended")
              queueMicrotask(() => video.dispatchEvent(new Event("seeked")));
          },
        });
      }
      if (tag === "canvas") {
        const canvas = el as HTMLCanvasElement;
        canvas.getContext = (() => ({
          drawImage: () => {},
          getImageData: () => ({ data: new Uint8ClampedArray([200, 200, 200, 255]) }),
        })) as unknown as HTMLCanvasElement["getContext"];
        canvas.toDataURL = () => "data:image/jpeg;base64,AAAA";
      }
      return el;
    });
    made = await import("./seekPreview");
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("ends the stream after its one picture, or the decoder would wait for more", async () => {
    const decoder = new made.MediaDecoder("avc1.64001f");
    await expect(decoder.decode(new ArrayBuffer(8), new ArrayBuffer(8))).resolves.toBe(
      "data:image/jpeg;base64,AAAA",
    );
    expect(FakeSource.made).toHaveLength(1);
    expect(FakeSource.made[0]?.ended).toBe(1);
    // The next picture goes through the same source, which is ended again.
    await expect(decoder.decode(new ArrayBuffer(8), new ArrayBuffer(8))).resolves.toMatch(/^data:/);
    expect(FakeSource.made).toHaveLength(1);
    expect(FakeSource.made[0]?.ended).toBe(2);
    decoder.dispose();
  });

  it("opens a new source after a picture that failed", async () => {
    const decoder = new made.MediaDecoder("avc1.64001f");
    width = 0;
    await expect(decoder.decode(new ArrayBuffer(8), new ArrayBuffer(8))).rejects.toThrow(
      "no picture",
    );
    width = 640;
    await expect(decoder.decode(new ArrayBuffer(8), new ArrayBuffer(8))).resolves.toMatch(/^data:/);
    expect(FakeSource.made).toHaveLength(2);
    decoder.dispose();
  });
});
