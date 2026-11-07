import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import type { Hunt } from "../../api/queries";
import { connectEvents } from "../../lib/events";
import { formatDateTime } from "../../lib/format";
import { instance } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { currentLocation, renderPage } from "../../test/render";
import { ActivityPage, PAGE, parseActivity, writeActivity } from "./ActivityPage";

// The schema types `outcome` as an opaque object.
const outcome = (o: object) => o as unknown as Hunt["outcome"];

function hunt(id: number, over: Partial<Hunt> = {}): Hunt {
  return {
    id,
    instance_id: 1,
    instance_name: "Radarr",
    command: "MoviesSearch",
    trigger: "auto",
    state: "completed",
    search_units: 1,
    item_count: 1,
    items: [{ id: 10 + id, title: `Movie ${id}` }],
    removed: 0,
    created_at: 1_700_000_000,
    dispatched_at: 1_700_000_001,
    finished_at: 1_700_000_100,
    outcome: outcome({ items: 1, still_violating: 0 }),
    ...over,
  };
}

const renderActivity = (path = "/activity") =>
  renderPage(<ActivityPage />, { path, route: "/activity" });

describe("activity page", () => {
  it("counts items deleted since apart from the ones not shown", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /hunts": { status: 200, body: [hunt(1, { item_count: 3, removed: 2 })] },
    });
    renderActivity();
    const list = await screen.findByRole("list", { name: "Hunts" });
    expect(within(list).getByText("2 removed from the library since")).toBeTruthy();
    expect(within(list).queryByText(/more$/)).toBeNull();
  });

  it("lists hunts with state text, command, trigger, items and outcome", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /hunts": {
        status: 200,
        body: [
          hunt(2, {
            state: "dispatch_failed",
            trigger: "manual",
            command: "SeasonSearch",
            season: 3,
            item_count: 30,
            items: [{ id: 5, title: "The Show", season: 3, episode: 1 }],
            outcome: outcome({ error: "instance_unreachable" }),
          }),
          hunt(1),
          hunt(0, { search_units: 1500, item_count: 12_345 }),
        ],
      },
    });
    renderActivity();
    const list = await screen.findByRole("list", { name: "Hunts" });
    const rows = within(list)
      .getAllByRole("listitem")
      .filter((li) => li.parentElement === list);
    expect(rows).toHaveLength(3);
    const first = rows[0] as HTMLElement;
    expect(within(first).getByText("Not sent")).toBeTruthy();
    expect(within(first).getByText("Season search · season 3")).toBeTruthy();
    expect(within(first).getByText("Manual")).toBeTruthy();
    expect(within(first).getByText("+29 more")).toBeTruthy();
    // The error code in words, not "error: instance_unreachable".
    expect(within(first).getByText("Could not reach the instance")).toBeTruthy();
    expect(within(first).getByRole("link", { name: "Radarr" }).getAttribute("href")).toBe(
      "/instances/1",
    );
    const link = within(first).getByRole("link", { name: "The Show S03E01" });
    expect(link.getAttribute("href")).toBe("/findings?item=5");
    // When, relative, with the exact time for the pointer, screen readers and machines.
    const when = first.querySelector("time");
    expect(when?.dateTime).toBe("2023-11-14T22:13:20.000Z");
    expect(when?.title).toBe(formatDateTime(1_700_000_000));
    const third = rows[2] as HTMLElement;
    // Counts group their digits, as everywhere else.
    expect(within(third).getByText("+12,344 more")).toBeTruthy();
    expect(within(third).getByText("1,500")).toBeTruthy();
    const second = rows[1] as HTMLElement;
    expect(within(second).getByText("Completed")).toBeTruthy();
    expect(within(second).getByText("1 item checked · all fixed")).toBeTruthy();
  });

  it("keeps instance and state filters in the URL and sends them", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Films" })] },
      "GET /hunts": { status: 200, body: [] },
    });
    renderActivity("/activity?instance=3&state=failed,bogus");
    await screen.findByText("Nothing matches");
    const [call] = api.find("GET", "/hunts");
    expect(call?.url.searchParams.get("instance")).toBe("3");
    expect(call?.url.searchParams.get("state")).toBe("failed");
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "" } });
    await waitFor(() => expect(currentLocation()).toBe("/activity?state=failed"));
    const toolbar = screen.getByRole("toolbar", { name: "Filters" });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("offers to clear the filters when nothing matches them", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Films" })] },
      "GET /hunts": { status: 200, body: [] },
    });
    renderActivity("/activity?instance=3&state=failed");
    const empty = (await screen.findByText("Nothing matches")).parentElement;
    fireEvent.click(within(empty as HTMLElement).getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
    expect(await screen.findByText("No hunts yet")).toBeTruthy();
  });

  it("loads older hunts with before=", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": (c) => ({
        status: 200,
        body: c.url.searchParams.get("before")
          ? [hunt(1)]
          : Array.from({ length: PAGE }, (_, i) => hunt(100 - i)),
      }),
    });
    renderActivity();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(api.find("GET", "/hunts")).toHaveLength(2));
    expect(api.find("GET", "/hunts")[1]?.url.searchParams.get("before")).toBe(
      String(100 - PAGE + 1),
    );
    await waitFor(() => expect(screen.queryByRole("button", { name: "Load more" })).toBeNull());
  });

  it("shows a failed Load more by its button and keeps the hunts shown", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": (c) =>
        c.url.searchParams.get("before")
          ? { status: 500, body: apiError("internal", "Something went wrong.", "req-more") }
          : { status: 200, body: Array.from({ length: PAGE }, (_, i) => hunt(100 - i)) },
    });
    renderActivity();
    const more = await screen.findByRole("button", { name: "Load more" });
    fireEvent.click(more);
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Request ID: req-more")).toBeTruthy();
    // Right after the button, not above the list.
    expect(more.parentElement?.nextElementSibling).toBe(alert);
    expect(screen.queryByText("Could not load the hunts")).toBeNull();
    expect(screen.getByRole("list", { name: "Hunts" })).toBeTruthy();
  });

  it("lets a refresh in flight land before Load more, then loads the next page", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let title = "Before";
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": (c) => ({
        status: 200,
        body: c.url.searchParams.get("before")
          ? [hunt(1)]
          : Array.from({ length: PAGE }, (_, i) =>
              hunt(100 - i, i === 0 ? { items: [{ id: 5, title }] } : {}),
            ),
      }),
    });
    renderActivity();
    await screen.findByRole("link", { name: "Before" });
    // The next refresh of the first page is held until the test lets it answer.
    const answer = api.fetch.getMockImplementation();
    if (!answer) throw new Error("mockApi answers through its implementation");
    let release: (() => void) | undefined;
    api.fetch.mockImplementation((input, init) => {
      const url = new URL(input instanceof Request ? input.url : input);
      if (!url.pathname.endsWith("/hunts") || url.searchParams.has("before") || release)
        return answer(input, init);
      return new Promise<Response>((r) => {
        release = () => r(answer(input, init));
      });
    });
    // The stream is down, so the page polls; the hunt changed meanwhile.
    title = "After";
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    await waitFor(() => expect(release).toBeDefined());
    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    act(() => release?.());
    // The refresh was not thrown away for the older page…
    expect(await screen.findByRole("link", { name: "After" })).toBeTruthy();
    // …and the click still loads it.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Load more" })).toBeNull());
    expect(screen.getByRole("link", { name: "Movie 1" })).toBeTruthy();
    expect(api.find("GET", "/hunts").filter((c) => c.url.searchParams.has("before"))).toHaveLength(
      1,
    );
  });

  it("polls only while the live stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": { status: 200, body: [hunt(1)] },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderActivity();
    await screen.findByRole("list", { name: "Hunts" });
    const before = api.find("GET", "/hunts").length;
    // Live: hunt.updated brings every change, so nothing polls.
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(api.find("GET", "/hunts")).toHaveLength(before);

    act(() => MockEventSource.latest().fail());
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(api.find("GET", "/hunts").length).toBeGreaterThan(before);
  });

  it("keeps the hunts shown when a poll fails while the stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let down = false;
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": () =>
        down
          ? { status: 502, body: apiError("unknown", "Bad gateway.", "req-away") }
          : { status: 200, body: [hunt(1)] },
    });
    renderActivity();
    await screen.findByRole("list", { name: "Hunts" });
    const before = api.find("GET", "/hunts").length;

    down = true;
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    await waitFor(() => expect(api.find("GET", "/hunts").length).toBeGreaterThan(before));
    await act(() => vi.advanceTimersByTimeAsync(100));
    expect(screen.queryByText("Could not load the hunts")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("list", { name: "Hunts" })).toBeTruthy();
  });

  it("says it is loading while the first hunts are on their way", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));
    renderActivity();
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Loading hunts…"));
  });

  it("cancels its request once the page is left", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderActivity();
    const hunts = () => seen.filter((r) => new URL(r.url).pathname.endsWith("/api/v1/hunts"));
    await waitFor(() => expect(hunts()).toHaveLength(1));
    expect(hunts()[0]?.signal.aborted).toBe(false);
    view.unmount();
    expect(hunts()[0]?.signal.aborted).toBe(true);
  });

  it("round-trips the filters", () => {
    const f = { instance: 2, state: ["dispatched", "failed"] };
    expect(parseActivity(writeActivity(f, new URLSearchParams("x=1")))).toEqual(f);
  });
});
