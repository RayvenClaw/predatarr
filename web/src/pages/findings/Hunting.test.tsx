import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { connectEvents } from "../../lib/events";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { item } from "../../test/fixtures";
import { formatCount } from "../../lib/format";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { FindingsPage } from "./FindingsPage";

function server(items = [item(1), item(2), item(3)], extra = {}) {
  return mockApi({
    "GET /items": { status: 200, body: { items, next_cursor: null } },
    "GET /items/facets": {
      status: 200,
      body: { total: items.length, status: {}, kind: {}, instance: {}, blocked: 0 },
    },
    "GET /instances": { status: 200, body: [] },
    "GET /languages": { status: 200, body: [] },
    "POST /items/actions": (c) => ({
      status: 200,
      body: { affected: (c.body as { item_ids: number[] }).item_ids.length },
    }),
    ...extra,
  });
}

const renderFindings = (path = "/findings") =>
  renderPage(<FindingsPage />, { path, route: "/findings" });

describe("bulk hunting actions", () => {
  it("hunts the selected items with a bare action body", async () => {
    const api = server();
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 3 (2020)"));
    expect(screen.getByText("Manual hunts still obey the search limits.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Hunt now" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
      action: "hunt",
      item_ids: [1, 3],
    });
    expect(await screen.findByText("Hunt queued for 2 items.")).toBeTruthy();
  });

  it("sends rescan and reset for the selection", async () => {
    const api = server();
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    fireEvent.click(await screen.findByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Reset" }));
    // Attempts and cooldowns cannot be brought back, so it asks first.
    const asked = await screen.findByRole("alertdialog", { name: "Reset 1 item?" });
    expect(api.find("POST", "/items/actions")).toHaveLength(1);
    fireEvent.click(within(asked).getByRole("button", { name: "Reset" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(2));
    expect(api.find("POST", "/items/actions").map((c) => c.body)).toEqual([
      { action: "rescan", item_ids: [2] },
      { action: "reset", item_ids: [2] },
    ]);
  });

  it("asks before hunting more than 50 items and mentions the limits", async () => {
    const many = Array.from({ length: 60 }, (_, i) => item(i + 1));
    const api = server(many);
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select all shown items"));
    fireEvent.click(screen.getByRole("button", { name: "Hunt now" }));
    const dialog = await screen.findByRole("dialog", { name: "Hunt 60 items?" });
    expect(within(dialog).getByText(/still obey the hourly and daily search limits/)).toBeTruthy();
    expect(api.find("POST", "/items/actions")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt 60 items" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    const body = api.find("POST", "/items/actions")[0]?.body as {
      action: string;
      item_ids: number[];
    };
    expect(body.action).toBe("hunt");
    expect(body.item_ids).toHaveLength(60);
  });

  it("still reports a hunt whose dialog the browser closed while it ran", async () => {
    const many = Array.from({ length: 60 }, (_, i) => item(i + 1));
    const api = server(many);
    const reply = api.fetch.getMockImplementation();
    if (!reply) throw new Error("mockApi answers through its implementation");
    let answer: (() => void) | undefined;
    api.fetch.mockImplementation((input, init) => {
      const method = input instanceof Request ? input.method : (init?.method ?? "GET");
      if (method !== "POST") return reply(input, init);
      return new Promise<Response>((r) => (answer = () => r(reply(input, init))));
    });
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select all shown items"));
    fireEvent.click(screen.getByRole("button", { name: "Hunt now" }));
    const dialog = await screen.findByRole("dialog", { name: "Hunt 60 items?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt 60 items" }));
    await waitFor(() => expect(answer).toBeDefined());
    // Chrome's second Escape, which the page cannot refuse.
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    answer?.();
    expect(await screen.findByText("Hunt queued for 60 items.")).toBeTruthy();
    expect(screen.queryByText("60 selected")).toBeNull();
  });
});

describe("a bulk action over more than one request", () => {
  it("says how far it got when a later request fails, and refreshes the list", async () => {
    // Rows 48 px tall, so the grid renders a window of the list and not all of it.
    const own = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
      configurable: true,
      get(this: HTMLElement) {
        return this.hasAttribute("data-index") ? 48 : 0;
      },
    });
    onTestFinished(() => {
      if (own) Object.defineProperty(HTMLElement.prototype, "offsetHeight", own);
    });
    const many = Array.from({ length: 1001 }, (_, i) => item(i + 1));
    let posts = 0;
    const api = server(many, {
      "POST /items/actions": () =>
        ++posts === 1
          ? { status: 200, body: { affected: 1000 } }
          : { status: 500, body: apiError("internal", "The database is busy.", "req-3") },
    });
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select all shown items"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    const alert = await within(bar).findByRole("alert");
    expect(alert.textContent).toContain(
      `${formatCount(1000)} of ${formatCount(1001)} items were done before this failed: The database is busy.`,
    );
    expect(alert.textContent).toContain("req-3");
    await waitFor(() => expect(api.find("GET", "/items")).toHaveLength(2));
  });
});

