import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockApi, type Call } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import type { Ready, Supported } from "./codec";
import { savePosition } from "./resume";
import type { StreamInfo } from "./stream";
import { WatchPage } from "./WatchPage";

// The page hands the playing part to the player (Player.test.tsx covers that one); here it is a
// marker that shows what the page decided: which audio track and where to start.
vi.mock("./Player", () => ({
  Player: (p: { id: string; initialAudio: number | null; startAt: number }) => (
    <div
      role="region"
      aria-label="Player"
      data-id={p.id}
      data-audio={String(p.initialAudio)}
      data-start={p.startAt}
    />
  ),
}));

const player = () => screen.findByRole("region", { name: "Player" });

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: "Film.2020.1080p.WEB",
    resume_key: "opaque",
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
    video_converted: false,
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
  saveable: false,
  library_id: null,
});

const yes: Supported = async () => true;

function setup(
  get: StreamInfo | ((n: number) => StreamInfo) = info("ready", ready()),
  supported: Supported = yes,
  path = "/watch/s1",
) {
  let n = 0;
  const api = mockApi({
    "GET /stream/{id}": () => ({ status: 200, body: typeof get === "function" ? get(n++) : get }),
    "DELETE /stream/{id}": { status: 204 },
  });
  const view = renderPage(<WatchPage supported={supported} />, { path, route: "/watch/:id" });
  return { api, ...view };
}

