import { useQueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { describe, expect, it, vi } from "vitest";
import {
  keys,
  type Forecast,
  type HistoryDay,
  type Instance,
  type InstanceForecast,
  type Outcomes,
} from "../../api/queries";
import { instance } from "../../test/fixtures";
import { apiError, mockApi as baseMockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { HistoryPage } from "./HistoryPage";
import { daysOf } from "./model";

/** The trend card asks for its own data; most tests here are about something else, so it gets none. */
const NO_TREND = {
  days: [],
  total: { id: null, name: "All", points: [] },
  instances: [],
  targets: [],
  marks: [],
};
const mockApi: typeof baseMockApi = (routes) =>
  baseMockApi({ "GET /stats/compliance": { status: 200, body: NO_TREND }, ...routes });

function days(n: number, over: (i: number) => Partial<HistoryDay> = () => ({})): HistoryDay[] {
  return Array.from({ length: n }, (_, i) => ({
    date: `2026-10-${String(i + 1).padStart(2, "0")}`,
    findings: null,
    hunts: 0,
    failed_hunts: 0,
    searches: 0,
    upgrades: 0,
    checked: 0,
    fixed: 0,
    imports: 0,
    removals: 0,
    ...over(i),
  }));
}

const counts = (violation: number, missing: number, unknown = 0) => ({
  total: 50,
  violation,
  missing,
  unknown,
  ok: 50 - violation - missing - unknown,
  ignored: 0,
  excluded: 0,
  audio: 0,
  subtitle: 0,
  quality: 0,
  blocked: 0,
});

const FULL = days(5, (i) => ({
  findings: counts(10 - i, 2, 1),
  searches: i === 4 ? 0 : 3,
  checked: i === 4 ? 0 : 4,
  fixed: i === 4 ? 0 : 1,
  imports: i === 3 ? 2 : 0,
  removals: i === 3 ? 1 : 0,
  failed_hunts: i === 0 ? 1 : 0,
}));

const OUTCOMES: Outcomes = {
  days: 30,
  recorded_since: 1_760_000_000,
  summary: {
    opened: 14,
    fixed: 9,
    fixed_by_hunt: 5,
    fixed_by_queue: 1,
    fixed_by_subtitle: 0,
    fixed_elsewhere: 3,
    reassessed: 0,
    open_now: 21,
    searches: 40,
    searches_per_hunt_fix: 8,
  },
  time_to_fix: {
    count: 9,
    median_secs: 3 * 86_400,
    p90_secs: 9 * 86_400,
    by_kind: [
      { kind: "audio", count: 6, median_secs: 86_400 },
      { kind: "subtitle", count: 3, median_secs: 9 * 86_400 },
    ],
  },
  indexers: [
    {
      indexer: "NZBdemo",
      grabs: 4,
      fixed: 2,
      no_fix: 1,
      unverified: 0,
      failed: 1,
      stalled: 0,
      pending: 0,
      fix_rate: 0.5,
    },
    {
      indexer: "Drone",
      grabs: 1,
      fixed: 0,
      no_fix: 0,
      unverified: 0,
      failed: 0,
      stalled: 0,
      pending: 1,
      fix_rate: null,
    },
  ],
  targets: [
    {
      target_id: 1,
      name: "German household",
      open: 21,
      fixed: 9,
      searches: 57,
      unresolved_searches: 31,
      exhausted: 4,
      looping: 2,
    },
    {
      target_id: 7,
      name: null,
      open: 0,
      fixed: 2,
      searches: 3,
      unresolved_searches: 0,
      exhausted: 0,
      looping: 0,
    },
  ],
};

const ESTIMATE = {
  searches_per_day: 200,
  items_per_day: 200,
  round_days: 40,
  clear_days: 120,
  fixes_per_day: 30,
  trend: "shrinking",
  limited_by: "daily_search_cap",
};

const INSTANCE_FORECAST: InstanceForecast = {
  instance_id: 1,
  name: "Radarr",
  open: 8100,
  waiting: 8000,
  missing: 500,
  cooling: 60,
  never_searched: 1200,
  held: {
    blocked: 90,
    ignored: 0,
    given_up: 10,
    looping: 0,
    no_release: 0,
    in_progress: 0,
    not_hunted: 0,
    batch_off: 0,
  },
  cooldown_secs: 7 * 86_400,
  items_per_search: 1,
  searches_per_fix: 6.5,
  new_per_day: 5,
  other_fixes_per_day: 2,
  recent_per_day: 180,
  peak_per_day: 200,
  estimate: ESTIMATE,
  scenarios: [
    {
      setting: "daily_search_cap",
      from: 200,
      to: 400,
      estimate: { ...ESTIMATE, round_days: 20, clear_days: 60, limited_by: "hourly_search_cap" },
    },
    { setting: "hourly_search_cap", from: 20, to: 40, estimate: ESTIMATE },
    {
      setting: "item_cooldown",
      from: 604_800,
      to: 302_400,
      estimate: ESTIMATE,
    },
  ],
};

const FORECAST: Forecast = {
  window_days: 30,
  instances: [INSTANCE_FORECAST],
  targets: [
    { target_id: 1, name: "German household", searches: 4800.4, share: 0.8, fixed: 0, open: 7000 },
    { target_id: 7, name: null, searches: 1200, share: 0.2, fixed: 80, open: 3 },
  ],
};

const forecastFor = (...rows: Partial<InstanceForecast>[]): Forecast => ({
  ...FORECAST,
  instances: rows.map((r) => ({ ...INSTANCE_FORECAST, ...r })),
});

const renderForecast = (body: Forecast) => {
  const api = mockApi({
    "GET /instances": { status: 200, body: [instance()] },
    "GET /stats/history": { status: 200, body: { days: FULL } },
    "GET /stats/outcomes": { status: 200, body: OUTCOMES },
    "GET /stats/forecast": { status: 200, body },
  });
  renderPage(<HistoryPage />, { path: "/history", route: "/history" });
  return api;
};

/** The first entry, failing the test when there is none. */
function one<T>(list: readonly T[], i = 0): T {
  const v = list[i];
  if (v === undefined) throw new Error(`no entry ${i}`);
  return v;
}

const render = (path = "/history", body: HistoryDay[] = FULL) => {
  const api = mockApi({
    "GET /instances": { status: 200, body: [instance(), instance({ id: 2, name: "Sonarr" })] },
    "GET /stats/history": { status: 200, body: { days: body } },
    "GET /stats/outcomes": { status: 200, body: OUTCOMES },
    "GET /stats/forecast": { status: 200, body: FORECAST },
  });
  renderPage(<HistoryPage />, { path, route: "/history" });
  return api;
};

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

/** The page at `path`, reached from /elsewhere, with a Back button above it. */
const renderWithBack = (path = "/history") => {
  mockApi({
    "GET /instances": { status: 200, body: [instance(), instance({ id: 2, name: "Sonarr" })] },
    "GET /stats/history": { status: 200, body: { days: FULL } },
    "GET /stats/outcomes": { status: 200, body: OUTCOMES },
    "GET /stats/forecast": { status: 200, body: FORECAST },
  });
  renderPage(
    <>
      <BackButton />
      <HistoryPage />
    </>,
    { path, route: "/history", before: ["/elsewhere"] },
  );
};
const back = () => fireEvent.click(screen.getByRole("button", { name: "Browser back" }));

describe("history page", () => {
  it("summarises the range and draws every chart", async () => {
    render();
    const tiles = await screen.findByRole("list", { name: "Summary" });
    // 10-0+2 = 12 at the start, 6+2 = 8 now.
    expect(within(tiles).getByText("Needs fixing").nextSibling?.textContent).toBe("8");
    // The counts start on Oct 1, so the change is told from there, not over the 30-day range.
    expect(within(tiles).getByText("Down 4 since Oct 1.")).toBeTruthy();
    expect(within(tiles).getByText("12")).toBeTruthy(); // searches
    expect(within(tiles).getByText("1 hunt failed.")).toBeTruthy();
    expect(within(tiles).getByText("25%")).toBeTruthy();
    expect(within(tiles).getByText("2 imports, 1 removal.")).toBeTruthy();

    for (const title of ["Findings", "Searches per day", "Hunt results", "Download queue"]) {
      expect(screen.getByRole("heading", { level: 2, name: title })).toBeTruthy();
    }
    const charts = screen.getAllByRole("group", { name: /Arrow keys move/ });
    expect(charts).toHaveLength(4);
    // Several series: a legend; one series: none.
    expect(screen.getAllByRole("list", { name: "Legend" })).toHaveLength(3);
  });

  it("switches to hourly ranges, asks for hours and labels the hours", async () => {
    const hourly = days(3, (i) => ({
      date: `2026-10-20T${String(10 + i)}`,
      findings: counts(5 - i, 0),
      searches: 2,
    }));
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /stats/history": { status: 200, body: { granularity: "hour", days: hourly } },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 200, body: FORECAST },
    });
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    await screen.findByRole("list", { name: "Summary" });
    fireEvent.click(screen.getByRole("button", { name: "Hourly" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?hours=24"));
    await waitFor(() =>
      expect(
        api.find("GET", "/stats/history").some((c) => c.url.searchParams.get("hours") === "24"),
      ).toBe(true),
    );
    expect(screen.getByRole("button", { name: "24 hours" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    expect(await screen.findByRole("heading", { name: "Searches per hour" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hourly" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    // The keyboard help counts in the charts' own buckets.
    expect(
      screen.getAllByRole("group", { name: /Arrow keys move by an hour/ }).length,
    ).toBeGreaterThan(0);
    expect(screen.queryAllByRole("group", { name: /Arrow keys move by a day/ })).toHaveLength(0);
    // The outcomes beside it are told in the whole UTC days the 24 hours reach into.
    const want = String(daysOf({ days: 30, hours: 24 }, Date.now()));
    await waitFor(() =>
      expect(
        api.find("GET", "/stats/outcomes").some((c) => c.url.searchParams.get("days") === want),
      ).toBe(true),
    );
    fireEvent.click(screen.getByRole("button", { name: "Daily" }));
    await waitFor(() => expect(currentLocation()).toBe("/history"));
  });

  it("asks the API for the range and instance in the URL, and writes changes back", async () => {
    const api = render("/history?days=90&instance=2");
    await screen.findByRole("list", { name: "Summary" });
    const call = one(api.find("GET", "/stats/history"));
    expect(call.url.searchParams.get("days")).toBe("90");
    expect(call.url.searchParams.get("instance")).toBe("2");
    expect(screen.getByRole("button", { name: "90 days" }).getAttribute("aria-pressed")).toBe(
      "true",
    );

    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?days=7&instance=2"));
    fireEvent.click(screen.getByRole("button", { name: "1 year" }));
    await waitFor(() => expect(currentLocation()).toContain("days=365"));
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "" } });
    await waitFor(() => expect(currentLocation()).toBe("/history?days=365"));
    await waitFor(() =>
      expect(
        api.find("GET", "/stats/history").some((c) => c.url.searchParams.get("days") === "365"),
      ).toBe(true),
    );
  });

  it("steps back through range and instance changes", async () => {
    renderWithBack();
    await screen.findByRole("list", { name: "Summary" });
    fireEvent.click(screen.getByRole("button", { name: "90 days" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90"));
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "2" } });
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90&instance=2"));

    back();
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90"));
    back();
    await waitFor(() => expect(currentLocation()).toBe("/history"));
    expect(screen.getByRole("button", { name: "30 days" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
  });

  it("undoes a switch to the table with one Back, and the range with the next", async () => {
    renderWithBack();
    await screen.findByRole("list", { name: "Summary" });
    fireEvent.click(screen.getByRole("button", { name: "90 days" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90"));
    fireEvent.click(screen.getByRole("button", { name: "Show as table" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90&view=table"));

    back();
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90"));
    expect(await screen.findAllByRole("group", { name: /Arrow keys move/ })).toHaveLength(4);
    expect(screen.getByRole("button", { name: "90 days" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    back();
    await waitFor(() => expect(currentLocation()).toBe("/history"));
  });

  it("adds no Back step for a press that changes nothing", async () => {
    renderWithBack();
    await screen.findByRole("list", { name: "Summary" });
    fireEvent.click(screen.getByRole("button", { name: "30 days" }));
    fireEvent.click(screen.getByRole("button", { name: "30 days" }));
    back();
    await waitFor(() => expect(currentLocation()).toBe("/elsewhere"));
  });

  it("adds no Back step for the chosen range in a hand-typed URL", async () => {
    renderWithBack("/history?instance=2&days=90");
    await screen.findByRole("option", { name: "Sonarr" });
    fireEvent.click(screen.getByRole("button", { name: "90 days" }));
    back();
    await waitFor(() => expect(currentLocation()).toBe("/elsewhere"));
  });

  it("drops an instance that no longer exists", async () => {
    const gone = (call: Call, body: unknown) =>
      call.url.searchParams.get("instance") === "99"
        ? { status: 404, body: apiError("not_found", "Not found.") }
        : { status: 200, body };
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance(), instance({ id: 2, name: "Sonarr" })] },
      "GET /stats/history": (call) => gone(call, { days: FULL }),
      "GET /stats/outcomes": (call) => gone(call, OUTCOMES),
      "GET /stats/forecast": (call) => gone(call, FORECAST),
    });
    renderPage(<HistoryPage />, { path: "/history?days=90&instance=99", route: "/history" });
    await waitFor(() => expect(currentLocation()).toBe("/history?days=90"));
    expect(await screen.findByRole("list", { name: "Summary" })).toBeTruthy();
    expect(await screen.findByRole("list", { name: "Outcome figures" })).toBeTruthy();
    expect(screen.queryByText(/Could not load/)).toBeNull();
    const last = api.find("GET", "/stats/history").at(-1);
    expect(last?.url.searchParams.get("days")).toBe("90");
    expect(last?.url.searchParams.has("instance")).toBe(false);
  });

  it("fetches a cached instance list again before dropping an instance it lacks", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance(), instance({ id: 2, name: "Sonarr" })] },
      "GET /stats/history": { status: 200, body: { days: FULL } },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 200, body: FORECAST },
    });
    // Fetched a second ago, before instance 2 was added: fresh to the app's 5 s staleTime, so
    // mounting the page alone would not fetch it again.
    function Cached() {
      const qc = useQueryClient();
      useState(() => {
        qc.setQueryDefaults(keys.instances, { staleTime: 5_000 });
        qc.setQueryData(keys.instances, [instance()], { updatedAt: Date.now() - 1_000 });
      });
      return <HistoryPage />;
    }
    renderPage(<Cached />, { path: "/history?days=90&instance=2", route: "/history" });
    await screen.findByRole("option", { name: "Sonarr", selected: true });
    expect(api.find("GET", "/instances")).toHaveLength(1);
    expect(currentLocation()).toBe("/history?days=90&instance=2");
  });

  it("falls back to 30 days for an unknown range", async () => {
    const api = render("/history?days=45");
    await screen.findByRole("list", { name: "Summary" });
    expect(one(api.find("GET", "/stats/history")).url.searchParams.get("days")).toBe("30");
  });

  it("shows the tooltip on keyboard focus and announces it", async () => {
    render();
    const findings = one(await screen.findAllByRole("group", { name: /Arrow keys move/ }));
    findings.focus();
    fireEvent.keyDown(findings, { key: "ArrowRight" });
    expect(findings.textContent).toContain("Oct 5, 2026");
    expect(findings.textContent).toContain("Below target");
    fireEvent.keyDown(findings, { key: "ArrowLeft" });
    await waitFor(() => expect(findings.textContent).toContain("Oct 4, 2026"));
    expect(
      within(findings).getByText(/Oct 4, 2026: Below target 7, No file 2, Can't tell 1/),
    ).toBeTruthy();
    fireEvent.keyDown(findings, { key: "Home" });
    expect(findings.textContent).toContain("Oct 1, 2026");
    fireEvent.keyDown(findings, { key: "Escape" });
    await waitFor(() => expect(findings.textContent).not.toContain("Oct 1, 2026"));
  });

  it("tells the findings lines apart without colour", async () => {
    render();
    const chart = await screen.findByRole("group", {
      name: /^Items below target, with no file or that predatarr can't tell/,
    });
    const dashes = (lines: Iterable<Element>) =>
      [...lines].map((l) => l.getAttribute("stroke-dasharray"));
    // Solid, dashed, dotted: the lines, their legend keys and their tooltip keys alike.
    const drawn = [null, "6 6", "0 5"];
    expect(dashes(chart.querySelectorAll("path"))).toEqual(drawn);
    const legend = within(chart.parentElement ?? chart).getByRole("list", { name: "Legend" });
    expect(dashes(legend.querySelectorAll("line"))).toEqual(drawn);
    chart.focus();
    fireEvent.keyDown(chart, { key: "End" });
    expect(dashes(chart.querySelectorAll("svg[width='18'] line"))).toEqual(drawn);
  });

  it("moves a week at a time with Page Up and Page Down", async () => {
    render(
      "/history",
      days(30, () => ({ searches: 1 })),
    );
    const chart = await screen.findByRole("group", { name: /^Searches per day/ });
    expect(chart.getAttribute("aria-label")).toContain("Page Up and Page Down by a week");
    chart.focus();
    fireEvent.keyDown(chart, { key: "End" });
    expect(chart.textContent).toContain("Oct 30, 2026");
    fireEvent.keyDown(chart, { key: "PageUp" });
    expect(chart.textContent).toContain("Oct 23, 2026");
    fireEvent.keyDown(chart, { key: "PageDown" });
    expect(chart.textContent).toContain("Oct 30, 2026");
    // Held at either end.
    fireEvent.keyDown(chart, { key: "PageDown" });
    expect(chart.textContent).toContain("Oct 30, 2026");
    fireEvent.keyDown(chart, { key: "Home" });
    fireEvent.keyDown(chart, { key: "PageUp" });
    expect(chart.textContent).toContain("Oct 1, 2026");
  });

  it("lists every value in the table view", async () => {
    render();
    fireEvent.click(await screen.findByRole("button", { name: "Show as table" }));
    const table = await screen.findByRole("table", { name: /Every value in the charts/ });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(1 + 5);
    // Newest first.
    expect(within(one(rows, 1)).getByRole("rowheader").textContent).toContain("Oct 5, 2026");
    expect(within(one(rows, 4)).getByText("2", { selector: "td" })).toBeTruthy();
    expect(screen.queryByRole("group", { name: /Arrow keys move/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show charts" }));
    expect(await screen.findAllByRole("group", { name: /Arrow keys move/ })).toHaveLength(4);
  });

  it("points to an instance's queue settings only where automation is off", async () => {
    const mode = (queue_mode: Instance["settings"]["queue_mode"]) => ({
      ...instance().settings,
      queue_mode,
    });
    mockApi({
      "GET /instances": {
        status: 200,
        body: [
          instance({ id: 1, name: "Movies", settings: mode("propose") }),
          instance({ id: 2, name: "Shows", settings: mode("off") }),
        ],
      },
      "GET /stats/history": { status: 200, body: { days: days(3) } },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 200, body: FORECAST },
    });
    const queue = async () => {
      const state = (await screen.findByText("No queue actions in this period")).parentElement;
      if (!state) throw new Error("no queue state");
      return state;
    };
    const view = renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    await screen.findByRole("option", { name: "Shows" });
    // Movies proposes queue actions: nothing to turn on, just none in this period.
    expect((await queue()).textContent).toBe("No queue actions in this period");
    view.unmount();

    renderPage(<HistoryPage />, { path: "/history?instance=2", route: "/history" });
    const link = await within(await queue()).findByRole("link", { name: "settings of Shows" });
    expect(link.getAttribute("href")).toBe("/instances/2?tab=settings");
  });

  it("opens on the table the URL asks for, with a toggle whose name is not contradicted", async () => {
    const api = render("/history?days=7&view=table");
    expect(await screen.findByRole("table", { name: /Every value in the charts/ })).toBeTruthy();
    const toggle = screen.getByRole("button", { name: "Show charts" });
    expect(toggle.hasAttribute("aria-pressed")).toBe(false);
    fireEvent.click(toggle);
    await waitFor(() => expect(currentLocation()).toBe("/history?days=7"));
    expect(await screen.findAllByRole("group", { name: /Arrow keys move/ })).toHaveLength(4);
    // The same answer in another form: not fetched again.
    expect(api.find("GET", "/stats/history")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Show as table" }));
    await waitFor(() => expect(currentLocation()).toBe("/history?days=7&view=table"));
  });

  it("says what is missing instead of drawing empty charts", async () => {
    render("/history", days(3));
    await screen.findByRole("list", { name: "Summary" });
    expect(screen.getByText("No counts yet")).toBeTruthy();
    expect(screen.getByText("No searches in this period")).toBeTruthy();
    expect(screen.getByText("No finished hunts in this period")).toBeTruthy();
    // Queue automation is off for both instances: where to turn it on, per instance.
    const queue = screen.getByText("No queue actions in this period").parentElement;
    if (!queue) throw new Error("no queue state");
    const link = await within(queue).findByRole("link", { name: "Instances" });
    expect(link.getAttribute("href")).toBe("/instances");
    expect(screen.queryAllByRole("group", { name: /Arrow keys move/ })).toHaveLength(0);
    expect(screen.getByText("Recorded from the first sync on.")).toBeTruthy();
  });

  it("cancels its requests once the page is left", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    const sent = (path: string) =>
      seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${path}`));
    await waitFor(() => expect(sent("/stats/history") && sent("/stats/outcomes")).toBeTruthy());
    view.unmount();
    expect(sent("/stats/history")?.signal.aborted).toBe(true);
    expect(sent("/stats/outcomes")?.signal.aborted).toBe(true);
  });

  it("says what is loading", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    await waitFor(() =>
      expect(screen.getAllByRole("status").map((el) => el.textContent)).toEqual(
        expect.arrayContaining(["Loading history…", "Loading outcomes…"]),
      ),
    );
  });

  it("reports an error and can retry", async () => {
    let fail = true;
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 200, body: FORECAST },
      "GET /stats/history": () =>
        fail
          ? {
              status: 500,
              body: { error: { code: "internal", message: "Boom.", request_id: "r" } },
            }
          : { status: 200, body: { days: FULL } },
    });
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    expect(await screen.findByText(/Boom\./)).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: /Retry|Try again/ }));
    expect(await screen.findByRole("list", { name: "Summary" })).toBeTruthy();
  });
});

describe("outcomes", () => {
  it("summarises fixes, time to fix and cost", async () => {
    const api = render("/history?days=90&instance=2");
    const tiles = await screen.findByRole("list", { name: "Outcome figures" });
    expect(within(tiles).getByText("9")).toBeTruthy();
    expect(
      within(tiles).getByText("5 by hunts, 1 by the download queue, 3 elsewhere."),
    ).toBeTruthy();
    expect(within(tiles).getByText("3 days")).toBeTruthy();
    expect(within(tiles).getByText("9 in 10 took 9 days or less.")).toBeTruthy();
    expect(within(tiles).getByText("8.0")).toBeTruthy();
    expect(within(tiles).getByText("40 searches, 5 fixed by a hunt.")).toBeTruthy();
    expect(within(tiles).getByText("21")).toBeTruthy();
    const call = one(api.find("GET", "/stats/outcomes"));
    expect(call.url.searchParams.get("days")).toBe("90");
    expect(call.url.searchParams.get("instance")).toBe("2");
  });

  it("lists time per kind, the costliest targets and the indexers", async () => {
    render();
    const kinds = await screen.findByRole("table", {
      name: "Median time to fix by problem",
    });
    expect(within(kinds).getByRole("row", { name: /Audio 6 1 day/ })).toBeTruthy();
    expect(within(kinds).getByRole("row", { name: /Subtitles 3 9 days/ })).toBeTruthy();
    // The cards sit under the Outcomes h2, so their titles are h3.
    expect(screen.getByRole("heading", { level: 2, name: "Outcomes" })).toBeTruthy();
    for (const title of ["Time to fix", "Targets", "Indexers"]) {
      expect(screen.getByRole("heading", { level: 3, name: title })).toBeTruthy();
    }

    const targets = screen.getByRole("table", { name: "Searches spent per target" });
    const rows = within(targets).getAllByRole("row");
    expect(one(rows, 1).textContent).toContain("German household");
    expect(
      within(one(rows, 1)).getByRole("link", { name: "German household" }).getAttribute("href"),
    ).toBe("/targets/1");
    expect(one(rows, 1).textContent).toContain("31");
    expect(one(rows, 2).textContent).toContain("Deleted target");

    const indexers = screen.getByRole("table", { name: "Grabs and their results per indexer" });
    const ix = within(indexers).getAllByRole("row");
    expect(one(ix, 1).textContent).toContain("NZBdemo");
    expect(one(ix, 1).textContent).toContain("50%");
    expect(one(ix, 2).textContent).toContain("Drone");
    expect(one(ix, 2).textContent).toContain("—");
    expect(within(indexers).getByRole("columnheader", { name: "Not judged yet" })).toBeTruthy();
  });

  it("loads beside the history, and shows even when the history fails", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /stats/history": { status: 500, body: apiError("internal", "Boom.") },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 200, body: FORECAST },
    });
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    expect(await screen.findByRole("list", { name: "Outcome figures" })).toBeTruthy();
    expect(screen.getByText(/Boom\./)).toBeTruthy();
    expect(api.find("GET", "/stats/outcomes")).toHaveLength(1);
  });

  it("dims itself while its own range loads, and retries on its own", async () => {
    let fail = false;
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /stats/history": { status: 200, body: { days: FULL } },
      "GET /stats/outcomes": () =>
        fail
          ? { status: 500, body: apiError("internal", "Outcomes broke.") }
          : { status: 200, body: OUTCOMES },
    });
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    await screen.findByRole("list", { name: "Outcome figures" });
    const section = screen.getByRole("region", { name: "Outcomes" });
    expect(section.getAttribute("aria-busy")).toBeNull();

    // Hold the outcomes for the new range while the history answers at once.
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    const answer = api.fetch.getMockImplementation();
    if (!answer) throw new Error("no fetch mock");
    api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      if (new URL(req.url).pathname.endsWith("/stats/outcomes")) await held;
      return answer(req);
    });
    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() =>
      expect(
        api.find("GET", "/stats/history").some((c) => c.url.searchParams.get("days") === "7"),
      ).toBe(true),
    );
    await waitFor(() =>
      expect(screen.getByRole("list", { name: "Summary" }).closest("[aria-busy]")).toBeNull(),
    );
    // The history has its 7 days; the outcomes still show the 30 and say so.
    expect(section.getAttribute("aria-busy")).toBe("true");
    release();
    await waitFor(() => expect(section.getAttribute("aria-busy")).toBeNull());

    fail = true;
    fireEvent.click(screen.getByRole("button", { name: "90 days" }));
    const alert = await within(section).findByRole("alert");
    expect(alert.textContent).toContain("Could not load the outcomes");
    expect(alert.textContent).toContain("Outcomes broke.");
    fail = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(within(section).queryByRole("alert")).toBeNull());
    expect(within(section).getByRole("list", { name: "Outcome figures" })).toBeTruthy();
  });

  it("says so when nothing has been recorded", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /stats/history": { status: 200, body: { days: FULL } },
      "GET /stats/outcomes": {
        status: 200,
        body: {
          ...OUTCOMES,
          recorded_since: null,
          summary: {
            ...OUTCOMES.summary,
            fixed: 0,
            fixed_by_hunt: 0,
            fixed_by_queue: 0,
            fixed_elsewhere: 0,
            reassessed: 0,
            searches_per_hunt_fix: null,
          },
          time_to_fix: { count: 0, median_secs: null, p90_secs: null, by_kind: [] },
          indexers: [],
          targets: [],
        },
      },
    });
    renderPage(<HistoryPage />, { path: "/history", route: "/history" });
    expect(await screen.findByText("No fixes in this period")).toBeTruthy();
    expect(screen.getByText("No findings in this period")).toBeTruthy();
    expect(screen.getByText("No grabs in this period")).toBeTruthy();
    expect(screen.getByText("Searches per hunt fix").nextSibling?.textContent).toBe("—");
  });
});

describe("Backlog forecast", () => {
  it("says how long the backlog takes and what holds it", async () => {
    renderForecast(FORECAST);
    const tiles = await screen.findByRole("list", { name: "Forecast for Radarr" });
    expect(within(tiles).getByText("4 months")).toBeTruthy();
    expect(within(tiles).getByText("40 days")).toBeTruthy();
    expect(within(tiles).getByText("8,000")).toBeTruthy();
    expect(within(tiles).getByText("Daily search limit")).toBeTruthy();
    expect(tiles.textContent).toContain("About 32 fixed a day, 5 new.");
    expect(tiles.textContent).toContain("60 in cooldown, 1,200 never searched.");
    expect(tiles.textContent).toContain("200 searches a day allowed, 180 a day lately.");
    expect(screen.getByText(/Not counted.*90 blocked, 10 given up\./)).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Backlog forecast" })).toBeTruthy();
  });

  it("shows what a changed limit would do, and which changes do nothing", async () => {
    renderForecast(FORECAST);
    const table = await screen.findByRole("table", {
      name: "What one changed setting would do for Radarr",
    });
    expect(
      within(table).getByRole("row", {
        name: /Daily search limit 200 → 400 20 days 2 months Hourly search limit/,
      }),
    ).toBeTruthy();
    expect(
      within(table).getByRole("row", { name: /Hourly search limit 20 → 40 No change No change/ }),
    ).toBeTruthy();
    expect(
      within(table).getByRole("row", { name: /Cooldown 7 days → 3 days 12 h No change/ }),
    ).toBeTruthy();
    expect(screen.getByRole("link", { name: "settings of Radarr" }).getAttribute("href")).toBe(
      "/instances/1?tab=settings",
    );
  });

  it("says so when no change would help", async () => {
    const pace = { ...ESTIMATE, limited_by: "pace" };
    renderForecast(
      forecastFor({
        estimate: pace,
        peak_per_day: 90,
        scenarios: [{ setting: "daily_search_cap", from: 200, to: 400, estimate: pace }],
      }),
    );
    const tiles = await screen.findByRole("list", { name: "Forecast for Radarr" });
    expect(within(tiles).getByText("Recent pace")).toBeTruthy();
    expect(screen.getByText(/busiest recent day had 90 searches/)).toBeTruthy();
    expect(screen.getByText(/None of these would change the estimate/)).toBeTruthy();
  });

  it("warns when items come back before a round ends", async () => {
    renderForecast(forecastFor({ cooldown_secs: 3 * 86_400 }));
    expect(await screen.findByText(/The first items come back after 3 days/)).toBeTruthy();
  });

  it("says plainly when the counts contradict the estimate", async () => {
    const check = {
      days: 13,
      from_open: 10_400,
      to_open: 10_569,
      jumps: 1,
      measured_per_day: 13,
      predicted_per_day: -86,
      verdict: "disagrees",
    };
    renderForecast(forecastFor({ check }));
    expect(await screen.findByText("The counts say otherwise")).toBeTruthy();
    expect(
      screen.getByText(
        /expects the backlog shrinks by about 86 a day, but over the last 13 days it grew by about 13 a day/,
      ),
    ).toBeTruthy();
    expect(screen.getByText(/1 jump from rule changes left out/)).toBeTruthy();
  });

  it("stays quiet when the counts agree", async () => {
    const check = {
      days: 13,
      from_open: 9000,
      to_open: 8000,
      jumps: 0,
      measured_per_day: -77,
      predicted_per_day: -86,
      verdict: "agrees",
    };
    renderForecast(forecastFor({ check }));
    expect((await screen.findAllByText("One round")).length).toBeGreaterThan(0);
    expect(screen.queryByText("The counts say otherwise")).toBeNull();
    expect(screen.queryByText("Slower than estimated")).toBeNull();
  });

  it("does not guess without enough fixes, nor when findings outrun them", async () => {
    renderForecast(
      forecastFor(
        {
          instance_id: 1,
          name: "Few fixes",
          searches_per_fix: null,
          estimate: { ...ESTIMATE, trend: "unknown", clear_days: null, fixes_per_day: null },
        },
        {
          instance_id: 2,
          name: "Falling behind",
          new_per_day: 400,
          estimate: { ...ESTIMATE, trend: "growing", clear_days: null, fixes_per_day: 50 },
        },
      ),
    );
    const few = await screen.findByRole("list", { name: "Forecast for Few fixes" });
    expect(few.textContent).toContain("Too few fixes in these days to tell.");
    const behind = screen.getByRole("list", { name: "Forecast for Falling behind" });
    expect(within(behind).getByText("Not shrinking")).toBeTruthy();
    expect(behind.textContent).toContain("About 400 new findings a usual day, 52 fixed.");
  });

  it("keeps an instance with nothing to do, or hunting off, to a sentence", async () => {
    renderForecast(
      forecastFor(
        {
          instance_id: 1,
          name: "Done",
          waiting: 0,
          estimate: { ...ESTIMATE, trend: "clear", round_days: 0, clear_days: null },
          scenarios: [],
        },
        {
          instance_id: 2,
          name: "Stopped",
          waiting: 1,
          estimate: { ...ESTIMATE, trend: "off", round_days: null, clear_days: null },
          scenarios: [],
        },
      ),
    );
    expect(await screen.findByText("Nothing waits for a search.")).toBeTruthy();
    expect(screen.getByText(/Hunting is off, so 1 finding waits/)).toBeTruthy();
    expect(screen.queryByRole("list", { name: "Forecast for Done" })).toBeNull();
  });

  it("ranks the targets by what they spent and flags spending without a fix", async () => {
    renderForecast(FORECAST);
    const table = await screen.findByRole("table", { name: "Share of the searches per target" });
    const rows = within(table).getAllByRole("row");
    expect(one(rows, 1).textContent).toContain("4,800");
    expect(one(rows, 1).textContent).toContain("80%");
    expect(
      within(one(rows, 1)).getByRole("link", { name: "German household" }).getAttribute("href"),
    ).toBe("/targets/1");
    expect(one(rows, 2).textContent).toContain("Deleted target");
    expect(one(rows, 2).textContent).toContain("15.0");
  });

  it("asks for the instance picked above, and fails on its own", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /stats/history": { status: 200, body: { days: FULL } },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
      "GET /stats/forecast": { status: 500, body: apiError("internal", "Forecast broke.") },
    });
    renderPage(<HistoryPage />, { path: "/history?instance=1", route: "/history" });
    expect((await screen.findByRole("alert")).textContent).toContain("Forecast broke.");
    expect(one(api.find("GET", "/stats/forecast")).url.searchParams.get("instance")).toBe("1");
    expect(await screen.findByRole("heading", { level: 2, name: "Outcomes" })).toBeTruthy();
    expect(await screen.findByRole("table", { name: "Searches spent per target" })).toBeTruthy();
  });
});
