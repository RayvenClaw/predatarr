import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { indexer } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { arrange, indexerError, SearchPage, type FoundRelease } from "./SearchPage";
import { loadSaved } from "./savedSearch";

function release(over: Partial<FoundRelease> = {}): FoundRelease {
  return {
    indexer_id: 1,
    title: "Some.Movie.2020.1080p.BluRay.x264-GRP",
    size: 1_500_000_000,
    published: 1_700_000_000,
    categories: [2040],
    seeders: 12,
    peers: 15,
    grabs: null,
    info_url: "https://tracker.example/details/1",
    magnet_url: null,
    download: "/api/v1/search/download/1/abcd",
    ...over,
  };
}

const renderSearch = () =>
  renderPage(<SearchPage />, { path: "/indexers/search", route: "/indexers/search" });

// The page remembers itself for the tab (savedSearch.ts); every test starts as a fresh tab.
beforeEach(() => sessionStorage.clear());

describe("manual search helpers", () => {
  it("filters by every word and sorts", () => {
    const a = release({ title: "Alpha.2020.1080p", published: 10, seeders: 1, size: 5 });
    const b = release({ title: "Beta.2020.2160p", published: 30, seeders: 9, size: 1 });
    const c = release({ title: "Gamma.2019.1080p", published: 20, seeders: null, size: 9 });
    const titles = (rs: FoundRelease[]) => rs.map((r) => r.title.split(".")[0]);
    expect(titles(arrange([a, b, c], "", "new"))).toEqual(["Beta", "Gamma", "Alpha"]);
    expect(titles(arrange([a, b, c], "", "seeders"))).toEqual(["Beta", "Alpha", "Gamma"]);
    expect(titles(arrange([a, b, c], "", "size"))).toEqual(["Gamma", "Alpha", "Beta"]);
    expect(titles(arrange([c, b, a], "", "title"))).toEqual(["Alpha", "Beta", "Gamma"]);
    expect(titles(arrange([a, b, c], "1080P 2020", "new"))).toEqual(["Alpha"]);
  });

  it("names why an indexer gave nothing", () => {
    expect(indexerError("not_supported")).toBe("Cannot search this way");
    expect(indexerError("indexer_rate_limited")).toBe(
      "The indexer says its request limit is reached.",
    );
    expect(indexerError("something_new")).toBe("something_new");
  });
});

describe("SearchPage", () => {
  it("searches every enabled indexer and lists what they found", async () => {
    const api = mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ id: 1, name: "NZBs" }),
          indexer({ id: 2, name: "Tracker", protocol: "torrent" }),
          indexer({ id: 3, name: "Off", enabled: false }),
        ],
      },
      "POST /search": {
        status: 200,
        body: {
          releases: [
            release({ magnet_url: "magnet:?xt=urn:btih:abc" }),
            release({ indexer_id: 2, title: "Other.Release", download: null }),
          ],
          indexers: [
            {
              id: 1,
              name: "NZBs",
              protocol: "usenet",
              origin: "miss",
              error: null,
              releases: 1,
              ms: 420,
            },
            {
              id: 2,
              name: "Tracker",
              protocol: "torrent",
              origin: null,
              error: "indexer_rate_limited",
              releases: 0,
              ms: 3,
            },
          ],
        },
      },
    });
    renderSearch();
    expect(await screen.findByRole("heading", { name: "Manual search" })).toBeTruthy();
    const form = screen.getByRole("search", { name: "Manual search" });
    const button = within(form).getByRole("button", { name: "Search" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(within(form).getByRole("searchbox"), { target: { value: "  some movie " } });
    fireEvent.click(button);

    const table = await screen.findByRole("table");
    expect(api.find("POST", "/search")[0]?.body).toEqual({
      q: "some movie",
      kind: "search",
      categories: [],
      indexers: [],
    });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    const first = rows[1] as HTMLElement;
    expect(
      within(first)
        .getByRole("link", { name: /^Some\.Movie/ })
        .getAttribute("href"),
    ).toBe("https://tracker.example/details/1");
    expect(
      within(first)
        .getByRole("link", { name: /^Download Some/ })
        .getAttribute("href"),
    ).toMatch(/\/api\/v1\/search\/download\/1\/abcd$/);
    expect(
      within(first)
        .getByRole("link", { name: /^Magnet link/ })
        .getAttribute("href"),
    ).toBe("magnet:?xt=urn:btih:abc");
    expect(within(first).getByText("12 / 15")).toBeTruthy();
    const asked = screen.getByRole("list", { name: "Indexers asked" });
    expect(within(asked).getByText(/NZBs: 1 release/)).toBeTruthy();
    expect(within(asked).getByText(/Tracker: The indexer says its request limit/)).toBeTruthy();
  });

  it("sends a TV search with season, episode, indexers and categories", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ id: 1 }), indexer({ id: 2, name: "B" })] },
      "POST /search": { status: 200, body: { releases: [], indexers: [] } },
    });
    renderSearch();
    const form = await screen.findByRole("search", { name: "Manual search" });
    await waitFor(() => expect(api.find("GET", "/indexers")).toHaveLength(1));
    fireEvent.change(within(form).getByRole("searchbox"), { target: { value: "show" } });
    fireEvent.change(within(form).getByRole("combobox", { name: "Kind" }), {
      target: { value: "tv" },
    });
    fireEvent.change(within(form).getByRole("textbox", { name: "Season" }), {
      target: { value: "2x" },
    });
    fireEvent.change(within(form).getByRole("textbox", { name: "Episode" }), {
      target: { value: "3" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Search" }));
    expect(await screen.findByText("Nothing found")).toBeTruthy();
    expect(api.find("POST", "/search")[0]?.body).toEqual({
      q: "show",
      kind: "tv",
      categories: [],
      indexers: [],
      season: 2,
      ep: 3,
    });
  });

  it("shows why a search failed", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "POST /search": {
        status: 400,
        body: apiError("invalid_request", "Search for 1–256 characters of text."),
      },
    });
    renderSearch();
    const form = await screen.findByRole("search", { name: "Manual search" });
    fireEvent.change(within(form).getByRole("searchbox"), { target: { value: "x" } });
    fireEvent.click(within(form).getByRole("button", { name: "Search" }));
    expect(await screen.findByText(/Search for 1–256 characters/)).toBeTruthy();
  });

  it("says when no indexer is enabled", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [indexer({ enabled: false })] } });
    renderSearch();
    expect(await screen.findByText("No enabled indexers")).toBeTruthy();
  });
});

