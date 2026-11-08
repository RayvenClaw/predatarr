import { QueryClient, useQueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { keys } from "../../api/queries";
import { connectEvents } from "../../lib/events";
import { instance } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { renderPage } from "../../test/render";
import { parseFilters } from "../findings/filters";
import { DashboardPage } from "./DashboardPage";

/** The /stats entry of one instance, with `violation` violations. */
const counts = (instance_id: number, violation: number) => ({
  instance_id,
  statuses: { violation },
  kinds: {},
  blocked: 0,
});

describe("dashboard", () => {
  it("links each tile to a list holding exactly what the tile counts", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /stats": {
        status: 200,
        body: [
          {
            instance_id: 1,
            statuses: { violation: 2, missing: 1, ignored: 1 },
            kinds: { audio: 1, missing: 1 },
            blocked: 1,
          },
        ],
      },
    });
    renderPage(<DashboardPage />);
    const card = await screen.findByRole("region", { name: "Movies" });
    // The card carries its app's mark, hidden from screen readers: the text names the app.
    const mark = card.querySelector("[data-kind]");
    expect(mark?.getAttribute("data-kind")).toBe("radarr");
    expect(mark?.getAttribute("aria-hidden")).toBe("true");
    const filtersOf = (name: RegExp) => {
      const href = within(card).getByRole("link", { name }).getAttribute("href") ?? "";
      return parseFilters(new URLSearchParams(href.split("?")[1]));
    };
    // Kinds count only actionable items: an ignored item with the kind must not be listed.
    expect(filtersOf(/^1 Audio$/)).toMatchObject({
      instance: 1,
      kind: ["audio"],
      status: ["violation", "missing"],
    });
    // Blocked counts violations only.
    expect(filtersOf(/^1 Blocked$/)).toMatchObject({
      instance: 1,
      blocked: true,
      status: ["violation"],
    });
    expect(filtersOf(/^1 Ignored$/)).toMatchObject({ status: ["ignored"] });
  });

  it("starts a hunt on an instance and reports a refusal", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies" }), instance({ id: 2, name: "Shows" })],
      },
      "GET /stats": { status: 200, body: [] },
      "POST /instances/1/hunt": { status: 202 },
      "POST /instances/2/hunt": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
    });
    renderPage(<DashboardPage />);
    const movies = await screen.findByRole("region", { name: "Movies" });
    fireEvent.click(within(movies).getByRole("button", { name: /Hunt now/ }));
    await within(movies).findByText("Hunt on Movies started.");
    expect(api.find("POST", "/instances/1/hunt")).toHaveLength(1);

    const shows = screen.getByRole("region", { name: "Shows" });
    fireEvent.click(within(shows).getByRole("button", { name: /Hunt now/ }));
    await within(shows).findByText(/Resume or enable the instance first/);
    await waitFor(() => expect(api.find("POST", "/instances/2/hunt")).toHaveLength(1));
  });

  it("cancels the counts request once the page is left", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderPage(<DashboardPage />);
    const stats = () => seen.find((r) => new URL(r.url).pathname.endsWith("/api/v1/stats"));
    await waitFor(() => expect(stats()).toBeTruthy());
    view.unmount();
    expect(stats()?.signal.aborted).toBe(true);
  });

  it("does not poll the counts at sync speed", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const run = { ...instance().run, syncing: true, done: 10, total: 100 };
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies", run })] },
      // An entry for every instance, as the server answers: a missing one is fetched again.
      "GET /stats": { status: 200, body: [counts(1, 0)] },
    });
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    await waitFor(() => expect(api.find("GET", "/stats")).toHaveLength(1));
    // A sync changes the counts only when it ends: without the stream, every 10 s.
    await act(() => vi.advanceTimersByTimeAsync(8_000));
    expect(api.find("GET", "/stats")).toHaveLength(1);
    await act(() => vi.advanceTimersByTimeAsync(3_000));
    expect(api.find("GET", "/stats")).toHaveLength(2);

    // Live, events refresh them and the poll is only a slow safety net.
    installEventSource();
    const stop = connectEvents(new QueryClient());
    act(() => MockEventSource.latest().open());
    const before = api.find("GET", "/stats").length;
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(api.find("GET", "/stats")).toHaveLength(before);
    stop();
  });

  it("fetches the counts once more for an instance added after them", async () => {
    let listed = [instance({ id: 1, name: "Movies" })];
    // The instances the server counts: every one it holds.
    let counted = [1];
    const api = mockApi({
      "GET /instances": () => ({ status: 200, body: listed }),
      "GET /stats": () => ({ status: 200, body: counted.map((id) => counts(id, id + 1)) }),
    });
    let qc: QueryClient | undefined;
    function Client() {
      qc = useQueryClient();
      return null;
    }
    renderPage(
      <>
        <Client />
        <DashboardPage />
      </>,
    );
    const refresh = () => act(() => qc?.invalidateQueries({ queryKey: keys.instances }));
    const statsCalls = () => api.find("GET", "/stats").length;
    const movies = await screen.findByRole("region", { name: "Movies" });
    await within(movies).findByRole("link", { name: /^2 Below target$/ });
    expect(statsCalls()).toBe(1);

    // Added in another tab: instance.status refetches the list, not the counts.
    listed = [...listed, instance({ id: 2, name: "Shows" })];
    counted = [1, 2];
    await refresh();
    const shows = await screen.findByRole("region", { name: "Shows" });
    await within(shows).findByRole("link", { name: /^3 Below target$/ });
    expect(statsCalls()).toBe(2);

    // Added and removed again before this list caught up: the counts leave it out for good.
    listed = [...listed, instance({ id: 3, name: "Anime" })];
    await refresh();
    await screen.findByRole("region", { name: "Anime" });
    await waitFor(() => expect(statsCalls()).toBe(3));
    await waitFor(() => expect(qc?.isFetching({ queryKey: keys.stats })).toBe(0));
    // A later list that still holds it does not ask again.
    listed = listed.map((i) => (i.id === 1 ? { ...i, name: "Films" } : i));
    await refresh();
    await screen.findByRole("region", { name: "Films" });
    expect(qc?.isFetching({ queryKey: keys.stats })).toBe(0);
    expect(statsCalls()).toBe(3);
  });

  it("shows failed counts with a Retry above the cards, not endless loading shapes", async () => {
    let fail = true;
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /stats": () =>
        fail
          ? { status: 500, body: apiError("internal", "Something went wrong.", "req-9") }
          : {
              status: 200,
              body: [{ instance_id: 1, statuses: { violation: 2 }, kinds: {}, blocked: 0 }],
            },
    });
    renderPage(<DashboardPage />);
    const alert = (await screen.findByText("Could not load the counts")).closest("[role=alert]");
    if (!(alert instanceof HTMLElement)) throw new Error("no alert");
    expect(alert.textContent).toContain("Request ID: req-9");
    const card = screen.getByRole("region", { name: "Movies" });
    expect(within(card).getByText("Counts unavailable.")).toBeTruthy();
    // Before the cards, which point to it.
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    fail = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    await within(card).findByRole("link", { name: /^2 Below target$/ });
    expect(screen.queryByText("Could not load the counts")).toBeNull();
    expect(within(card).queryByText("Counts unavailable.")).toBeNull();
  });

  it("says what is loading: the instances, then each card's counts", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    });
    // Hold every answer until the first status is checked, and the counts for good.
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    const answer = api.fetch.getMockImplementation();
    if (!answer) throw new Error("no fetch mock");
    api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      await held;
      if (new URL(req.url).pathname.endsWith("/api/v1/stats")) return new Promise(() => {});
      return answer(req);
    });
    renderPage(<DashboardPage />);
    const said = (root: HTMLElement) =>
      within(root)
        .queryAllByRole("status")
        .map((el) => el.textContent);
    await waitFor(() => expect(said(document.body)).toContain("Loading instances…"));
    release();
    const card = await screen.findByRole("region", { name: "Movies" });
    await waitFor(() => expect(said(card)).toContain("Loading the counts of Movies…"));
    expect(said(document.body)).not.toContain("Loading instances…");
  });

  it("moves its relative times on while the data stays the same", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const at = Math.floor(Date.now() / 1000);
    const last_sync = { at, ok: true, error: null, report: null };
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies", last_sync })] },
      "GET /stats": { status: 200, body: [] },
    });
    renderPage(<DashboardPage />);
    const card = await screen.findByRole("region", { name: "Movies" });
    expect(within(card).getByText("just now")).toBeTruthy();
    // Every poll answers the same, so only a clock can move the text on.
    await act(() => vi.advanceTimersByTimeAsync(180_000));
    expect(within(card).getByText("3 minutes ago")).toBeTruthy();
  });

  it("offers no hunt on a paused instance", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies", paused_reason: "user" })],
      },
      "GET /stats": { status: 200, body: [] },
    });
    renderPage(<DashboardPage />);
    const card = await screen.findByRole("region", { name: "Movies" });
    expect(within(card).getByRole("button", { name: /Hunt now/ })).toHaveProperty("disabled", true);
  });

  it("drops a paused instance from Needs attention once it is resumed here", async () => {
    let paused = true;
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies", paused_reason: "user" })],
      },
      "GET /stats": { status: 200, body: [] },
      "GET /system/problems": () => ({
        status: 200,
        body: paused
          ? [
              {
                severity: "warn",
                kind: "instance_paused",
                subject: "Movies",
                detail: "user",
                page: "/instances/1",
              },
            ]
          : [],
      }),
      "POST /instances/1/resume": () => {
        paused = false;
        return { status: 204 };
      },
    });
    renderPage(<DashboardPage />);
    await screen.findByText("Movies is paused");
    const card = await screen.findByRole("region", { name: "Movies" });
    fireEvent.click(within(card).getByRole("button", { name: /Resume/ }));
    await waitFor(() => expect(screen.queryByText("Movies is paused")).toBeNull());
    expect(api.find("GET", "/system/problems")).toHaveLength(2);
  });
});

