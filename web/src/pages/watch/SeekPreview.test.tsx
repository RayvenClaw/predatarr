import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PreviewImage, emptyTrack, fillTrack } from "./SeekPreview";
import { Previews, cueText, type Decoder, type Loader } from "./seekPreview";

/** The skin's box around the image: it says whether the pointer is on the slider. */
function Box({ pointing, children }: { pointing: boolean; children: React.ReactNode }) {
  return (
    <div className="media-slider-preview" data-pointing={pointing ? "" : undefined}>
      {children}
    </div>
  );
}

function rig() {
  const urls: string[] = [];
  let answer: ((ok: boolean) => void) | null = null;
  const loader: Loader = (url) => {
    urls.push(url);
    if (url.endsWith("init.mp4")) return Promise.resolve(new ArrayBuffer(1));
    return new Promise((done, fail) => {
      answer = (ok) => (ok ? done(new ArrayBuffer(8)) : fail(new Error("502")));
    });
  };
  const decoder: Decoder = { decode: async () => "data:image/jpeg;base64,AAAA", dispose: vi.fn() };
  const previews = new Previews("abc", decoder, loader, 200);
  return { previews, urls, answer: (ok: boolean) => answer?.(ok) };
}

describe("the picture over the seek bar", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("is asked for when the pointer rests on the slider, and shown when it is made", async () => {
    const r = rig();
    const view = render(
      <Box pointing>
        <PreviewImage previews={r.previews} src={cueText(3)} className="x" />
      </Box>,
    );
    const img = view.container.querySelector("img");
    expect(img?.hasAttribute("src")).toBe(false);
    expect(img?.className).toBe("x");
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(r.urls.at(-1)).toMatch(/\/preview\/3\.m4s$/);
    await act(async () => {
      r.answer(true);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(img?.getAttribute("src")).toBe("data:image/jpeg;base64,AAAA");

    // Another moment: no picture of the old one stays under the new time.
    view.rerender(
      <Box pointing>
        <PreviewImage previews={r.previews} src={cueText(4)} className="x" />
      </Box>,
    );
    expect(img?.hasAttribute("src")).toBe(false);
    // And back: it is there at once.
    view.rerender(
      <Box pointing>
        <PreviewImage previews={r.previews} src={cueText(3)} className="x" />
      </Box>,
    );
    expect(img?.getAttribute("src")).toBe("data:image/jpeg;base64,AAAA");
  });

  it("loads nothing while the pointer is elsewhere", async () => {
    const r = rig();
    const view = render(
      <Box pointing={false}>
        <PreviewImage previews={r.previews} src={cueText(0)} />
      </Box>,
    );
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(r.urls).toEqual([]);
    // The skin marks its box when the pointer comes: now it is asked for.
    await act(async () => {
      view.container.querySelector(".media-slider-preview")?.setAttribute("data-pointing", "");
      await vi.advanceTimersByTimeAsync(0);
    });
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(r.urls.some((u) => u.endsWith("/preview/0.m4s"))).toBe(true);
  });

  it("tells the skin when no picture can be made", async () => {
    const r = rig();
    const view = render(
      <Box pointing>
        <PreviewImage previews={r.previews} src={cueText(2)} />
      </Box>,
    );
    const failed = vi.fn();
    view.container.querySelector("img")?.addEventListener("error", failed);
    await act(() => vi.advanceTimersByTimeAsync(200));
    await act(async () => {
      r.answer(false);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(failed).toHaveBeenCalledTimes(1);
  });

  it("hands the skin its image element", () => {
    const r = rig();
    const ref = { current: null as HTMLImageElement | null };
    const view = render(
      <Box pointing={false}>
        <PreviewImage previews={r.previews} ref={ref} src={undefined} />
      </Box>,
    );
    expect(ref.current).toBe(view.container.querySelector("img"));
  });
});

describe("the thumbnails track", () => {
  /** jsdom has neither text tracks nor cues: the least a video needs for this. */
  function fakeVideo() {
    const tracks: {
      kind: string;
      label: string;
      mode: string;
      cues: { startTime: number; endTime: number; text: string }[];
      addCue(c: never): void;
      removeCue(c: never): void;
    }[] = [];
    const list = Object.assign(new EventTarget(), {
      [Symbol.iterator]: () => tracks[Symbol.iterator](),
    });
    Object.defineProperty(list, "length", { get: () => tracks.length });
    const video = {
      textTracks: new Proxy(list, {
        get(t, k) {
          if (typeof k === "string" && /^\d+$/.test(k)) return tracks[Number(k)];
          const v: unknown = Reflect.get(t, k, t);
          return typeof v === "function" ? (v as (...a: unknown[]) => unknown).bind(t) : v;
        },
      }),
      addTextTrack(kind: string, label: string) {
        const track = {
          kind,
          label,
          mode: "disabled",
          cues: [] as { startTime: number; endTime: number; text: string }[],
          addCue(c: never) {
            this.cues.push(c);
          },
          removeCue(c: never) {
            this.cues.splice(this.cues.indexOf(c), 1);
          },
        };
        tracks.push(track);
        return track;
      },
    };
    return { video: video as unknown as HTMLVideoElement, tracks, list };
  }

  beforeEach(() => {
    vi.stubGlobal(
      "VTTCue",
      class {
        constructor(
          public startTime: number,
          public endTime: number,
          public text: string,
        ) {}
      },
    );
  });
  afterEach(() => vi.unstubAllGlobals());

  it("gets one cue per segment and tells the skin, once and again", () => {
    const { video, tracks, list } = fakeVideo();
    const changed = vi.fn();
    list.addEventListener("change", changed);
    fillTrack(video, [0, 6, 10.5, 16]);
    expect(tracks).toHaveLength(1);
    expect(tracks[0]).toMatchObject({ kind: "metadata", label: "thumbnails", mode: "hidden" });
    expect(tracks[0]?.cues.map((c) => [c.startTime, c.endTime, c.text])).toEqual([
      [0, 6, "seekpreview:0"],
      [6, 10.5, "seekpreview:1"],
      [10.5, 16, "seekpreview:2"],
    ]);
    expect(changed).toHaveBeenCalledTimes(1);
    // Another source on the same element: the same track, the new cues.
    fillTrack(video, [0, 5]);
    expect(tracks).toHaveLength(1);
    expect(tracks[0]?.cues).toHaveLength(1);
    emptyTrack(video);
    expect(tracks[0]?.cues).toHaveLength(0);
    expect(changed).toHaveBeenCalledTimes(3);
  });
});
