import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { apiError, mockApi, type Reply } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { QualityClaimsPage } from "./QualityClaimsPage";

const count = (key: string, lower: number, agrees: number) => ({
  key,
  files: lower + agrees,
  downloads: lower + agrees,
  lower,
  agrees,
  higher: 0,
  differs: 0,
});

const SUMMARY = {
  days: 90,
  files: 12,
  total: { ...count("", 9, 2), higher: 1, differs: 0 },
  markers: [count("PDTV", 9, 0)],
  pairs: [count("HDTV-720p → SDTV", 7, 1)],
  groups: [],
  indexers: [],
  parser_disagrees: [],
};

const claim = (id: number, over = {}) => ({
  id,
  instance_id: 1,
  instance_name: "Sonarr",
  release_title: `Show.S01E0${id}.German.HR.WS.PDTV.XviD-GRP`,
  verdict: "lower",
  claimed_quality: "HDTV-720p",
  file_quality: "SDTV",
  rejections: ["Not an upgrade for existing episode file"],
  last_seen_at: 1_700_000_000,
  ...over,
});

const server = (extra: Record<string, Reply | ((c: never) => Reply)> = {}) =>
  mockApi({
    "GET /instances": { status: 200, body: [instance({ id: 1, name: "Sonarr", kind: "sonarr" })] },
    "GET /queue/quality-claims/summary": { status: 200, body: SUMMARY },
    "GET /queue/quality-claims": { status: 200, body: [claim(1)] },
    ...extra,
  });

const page = (path = "/downloads/claims") => renderPage(<QualityClaimsPage />, { path });

describe("quality claims page", () => {
  it("counts what names claimed and lists the files", async () => {
    server();
    page();
    const tiles = await screen.findByRole("list", { name: "Files by what their name claimed" });
    expect(within(tiles).getByText("12")).toBeTruthy();
    const words = await screen.findByRole("table", { name: "Claims by Name words" });
    expect(within(words).getByText("PDTV")).toBeTruthy();
    const files = await screen.findByRole("table", { name: "Downloaded files" });
    expect(within(files).getByText("Show.S01E01.German.HR.WS.PDTV.XviD-GRP")).toBeTruthy();
    expect(within(files).getByText("File lower")).toBeTruthy();
    expect(within(files).getByText("SDTV")).toBeTruthy();
    expect(within(files).getByText(/Not an upgrade/)).toBeTruthy();
  });

  it("switches the grouping without asking again", async () => {
    const api = server();
    page();
    await screen.findByRole("table", { name: "Claims by Name words" });
    fireEvent.change(screen.getByLabelText("Group by"), { target: { value: "pairs" } });
    const table = await screen.findByRole("table", { name: "Claims by Qualities" });
    expect(within(table).getByText("HDTV-720p → SDTV")).toBeTruthy();
    expect(api.find("GET", "/queue/quality-claims/summary")).toHaveLength(1);
  });

  it("sends the filters kept in the address, and takes a bad one for none", async () => {
    const api = server();
    page("/downloads/claims?verdict=lower&days=30&instance=1&q=PDTV");
    await screen.findByRole("table", { name: "Downloaded files" });
    const list = api.find("GET", "/queue/quality-claims")[0]?.url.searchParams;
    expect(list?.get("verdict")).toBe("lower");
    expect(list?.get("days")).toBe("30");
    expect(list?.get("instance")).toBe("1");
    expect(list?.get("q")).toBe("PDTV");
    expect(api.find("GET", "/queue/quality-claims/summary")[0]?.url.searchParams.get("days")).toBe(
      "30",
    );
  });

  it("ignores values the address should not hold", async () => {
    const api = server();
    page("/downloads/claims?verdict=odd&days=3&instance=x");
    await screen.findByRole("table", { name: "Downloaded files" });
    const list = api.find("GET", "/queue/quality-claims")[0]?.url.searchParams;
    expect(list?.has("verdict")).toBe(false);
    expect(list?.has("instance")).toBe(false);
    expect(list?.get("days")).toBe("90");
  });

  it("does not take an object's built-in names for verdicts", async () => {
    const api = server();
    page("/downloads/claims?verdict=constructor");
    await screen.findByRole("table", { name: "Downloaded files" });
    const list = api.find("GET", "/queue/quality-claims")[0]?.url.searchParams;
    expect(list?.has("verdict")).toBe(false);
  });

  it("pages older files by id", async () => {
    const full = Array.from({ length: 50 }, (_, i) => claim(100 - i));
    const api = server({
      "GET /queue/quality-claims": ((c: { url: URL }) =>
        c.url.searchParams.get("before")
          ? { status: 200, body: [claim(1)] }
          : { status: 200, body: full }) as never,
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(api.find("GET", "/queue/quality-claims")).toHaveLength(2));
    expect(api.find("GET", "/queue/quality-claims")[1]?.url.searchParams.get("before")).toBe("51");
  });

  it("explains an empty list and shows a failure", async () => {
    server({ "GET /queue/quality-claims": { status: 200, body: [] } });
    const { unmount } = page();
    expect(await screen.findByText("No claims here")).toBeTruthy();
    unmount();
    server({ "GET /queue/quality-claims": { status: 500, body: apiError("internal") } });
    page();
    expect(await screen.findByText("Could not load the claims")).toBeTruthy();
  });

  it("tells a search that matches nothing from no claims at all, and clears it", async () => {
    const api = server({
      "GET /queue/quality-claims": ((c: { url: URL }) =>
        c.url.searchParams.get("q") || c.url.searchParams.get("verdict")
          ? { status: 200, body: [] }
          : { status: 200, body: [claim(1)] }) as never,
    });
    page("/downloads/claims?q=nothing&verdict=higher&days=30");
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    expect(screen.queryByText("No claims here")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await screen.findByRole("table", { name: "Downloaded files" });
    const last = api.find("GET", "/queue/quality-claims").at(-1)?.url.searchParams;
    expect(last?.has("q")).toBe(false);
    expect(last?.has("verdict")).toBe(false);
    // The period is the whole page's, summary included: it stays.
    expect(last?.get("days")).toBe("30");
  });
});