describe("dashboard layout", () => {
  const LAYOUT_KEY = "predatarr.dashboard.layout";
  const two = () =>
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies" }), instance({ id: 2, name: "Shows" })],
      },
      "GET /stats": { status: 200, body: [] },
    });
  const names = () =>
    screen
      .getAllByRole("region")
      .map((r) => r.getAttribute("aria-labelledby"))
      .filter((id) => id?.startsWith("inst-"));
  const stored = () => JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? "null");
  /** A grid wide enough for three columns, and cards 300 px tall: jsdom lays nothing out. */
  const wideScreen = () =>
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
      this: HTMLElement,
    ) {
      const width = this.dataset.card ? 384 : 1200;
      return { width, height: 300, top: 0, left: 0, right: width, bottom: 300 } as DOMRect;
    });

  afterEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
  });

  it("shows the arrange controls only while editing", async () => {
    two();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    expect(screen.queryByRole("group", { name: "Arrange Movies" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Edit layout" }));
    expect(screen.getByRole("group", { name: "Arrange Movies" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Resize Shows" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("group", { name: "Arrange Movies" })).toBeNull();
  });

  it("moves a card and keeps the order for the next visit", async () => {
    two();
    const page = renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    expect(names()).toEqual(["inst-1", "inst-2"]);
    fireEvent.click(screen.getByRole("button", { name: "Edit layout" }));
    const earlier = screen.getByRole("button", { name: "Move Shows earlier" });
    fireEvent.click(earlier);
    expect(names()).toEqual(["inst-2", "inst-1"]);
    // Focus stays on the control, which cannot move the card any further now.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Move Shows earlier" }));
    expect(document.activeElement?.getAttribute("aria-disabled")).toBe("true");
    // The arrow keys on the handle move it too.
    fireEvent.keyDown(screen.getByRole("button", { name: "Move Shows" }), { key: "ArrowRight" });
    fireEvent.keyDown(screen.getByRole("button", { name: "Move Movies" }), { key: "ArrowRight" });
    expect(names()).toEqual(["inst-2", "inst-1"]);
    expect(stored().cards.map((c: { id: string }) => c.id)).toEqual([
      "instance:2",
      "instance:1",
      "discovery",
    ]);

    page.unmount();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    expect(names()).toEqual(["inst-2", "inst-1"]);
  });

  it("does not move a card behind the hidden Upcoming card", async () => {
    // No discovery API answers here, so its card is not shown, but it keeps its place last.
    two();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    fireEvent.click(screen.getByRole("button", { name: "Edit layout" }));
    const later = screen.getByRole("button", { name: "Move Shows later" });
    expect(later.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(later);
    fireEvent.keyDown(screen.getByRole("button", { name: "Move Shows" }), { key: "ArrowRight" });
    expect(localStorage.getItem(LAYOUT_KEY)).toBeNull();
    expect(screen.queryByRole("button", { name: "Reset layout" })).toBeNull();
    expect(names()).toEqual(["inst-1", "inst-2"]);
  });

  it("sizes a card in columns and pixels, and resets to the default", async () => {
    wideScreen();
    two();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    fireEvent.click(screen.getByRole("button", { name: "Edit layout" }));
    /** The style of the grid cell holding the Movies card. */
    const cell = () => {
      const el = screen.getByRole("region", { name: "Movies" }).closest<HTMLElement>("[data-card]");
      if (!el) throw new Error("the Movies card has no grid cell");
      return el.style;
    };

    fireEvent.click(screen.getByRole("button", { name: "Make Movies wider" }));
    expect(cell().gridColumn).toBe("span 2");
    const grip = screen.getByRole("button", { name: "Resize Movies" });
    fireEvent.keyDown(grip, { key: "ArrowRight" });
    expect(cell().gridColumn).toBe("span 3");
    // Three columns fit: wider stops there.
    fireEvent.keyDown(screen.getByRole("button", { name: "Resize Movies" }), { key: "ArrowRight" });
    expect(cell().gridColumn).toBe("span 3");
    fireEvent.keyDown(screen.getByRole("button", { name: "Resize Movies" }), { key: "ArrowDown" });
    expect(cell().height).toBe("344px");
    expect(stored().cards[0]).toEqual({ id: "instance:1", cols: 3, height: 344 });

    fireEvent.click(screen.getByRole("button", { name: "Fit height" }));
    expect(cell().height).toBe("");
    expect(stored().cards[0]).toEqual({ id: "instance:1", cols: 3 });

    fireEvent.click(screen.getByRole("button", { name: "Reset layout" }));
    expect(cell().gridColumn).toBe("");
    expect(localStorage.getItem(LAYOUT_KEY)).toBeNull();
    expect(screen.queryByRole("button", { name: "Reset layout" })).toBeNull();
  });

  it("ignores a stored layout it cannot read", async () => {
    localStorage.setItem(LAYOUT_KEY, '{"cards":[{"id":"instance:1","cols":"wide"}');
    two();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    expect(names()).toEqual(["inst-1", "inst-2"]);
  });
});

describe("getting started", () => {
  const steps = () =>
    within(screen.getByRole("region", { name: "Get started" }))
      .getAllByRole("listitem")
      .map((li) => li.querySelector("h3")?.textContent);

  it("walks a fresh install through its steps, the next one with its link", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderPage(<DashboardPage />);
    const guide = await screen.findByRole("region", { name: "Get started" });
    expect(steps()).toEqual([
      "Connect Radarr or Sonarr",
      "Say what a good file has",
      "Give each instance a target",
      "Let the first sync finish",
    ]);
    const current = within(guide).getByRole("listitem", { current: "step" });
    expect(within(current).getByRole("heading").textContent).toBe("Connect Radarr or Sonarr");
    expect(within(guide).getByRole("link", { name: "Add an instance" }).getAttribute("href")).toBe(
      "/instances?add=1",
    );
    expect(within(guide).getByText("0 of 4 steps done.", { exact: false })).toBeTruthy();
  });

  it("points at the instance that has no target, and hides for good on request", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 3, name: "Movies", last_sync: { at: 100, ok: true } })],
      },
      "GET /targets": { status: 200, body: [{ id: 1, name: "German" }] },
      "GET /instances/3/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
    });
    const page = renderPage(<DashboardPage />);
    const guide = await screen.findByRole("region", { name: "Get started" });
    const current = within(guide).getByRole("listitem", { current: "step" });
    expect(within(current).getByText(/Movies has no target yet/)).toBeTruthy();
    expect(within(guide).getByRole("link", { name: "Choose targets" }).getAttribute("href")).toBe(
      "/instances/3?tab=assignments",
    );
    // Connected, a target exists and the sync ran: only the assignment is left.
    expect(within(guide).getAllByText(/\(done\)/)).toHaveLength(3);

    fireEvent.click(within(guide).getByRole("button", { name: "Hide guide" }));
    expect(screen.queryByRole("region", { name: "Get started" })).toBeNull();
    page.unmount();
    renderPage(<DashboardPage />);
    await screen.findByRole("region", { name: "Movies" });
    expect(screen.queryByRole("region", { name: "Get started" })).toBeNull();
  });

  it("is gone once every step is done, and says what waits for the user", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 3, name: "Movies", last_sync: { at: 100, ok: true } })],
      },
      "GET /targets": { status: 200, body: [{ id: 1, name: "German" }] },
      "GET /instances/3/assignments": {
        status: 200,
        body: { default_target_id: 1, type_defaults: [], overrides: [] },
      },
      "GET /stats": {
        status: 200,
        body: [{ instance_id: 3, statuses: { violation: 2, missing: 1 }, kinds: {}, blocked: 0 }],
      },
      "GET /queue/pending": { status: 200, body: { proposed: 0, no_progress: 0 } },
    });
    renderPage(<DashboardPage />);
    const waiting = await screen.findByRole("link", { name: /^3 below target or without a file/ });
    expect(waiting.getAttribute("href")).toBe("/findings?status=violation,missing");
    expect(screen.queryByRole("region", { name: "Get started" })).toBeNull();
  });

  it("says when nothing waits", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Movies" })] },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
      "GET /queue/pending": { status: 200, body: { proposed: 0, no_progress: 0 } },
      "GET /discovery/status": { status: 200, body: { counts: {} } },
    });
    renderPage(<DashboardPage />);
    expect(await screen.findByText(/Nothing needs you right now/)).toBeTruthy();
  });

  it("does not call it calm while a count is missing", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Movies" })] },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
      "GET /queue/pending": { status: 500, body: apiError("internal") },
      "GET /discovery/status": { status: 200, body: { counts: {} } },
    });
    renderPage(<DashboardPage />);
    await waitFor(() => expect(api.find("GET", "/queue/pending").length).toBeGreaterThan(0));
    await screen.findByRole("heading", { name: "Dashboard" });
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.queryByText(/Nothing needs you right now/)).toBeNull();
  });
});