describe("focus after a bulk action", () => {
  /** Focus is on a row of the Findings grid. */
  const onRow = () => {
    const at = document.activeElement;
    return at?.getAttribute("role") === "row" && !!at.closest('[role$="grid"]');
  };

  it("returns to the grid when the bar and its button go", async () => {
    server();
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select Movie 2 (2020)"));
    const rescan = screen.getByRole("button", { name: "Rescan" });
    rescan.focus();
    fireEvent.click(rescan);
    expect(await screen.findByText("Rescan requested for 1 item.")).toBeTruthy();
    await waitFor(() => expect(onRow()).toBe(true));
  });

  it("returns to the grid after the Ignore dialog, whose opener went with the bar", async () => {
    server();
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select Movie 2 (2020)"));
    const ignore = screen.getByRole("button", { name: "Ignore…" });
    ignore.focus();
    fireEvent.click(ignore);
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    expect(await screen.findByText("Ignored 1 item.")).toBeTruthy();
    await waitFor(() => expect(onRow()).toBe(true));
  });

  it("returns to the grid from Clear selection", async () => {
    server();
    renderFindings();
    fireEvent.click(await screen.findByLabelText("Select Movie 2 (2020)"));
    const clear = screen.getByRole("button", { name: "Clear selection" });
    clear.focus();
    fireEvent.click(clear);
    await waitFor(() => expect(onRow()).toBe(true));
  });
});

