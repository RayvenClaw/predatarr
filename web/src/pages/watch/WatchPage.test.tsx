import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ShownError } from "../../api/client";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import type { Ready, Supported } from "./codec";
import { loadOrigin, saveOrigin } from "./origin";
import { savePosition } from "./resume";
import { progress } from "./steps.fixture";
import type { StreamInfo } from "./stream";
import { StreamDetails } from "./StreamSteps";
import { LibraryWatchPage, WatchPage } from "./WatchPage";

// The page hands the playing part to the player (Player.test.tsx covers that one); here it is a
// marker that shows what the page decided: which audio track and where to start.
vi.mock("./Player", () => ({
  Player: (p: {
    id: string;
    initialAudio: number | null;
    startAt: number;
    onCanPlay?: () => void;
    onVideo?: (v: HTMLVideoElement | null) => void;
    onFrame?: () => void;
  }) => (
    <div
      role="region"
      aria-label="Player"
      data-id={p.id}
      data-audio={String(p.initialAudio)}
      data-start={p.startAt}
    >
      <button type="button" onClick={p.onCanPlay}>
        first picture
      </button>
      <button type="button" onClick={() => p.onVideo?.(film.video as HTMLVideoElement)}>
        video attached
      </button>
      {p.onFrame && (
        <button type="button" onClick={p.onFrame}>
          pause button
        </button>
      )}
    </div>
  ),
}));

const player = () => screen.findByRole("region", { name: "Player" });

const film = vi.hoisted(() => ({
  video: {} as unknown,
  grab: vi.fn(),
}));

vi.mock("./frame", async (real) => ({
  ...(await real<typeof import("./frame")>()),
  grabFrame: film.grab,
}));

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: "Film.2020.1080p.WEB",
    resume_key: "opaque",
    copy_key: "opaque",
    duration_ms: 7_200_000,
    segments: 1500,
    video_codec: "avc1.640028",
    width: 1920,
    height: 1080,
    frame_rate: 23.976,
    video_range: "SDR",
    audio: [
      {
        index: 0,
        codec: "mp4a.40.2",
        language: "eng",
        name: "",
        channels: 6,
        sample_rate: 48_000,
        default: true,
        converted_from: null,
      },
      {
        index: 1,
        codec: "ac-3",
        language: "deu",
        name: "Deutsch",
        channels: 2,
        sample_rate: 44_100,
        default: false,
        converted_from: null,
      },
    ],
    subtitles: [
      {
        index: 0,
        language: "eng",
        name: "English",
        default: false,
        forced: false,
        external: false,
      },
    ],
    image_subtitles: [],
    chapters: [],
    health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
    video_converted: false,
    previews: false,
    missing_articles: 0,
    unavailable_articles: 0,
    gap_bytes: 0,
    silent_audio_frames: 0,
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
  library_poster: false,
  file_name: null,
  download_stopped: false,
  browsable: false,
  notice: null,
  unlockable: false,
  progress: progress(),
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
    "POST /stream/{id}/detach": { status: 204 },
  });
  const view = renderPage(<WatchPage supported={supported} />, { path, route: "/watch/:id" });
  return { api, ...view };
}

