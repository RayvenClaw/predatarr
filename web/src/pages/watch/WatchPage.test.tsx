import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockApi, type Call } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import type { Ready, Supported } from "./codec";
import { savePosition } from "./resume";
import type { StreamInfo } from "./stream";
import { WatchPage } from "./WatchPage";

const hls = vi.hoisted(() => {
  class FakeHls {
    static supported = true;
    static isSupported = () => FakeHls.supported;
    static Events = { MANIFEST_PARSED: "manifestParsed", ERROR: "error" };
    static ErrorTypes = { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError" };
    static instances: FakeHls[] = [];
    handlers = new Map<string, (...a: unknown[]) => void>();
    subtitleTrack = -2;
    subtitleDisplay = true;
    destroyed = false;
    loaded: string | null = null;
    startLoad = vi.fn();
    recoverMediaError = vi.fn();
    constructor(public config: Record<string, unknown>) {
      FakeHls.instances.push(this);
    }
    on(name: string, fn: (...a: unknown[]) => void) {
      this.handlers.set(name, fn);
    }
    loadSource(url: string) {
      this.loaded = url;
    }
    attachMedia() {}
    destroy() {
      this.destroyed = true;
    }
    emit(name: string, ...args: unknown[]) {
      this.handlers.get(name)?.(...args);
    }
  }
  return FakeHls;
});

vi.mock("hls.js", () => ({ default: hls }));

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: "Film.2020.1080p.WEB",
    duration_ms: 7_200_000,
    segments: 1500,
    video_codec: "avc1.640028",
    width: 1920,
    height: 1080,
    video_range: "SDR",
    audio: [
      { index: 0, codec: "mp4a.40.2", language: "eng", name: "", channels: 6, default: true },
      { index: 1, codec: "ac-3", language: "deu", name: "Deutsch", channels: 2, default: false },
    ],
    subtitles: [{ index: 0, language: "eng", name: "English", default: false, forced: false }],
    health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
    missing_articles: 0,
    unavailable_articles: 0,
    gap_bytes: 0,
    ...over,
  };
}

const info = (
  phase: string,
  r?: Ready,
  failure?: { code: string; message: string },
): StreamInfo => ({
  id: "s1",
  phase,
  ready: r ?? null,
  failure: failure ?? null,
});

const yes: Supported = async () => true;

function setup(
  get: StreamInfo | ((n: number) => StreamInfo) = info("ready", ready()),
  supported: Supported = yes,
) {
  let n = 0;
  const api = mockApi({
    "GET /stream/{id}": () => ({ status: 200, body: typeof get === "function" ? get(n++) : get }),
    "DELETE /stream/{id}": { status: 204 },
  });
  const view = renderPage(<WatchPage supported={supported} />, {
    path: "/watch/s1",
    route: "/watch/:id",
  });
  return { api, ...view };
}

const lastHls = () => hls.instances[hls.instances.length - 1];

/** Gives the page's <video> a playing/paused state and a settable position. */
function installMedia() {
  const calls = { play: 0, pause: 0 };
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(function (
    this: HTMLMediaElement,
  ) {
    calls.play++;
    Object.defineProperty(this, "paused", { value: false, configurable: true });
    this.dispatchEvent(new Event("play"));
    return Promise.resolve();
  });
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(function (
    this: HTMLMediaElement,
  ) {
    calls.pause++;
    Object.defineProperty(this, "paused", { value: true, configurable: true });
    this.dispatchEvent(new Event("pause"));
  });
  return calls;
}

function video(): HTMLVideoElement {
  const v = document.querySelector("video");
  if (!v) throw new Error("no video");
  if (!Object.getOwnPropertyDescriptor(v, "currentTime")) {
    let t = 0;
    Object.defineProperty(v, "currentTime", {
      get: () => t,
      set: (x: number) => (t = x),
      configurable: true,
    });
  }
  return v;
}

const deletes = (api: ReturnType<typeof mockApi>) => api.find("DELETE", "/stream/s1");

