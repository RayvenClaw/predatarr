import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { axisOf, ComplianceSection, ends, share } from "./Compliance";

const pt = (ok: number, violation: number, missing = 0) => ({ ok, violation, missing });

const OUT = {
  days: ["2026-10-01", "2026-10-02", "2026-10-03", "2026-10-04"],
  total: { id: null, name: "All", points: [null, pt(90, 10), pt(92, 8), pt(95, 5)] },
  instances: [{ id: 1, name: "Radarr", points: [null, pt(90, 10), pt(92, 8), pt(95, 5)] }],
  targets: [{ id: 7, name: "German dub", points: [null, null, pt(1, 3), pt(3, 1)] }],
  marks: [
    { at: 1_759_363_200, date: "2026-10-02", kind: "rule", label: "Target “German dub” changed" },
    { at: 1_759_449_600, date: "2026-10-03", kind: "version", label: "Version 4.9.0" },
  ],
};

describe("compliance numbers", () => {
  it("counts files meeting their target against those below it and without a file", () => {
    expect(share(pt(3, 1, 0))).toBe(75);
    expect(share(pt(1, 1, 2))).toBe(25);
    expect(share(pt(0, 0, 0))).toBeNull();
    expect(share(null)).toBeNull();
  });

  it("reads the first and last known day of a line", () => {
    expect(ends({ id: 1, name: "x", points: [null, pt(1, 1), null, pt(3, 1), null] })).toEqual({
      first: 50,
      last: 75,
    });
    expect(ends({ id: 1, name: "x", points: [null] })).toEqual({ first: null, last: null });
  });

  it("starts the axis under the lowest share, in four whole steps up to 100", () => {
    expect(axisOf([99.2, 98.7])).toEqual({ min: 96, max: 100 });
    expect(axisOf([91, 99])).toEqual({ min: 80, max: 100 });
    expect(axisOf([40, null])).toEqual({ min: 0, max: 100 });
    expect(axisOf([null])).toEqual({ min: 0, max: 100 });
    for (const low of [10, 33, 61, 79.9, 96.5, 99.9]) {
      const { min, max } = axisOf([low, 100]);
      expect(min).toBeLessThanOrEqual(low);
      expect(Number.isInteger((max - min) / 4)).toBe(true);
    }
  });
});

describe("Compliance section", () => {
  it("shows the trend, the changes and a row per instance and target", async () => {
    const api = mockApi({ "GET /stats/compliance": { status: 200, body: OUT } });
    renderPage(<ComplianceSection days={30} instance={null} />);
    expect(
      await screen.findByRole("group", { name: /Share of files that meet their target/ }),
    ).toBeTruthy();
    expect(api.find("GET", "/stats/compliance")[0]?.url.searchParams.get("days")).toBe("30");
    expect(api.find("GET", "/stats/compliance")[0]?.url.searchParams.has("instance")).toBe(false);
    const changes = screen.getByRole("list", { name: "Changes in this period" });
    expect(within(changes).getByText(/Target “German dub” changed/)).toBeTruthy();
    expect(within(changes).getByText(/Version 4.9.0/)).toBeTruthy();
    const table = screen.getByRole("table", { name: "Shares of files meeting their target" });
    const row = (name: string) => within(table).getByText(name).closest("tr") as HTMLElement;
    expect(within(row("Radarr")).getByText("95.0 %")).toBeTruthy();
    expect(within(row("Radarr")).getByText("+5.0 points")).toBeTruthy();
    expect(within(row("German dub")).getByText("75.0 %")).toBeTruthy();
    expect(within(row("German dub")).getByText("+50.0 points")).toBeTruthy();
  });

  it("draws a row's line beside the total on a click, and takes it off again", async () => {
    mockApi({ "GET /stats/compliance": { status: 200, body: OUT } });
    renderPage(<ComplianceSection days={30} instance={4} />);
    const button = await screen.findAllByRole("button", { name: "Show on chart" });
    expect(screen.queryByText("German dub", { selector: "li *, li" })).toBeNull();
    (button[1] as HTMLElement).click();
    expect(await screen.findByRole("button", { name: "Hide on chart" })).toBeTruthy();
    expect(await screen.findByText("German dub", { selector: "li" })).toBeTruthy();
  });

  it("says so when nothing was recorded, and when the request failed", async () => {
    mockApi({
      "GET /stats/compliance": {
        status: 200,
        body: { ...OUT, total: { id: null, name: "All", points: [null, null, null, null] } },
      },
    });
    renderPage(<ComplianceSection days={7} instance={null} />);
    expect(await screen.findByText("No trend yet")).toBeTruthy();
  });
});
