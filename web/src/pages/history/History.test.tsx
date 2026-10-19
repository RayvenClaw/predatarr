import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { HistoryDay } from "../../api/queries";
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
    expect(within(tiles).getByText("Down 4 over 30 days.")).toBeTruthy();
    expect(within(tiles).getByText("12")).toBeTruthy(); // searches
    expect(within(tiles).getByText("1 hunts failed.")).toBeTruthy();
    expect(within(tiles).getByText("25%")).toBeTruthy();
    expect(within(tiles).getByText("3 imports".replace("3", "2") + ", 1 removals.")).toBeTruthy();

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
    const table = await screen.findByRole("table");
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
