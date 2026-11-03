import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Schemas } from "../../api/client";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi, type Reply } from "../../test/mockApi";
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

const EXPLAINED = {
  instance_id: 1,
  verdict: "remove",
  rule: "below_min_format_score",
  profile_id: 4,
  quality: "WEBDL-1080p",
  group: "GRP",
  languages: ["German"],
  item: "The Matrix",
  revised: false,
  file: { quality: "HDTV-720p", cf_score: 10, cutoff_not_met: true },
  profiles: [
    {
      id: 4,
      name: "HD",
      quality: "allowed",
      upgrade_allowed: true,
      min_format_score: 100,
      cutoff_format_score: 200,
      min_upgrade_format_score: 1,
      score_low: 50,
      score_high: 50,
      formats: [
        { id: 1, name: "German", score: 50, matched: "pass", unknown: [] },
        { id: 2, name: "Bad group", score: -10, matched: "fail", unknown: [] },
      ],
      rule: "below_min_format_score",
      unsure: false,
      doubts: [],
    },
    {
      id: 5,
      name: "Any",
      quality: "unknown",
      upgrade_allowed: false,
      min_format_score: 0,
      cutoff_format_score: 0,
      min_upgrade_format_score: 1,
      score_low: 0,
      score_high: 80,
      formats: [{ id: 3, name: "x265", score: 80, matched: "unknown", unknown: ["no_group"] }],
      rule: null,
      unsure: true,
      doubts: ["score"],
    },
  ],
};

describe("Release filter tester and rules", () => {
  const server = (extra = {}) =>
    mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /indexers": { status: 200, body: [{ id: 3, name: "Usenet one" }] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
      ...extra,
    });

  it("judges a name and says what each profile answered", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/explain": { status: 200, body: EXPLAINED },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    const judge = within(box).getByRole<HTMLButtonElement>("button", { name: "Judge it" });
    expect(judge.disabled).toBe(true);
    fireEvent.change(within(box).getByLabelText("Release name"), {
      target: { value: " The.Matrix.1999.German.1080p.WEB-DL-GRP " },
    });
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "1.5" } });
    fireEvent.change(within(box).getByLabelText(/^Indexer/), { target: { value: "3" } });
    fireEvent.click(judge);
    // The instance only records, so nothing is really removed.
    expect(await within(box).findByText("Would be removed")).toBeTruthy();
    const q = api.find("GET", "/instances/1/release-filter/explain")[0]?.url.searchParams;
    expect(q?.get("title")).toBe("The.Matrix.1999.German.1080p.WEB-DL-GRP");
    expect(q?.get("size")).toBe(String(1.5 * 1024 ** 3));
    expect(q?.get("indexer")).toBe("3");
    expect(q?.has("query")).toBe(false);

    const rows = within(box).getAllByRole("row");
    expect(within(rows[1] as HTMLElement).getByText("Allowed")).toBeTruthy();
    expect(within(rows[1] as HTMLElement).getByText(/German \(\+50\)/)).toBeTruthy();
    // What did not match is not worth a line.
    expect(within(rows[1] as HTMLElement).queryByText(/Bad group/)).toBeNull();
    expect(within(rows[2] as HTMLElement).getByText("0 to 80")).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText(/Not sure: the score depends/)).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText(/x265 \(\+80\), could not tell/)).toBeTruthy();
  });

  it("refuses a size that is not one and shows a failed judgement", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/explain": {
        status: 404,
        body: apiError("not_found", "Not here."),
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    fireEvent.change(within(box).getByLabelText("Release name"), { target: { value: "A" } });
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "big" } });
    fireEvent.submit(within(box).getByRole("button", { name: "Judge it" }));
    expect(api.find("GET", "/instances/1/release-filter/explain")).toHaveLength(0);
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "" } });
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(await within(box).findByText(/Not here\./)).toBeTruthy();
  });

  it("loads the rules only when they are opened", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/rules": {
        status: 200,
        body: {
          instance_id: 1,
          in_use: [4],
          profiles: [
            {
              id: 4,
              name: "HD",
              upgradeAllowed: true,
              minFormatScore: 100,
              cutoffFormatScore: 200,
              formatItems: [
                { format: 1, score: 50 },
                { format: 2, score: 0 },
              ],
            },
          ],
          formats: [{ id: 1, name: "German", specifications: [{}, {}] }],
        },
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    const summary = await within(card).findByText("What it judges with");
    expect(api.find("GET", "/instances/1/release-filter/rules")).toHaveLength(0);
    const details = summary.closest("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const table = await within(card).findByRole("table", {
      name: "Quality profiles the filter judges with",
    });
    const cells = within(table)
      .getAllByRole("cell")
      .map((c) => c.textContent);
    expect(cells).toEqual(["HD", "Yes", "Allowed", "100", "200", "1"]);
    expect(within(card).getByText(/German \(2 conditions\)/)).toBeTruthy();
  });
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
