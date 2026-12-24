import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Schemas } from "../../api/client";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { ArrRequestPage, why } from "./ArrRequestPage";

type Release = Schemas["ReleaseOut"];

function release(over: Partial<Release> = {}): Release {
  return {
    indexer_id: 1,
    indexer_name: "NZBs",
    title: "Dune.Part.Two.2024.1080p.BluRay.x264-GRP",
    sent_title: null,
    would_title: null,
    title_ambiguous: false,
    size: 8_000_000_000,
    seeders: 40,
    decision: "sent",
    rule: null,
    profile_id: null,
    profile_name: null,
    note: null,
    ...over,
  };
}

const detail: Schemas["ArrRequestOut"] = {
  id: 7,
  at: 1_700_000_000,
  instance_id: 2,
  instance_name: "Radarr",
  entry: "torrent",
  entry_name: "Torrent indexers",
  kind: "search",
  query: "t=movie&cat=2000&imdbid=15239678&tmdbid=693134",
  ms: 840,
  note: null,
  received: 4,
  sent: 2,
  filtered: 1,
  renamed: 1,
  dropped: 1,
  skipped: [{ indexer_id: 3, indexer_name: "Text only", reason: "no_title" }],
  answers: [
    {
      id: 11,
      at: 1_700_000_000,
      instance_id: 2,
      instance_name: "Radarr",
      indexer_id: 1,
      indexer_name: "NZBs",
      kind: "search",
      source: "arr",
      query: "t=movie&cat=2000&imdbid=15239678",
      title: null,
      origin: "miss",
      error: null,
      ms: 800,
      releases: 2,
      filtered: 1,
      extras: 0,
      arr_request_id: 7,
    },
    {
      id: 12,
      at: 1_700_000_000,
      instance_id: 2,
      instance_name: "Radarr",
      indexer_id: 2,
      indexer_name: "Tracker",
      kind: "search",
      source: "arr",
      query: "t=movie&cat=2000&tmdbid=693134",
      title: null,
      origin: "error",
      error: "indexer_backing_off",
      ms: 1,
      releases: 0,
      filtered: 0,
      extras: 0,
      arr_request_id: 7,
    },
  ],
  releases: [
    release(),
    release({
      title: "Dune.Teil.Zwei.2024.German.DL.1080p.BluRay.x264-GRP",
      sent_title: "Dune.Part.Two.2024.German.DL.1080p.BluRay.x264-GRP",
    }),
    release({
      title: "Dune.Part.Two.2024.720p.WEB-DL-GRP",
      decision: "filtered",
      rule: "quality_not_allowed",
      profile_id: 4,
      profile_name: "HD-1080p",
    }),
    release({ title: "Dune.Part.Two.2024.2160p.REMUX-X", decision: "min_seeders", seeders: 1 }),
  ],
  truncated: false,
};

const renderDetail = (id = "7") =>
  renderPage(<ArrRequestPage />, {
    path: `/indexers/requests/arr/${id}`,
    route: "/indexers/requests/arr/:id",
  });

describe("why a release went or did not", () => {
  it("names the rule and the profile, the seeders, the missing link and the notes", () => {
    expect(why(release({ decision: "filtered", rule: "not_an_upgrade", profile_id: 2 }))).toBe(
      "No upgrade of the file (profile #2)",
    );
    expect(why(release({ decision: "filtered", rule: "other_title" }))).toBe(
      "Names another title than the one searched by id",
    );
    expect(why(release({ decision: "filtered", rule: "imported_without_fix" }))).toBe(
      "Already imported without fixing the item",
    );
    expect(why(release({ decision: "min_seeders" }))).toMatch(/Fewer seeders/);
    expect(why(release({ decision: "no_link" }))).toMatch(/download link/);
    expect(
      why(
        release({
          note: "would_filter",
          rule: "below_min_format_score",
          profile_name: "Any",
          profile_id: 1,
        }),
      ),
    ).toBe(
      "The filter is only recording; it would have removed this. Custom-format score too low (Any)",
    );
    expect(why(release({ title_ambiguous: true }))).toMatch(/several library items/);
    expect(why(release())).toBe("");
  });
});