describe("item drawer hunting", () => {
  it("shows the hunt timeline and hunts the item", async () => {
    const api = server([item(1)], {
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, { hunt_state: "cooldown" }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: null,
          warnings: [],
          tags: [],
          hunt: {
            state: "cooldown",
            attempts: 2,
            cooldown_until: 1_800_000_000,
            last_searched_at: 1_700_000_000,
            empty_searches: 3,
            next_wait_secs: 32 * 86_400,
            release: {
              released_at: 1_700_000_000,
              search_at: 1_700_021_600,
              retry_until: 1_700_108_000,
              retry_secs: 7_200,
            },
          },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: null, alternatives: [] },
        },
      },
      "GET /hunts": {
        status: 200,
        body: [
          {
            id: 9,
            instance_id: 1,
            instance_name: "Radarr",
            command: "MoviesSearch",
            trigger: "manual",
            state: "completed",
            search_units: 1,
            item_count: 3,
            items: [{ id: 1, title: "Movie 1" }],
            created_at: 1_700_000_000,
            finished_at: 1_700_000_500,
            outcome: { items: 3, still_violating: 1 },
          },
        ],
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const timeline = await within(dialog).findByRole("list", { name: "Hunt timeline" });
    expect(within(timeline).getByText("Completed")).toBeTruthy();
    expect(within(dialog).getByText(/^Since .*, then every 2 h until /)).toBeTruthy();
    expect(within(timeline).getByText("Movie search")).toBeTruthy();
    expect(within(timeline).getByText("3 items checked · 1 still needs fixing")).toBeTruthy();
    expect(api.find("GET", "/hunts")[0]?.url.searchParams.get("item")).toBe("1");
    expect(within(dialog).getByText(/Cooldown until \w/)).toBeTruthy();
    expect(within(dialog).getByText("3 searches in a row, next wait 32 days")).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt now" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({ action: "hunt", item_ids: [1] });
    expect(await within(dialog).findByText(/Hunt queued/)).toBeTruthy();
  });

  it("keeps the timeline when a refresh of it fails, and retries a first load", async () => {
    const hunt = {
      id: 9,
      instance_id: 1,
      instance_name: "Radarr",
      command: "MoviesSearch",
      trigger: "manual",
      state: "completed",
      search_units: 1,
      item_count: 1,
      items: [],
      created_at: 1_700_000_000,
      outcome: {},
    };
    let replies: { status: number; body: unknown }[] = [
      { status: 400, body: apiError("invalid", "No timeline.") },
      { status: 200, body: [hunt] },
    ];
    const api = server([item(1)], {
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1),
          original_language: { code: null, name: null, raw: null },
          target: null,
          warnings: [],
          tags: [],
          hunt: { state: "idle", attempts: 0 },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: null, alternatives: [] },
        },
      },
      "GET /hunts": () =>
        replies.shift() ?? { status: 400, body: apiError("invalid", "No timeline.") },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    await within(dialog).findByText("No timeline.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Retry" }));
    await within(dialog).findByRole("list", { name: "Hunt timeline" });

    replies = [];
    const asked = api.find("GET", "/hunts").length;
    fireEvent.click(within(dialog).getByRole("button", { name: "Rescan" }));
    await waitFor(() => expect(api.find("GET", "/hunts").length).toBeGreaterThan(asked));
    await act(() => new Promise((done) => setTimeout(done)));
    expect(within(dialog).getByRole("list", { name: "Hunt timeline" })).toBeTruthy();
  });
});