const deletes = (api: ReturnType<typeof mockApi>) => api.find("DELETE", "/stream/s1");

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("preparing and failing", () => {
  it("shows the phase it is in and moves on to the player", async () => {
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
    expect(await player()).toBeTruthy();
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

  it("saves the NZB once it arrived, whatever became of the stream, and says so", async () => {
    const user = userEvent.setup();
    const api = mockApi({
      "GET /stream/{id}": {
        status: 200,
        body: {
          ...info("failed", undefined, { code: "unsupported", message: "No." }),
          saveable: true,
        },
      },
      "DELETE /stream/{id}": { status: 204 },
      "POST /stream/{id}/save": { status: 201, body: { id: 7 } },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    await user.click(await screen.findByRole("button", { name: "Save NZB" }));
    expect(await screen.findByText("Saved to the NZB library")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Save NZB" })).toBeNull();
    expect(api.find("POST", "/stream/s1/save")).toHaveLength(1);
  });

  it("offers no save before the NZB is there", async () => {
    setup(info("fetching_nzb"));
    await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(screen.queryByRole("button", { name: "Save NZB" })).toBeNull();
  });

  it("shows an entry that is already saved, and why a save failed", async () => {
    const user = userEvent.setup();
    setup({ ...info("ready", ready()), saveable: true, library_id: 3 });
    expect(await screen.findByText("Saved to the NZB library")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Saved/ })).toBeNull();
    cleanup();

    mockApi({
      "GET /stream/{id}": { status: 200, body: { ...info("probing"), saveable: true } },
      "DELETE /stream/{id}": { status: 204 },
      "POST /stream/{id}/save": {
        status: 409,
        body: {
          error: { code: "library_full", message: "The NZB library is full.", request_id: "r" },
        },
      },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    await user.click(await screen.findByRole("button", { name: "Save NZB" }));
    expect(await screen.findByText(/The NZB library is full/)).toBeTruthy();
  });

  it("goes back to the library, and skips the indexer step, for a stream started there", async () => {
    setup(info("probing"), yes, "/watch/s1?from=library");
    const steps = await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(within(steps).queryByText(/Getting the release file/)).toBeNull();
    expect(screen.getByRole("link", { name: "Stop and go back" }).getAttribute("href")).toBe(
      "/nzb-library",
    );
  });

  it("keeps a playing film through a failed poll, and keeps polling", async () => {
    let n = 0;
    const api = mockApi({
      "GET /stream/{id}": () =>
        n++ === 0
          ? { status: 200, body: info("ready", ready()) }
          : { status: 500, body: { error: { code: "internal", message: "x" } } },
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    expect(await player()).toBeTruthy();
    await act(async () => {
      await new Promise((done) => setTimeout(done, 5_200));
    });
    expect(api.find("GET", "/stream/s1").length).toBeGreaterThan(1);
    expect(screen.getByRole("region", { name: "Player" })).toBeTruthy();
    expect(screen.queryByText("Could not reach the stream")).toBeNull();
  });

  it("keeps the release's name out of the tab's title, and so the browser's history", async () => {
    setup();
    expect(await screen.findByRole("heading", { name: "Film.2020.1080p.WEB" })).toBeTruthy();
    expect(document.title).not.toContain("Film");
    expect(document.title).toContain("Watch");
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
    expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
  });

  it("plays a refused High 10 film after Try anyway, under the accepted name", async () => {
    setup(
      info("ready", ready({ video_codec: "avc1.6e0032", audio: [] })),
      async (t) => !t.includes("avc1.6e"),
    );
    expect(await screen.findByText(/10-bit H\.264 \(High 10 profile\)/)).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Try anyway" }));
    expect(await player()).toBeTruthy();
  });

  it("offers no Try anyway for a video the browser refuses under every name", async () => {
    setup(info("ready", ready({ video_codec: "avc1.6e0032" })), async () => false);
    await screen.findByRole("heading", { name: "This browser cannot play this video" });
    expect(screen.queryByRole("button", { name: "Try anyway" })).toBeNull();
  });

  it("picks another audio track when the default one cannot be decoded, and says so", async () => {
    const r = ready({
      audio: [
        { index: 0, codec: "ac-3", language: "eng", name: "", channels: 6, default: true },
        { index: 1, codec: "mp4a.40.2", language: "deu", name: "", channels: 2, default: false },
      ],
    });
    setup(info("ready", r), async (t) => !t.includes("ac-3"));
    expect(await screen.findByText(/cannot play the Dolby Digital \(AC-3\) sound/)).toBeTruthy();
    expect((await player()).getAttribute("data-audio")).toBe("1");
  });

  it("plays without sound, naming what is missing, when no track works", async () => {
    setup(info("ready", ready()), async (t) => !t.includes("mp4a") && !t.includes("ac-3"));
    expect(
      await screen.findByText(/No sound: this browser cannot decode AAC, Dolby Digital \(AC-3\)/),
    ).toBeTruthy();
    expect((await player()).getAttribute("data-audio")).toBe("null");
  });
});

describe("banners and live counters", () => {
  it("says when the film is converted on the server", async () => {
    setup(info("ready", ready({ video_converted: true })));
    expect(await screen.findByText(/converted for your browser on the server/)).toBeTruthy();
  });

  it("says nothing about conversion for a film that is only repackaged", async () => {
    setup();
    await player();
    expect(screen.queryByText(/converted for your browser/)).toBeNull();
  });

  it("warns about missing articles and a slow provider", async () => {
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
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { api } = setup((n) =>
      info(
        "ready",
        ready(n > 0 ? { missing_articles: 3, unavailable_articles: 1, gap_bytes: 2_000_000 } : {}),
      ),
    );
    await player();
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

describe("leaving and resuming", () => {
  it("stops the stream when the page is left, but not for a quick remount", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { api, unmount } = setup();
    await player();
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
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const first = setup();
    await player();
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
    const { api } = setup();
    await player();
    window.dispatchEvent(new Event("pagehide"));
    await waitFor(() => expect(deletes(api)).toHaveLength(1));
  });

  it("offers to resume where the release was left and applies the choice", async () => {
    savePosition("opaque", 2472, 7200, 1);
    const user = userEvent.setup();
    setup();
    expect(
      await screen.findByRole("heading", { name: "Continue where you stopped?" }),
    ).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Resume at 41:12" }));
    expect((await player()).getAttribute("data-start")).toBe("2472");
  });

  it("starts over when asked to", async () => {
    savePosition("opaque", 2472, 7200, 1);
    const user = userEvent.setup();
    setup();
    await user.click(await screen.findByRole("button", { name: "Start over" }));
    expect((await player()).getAttribute("data-start")).toBe("0");
  });
});