describe("what one *arr request got", () => {
  it("shows the totals, the indexers asked and left out, and every release with its fate", async () => {
    mockApi({ "GET /indexers/requests/arr/{id}": { status: 200, body: detail } });
    renderDetail();
    expect(await screen.findByRole("heading", { name: "Search by Radarr" })).toBeTruthy();
    expect(screen.getByText(/through Torrent indexers/)).toBeTruthy();
    const summary = screen.getByLabelText("Summary");
    expect(within(summary).getByText("Sent to Radarr")).toBeTruthy();

    const skipped = screen.getByRole("list", { name: "Indexers not asked" });
    expect(within(skipped).getByText("Text only")).toBeTruthy();
    expect(within(skipped).getByText(/not in predatarr's library/)).toBeTruthy();

    const asked = screen.getByRole("table", { name: "Indexers asked" });
    expect(within(asked).getByText("From the indexer")).toBeTruthy();
    expect(
      within(asked).getByText("The indexer was backing off after earlier failures."),
    ).toBeTruthy();
    expect(within(asked).getByRole("link", { name: "Tracker" }).getAttribute("href")).toBe(
      "/indexers/requests?indexer=2",
    );

    const table = screen.getByRole("table", { name: "Releases" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(4);
    expect(within(rows[1] as HTMLElement).getByText(/Renamed from Dune\.Teil\.Zwei/)).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText("Filtered out")).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText("Quality not allowed (HD-1080p)")).toBeTruthy();
    expect(within(rows[3] as HTMLElement).getByText("Too few seeders")).toBeTruthy();

    // Only what did not reach Radarr, then only the renamed ones.
    fireEvent.change(screen.getByLabelText("Show"), { target: { value: "not_sent" } });
    expect(within(table).getAllByRole("row").slice(1)).toHaveLength(2);
    fireEvent.change(screen.getByLabelText("Show"), { target: { value: "renamed" } });
    const renamed = within(screen.getByRole("table", { name: "Releases" })).getAllByRole("row");
    expect(renamed.slice(1)).toHaveLength(1);
  });

  it("lets a long release name wrap between its words and keeps it whole", async () => {
    mockApi({ "GET /indexers/requests/arr/{id}": { status: 200, body: detail } });
    renderDetail();
    const table = await screen.findByRole("table", { name: "Releases" });
    const { title, sent_title: sent } = detail.releases[1] as ReturnType<typeof release>;
    const row = within(table).getAllByRole("row")[2] as HTMLElement;
    const cell = row.querySelectorAll("td")[1] as HTMLElement;
    expect(cell.textContent).toBe(`${sent}Renamed from ${title}`);
    expect(cell.querySelectorAll("wbr")).toHaveLength(18);
  });

  it("lists an indexer's exact duplicates as separate rows", async () => {
    const warn = vi.spyOn(console, "error").mockImplementation(() => {});
    const twice = { ...detail, releases: [release(), release()] };
    mockApi({ "GET /indexers/requests/arr/{id}": { status: 200, body: twice } });
    renderDetail();
    const table = await screen.findByRole("table", { name: "Releases" });
    expect(within(table).getAllByRole("row").slice(1)).toHaveLength(2);
    // React says so when two rows share a key.
    expect(warn.mock.calls.flat().join(" ")).not.toMatch(/same key/);
    warn.mockRestore();
  });

  it("says when a request is gone", async () => {
    mockApi({
      "GET /indexers/requests/arr/{id}": {
        status: 404,
        body: { error: { code: "not_found", message: "Not found." } },
      },
    });
    renderDetail("9");
    expect(await screen.findByText("No such request")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("offers a retry when the request could not be loaded", async () => {
    mockApi({
      "GET /indexers/requests/arr/{id}": {
        status: 500,
        body: { error: { code: "internal_error", message: "Something went wrong." } },
      },
    });
    renderDetail("9");
    expect(await screen.findByText("Could not load this request")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("does not ask for an id that cannot be one", () => {
    const api = mockApi({});
    renderDetail("abc");
    expect(screen.getByText("No such request")).toBeTruthy();
    expect(api.find("GET", "/indexers/requests/arr/{id}")).toHaveLength(0);
  });
});
