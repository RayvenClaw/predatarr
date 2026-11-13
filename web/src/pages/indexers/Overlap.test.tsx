import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { Overlap, overlapVerdict } from "./Overlap";
import type { IndexerOverlap } from "./queries";

function row(over: Partial<IndexerOverlap> = {}): IndexerOverlap {
  return {
    id: 1,
    name: "NZBs",
    enabled: true,
    grabs: 0,
    only_here: 0,
    elsewhere: 0,
    unknown: 0,
    fixed: 0,
    fixed_only_here: 0,
    with: [],
    ...over,
  };
}

const NOW = Math.floor(Date.now() / 1000);

describe("what each indexer alone brought", () => {
  it("says in words who brought nothing and who only brought copies", () => {
    expect(
      overlapVerdict([
        row({ name: "Idle" }),
        row({ name: "Off", enabled: false }),
        row({ name: "Copy", grabs: 4, elsewhere: 4 }),
        row({ name: "Twin", grabs: 1, elsewhere: 1 }),
        row({ name: "Unsure", grabs: 3, elsewhere: 2, unknown: 1 }),
        row({ name: "Needed", grabs: 9, only_here: 2, elsewhere: 7 }),
      ]),
    ).toEqual([
      "Nothing was downloaded from Idle.",
      "Every release downloaded from Copy and Twin was on another indexer too.",
    ]);
    expect(overlapVerdict([row({ grabs: 2, only_here: 2 })])).toEqual([]);
  });

  it("lists the downloads per indexer and asks for the days shown", async () => {
    const api = mockApi({
      "GET /indexers/overlap": {
        status: 200,
        body: {
          days: 7,
          since: NOW - 86_400 * 90,
          indexers: [
            row({
              grabs: 1234,
              only_here: 30,
              elsewhere: 1200,
              unknown: 4,
              fixed: 50,
              fixed_only_here: 3,
              with: [
                { indexer_id: 2, name: "Geek", grabs: 900 },
                { indexer_id: 9, name: null, grabs: 2 },
              ],
            }),
            row({ id: 2, name: "Geek" }),
          ],
        },
      },
    });
    renderPage(<Overlap days={7} />, { path: "/indexers/stats" });
    const table = await screen.findByRole("table", { name: /Downloads per indexer over 7 days/ });
    const [, first] = within(table).getAllByRole("row");
    if (!first) throw new Error("missing row");
    expect(
      within(first)
        .getAllByRole("cell")
        .map((c) => c.textContent),
    ).toEqual(["1,234", "30", "1,200", "4", "50", "3", "Geek (900), a deleted indexer (2)"]);
    expect(screen.getByText("Nothing was downloaded from Geek.")).toBeTruthy();
    expect(screen.queryByText(/Recorded since/)).toBeNull();
    expect(
      api.calls.find((c) => c.path === "/indexers/overlap")?.url.searchParams.get("days"),
    ).toBe("7");
  });

  it("says when the record is younger than the range, and when there is none", async () => {
    mockApi({
      "GET /indexers/overlap": {
        status: 200,
        body: { days: 30, since: NOW - 3600, indexers: [row({ grabs: 1, only_here: 1 })] },
      },
    });
    const first = renderPage(<Overlap days={30} />, { path: "/indexers/stats" });
    expect(await screen.findByText(/Recorded since .*covers less than 30 days/)).toBeTruthy();
    first.unmount();

    mockApi({
      "GET /indexers/overlap": { status: 200, body: { days: 30, since: null, indexers: [row()] } },
    });
    renderPage(<Overlap days={30} />, { path: "/indexers/stats" });
    expect(await screen.findByText("No downloads recorded yet")).toBeTruthy();
    expect(screen.queryByRole("table")).toBeNull();
  });
});
