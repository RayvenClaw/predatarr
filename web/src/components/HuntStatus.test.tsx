import { QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { connectEvents, liveConnected } from "../lib/events";
import { instance } from "../test/fixtures";
import { mockApi } from "../test/mockApi";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { renderPage } from "../test/render";
import { HuntStatusBlock, Meter, RecentHunts } from "./HuntStatus";

describe("hunt status block", () => {
  it("shows the limits as meters, queue, outstanding command, cycle error and recent hunts", async () => {
    const api = mockApi({
      "GET /hunts": {
        status: 200,
        body: [
          {
            id: 4,
            instance_id: 1,
            instance_name: "Radarr",
            command: "EpisodeSearch",
            trigger: "auto",
            state: "failed",
            search_units: 2,
            item_count: 2,
            items: [{ id: 1, title: "Show", season: 1, episode: 2 }],
            created_at: 1_700_000_000,
            outcome: {},
          },
        ],
      },
    });
    const inst = instance({
      hunt: {
        units_last_hour: 20,
        units_last_day: 57,
        hourly_cap: 20,
        daily_cap: 200,
        upgrades_last_day: 50,
        upgrades_downloading: 4,
        daily_upgrade_cap: 50,
        queue_total: 12,
        queue_bytes: 3 * 1024 ** 4,
        queue_checked_at: null,
        last_cycle_at: null,
        consecutive_failures: 3,
        last_cycle_error: "instance_unreachable",
        schedule_open: true,
        schedule_changes_at: null,
        outstanding: {
          id: 5,
          instance_id: 1,
          instance_name: "Radarr",
          command: "MoviesSearch",
          trigger: "manual",
          state: "dispatched",
          search_units: 1,
          item_count: 1,
          items: [{ id: 2, title: "Heat" }],
          removed: 0,
          created_at: 1_700_000_000,
          outcome: {},
        },
      },
    });
    renderPage(<HuntStatusBlock inst={inst} />);
    const hour = screen.getByRole("meter", { name: "Searches this hour" });
    expect(hour.getAttribute("aria-valuenow")).toBe("20");
    expect(hour.getAttribute("aria-valuemax")).toBe("20");
    expect(screen.getByText("20 / 20 · limit reached")).toBeTruthy();
    expect(
      screen.getByRole("meter", { name: "Searches today" }).getAttribute("aria-valuenow"),
    ).toBe("57");
    const upgrades = screen.getByRole("meter", { name: "Upgrades today" });
    expect(upgrades.getAttribute("aria-valuetext")).toMatch(/ upgrades$/);
    expect(upgrades.getAttribute("aria-valuemax")).toBe("50");
    expect(screen.getByText("50 / 50 · 4 still downloading · limit reached")).toBeTruthy();
    expect(
      screen.getByText(
        /12 in the \*arr queue · 3.0 TB still to download · hunting waits for the queue/,
      ),
    ).toBeTruthy();
    expect(screen.getByText(/Movie search: Heat/)).toBeTruthy();
    expect(screen.getByText("Last hunt cycle failed (3 times in a row)")).toBeTruthy();
    expect(screen.getByText("Could not reach the instance.")).toBeTruthy();
    expect(await screen.findByText(/Episode search: Show/)).toBeTruthy();
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(api.find("GET", "/hunts")[0]?.url.searchParams.get("limit")).toBe("5");
    // The arrow is decoration, not part of the link's name.
    expect(screen.getByRole("link", { name: "All activity" }).getAttribute("href")).toBe(
      "/activity?instance=1",
    );
  });
});

describe("recent hunts", () => {
  it("cancel their request once nothing on screen reads it any more", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderPage(<RecentHunts instanceId={1} />);
    const hunts = () => seen.find((r) => new URL(r.url).pathname.endsWith("/api/v1/hunts"));
    await waitFor(() => expect(hunts()).toBeTruthy());
    expect(hunts()?.signal.aborted).toBe(false);
    view.unmount();
    expect(hunts()?.signal.aborted).toBe(true);
  });

  it("are polled only while the live stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({ "GET /hunts": { status: 200, body: [] } });
    // The mock never pings: keep the idle watchdog out of the minute this test waits.
    const stop = connectEvents(new QueryClient(), { batchMs: 1, idleMs: 10 * 60_000 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderPage(<RecentHunts instanceId={1} />);
    await screen.findByText("No hunts yet.");
    const before = api.find("GET", "/hunts").length;
    // Live: hunt.updated brings every change, so nothing polls.
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(liveConnected()).toBe(true);
    expect(api.find("GET", "/hunts")).toHaveLength(before);

    act(() => MockEventSource.latest().fail());
    expect(liveConnected()).toBe(false);
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(api.find("GET", "/hunts").length).toBeGreaterThan(before);
  });
});

describe("hunt status schedule", () => {
  it("says nothing without a window and explains a closed one", () => {
    mockApi({ "GET /hunts": { status: 200, body: [] } });
    const plain = renderPage(<HuntStatusBlock inst={instance()} recent={false} />);
    expect(screen.queryByText("Schedule")).toBeNull();
    plain.unmount();

    const base = instance();
    const quiet = instance({
      settings: { ...base.settings, window_mode: "never_within" },
      hunt: { ...base.hunt, schedule_open: false, schedule_changes_at: 4_000_000_000 },
    });
    renderPage(<HuntStatusBlock inst={quiet} recent={false} />);
    expect(screen.getByText("Schedule")).toBeTruthy();
    expect(screen.getByText(/quiet hours: automatic searches wait · resumes/)).toBeTruthy();
  });
});

describe("meter", () => {
  it("groups the digits of large numbers, in its text and for assistive tech", () => {
    render(<Meter label="Searches today" value={1234} max={2000} />);
    expect(screen.getByText("1,234 / 2,000")).toBeTruthy();
    expect(
      screen.getByRole("meter", { name: "Searches today" }).getAttribute("aria-valuetext"),
    ).toBe("1,234 of 2,000 searches");
  });
});