describe("the getting started count", () => {
  const unassigned = { default_target_id: null, type_defaults: [], overrides: [] };

  it("counts the steps ticked, also those after one left open", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 3, name: "Movies", last_sync: { at: 100, ok: true } })],
      },
      "GET /targets": { status: 200, body: [] },
      "GET /instances/3/assignments": { status: 200, body: unassigned },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
    });
    renderPage(<DashboardPage />);
    const guide = await screen.findByRole("region", { name: "Get started" });
    expect(within(guide).getAllByText(/\(done\)/)).toHaveLength(2);
    expect(within(guide).getByText("2 of 4 steps done.", { exact: false })).toBeTruthy();
  });

  it("does not tick the assignments when the overrides only exclude", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 3, name: "Movies", last_sync: { at: 100, ok: true } })],
      },
      "GET /targets": { status: 200, body: [{ id: 1, name: "German" }] },
      "GET /instances/3/assignments": {
        status: 200,
        body: { ...unassigned, overrides: [{ tag_id: 4, target_id: null }] },
      },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
    });
    renderPage(<DashboardPage />);
    const guide = await screen.findByRole("region", { name: "Get started" });
    const current = within(guide).getByRole("listitem", { current: "step" });
    expect(within(current).getByText(/Movies has no target yet/)).toBeTruthy();
  });

  it("does not tick the assignments when they could not be read", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 3, name: "Movies", last_sync: { at: 100, ok: true } })],
      },
      "GET /targets": { status: 200, body: [{ id: 1, name: "German" }] },
      "GET /instances/3/assignments": { status: 500, body: apiError("internal") },
      "GET /stats": { status: 200, body: [counts(3, 0)] },
    });
    renderPage(<DashboardPage />);
    const guide = await screen.findByRole("region", { name: "Get started" });
    const current = within(guide).getByRole("listitem", { current: "step" });
    expect(within(current).getByRole("heading").textContent).toBe("Give each instance a target");
  });
});