describe("playing a Usenet release", () => {
  function found(status = 200, stream: unknown = { id: "s1", phase: "fetching_nzb" }) {
    return mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ id: 1, name: "NZBs" }),
          indexer({ id: 2, name: "Tracker", protocol: "torrent" }),
        ],
      },
      "POST /search": {
        status: 200,
        body: {
          releases: [
            release(),
            release({
              indexer_id: 2,
              title: "Torrent.Release",
              download: "/api/v1/search/download/2/ffee",
            }),
          ],
          indexers: [
            {
              id: 1,
              name: "NZBs",
              protocol: "usenet",
              origin: "miss",
              error: null,
              releases: 1,
              ms: 5,
            },
            {
              id: 2,
              name: "Tracker",
              protocol: "torrent",
              origin: "miss",
              error: null,
              releases: 1,
              ms: 5,
            },
          ],
        },
      },
      "POST /stream": { status, body: stream },
    });
  }

  async function search() {
    renderSearch();
    const form = await screen.findByRole("search", { name: "Manual search" });
    fireEvent.change(within(form).getByRole("searchbox"), { target: { value: "movie" } });
    fireEvent.click(within(form).getByRole("button", { name: "Search" }));
    return screen.findByRole("table");
  }

  it("starts the stream with the release token and opens the watch page", async () => {
    const api = found();
    const table = await search();
    fireEvent.click(within(table).getByRole("button", { name: /^Play Some\.Movie/ }));
    await waitFor(() => expect(currentLocation()).toBe("/watch/s1"));
    expect(api.find("POST", "/stream")[0]?.body).toEqual({ indexer: 1, token: "abcd" });
  });

  it("offers Play on Usenet results only", async () => {
    found();
    const table = await search();
    expect(within(table).getAllByRole("button", { name: /^Play / })).toHaveLength(1);
    expect(within(table).queryByRole("button", { name: /^Play Torrent/ })).toBeNull();
  });

  it("shows why a stream could not start and stays on the search", async () => {
    found(400, apiError("invalid_request", "Set up a Usenet provider in the settings first."));
    const table = await search();
    fireEvent.click(within(table).getByRole("button", { name: /^Play Some\.Movie/ }));
    expect(await screen.findByText("Set up a Usenet provider in the settings first.")).toBeTruthy();
    expect(currentLocation()).toBe("/indexers/search");
  });
});

describe("coming back to the search", () => {
  const found = {
    releases: [
      release({ title: "Alpha.2020.1080p" }),
      release({ title: "Beta.2020.2160p", download: "/api/v1/search/download/1/beef" }),
    ],
    indexers: [
      { id: 1, name: "NZBs", protocol: "usenet", origin: "miss", error: null, releases: 2, ms: 5 },
    ],
  };
  const routes = {
    "GET /indexers": { status: 200, body: [indexer({ id: 1, name: "NZBs" })] },
    "POST /search": { status: 200, body: found },
  } as const;

  const queryBox = () =>
    within(screen.getByRole("search", { name: "Manual search" })).getByRole(
      "searchbox",
    ) as HTMLInputElement;

  it("restores the form, the filter and the results, running the last search again", async () => {
    const api = mockApi(routes);
    const first = renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(queryBox(), { target: { value: "some movie" } });
    fireEvent.click(
      within(screen.getByRole("search", { name: "Manual search" })).getByRole("button", {
        name: "Search",
      }),
    );
    await screen.findByRole("table");
    fireEvent.change(screen.getByPlaceholderText("Title contains…"), { target: { value: "beta" } });
    await waitFor(() =>
      expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(2),
    );

    // Leave (open a stream, visit another page) and come back.
    first.unmount();
    renderSearch();
    expect(queryBox().value).toBe("some movie");
    const table = await screen.findByRole("table");
    expect(within(table).getAllByRole("row")).toHaveLength(2);
    expect((screen.getByPlaceholderText("Title contains…") as HTMLInputElement).value).toBe("beta");
    const asked = api.find("POST", "/search");
    expect(asked).toHaveLength(2);
    expect(asked[1]?.body).toEqual(asked[0]?.body);
  });

  it("starts empty on a tab that never searched, and ignores damaged storage", async () => {
    const api = mockApi(routes);
    sessionStorage.setItem("predatarr.manual-search.v1", "{not json");
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    expect(queryBox().value).toBe("");
    expect(api.find("POST", "/search")).toHaveLength(0);
    for (const bad of [
      { q: 5 },
      {
        q: "x",
        kind: "music",
        season: "",
        ep: "",
        chosen: [],
        categories: [],
        filter: "",
        sort: "new",
        shown: 200,
      },
    ]) {
      sessionStorage.setItem("predatarr.manual-search.v1", JSON.stringify(bad));
      expect(loadSaved()).toBeNull();
    }
  });
});
