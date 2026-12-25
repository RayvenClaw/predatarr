import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import type { Entry } from "./files";
import { COUNTDOWN_S, NextUp } from "./NextUp";
import { progress } from "./steps.fixture";
import type { StreamInfo } from "./stream";

const episode = (id: number): Entry => ({
  id,
  name: `Show.S01E0${id}.mkv`,
  size: 2_000_000,
  size_exact: true,
  resume_key: "",
  watched: false,
  resume_seconds: 0,
  kind: "video",
  parts: 1,
  packing: "file",
  encrypted: false,
});

const INFO: StreamInfo = {
  id: "s1",
  phase: "ready",
  ready: null,
  failure: null,
  saveable: false,
  library_id: null,
  library_poster: false,
  file_name: "Show.S01E01.mkv",
  download_stopped: false,
  browsable: true,
  notice: null,
  unlockable: false,
  progress: progress(),
};

async function setup() {
  const api = mockApi({
    "GET /stream/{id}/files": {
      status: 200,
      body: { entries: [episode(1), episode(2)], truncated: false },
    },
    "POST /stream/{id}/browse": { status: 200, body: INFO },
    "POST /stream/{id}/files/{n}/play": { status: 200, body: INFO },
  });
  const video = document.createElement("video");
  renderPage(<NextUp info={INFO} video={video} />, { path: "/watch/s1", route: "/watch/:id" });
  await screen.findByRole("button", { name: "Next" });
  const end = () => act(() => void video.dispatchEvent(new Event("ended")));
  const plays = () => api.find("POST", "/stream/s1/files/2/play").length;
  return { end, plays };
}

/** One second at a time, because each tick is set by the render after the one before. */
async function seconds(n: number) {
  for (let i = 0; i < n; i++) await act(() => vi.advanceTimersByTimeAsync(1000));
}

describe("play next", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });
  afterEach(() => {
    vi.useRealTimers();
    localStorage.clear();
  });

  it("counts down when a video ends and starts the next one once", async () => {
    const { end, plays } = await setup();
    expect(screen.queryByRole("status")).toBeNull();
    end();
    expect(screen.getByRole("status").textContent).toContain(`S01E02 in ${COUNTDOWN_S} s`);
    await seconds(2);
    expect(screen.getByRole("status").textContent).toContain(`in ${COUNTDOWN_S - 2} s`);
    expect(plays()).toBe(0);
    await seconds(COUNTDOWN_S);
    await waitFor(() => expect(plays()).toBe(1));
    expect(screen.queryByRole("status")).toBeNull();
    await seconds(COUNTDOWN_S);
    expect(plays()).toBe(1);
  });

  it.each([
    ["Cancel", () => fireEvent.click(screen.getByRole("button", { name: "Cancel" }))],
    ["turning it off", () => fireEvent.click(screen.getByRole("checkbox"))],
  ])("starts nothing after %s", async (_, stop) => {
    const { end, plays } = await setup();
    end();
    stop();
    expect(screen.queryByRole("status")).toBeNull();
    await seconds(COUNTDOWN_S * 2);
    expect(plays()).toBe(0);
  });
});
