import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { HistoryDay, Outcomes } from "../../api/queries";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { HistoryPage } from "./HistoryPage";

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
    },
    {
      target_id: 7,
      name: null,
      open: 0,
      fixed: 2,
      searches: 3,
      unresolved_searches: 0,
      exhausted: 0,
    },
  ],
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
  });
  renderPage(<HistoryPage />, { path, route: "/history" });
  return api;
};

describe("history page", () => {
  it("summarises the range and draws every chart", async () => {
    render();
    const tiles = await screen.findByRole("list", { name: "Summary" });
    // 10-0+2 = 12 at the start, 6+2 = 8 now.
    expect(within(tiles).getByText("Needing attention").nextSibling?.textContent).toBe("8");
    // The counts start on Oct 1, so the change is told from there, not over the 30-day range.
    expect(within(tiles).getByText("Down 4 since Oct 1.")).toBeTruthy();
    expect(within(tiles).getByText("12")).toBeTruthy(); // searches
    expect(within(tiles).getByText("1 hunt failed.")).toBeTruthy();
    expect(within(tiles).getByText("25%")).toBeTruthy();
    expect(within(tiles).getByText("2 imports, 1 removal.")).toBeTruthy();

    for (const title of ["Findings", "Searches per day", "Hunt results", "Download queue"]) {
      expect(screen.getByRole("heading", { name: title })).toBeTruthy();
    }
    const charts = screen.getAllByRole("group", { name: /Arrow keys move/ });
    expect(charts).toHaveLength(4);
    // Several series: a legend; one series: none.
    expect(screen.getAllByRole("list", { name: "Legend" })).toHaveLength(3);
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
    expect(findings.textContent).toContain("Violations");
    fireEvent.keyDown(findings, { key: "ArrowLeft" });
    await waitFor(() => expect(findings.textContent).toContain("Oct 4, 2026"));
    expect(
      within(findings).getByText(/Oct 4, 2026: Violations 7, Missing 2, Unknown 1/),
    ).toBeTruthy();
    fireEvent.keyDown(findings, { key: "Home" });
    expect(findings.textContent).toContain("Oct 1, 2026");
    fireEvent.keyDown(findings, { key: "Escape" });
    await waitFor(() => expect(findings.textContent).not.toContain("Oct 1, 2026"));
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

  it("says what is missing instead of drawing empty charts", async () => {
    render("/history", days(3));
    await screen.findByRole("list", { name: "Summary" });
    expect(screen.getByText("No counts yet")).toBeTruthy();
    expect(screen.getByText("No searches in this period")).toBeTruthy();
    expect(screen.getByText("No finished hunts in this period")).toBeTruthy();
    expect(screen.getByText("No queue actions in this period")).toBeTruthy();
    expect(screen.queryAllByRole("group", { name: /Arrow keys move/ })).toHaveLength(0);
    expect(screen.getByText("Recorded from the first sync on.")).toBeTruthy();
  });

  it("reports an error and can retry", async () => {
    let fail = true;
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /stats/outcomes": { status: 200, body: OUTCOMES },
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
      name: "Median time to fix by kind of finding",
    });
    expect(within(kinds).getByRole("row", { name: /Audio language 6 1 day/ })).toBeTruthy();
    expect(within(kinds).getByRole("row", { name: /Subtitles 3 9 days/ })).toBeTruthy();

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