beforeEach(() => {
  hls.instances.length = 0;
  hls.supported = true;
  localStorage.clear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("preparing and failing", () => {
  it("shows the phase it is in and moves on to the player", async () => {
    installMedia();
    setup((n) => (n === 0 ? info("probing") : info("ready", ready())));
    const steps = await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(
      within(steps)
        .getByText(/Looking at the files on Usenet/)
        .closest("li")
        ?.getAttribute("aria-current"),
    ).toBe("step");
    expect(
      within(steps)
        .getByText(/Getting the release file/)
        .closest("li")
        ?.getAttribute("data-state"),
    ).toBe("done");
    expect(await screen.findByRole("slider", { name: "Seek" }, { timeout: 3000 })).toBeTruthy();
  });

  it("shows the server's failure text and a way back, nothing else", async () => {
    setup(
      info("failed", undefined, {
        code: "incomplete",
        message:
          "The release is incomplete on your Usenet providers (3 of 8 checked articles are missing). Try another result.",
      }),
    );
    expect(await screen.findByText(/3 of 8 checked articles are missing/)).toBeTruthy();
    expect(screen.getByText("This release cannot be streamed")).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /back/i })[0]?.getAttribute("href")).toBe(
      "/indexers/search",
    );
    expect(document.querySelector("video")).toBeNull();
  });

  it("says a stream that is gone has ended", async () => {
    mockApi({
      "GET /stream/{id}": {
        status: 404,
        body: { error: { code: "not_found", message: "Not found.", request_id: "r" } },
      },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    expect(await screen.findByText("This stream has ended")).toBeTruthy();
  });
});

describe("the codec check", () => {
  it("explains a video this browser cannot decode instead of playing it", async () => {
    setup(
      info("ready", ready({ video_codec: "hvc1.1.6.L120.90" })),
      async (t) => !t.includes("hvc1"),
    );
    expect(
      await screen.findByRole("heading", { name: "This browser cannot play this video" }),
    ).toBeTruthy();
    expect(screen.getByText(/HEVC \(H\.265\)/)).toBeTruthy();
    expect(screen.getByText(/usually plays in Safari/)).toBeTruthy();
    expect(hls.instances).toHaveLength(0);
    expect(document.querySelector("video")).toBeNull();
  });

  it("picks another audio track when the default one cannot be decoded, and says so", async () => {
    installMedia();
    const r = ready({
      audio: [
        { index: 0, codec: "ac-3", language: "eng", name: "", channels: 6, default: true },
        { index: 1, codec: "mp4a.40.2", language: "deu", name: "", channels: 2, default: false },
      ],
    });
    setup(info("ready", r), async (t) => !t.includes("ac-3"));
    expect(await screen.findByText(/cannot play the Dolby Digital \(AC-3\) sound/)).toBeTruthy();
    await waitFor(() =>
      expect(lastHls()?.loaded).toMatch(/\/api\/v1\/stream\/s1\/master\.m3u8\?audio=1$/),
    );
  });

  it("plays without sound, naming what is missing, when no track works", async () => {
    installMedia();
    setup(info("ready", ready()), async (t) => !t.includes("mp4a") && !t.includes("ac-3"));
    expect(
      await screen.findByText(/No sound: this browser cannot decode AAC, Dolby Digital \(AC-3\)/),
    ).toBeTruthy();
    await waitFor(() => expect(lastHls()?.loaded).toMatch(/master\.m3u8$/));
  });
});

describe("banners and live counters", () => {
  it("warns about missing articles and a slow provider", async () => {
    installMedia();
    setup(
      info(
        "ready",
        ready({
          health: {
            verdict: "degraded",
            missing: 2,
            sampled: 20,
            mbps: 1.5,
            bitrate_mbps: 3.2,
            slow: true,
          },
        }),
      ),
    );
    expect(
      await screen.findByText(
        /Some articles are missing from your providers \(2 of 20 checked\); expect short glitches/,
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        /download at 1\.5 MB\/s but this film needs about 3\.2 MB\/s; expect stalls/,
      ),
    ).toBeTruthy();
  });

  it("keeps polling while playing and shows the gaps that appear", async () => {
    installMedia();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { api } = setup((n) =>
      info(
        "ready",
        ready(n > 0 ? { missing_articles: 3, unavailable_articles: 1, gap_bytes: 2_000_000 } : {}),
      ),
    );
    await screen.findByRole("slider", { name: "Seek" });
    expect(screen.queryByText(/So far/)).toBeNull();
    const before = api.find("GET", "/stream/s1").length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_100);
    });
    await waitFor(() => expect(api.find("GET", "/stream/s1").length).toBeGreaterThan(before));
    expect(
      await screen.findByText(/So far 3 articles were missing and 1 could not be fetched/),
    ).toBeTruthy();
  });
});