describe("item drawer release check", () => {
  const detail = (check: unknown) => ({
    status: 200,
    body: {
      item: item(1, { kinds: ["audio"] }),
      original_language: { code: "eng", name: "English", raw: "English" },
      target: { id: 1, name: "German household" },
      warnings: [],
      tags: [],
      hunt: { state: "idle", attempts: 0 },
      release_check: check,
      file: null,
      trace: { accept: null, alternatives: [] },
    },
  });
  const last = (over: object) => ({
    checked_at: Math.floor(Date.now() / 1000) - 120,
    verdict: "fixable",
    current: true,
    total: 12,
    better: 3,
    grabbable: 2,
    unverifiable: 0,
    best: {
      title: "Movie.2020.GERMAN.DL.1080p",
      indexer: "NZBdemo",
      quality: "WEBDL-1080p",
      languages: ["German", "English"],
      size: 4_000_000_000,
      custom_format_score: 0,
      rejected: false,
      rejections: [],
      improves: ["audio_language"],
    },
    rejections: [],
    ...over,
  });

  it("starts a check, follows it, and shows what the *arr found", async () => {
    let phase: "idle" | "running" | "done" = "idle";
    const api = server([item(1)], {
      "GET /items/{id}": () => {
        const body = phase === "idle" ? { running: false, error: null, last: null } : null;
        if (phase === "running") {
          phase = "done";
          return detail({ running: true, error: null, last: null });
        }
        return detail(body ?? { running: false, error: null, last: last({}) });
      },
      "POST /items/{id}/release-check": () => {
        phase = "running";
        return { status: 202, body: { item_id: 1 } };
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(await within(dialog).findByText(/Counts as one search toward your limits/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Check for releases" }));
    await waitFor(() => expect(api.find("POST", "/items/1/release-check")).toHaveLength(1));
    expect(await within(dialog).findByText("A fix is out there.")).toBeTruthy();
    expect(within(dialog).getByText("Movie.2020.GERMAN.DL.1080p")).toBeTruthy();
    expect(within(dialog).getByText(/NZBdemo · WEBDL-1080p · German, English/)).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Check again" })).toBeTruthy();
    expect(within(dialog).getByText(/Hunts use this result while it is recent/)).toBeTruthy();
  });

  it("takes the release on offer, and says when it is gone", async () => {
    const until = Math.floor(Date.now() / 1000) + 600;
    let gone = true;
    const api = server([item(1)], {
      "GET /items/{id}": () =>
        detail({ running: false, error: null, takeable_until: until, last: last({}) }),
      "POST /items/{id}/release-check/take": () =>
        gone
          ? { status: 409, body: apiError("release_gone", "This release is no longer on offer.") }
          : { status: 200, body: { item_id: 1, hunt_id: 7 } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const take = await within(dialog).findByRole("button", { name: "Take this release" });
    fireEvent.click(take);
    expect(await within(dialog).findByText("This release is no longer on offer.")).toBeTruthy();
    gone = false;
    fireEvent.click(within(dialog).getByRole("button", { name: "Take this release" }));
    expect(await within(dialog).findByText(/Radarr has taken it/)).toBeTruthy();
    expect(api.find("POST", "/items/1/release-check/take")).toHaveLength(2);
    expect(within(dialog).queryByRole("button", { name: "Take this release" })).toBeNull();
  });

  it("offers nothing to take once the *arr has forgotten what it found", async () => {
    server([item(1)], {
      "GET /items/{id}": detail({
        running: false,
        error: null,
        takeable_until: Math.floor(Date.now() / 1000) - 1,
        last: last({}),
      }),
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    await within(dialog).findByText("A fix is out there.");
    expect(within(dialog).queryByRole("button", { name: "Take this release" })).toBeNull();
  });

  it("follows a running check by polling only while the live stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const stop = connectEvents(new QueryClient());
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    const api = server([item(1)], {
      "GET /items/{id}": detail({ running: true, error: null, last: null }),
    });
    const reads = () => api.find("GET", "/items/1").length;
    renderFindings("/findings?item=1");
    await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    await waitFor(() => expect(reads()).toBe(1));
    // The end of the check comes as an event: no reason to ask every 2 s.
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(reads()).toBe(1);
    act(() => MockEventSource.latest().fail());
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(reads()).toBeGreaterThan(1);
  });

  it("explains rejections and marks an out-of-date result", async () => {
    server([item(1)], {
      "GET /items/{id}": detail({
        running: false,
        error: null,
        last: last({
          verdict: "rejected",
          current: false,
          grabbable: 0,
          rejections: [{ reason: "Not an upgrade for existing movie file", count: 3 }],
        }),
      }),
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(
      await within(dialog).findByText("Radarr rejects every release that would fix this."),
    ).toBeTruthy();
    expect(within(dialog).getByText("Not an upgrade for existing movie file")).toBeTruthy();
    expect(within(dialog).getByText(/Out of date: hunts ignore it/)).toBeTruthy();
  });

  it("reports a failed background check and a refused start", async () => {
    server([item(1)], {
      "GET /items/{id}": detail({ running: false, error: "instance_unreachable", last: null }),
      "POST /items/{id}/release-check": {
        status: 429,
        body: {
          error: {
            code: "search_cap_reached",
            message: "The hourly or daily search limit is used up.",
            request_id: "r1",
          },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(await within(dialog).findByText("Could not reach the instance.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Check for releases" }));
    expect(
      await within(dialog).findByText(/The hourly or daily search limit is used up\./),
    ).toBeTruthy();
  });

  it("offers no check for an item with nothing to fix", async () => {
    server([item(1)], {
      "GET /items/{id}": {
        status: 200,
        body: {
          ...detail({ running: false, error: null, last: null }).body,
          item: item(1, { status: "ok", kinds: [] }),
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    await within(dialog).findByText("Target:");
    expect(within(dialog).queryByRole("button", { name: "Check for releases" })).toBeNull();
  });
});