const deletes = (api: ReturnType<typeof mockApi>) => api.find("DELETE", "/stream/s1");

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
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

  it("asks often in the first seconds, so a ready stream is not left waiting, then less", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let elapsed = 100;
    const { api } = setup(() => ({
      ...info("probing"),
      progress: progress({ elapsed_ms: elapsed }),
    }));
    const polls = () => api.find("GET", "/stream/s1").length;
    const during = async (ms: number) => {
      const before = polls();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
      });
      return polls() - before;
    };
    await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(await during(1_500)).toBeGreaterThanOrEqual(6);
    elapsed = 20_000;
    await during(500);
    expect(await during(3_000)).toBeLessThanOrEqual(7);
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

  it("tries another copy from the search the stream came from", async () => {
    const search = "a".repeat(32);
    saveOrigin("s1", { search, row: 4, tried: [1] });
    const failed = info("failed", undefined, { code: "incomplete", message: "Gone." });
    const next = { ...info("probing"), id: "s2" };
    const api = mockApi({
      "GET /stream/{id}": (_c, p) => ({ status: 200, body: p.id === "s2" ? next : failed }),
      "DELETE /stream/{id}": { status: 204 },
      "POST /stream/{id}/detach": { status: 204 },
      "POST /stream/{id}/another": { status: 200, body: { stream: next, row: 9 } },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    await userEvent.click(await screen.findByRole("button", { name: "Try another copy" }));
    await waitFor(() => expect(currentLocation()).toBe("/watch/s2"));
    expect(api.find("POST", "/stream/s1/another")[0]?.body).toEqual({ search, row: 4, tried: [1] });
    // The next one remembers both rows as tried.
    expect(loadOrigin("s2")).toEqual({ search, row: 9, tried: [1, 4] });
  });

  it("offers no other copy for a stream not started from a search", async () => {
    setup(info("failed", undefined, { code: "x", message: "No." }));
    expect(await screen.findByText("This release cannot be streamed")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try another copy" })).toBeNull();
  });

  it("says when no other copy could be found", async () => {
    saveOrigin("s1", { search: "b".repeat(32), row: 0, tried: [] });
    mockApi({
      "GET /stream/{id}": {
        status: 200,
        body: info("failed", undefined, { code: "x", message: "No." }),
      },
      "DELETE /stream/{id}": { status: 204 },
      "POST /stream/{id}/detach": { status: 204 },
      "POST /stream/{id}/another": {
        status: 404,
        body: apiError(
          "no_other_copy",
          "No other copy of this film or episode in the search could be streamed.",
        ),
      },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    await userEvent.click(await screen.findByRole("button", { name: "Try another copy" }));
    expect(await screen.findByText(/No other copy of this film or episode/)).toBeTruthy();
  });

  it("shows where a failed stream stopped, what it found and the code", async () => {
    setup({
      ...info("failed", undefined, { code: "unsupported", message: "No." }),
      file_name: "Film.mkv",
      progress: progress({
        timeline: [
          { phase: "fetching_nzb", at_ms: 0 },
          { phase: "probing", at_ms: 300 },
          { phase: "checking", at_ms: 900 },
          { phase: "opening", at_ms: 1_000 },
          { phase: "failed", at_ms: 3_000 },
        ],
        work: { what: "index", done: 0, total: 0 },
        bytes_read: 2_048,
        file: {
          container: "avi",
          packing: "rar",
          compressed: true,
          encrypted: false,
          size: 1_073_741_824,
          posted_files: 40,
        },
      }),
    });
    const steps = await screen.findByRole("list", { name: "Getting the stream ready" });
    const stopped = within(steps)
      .getByText(/Reading the video/)
      .closest("li");
    expect(stopped?.getAttribute("data-state")).toBe("failed");
    expect(stopped?.textContent).toContain("2.0 KB of the file read");
    expect(stopped?.textContent).toContain("2 s");
    expect(screen.getByText("Error code: unsupported")).toBeTruthy();
    expect(screen.getByText("AVI")).toBeTruthy();
    expect(screen.getAllByText(/RAR archive, 40 volumes, compressed/).length).toBeGreaterThan(0);
    expect(screen.getAllByText("Film.mkv").length).toBe(2);
  });

  it("says what a stuck stream is waiting for, and names the file before it plays", async () => {
    setup({
      ...info("probing"),
      file_name: "Film.mkv",
      progress: progress({
        quiet_ms: 30_000,
        work: { what: "files", done: 3, total: 12 },
        providers: [
          {
            name: "news",
            in_use: 0,
            max_connections: 20,
            breaker: "open",
            retry_in_ms: 4_000,
            dials_failed: 5,
          },
        ],
      }),
    });
    expect(await screen.findByText(/File 3 of 12/)).toBeTruthy();
    expect(screen.getByText(/Nothing has moved for 30 s/).textContent).toContain(
      "providers are not answering",
    );
    expect(
      screen.getByText(/0 of 20 connections in use \(whole server\), not answering/),
    ).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Film.mkv" })).toBeTruthy();
  });

  it("says a saved film plays from this server, and leaves the providers out", async () => {
    setup({
      ...info("ready", ready()),
      progress: progress({
        on_disk: "all",
        nzb: { files: 1, articles: 10, encoded_bytes: 1 },
        checked: { verdict: "ok", missing: 0, sampled: 10, mbps: 12 },
        providers: [
          { name: "news", in_use: 8, max_connections: 20, breaker: "closed", dials_failed: 0 },
        ],
      }),
    });
    await player();
    expect(screen.getByText("About this stream, from this server")).toBeTruthy();
    expect(screen.getByText("This server's disk, nothing from Usenet")).toBeTruthy();
    expect(screen.queryByText("Provider news")).toBeNull();
    expect(screen.queryByText("Download speed")).toBeNull();
  });

  it("folds the steps away once the film can play, and tells the file's details", async () => {
    const user = userEvent.setup();
    setup({
      ...info("ready", ready()),
      progress: progress({
        segments_built: 1,
        last_build_ms: 1_500,
        file: {
          container: "ebml",
          packing: "file",
          compressed: false,
          encrypted: false,
          size: 1_048_576,
          posted_files: 1,
        },
      }),
    });
    await player();
    const steps = await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(within(steps).getByText(/Built in 1.5 s/)).toBeTruthy();
    expect(steps.closest("details")).toBeNull();

    await user.click(screen.getByRole("button", { name: "first picture" }));
    expect(screen.getByText("How the stream started").closest("details")?.open).toBe(false);
    expect(screen.getByText("Matroska (MKV, WebM)")).toBeTruthy();
    expect(screen.getByText(/H.264 \(avc1.640028\), 1920×1080, 23.98 fps, SDR/)).toBeTruthy();
    expect(screen.getByText("As it is, not converted")).toBeTruthy();
    expect(screen.getByText(/Deutsch · Dolby Digital \(AC-3\) · stereo · 44.1 kHz/)).toBeTruthy();
    expect(screen.getByText("English · ENG")).toBeTruthy();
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

  describe("a frame as the poster", () => {
    const frame = { blob: new Blob([new Uint8Array([0xab])]), url: "data:image/webp;base64,qw==" };
    const running = () => ({
      readyState: 4,
      videoWidth: 1920,
      videoHeight: 1080,
      currentTime: 600,
      paused: false,
      pause: vi.fn(),
      play: vi.fn(async () => {}),
    });
    const stop = () => screen.getByRole("link", { name: "Stop and go back" });

    async function watching(over: Partial<StreamInfo>, routes = {}) {
      const user = userEvent.setup();
      const video = running();
      film.video = video;
      film.grab.mockReset();
      film.grab.mockResolvedValue(frame);
      const api = mockApi({
        "GET /stream/{id}": { status: 200, body: { ...info("ready", ready()), ...over } },
        "DELETE /stream/{id}": { status: 204 },
        "POST /stream/{id}/save": { status: 201, body: { id: 7 } },
        "PUT /nzb-library/{id}/poster": { status: 200, body: { id: 7 } },
        ...routes,
      });
      renderPage(<WatchPage supported={yes} />, {
        path: "/watch/s1?from=library",
        route: "/watch/:id",
      });
      await player();
      await user.click(screen.getByRole("button", { name: "video attached" }));
      return { user, api, video };
    }

    it("asks on stopping an entry with no poster, and stores the frame before leaving", async () => {
      const { user, api, video } = await watching({ library_id: 3 });
      await user.click(stop());
      const dialog = await screen.findByRole("dialog");
      expect(video.pause).toHaveBeenCalled();
      expect(currentLocation()).toContain("/watch/s1");
      expect(within(dialog).getByRole("img", { name: "The frame on screen" })).toBeTruthy();
      await user.click(within(dialog).getByRole("button", { name: "Use as poster and stop" }));
      await waitFor(() => expect(currentLocation()).toBe("/nzb-library"));
      expect(api.find("PUT", "/nzb-library/3/poster")[0]?.body).toEqual({ data: "ab" });
      expect(api.find("POST", "/stream/s1/save")).toHaveLength(0);
    });

    it("can stop without one, or go on watching where it was", async () => {
      const { user, api, video } = await watching({ library_id: 3 });
      await user.click(stop());
      await user.click(await screen.findByRole("button", { name: "Keep watching" }));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(video.play).toHaveBeenCalled();
      expect(currentLocation()).toContain("/watch/s1");

      await user.click(stop());
      await user.click(await screen.findByRole("button", { name: "Stop without poster" }));
      await waitFor(() => expect(currentLocation()).toBe("/nzb-library"));
      expect(api.find("PUT", "/nzb-library/3/poster")).toHaveLength(0);
    });

    it("leaves at once when there is nothing to ask", async () => {
      const { user } = await watching({ library_id: 3, library_poster: true });
      await user.click(stop());
      await waitFor(() => expect(currentLocation()).toBe("/nzb-library"));
      expect(film.grab).not.toHaveBeenCalled();
      cleanup();

      // Trying out releases from the search must not ask each time.
      await watching({ saveable: true });
      await user.click(stop());
      await waitFor(() => expect(currentLocation()).toBe("/nzb-library"));
      expect(screen.queryByRole("dialog")).toBeNull();
      cleanup();

      const blackout = await watching({ library_id: 3 });
      film.grab.mockRejectedValue(new Error("black"));
      await blackout.user.click(stop());
      await waitFor(() => expect(currentLocation()).toBe("/nzb-library"));
    });

    it("takes the frame while paused, saving a release that is not in the library yet", async () => {
      const { user, api } = await watching({ saveable: true });
      await user.click(screen.getByRole("button", { name: "pause button" }));
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).getByText(/saved to the library along with it/)).toBeTruthy();
      await user.click(within(dialog).getByRole("button", { name: "Use as poster" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(api.find("POST", "/stream/s1/save")).toHaveLength(1);
      expect(api.find("PUT", "/nzb-library/7/poster")).toHaveLength(1);
      expect(await screen.findByText("Has a poster")).toBeTruthy();
      expect(currentLocation()).toContain("/watch/s1");
    });

    it("offers no frame where there is nowhere to put it, and says why one failed", async () => {
      await watching({ saveable: false });
      expect(screen.queryByRole("button", { name: "pause button" })).toBeNull();
      cleanup();

      const { user } = await watching({ library_id: 3 });
      film.grab.mockRejectedValue(new ShownError("This frame is black."));
      await user.click(screen.getByRole("button", { name: "pause button" }));
      expect(await screen.findByText(/This frame is black/)).toBeTruthy();
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("keeps the dialog open when the poster cannot be stored", async () => {
      const { user } = await watching(
        { library_id: 3 },
        {
          "PUT /nzb-library/{id}/poster": {
            status: 413,
            body: { error: { code: "too_large", message: "Too large.", request_id: "r" } },
          },
        },
      );
      await user.click(stop());
      await user.click(await screen.findByRole("button", { name: "Use as poster and stop" }));
      expect(await screen.findByText(/Too large/)).toBeTruthy();
      expect(currentLocation()).toContain("/watch/s1");
    });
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

  it("names the NZB library, not the Library page, as the way back", async () => {
    mockApi({
      "GET /stream/{id}": {
        status: 404,
        body: { error: { code: "not_found", message: "Not found.", request_id: "r" } },
      },
    });
    renderPage(<WatchPage supported={yes} />, {
      path: "/watch/s1?from=library",
      route: "/watch/:id",
    });
    const back = await screen.findByRole("link", { name: "Back to the NZB library" });
    expect(back.getAttribute("href")).toBe("/nzb-library");
    expect(screen.getByText(/Start it again from the NZB library/)).toBeTruthy();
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
    expect(screen.getByText(/The video is HEVC \(H\.265\)/)).toBeTruthy();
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
        {
          index: 0,
          codec: "ac-3",
          language: "eng",
          name: "",
          channels: 6,
          sample_rate: 48_000,
          default: true,
          converted_from: null,
        },
        {
          index: 1,
          codec: "mp4a.40.2",
          language: "deu",
          name: "",
          channels: 2,
          sample_rate: 48_000,
          default: false,
          converted_from: null,
        },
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
        /download at 1\.5 MB\/s but this video needs about 3\.2 MB\/s; expect stalls/,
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

describe("sound the server could not decode", () => {
  it("says so once converted frames came out silent, and not before", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    setup((n) => info("ready", ready(n > 0 ? { silent_audio_frames: 12 } : {})));
    await player();
    expect(screen.queryByText(/cannot decode yet/)).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_100);
    });
    expect(await screen.findByText(/uses a coding this server cannot decode yet/)).toBeTruthy();
  });
});

describe("downloading the video", () => {
  it("links the file once the stream is ready, not before", async () => {
    setup((n) => (n === 0 ? info("opening") : info("ready", ready())));
    await screen.findByText("Preparing the stream…");
    expect(screen.queryByRole("link", { name: "Download video" })).toBeNull();
    const link = await screen.findByRole("link", { name: "Download video" });
    expect(link.getAttribute("href")).toMatch(/\/api\/v1\/stream\/s1\/download$/);
    expect(link.hasAttribute("download")).toBe(true);
  });

  it("offers it to a browser that cannot play the film", async () => {
    setup(
      info("ready", ready({ video_codec: "hvc1.1.6.L120.90" })),
      async (t) => !t.includes("hvc1"),
    );
    await screen.findByRole("heading", { name: "This browser cannot play this video" });
    expect(screen.getByRole("link", { name: "Download video" })).toBeTruthy();
  });

  it("says when a download stopped short, and why", async () => {
    setup({ ...info("ready", ready()), download_stopped: true });
    expect((await screen.findByRole("alert")).textContent).toContain("the file is incomplete");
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

  it("keeps the stream for a return when the tab is closed or reloaded", async () => {
    const { api } = setup();
    await player();
    window.dispatchEvent(new Event("pagehide"));
    await waitFor(() => expect(api.find("POST", "/stream/s1/detach")).toHaveLength(1));
    expect(deletes(api)).toHaveLength(0);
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

  it("finds a place this browser kept under the release before places were kept per film", async () => {
    savePosition("old-release", 2472, 7200, 1);
    setup(info("ready", ready({ resume_key: "film", copy_key: "old-release" })));
    expect(await screen.findByRole("button", { name: "Resume at 41:12" })).toBeTruthy();
  });

  it("starts over when asked to", async () => {
    savePosition("opaque", 2472, 7200, 1);
    const user = userEvent.setup();
    setup();
    await user.click(await screen.findByRole("button", { name: "Start over" }));
    expect((await player()).getAttribute("data-start")).toBe("0");
  });
});

describe("the way back to the library", () => {
  const backTo = async (back: string) => {
    setup(info("probing"), yes, `/watch/s1?from=library&back=${encodeURIComponent(back)}`);
    const link = await screen.findByRole("link", { name: "Stop and go back" });
    return link.getAttribute("href");
  };

  it("returns to the folder and sort the stream was started from", async () => {
    expect(await backTo("/nzb-library?folder=7&sort=size")).toBe("/nzb-library?folder=7&sort=size");
  });

  it.each([
    "https://evil.example/",
    "//evil.example/nzb-library",
    "/\\evil.example",
    "/nzb-library/../settings",
    "/nzb-library.evil?folder=7",
    "/settings",
    "javascript:alert(1)",
    "/nzb-library?folder=7#x",
    "/nzb-library?folder=<b>",
    `/nzb-library?sort=${"a".repeat(200)}`,
  ])("ignores %s", async (back) => {
    expect(await backTo(back)).toBe("/nzb-library");
  });

  it("does not take a place from a stream not started in the library", async () => {
    setup(info("probing"), yes, "/watch/s1?back=%2Fnzb-library%3Ffolder%3D7");
    const link = await screen.findByRole("link", { name: "Stop and go back" });
    expect(link.getAttribute("href")).toBe("/indexers/search");
  });
});

describe("an encrypted release", () => {
  const locked = (message: string) => ({
    ...info("failed", undefined, { code: "needs_password", message }),
    unlockable: true,
  });

  function withPassword(reply: { status: number; body: unknown }) {
    const api = mockApi({
      "GET /stream/{id}": { status: 200, body: locked("The release is encrypted.") },
      "POST /stream/{id}/password": reply,
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    return api;
  }

  it("asks for the password, sends it and goes on preparing", async () => {
    const api = withPassword({ status: 200, body: info("probing") });
    const field = await screen.findByLabelText<HTMLInputElement>(/^Password/);
    expect(field.type).toBe("password");
    expect(field.autocomplete).toBe("off");
    const open = screen.getByRole<HTMLButtonElement>("button", { name: "Open the release" });
    expect(open.disabled).toBe(true);
    await userEvent.type(field, "s3cret");
    await userEvent.click(open);
    await waitFor(() => expect(api.find("POST", "/stream/s1/password")).toHaveLength(1));
    expect(api.find("POST", "/stream/s1/password")[0]?.body).toEqual({ password: "s3cret" });
    await waitFor(() => expect(screen.queryByLabelText(/^Password/)).toBeNull());
  });

  it("keeps the form and says why when the server refuses", async () => {
    withPassword({ status: 429, body: apiError("too_many_tries", "That was too many tries.") });
    await userEvent.type(await screen.findByLabelText(/^Password/), "guess");
    await userEvent.click(screen.getByRole("button", { name: "Open the release" }));
    expect(await screen.findByText(/That was too many tries\./)).toBeTruthy();
  });

  it("asks for nothing on a stream that cannot take a password", async () => {
    mockApi({
      "GET /stream/{id}": {
        status: 200,
        body: info("failed", undefined, { code: "x", message: "No." }),
      },
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    expect(await screen.findByText("This release cannot be streamed")).toBeTruthy();
    expect(screen.queryByLabelText(/^Password/)).toBeNull();
  });
});

describe("the files of a release", () => {
  const files = { entries: [], truncated: false };
  const browsable = (phase: string, r?: Ready, failure?: { code: string; message: string }) => ({
    ...info(phase, r, failure),
    browsable: true,
  });

  function withFiles(get: StreamInfo | ((n: number) => StreamInfo)) {
    let n = 0;
    const api = mockApi({
      "GET /stream/{id}": () => ({ status: 200, body: typeof get === "function" ? get(n++) : get }),
      "GET /stream/{id}/files": { status: 200, body: files },
      "POST /stream/{id}/browse": () => ({ status: 200, body: browsable("browse") }),
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<WatchPage supported={yes} />, { path: "/watch/s1", route: "/watch/:id" });
    return api;
  }

  it("shows the list of a release that has no video, with no failure and no player", async () => {
    withFiles(browsable("browse"));
    expect(await screen.findByText("Files in this release")).toBeTruthy();
    expect(screen.queryByText("This release cannot be streamed")).toBeNull();
    expect(screen.queryByRole("region", { name: "Player" })).toBeNull();
    // Nothing to browse again from the list itself.
    expect(screen.queryByRole("button", { name: "Browse files" })).toBeNull();
  });

  it("can be saved to the NZB library from its list, and opens as its list from there", async () => {
    const saved = { ...browsable("browse"), saveable: true };
    const api = mockApi({
      "GET /stream/{id}": { status: 200, body: saved },
      "GET /stream/{id}/files": { status: 200, body: files },
      "POST /stream/{id}/save": { status: 201, body: { id: 7 } },
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<WatchPage supported={yes} />, {
      path: "/watch/s1?from=library",
      route: "/watch/:id",
    });
    expect(await screen.findByText("Files in this release")).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /back/i })[0]?.getAttribute("href")).toBe(
      "/nzb-library",
    );
    await userEvent.click(screen.getByRole("button", { name: "Save NZB" }));
    await waitFor(() => expect(api.find("POST", "/stream/s1/save")).toHaveLength(1));
    expect(await screen.findByText("Saved to the NZB library")).toBeTruthy();
  });

  it("offers the list on a film that plays and on a release that failed", async () => {
    const api = withFiles(browsable("ready", ready()));
    expect(await player()).toBeTruthy();
    await userEvent.click(await screen.findByRole("button", { name: "Browse files" }));
    await waitFor(() => expect(api.find("POST", "/stream/s1/browse")).toHaveLength(1));
    cleanup();

    withFiles(browsable("failed", undefined, { code: "unsupported", message: "No." }));
    expect(await screen.findByText("This release cannot be streamed")).toBeTruthy();
    expect(await screen.findByRole("button", { name: "Browse files" })).toBeTruthy();
  });

  it("does not offer a list nobody read, or one while the film is still being prepared", async () => {
    withFiles(info("failed", undefined, { code: "incomplete", message: "No." }));
    expect(await screen.findByText("This release cannot be streamed")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Browse files" })).toBeNull();
    cleanup();

    withFiles(browsable("probing"));
    await screen.findByRole("list", { name: "Getting the stream ready" });
    expect(screen.queryByRole("button", { name: "Browse files" })).toBeNull();
  });
});

describe("what is fetched for the player before it asks", () => {
  const kept = () =>
    [...document.head.querySelectorAll<HTMLLinkElement>('link[rel="preload"][as="fetch"]')]
      .map((l) => l.getAttribute("href")?.replace(/^.*\/stream\//, "") ?? "")
      .filter((href) => href.startsWith("pre"));
  const film = (id: string) => ({ ...info("ready", ready()), id });

  it("is the playlists, the init and the first segment of the chosen sound", async () => {
    setup(film("pre1"), yes, "/watch/pre1");
    await player();
    expect(kept()).toEqual([
      "pre1/master.m3u8?audio=0",
      "pre1/index.m3u8?audio=0",
      "pre1/init.mp4?audio=0",
      "pre1/seg/0.m4s?audio=0",
    ]);
  });

  it("is nothing while the page asks where to go on, and no first segment for a later place", async () => {
    const user = userEvent.setup();
    savePosition("opaque", 1_000, 7_200, Date.now());
    setup(film("pre2"), yes, "/watch/pre2");
    const resume = await screen.findByRole("button", { name: /Resume at/ });
    // Another file of the release would play under the same addresses.
    expect(kept().filter((href) => href.startsWith("pre2"))).toEqual([]);
    await user.click(resume);
    await player();
    expect(kept().filter((href) => href.startsWith("pre2"))).toEqual([
      "pre2/master.m3u8?audio=0",
      "pre2/index.m3u8?audio=0",
      "pre2/init.mp4?audio=0",
    ]);
  });
});

describe("the library's own address", () => {
  const libraryPage = (start: Parameters<typeof mockApi>[0][string]) => {
    const api = mockApi({
      "POST /nzb-library/{id}/stream": start,
      "GET /stream/{id}": () => ({ status: 200, body: info("probing") }),
      "DELETE /stream/{id}": { status: 204 },
      "POST /stream/{id}/detach": { status: 204 },
    });
    const view = renderPage(<LibraryWatchPage supported={yes} />, {
      path: "/watch/library/7",
      route: "/watch/library/:entry",
    });
    return { api, ...view };
  };

  it("starts the entry's stream once and then shows it", async () => {
    const { api } = libraryPage({ status: 200, body: info("probing") });
    expect(await screen.findByRole("list", { name: "Getting the stream ready" })).toBeTruthy();
    expect(api.find("POST", "/nzb-library/7/stream")).toHaveLength(1);
  });

  it("shows the steps from the start's own answer, without asking again first", async () => {
    let answer = () => {};
    const held = new Promise<void>((done) => (answer = done));
    const api = mockApi({
      "POST /nzb-library/{id}/stream": { status: 200, body: info("probing") },
      "GET /stream/{id}": async () => {
        await held;
        return { status: 200, body: info("probing") };
      },
      "DELETE /stream/{id}": { status: 204 },
    });
    renderPage(<LibraryWatchPage supported={yes} />, {
      path: "/watch/library/7",
      route: "/watch/library/:entry",
    });
    expect(await screen.findByRole("list", { name: "Getting the stream ready" })).toBeTruthy();
    expect(api.find("POST", "/nzb-library/7/stream")).toHaveLength(1);
    answer();
  });

  it("starts at the moment the address names, without asking where to resume", async () => {
    savePosition("opaque", 600, 7200, Date.now());
    mockApi({
      "POST /nzb-library/{id}/stream": { status: 200, body: info("ready", ready()) },
      "GET /stream/{id}": { status: 200, body: info("ready", ready()) },
      "DELETE /stream/{id}": { status: 204 },
      "GET /moments/{id}": {
        status: 200,
        body: { library_id: 7, at_ms: 90_500, resume_key: "opaque", only_video: true },
      },
    });
    renderPage(<LibraryWatchPage supported={yes} />, {
      path: "/watch/library/7?from=moments&moment=5",
      route: "/watch/library/:entry",
    });
    expect((await player()).getAttribute("data-start")).toBe("90.5");
    await waitFor(() => expect(currentLocation()).toBe("/watch/library/7?from=moments"));
    expect(screen.getByRole("link", { name: "Stop and go back" }).getAttribute("href")).toBe(
      "/moments",
    );
  });

  it("says why it could not start and offers the way back", async () => {
    libraryPage({
      status: 429,
      body: apiError("stream_limit", "You already have a stream running. Stop it first."),
    });
    expect(await screen.findByText(/You already have a stream running/)).toBeTruthy();
    expect(screen.getByRole("link", { name: /Back to the NZB library/ })).toBeTruthy();
  });
});

describe("the subtitle tuner", () => {
  const tuner = () => screen.queryByText("Subtitle timing and looks");

  it("comes once a subtitle file is added to a film without subtitles of its own", async () => {
    const user = userEvent.setup();
    const tracks: { kind: string }[] = [];
    const list = Object.assign(new EventTarget(), { length: 0 });
    const add = (kind: string) => {
      tracks.push({ kind });
      Object.assign(list, { length: tracks.length, [tracks.length - 1]: { kind } });
      list.dispatchEvent(new Event("addtrack"));
    };
    film.video = { textTracks: list };
    setup(info("ready", ready({ subtitles: [] })));
    await player();
    expect(tuner()).toBeNull();
    await user.click(screen.getByRole("button", { name: "video attached" }));
    act(() => add("metadata"));
    expect(tuner()).toBeNull();
    act(() => add("subtitles"));
    expect(tuner()).not.toBeNull();
  });

  it("is there from the start when the film has subtitles", async () => {
    setup();
    await player();
    expect(tuner()).not.toBeNull();
  });
});

describe("about this stream", () => {
  it("says None for audio when the only tracks listed are conversions", () => {
    const converted = {
      index: 2,
      codec: "flac",
      language: "eng",
      name: "",
      channels: 2,
      sample_rate: 48_000,
      default: false,
      converted_from: 1,
    };
    const shown = info("ready", ready({ audio: [converted] }));
    // The details show once the NZB is read.
    shown.progress = progress({ nzb: { files: 1, articles: 10 } as StreamInfo["progress"]["nzb"] });
    render(<StreamDetails info={shown} />);
    const audio = screen.getByText("Audio", { selector: "dt" });
    expect(audio.nextElementSibling?.textContent).toBe("None");
  });
});