describe("the player", () => {
  it("starts hls.js on the master playlist and plays", async () => {
    const calls = installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await waitFor(() => expect(hls.instances.length).toBeGreaterThan(0));
    const h = lastHls();
    expect(h?.loaded).toMatch(/\/api\/v1\/stream\/s1\/master\.m3u8\?audio=0$/);
    expect(h?.config.startPosition).toBe(-1);
    act(() => h?.emit("manifestParsed"));
    expect(calls.play).toBe(1);
    expect(h?.subtitleDisplay).toBe(false);
    expect(h?.subtitleTrack).toBe(-1);
  });

  it("recovers from network and media errors and gives up on others", async () => {
    installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await waitFor(() => expect(hls.instances.length).toBeGreaterThan(0));
    const h = lastHls();
    act(() => h?.emit("error", "error", { fatal: false, type: "networkError" }));
    expect(h?.startLoad).not.toHaveBeenCalled();
    act(() => h?.emit("error", "error", { fatal: true, type: "networkError" }));
    // The retry waits a moment instead of hammering the server.
    expect(h?.startLoad).not.toHaveBeenCalled();
    await waitFor(() => expect(h?.startLoad).toHaveBeenCalledTimes(1), { timeout: 3000 });
    act(() => h?.emit("error", "error", { fatal: true, type: "mediaError" }));
    expect(h?.recoverMediaError).toHaveBeenCalledTimes(1);
    act(() => h?.emit("error", "error", { fatal: true, type: "otherError" }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/stream could not be read/);
  });

  it("gives up when a fatal network error keeps coming back", async () => {
    installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await waitFor(() => expect(hls.instances.length).toBeGreaterThan(0));
    const h = lastHls();
    for (let i = 0; i < 6; i++) {
      act(() => h?.emit("error", "error", { fatal: true, type: "networkError" }));
    }
    expect((await screen.findByRole("alert")).textContent).toMatch(/stream could not be read/);
  });

  it("has labelled controls and a seek bar that says where it is", async () => {
    installMedia();
    setup();
    const seek = await screen.findByRole("slider", { name: "Seek" });
    expect(seek?.getAttribute("aria-valuemin")).toBe("0");
    expect(seek?.getAttribute("aria-valuemax")).toBe("7200");
    expect(seek?.getAttribute("aria-valuetext")).toBe("0:00 of 2:00:00");
    for (const name of [
      "Play",
      "Mute",
      "Volume",
      "Audio track",
      "Subtitles",
      "Playback speed",
      "Full screen",
    ]) {
      expect(screen.getByLabelText(name)).toBeTruthy();
    }
    const v = video();
    act(() => {
      (v as { currentTime: number }).currentTime = 125;
      v.dispatchEvent(new Event("timeupdate"));
    });
    expect(seek?.getAttribute("aria-valuenow")).toBe("125");
    expect(seek?.getAttribute("aria-valuetext")).toBe("2:05 of 2:00:00");
  });

  it("toggles play and pause from the button and from the keyboard", async () => {
    const calls = installMedia();
    const user = userEvent.setup();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await user.click(screen.getByRole("button", { name: "Play" }));
    expect(calls.play).toBe(1);
    expect(screen.getByRole("button", { name: "Pause" })).toBeTruthy();
    await user.keyboard(" ");
    expect(calls.pause).toBe(1);
    await user.keyboard("k");
    expect(calls.play).toBe(2);
  });

  it("seeks and mutes with the keys", async () => {
    installMedia();
    const user = userEvent.setup();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    const v = video();
    (v as { currentTime: number }).currentTime = 100;
    await user.keyboard("l");
    expect(v.currentTime).toBe(110);
    await user.keyboard("j");
    expect(v.currentTime).toBe(100);
    await user.keyboard("{ArrowRight}");
    expect(v.currentTime).toBe(105);
    await user.keyboard("{ArrowLeft}{ArrowLeft}");
    expect(v.currentTime).toBe(95);
    await user.keyboard("m");
    expect(v.muted).toBe(true);
    expect(screen.getByRole("button", { name: "Unmute" })).toBeTruthy();
    await user.keyboard("m");
    expect(v.muted).toBe(false);
    v.volume = 0.5;
    await user.keyboard("{ArrowUp}");
    expect(v.volume).toBeCloseTo(0.6);
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(v.volume).toBeCloseTo(0.4);
  });

  it("does not take keys meant for a form field", async () => {
    installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    const v = video();
    (v as { currentTime: number }).currentTime = 100;
    const volume = screen.getByLabelText("Volume");
    fireEvent.keyDown(volume, { key: "l" });
    expect(v.currentTime).toBe(100);
    fireEvent.keyDown(document, { key: "l", ctrlKey: true });
    expect(v.currentTime).toBe(100);
  });

  it("seeks where the seek bar is clicked, Home and End included", async () => {
    installMedia();
    setup();
    const seek = await screen.findByRole("slider", { name: "Seek" });
    video(); // gives the element a settable position before the component writes to it
    seek.getBoundingClientRect = () => ({
      left: 0,
      width: 200,
      top: 0,
      right: 200,
      bottom: 8,
      height: 8,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    seek.dispatchEvent(new MouseEvent("pointerdown", { clientX: 50, bubbles: true, buttons: 1 }));
    expect(video().currentTime).toBeCloseTo(1800);
    fireEvent.keyDown(seek, { key: "End" });
    expect(video().currentTime).toBe(7200);
    fireEvent.keyDown(seek, { key: "Home" });
    expect(video().currentTime).toBe(0);
  });

  it("shows when it waits for Usenet", async () => {
    installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    act(() => video().dispatchEvent(new Event("waiting")));
    expect(screen.getByRole("status", { name: "" }).textContent).toContain("Waiting for Usenet…");
    act(() => video().dispatchEvent(new Event("playing")));
    expect(screen.queryByText("Waiting for Usenet…")).toBeNull();
  });

  it("changes the speed", async () => {
    installMedia();
    const user = userEvent.setup();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await user.click(screen.getByRole("button", { name: "Playback speed" }));
    await user.click(screen.getByRole("menuitemradio", { name: "1.5×" }));
    expect(video().playbackRate).toBe(1.5);
    expect(screen.getByRole("button", { name: "Playback speed" }).textContent).toContain("1.5×");
  });
});

describe("audio and subtitles", () => {
  it("lists the audio tracks and loads the other playlist at the same place", async () => {
    installMedia();
    const user = userEvent.setup();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await waitFor(() => expect(hls.instances.length).toBeGreaterThan(0));
    const first = lastHls();
    (video() as { currentTime: number }).currentTime = 321;
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    const items = screen.getAllByRole("menuitemradio");
    expect(items.map((i) => i.textContent)).toEqual([
      "ENG · AAC · 6 channels",
      "Deutsch · Dolby Digital (AC-3) · stereo",
    ]);
    expect(items[0]?.getAttribute("aria-checked")).toBe("true");
    await user.click(items[1] as HTMLElement);
    await waitFor(() => expect(first?.destroyed).toBe(true));
    const next = lastHls();
    expect(next).not.toBe(first);
    expect(next?.loaded).toMatch(/master\.m3u8\?audio=1$/);
    expect(next?.config.startPosition).toBe(321);
  });

  it("turns a subtitle track on through hls.js and off again", async () => {
    installMedia();
    const user = userEvent.setup();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    await waitFor(() => expect(hls.instances.length).toBeGreaterThan(0));
    const h = lastHls();
    await user.click(screen.getByRole("button", { name: "Subtitles" }));
    expect(screen.getAllByRole("menuitemradio").map((i) => i.textContent)).toEqual([
      "Off",
      "English",
    ]);
    await user.click(screen.getByRole("menuitemradio", { name: "English" }));
    expect(h?.subtitleTrack).toBe(0);
    expect(h?.subtitleDisplay).toBe(true);
    await user.click(screen.getByRole("button", { name: "Subtitles" }));
    await user.click(screen.getByRole("menuitemradio", { name: "Off" }));
    expect(h?.subtitleTrack).toBe(-1);
    expect(h?.subtitleDisplay).toBe(false);
  });

  it("has no menus for tracks that do not exist", async () => {
    installMedia();
    setup(info("ready", ready({ audio: [], subtitles: [] })));
    await screen.findByRole("slider", { name: "Seek" });
    expect(screen.queryByLabelText("Audio track")).toBeNull();
    expect(screen.queryByLabelText("Subtitles")).toBeNull();
    expect(lastHls()?.loaded).toMatch(/master\.m3u8$/);
  });
});

describe("leaving and resuming", () => {
  it("stops the stream when the page is left, but not for a quick remount", async () => {
    installMedia();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { api, unmount } = setup();
    await screen.findByRole("slider", { name: "Seek" });
    unmount();
    expect(deletes(api)).toHaveLength(0);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_100);
    });
    expect(deletes(api)).toHaveLength(1);
    const call = deletes(api)[0] as Call;
    expect(call.headers.get("content-type")).toBe("application/json");
  });

  it("does not stop a stream that is back within the grace time", async () => {
    installMedia();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const first = setup();
    await screen.findByRole("slider", { name: "Seek" });
    first.unmount();
    const second = renderPage(<WatchPage supported={yes} />, {
      path: "/watch/s1",
      route: "/watch/:id",
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_500);
    });
    expect(deletes(first.api)).toHaveLength(0);
    second.unmount();
  });

  it("stops the stream at once when the tab is closed", async () => {
    installMedia();
    const { api } = setup();
    await screen.findByRole("slider", { name: "Seek" });
    window.dispatchEvent(new Event("pagehide"));
    await waitFor(() => expect(deletes(api)).toHaveLength(1));
  });

  it("offers to resume where the release was left and applies the choice", async () => {
    installMedia();
    savePosition("Film.2020.1080p.WEB", 2472, 7200, 1);
    const user = userEvent.setup();
    setup();
    expect(
      await screen.findByRole("heading", { name: "Continue where you stopped?" }),
    ).toBeTruthy();
    expect(hls.instances).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Resume at 41:12" }));
    await screen.findByRole("slider", { name: "Seek" });
    expect(lastHls()?.config.startPosition).toBe(2472);
  });

  it("starts over when asked to", async () => {
    installMedia();
    savePosition("Film.2020.1080p.WEB", 2472, 7200, 1);
    const user = userEvent.setup();
    setup();
    await user.click(await screen.findByRole("button", { name: "Start over" }));
    await screen.findByRole("slider", { name: "Seek" });
    expect(lastHls()?.config.startPosition).toBe(-1);
  });

  it("saves the position while playing", async () => {
    installMedia();
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    act(() => {
      (video() as { currentTime: number }).currentTime = 900;
      video().dispatchEvent(new Event("timeupdate"));
    });
    const stored = JSON.parse(localStorage.getItem("predatarr.watch.resume") ?? "{}") as Record<
      string,
      { t: number }
    >;
    expect(stored["Film.2020.1080p.WEB"]?.t).toBe(900);
  });
});

describe("browsers without hls.js support", () => {
  it("uses the browser's own HLS where it has it", async () => {
    installMedia();
    hls.supported = false;
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("maybe");
    vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
    setup();
    await screen.findByRole("slider", { name: "Seek" });
    expect(hls.instances).toHaveLength(0);
    expect(video().getAttribute("src")).toMatch(/master\.m3u8\?audio=0$/);
  });

  it("says so when nothing can play HLS", async () => {
    hls.supported = false;
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("");
    setup();
    expect((await screen.findByRole("alert")).textContent).toMatch(/cannot play streams/);
  });
});
