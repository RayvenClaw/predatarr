import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Schemas } from "../../api/client";
import { instance, SETTINGS } from "../../test/fixtures";
import { mockApi, type Reply } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { fillDays, ReleaseFilterPage } from "./ReleaseFilterPage";

type Report = Schemas["FilterReport"];

const today = Math.floor(Date.now() / 86_400_000);

const DAY: Schemas["FilterDay"] = {
  day: today,
  judged: 200,
  removed: 50,
  kept_unknown: 30,
  kept_guard: 1,
  quality_not_allowed: 20,
  below_min_format_score: 10,
  not_an_upgrade: 20,
};

function report(over: Partial<Report> = {}): Report {
  return {
    instance_id: 1,
    mode: "log",
    upgrades: true,
    today,
    days: [DAY],
    recent: [
      {
        at: Math.floor(Date.now() / 1000) - 60,
        indexer_id: 3,
        title: "The.Godfather.1972.720p.BluRay.x264-GRP",
        rule: "quality_not_allowed",
        profile_id: 1,
        would: true,
      },
    ],
    engine: {
      profiles: 3,
      profiles_in_use: 2,
      formats: 12,
      unsupported: [{ implementation: "LanguageSpecification", count: 4 }],
      broken: ["Odd format"],
      runaway_patterns: 0,
    },
    ...over,
  };
}

const RECORDING = instance({
  id: 1,
  name: "Radarr",
  settings: { ...SETTINGS, filter_mode: "log" },
});

describe("Release filter page", () => {
  it("shows what an instance's filter judged, would remove, and could not judge", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    await within(card).findByText("Only recording");
    const tiles = within(card).getByRole("list", { name: "Releases judged for Radarr" });
    expect(within(tiles).getByText("Would be removed")).toBeTruthy();
    expect(within(tiles).getByText("200")).toBeTruthy();
    expect(within(tiles).getByText("50")).toBeTruthy();
    expect(within(card).getByRole("group", { name: /50 of 200 would be removed/ })).toBeTruthy();
    expect(within(card).getByText(/Language ×4/)).toBeTruthy();
    expect(within(card).getByText(/Odd format/)).toBeTruthy();
    fireEvent.click(within(card).getByText(/Would have removed lately/));
    const table = within(card).getByRole("table", { name: "Recently removed releases of Radarr" });
    expect(within(table).getByText("The.Godfather.1972.720p.BluRay.x264-GRP")).toBeTruthy();
    expect(within(table).getByText("Quality not allowed")).toBeTruthy();

    // The period is picked like the statistics' range.
    expect(screen.getByRole("button", { name: "30 days" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() =>
      expect(
        api.find("GET", "/instances/1/release-filter").some((c) => c.url.search === "?days=7"),
      ).toBe(true),
    );
  });

  it("keeps the figures while another range loads, instead of a spinner", async () => {
    let answer: (r: Reply) => void = () => {};
    mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": (c) =>
        c.url.searchParams.get("days") === "7"
          ? new Promise<Reply>((r) => (answer = r))
          : { status: 200, body: report() },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    await within(card).findByRole("list", { name: "Releases judged for Radarr" });
    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() => expect(card.getAttribute("aria-busy")).toBe("true"));
    expect(within(card).getByRole("list", { name: "Releases judged for Radarr" })).toBeTruthy();
    answer({ status: 200, body: report({ days: [{ ...DAY, judged: 7 }] }) });
    await waitFor(() => expect(card.getAttribute("aria-busy")).toBeNull());
  });

  it("explains an instance whose filter is off", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Sonarr" })] },
      "GET /instances/{id}/release-filter": {
        status: 200,
        body: report({ mode: "off", days: [], recent: [], engine: null }),
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Sonarr" });
    expect(await within(card).findByText(/every release reaches the instance/)).toBeTruthy();
    expect(within(card).queryByRole("list", { name: /Releases judged/ })).toBeNull();
  });

  it("fills the days nothing was judged on", () => {
    const filled = fillDays([{ ...DAY, day: 100 }], 3, 101);
    expect(filled.map((d) => [d.date, d.judged])).toEqual([
      ["1970-04-10", 0],
      ["1970-04-11", 200],
      ["1970-04-12", 0],
    ]);
  });
});
