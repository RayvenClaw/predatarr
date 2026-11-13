import { act, render, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Ready } from "./codec";
import { PreviewImage, segmentCues, useSeekPreviews } from "./SeekPreview";
import { FakeVTTCue, fakeVideo } from "./tracks.fixture";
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
  const PLAYLIST =
    "#EXTM3U\n#EXTINF:6.0,\nseg/0.m4s\n#EXTINF:4.5,\nseg/1.m4s\n#EXTINF:5.5,\nseg/2.m4s\n";
  const ready = { previews: true, video_codec: "avc1.64001f" } as Ready;

  beforeEach(() => {
    vi.stubGlobal("VTTCue", FakeVTTCue);
    vi.stubGlobal("ManagedMediaSource", undefined);
    vi.stubGlobal("MediaSource", { isTypeSupported: () => true });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(PLAYLIST)),
    );
  });
  afterEach(() => vi.unstubAllGlobals());

  it("has one cue per segment", () => {
    expect(
      segmentCues([0, 6, 10.5, 10.5, 16]).map((c) => [c.startTime, c.endTime, c.text]),
    ).toEqual([
      [0, 6, "seekpreview:0"],
      [6, 10.5, "seekpreview:1"],
      [10.5, 16, "seekpreview:3"],
    ]);
  });

  it("is written when the player starts, and again after the player emptied it", async () => {
    const { video, tracks } = fakeVideo();
    const hook = renderHook(() => useSeekPreviews("abc", ready, video));
    await waitFor(() => expect(hook.result.current).toBeDefined());
    expect(tracks).toHaveLength(1);
    expect(tracks[0]).toMatchObject({ kind: "metadata", label: "thumbnails", mode: "hidden" });
    expect(tracks[0]?.cues).toHaveLength(3);
    // hls.js clears the cues of every text track when it loads a playlist (other sound, a recovery).
    tracks[0]?.cues.splice(0);
    act(() => void video.dispatchEvent(new Event("loadedmetadata")));
    expect(tracks[0]?.cues.map((c) => c.text)).toEqual([
      "seekpreview:0",
      "seekpreview:1",
      "seekpreview:2",
    ]);
    // The player gone: the cues go, and no later load brings them back.
    hook.unmount();
    expect(tracks[0]?.cues).toHaveLength(0);
    video.dispatchEvent(new Event("loadedmetadata"));
    expect(tracks[0]?.cues).toHaveLength(0);
  });
});
