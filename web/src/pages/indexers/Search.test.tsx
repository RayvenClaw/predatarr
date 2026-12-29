import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ui } from "../../components/ui";
import { indexer } from "../../test/fixtures";
import { apiError, mockApi, type Call, type Reply } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { loadPrefs, loadSaved } from "./savedSearch";
import { SearchPage, indexerError } from "./SearchPage";
import { COLUMNS } from "./searchColumns";
import {
  activeCount,
  amount,
  filterChips,
  releaseQuery,
  DEFAULT_VIEW,
  EMPTY_FILTERS,
  type Facets,
  type FoundRelease,
  type IndexerProgress,
  type SearchResults,
  type SearchStatus,
} from "./searchModel";

// ---- builders -----------------------------------------------------------------------------

function release(over: Partial<FoundRelease> = {}): FoundRelease {
  return {
    id: 1,
    indexer_id: 1,
    indexer: "NZBs",
    protocol: "usenet",
    title: "Some.Movie.2020.1080p.BluRay.x264-GRP",
    size: 1_500_000_000,
    published: 1_700_000_000,
    categories: [2040],
    category: "movies",
    seeders: null,
    peers: null,
    grabs: 7,
    files: 42,
    passworded: null,
    info_url: "https://nzbs.example/details/1",
    magnet_url: null,
    freeleech: false,
    download_factor: null,
    upload_factor: null,
    min_ratio: null,
    min_seed_time: null,
    tags: [],
    download: "/api/v1/search/download/1/abcd",
    parsed: {
      resolution: 1080,
      source: "bluray",
      codec: "h264",
      audio: "dts",
      hdr: null,
      group: "GRP",
      year: 2020,
      season: null,
      episode: null,
      season_pack: false,
      languages: ["german"],
      flags: [],
    },
    copies: [],
    watched: false,
    ...over,
  };
}

const rows = (n: number, from = 1): FoundRelease[] =>
  Array.from({ length: n }, (_, i) =>
    release({
      id: from + i,
      title: `Row.${String(from + i).padStart(3, "0")}.2020.1080p-GRP`,
      download: `/api/v1/search/download/1/t${from + i}`,
    }),
  );

function progress(over: Partial<IndexerProgress> = {}): IndexerProgress {
  return {
    id: 1,
    name: "NZBs",
    protocol: "usenet",
    state: "done",
    origin: "miss",
    error: null,
    pages: 3,
    releases: 250,
    reported_total: 250,
    more: false,
    ms: 1200,
    ...over,
  };
}

function status(over: Partial<SearchStatus> = {}): SearchStatus {
  return {
    id: "ab12",
    state: "done",
    started: 1_700_000_000,
    finished: 1_700_000_005,
    total: 250,
    cache_only: false,
    indexers: [progress()],
    ...over,
  };
}

/** A search with an indexer that has seeders. */
const withTorrents = () => status({ indexers: [progress({ protocol: "torrent" })] });

const facet = (value: string, label: string, count: number) => ({ value, label, count });

function facets(over: Partial<Facets> = {}): Facets {
  return {
    indexers: [facet("1", "NZBs", 120), facet("2", "Tracker", 5)],
    protocols: [facet("usenet", "Usenet", 120), facet("torrent", "Torrent", 5)],
    resolutions: [facet("1080", "1080p", 100), facet("720", "720p", 20)],
    sources: [facet("bluray", "BluRay", 80)],
    codecs: [facet("h264", "H.264", 90)],
    audios: [],
    hdrs: [],
    categories: [facet("movies", "Movies", 120)],
    languages: [facet("german", "German", 10)],
    groups: [facet("GRP", "GRP", 50)],
    tags: [],
    ...over,
  };
}

function results(over: Partial<SearchResults> = {}): SearchResults {
  const list = over.releases ?? rows(3);
  return {
    total: 125,
    matched: 125,
    offset: 0,
    limit: 50,
    releases: list,
    facets: facets(),
    ...over,
  };
}

interface Server {
  status: () => SearchStatus | Reply;
  page: (params: Record<string, string>) => SearchResults | Reply;
  add?: Reply;
}

const isReply = (v: unknown): v is Reply => typeof v === "object" && v !== null && "status" in v;

/** A search server that answers from `server`, whose fields a test may swap while it runs. */
/** The request's view, its values as text. */
const asStrings = (body: unknown) =>
  Object.fromEntries(Object.entries(body as object).map(([k, v]) => [k, String(v)]));

function routes(server: Server) {
  return {
    "GET /indexers": {
      status: 200,
      body: [
        indexer({ id: 1, name: "NZBs" }),
        indexer({ id: 2, name: "Tracker", protocol: "torrent" }),
      ],
    },
    "POST /search": { status: 202, body: { id: "ab12" } },
    "GET /search/{id}": () => {
      const s = server.status();
      return isReply(s) ? s : { status: 200, body: s };
    },
    "POST /search/{id}/releases": (c: Call) => {
      const p = server.page(asStrings(c.body));
      return isReply(p) ? p : { status: 200, body: p };
    },
    "DELETE /search/{id}": { status: 204 },
    "POST /search/{id}/stop": () => ({ status: 200, body: status({ state: "cancelled" }) }),
    "POST /nzb-library": server.add ?? { status: 201, body: { id: 7, offline: null } },
    "PUT /nzb-library/{id}/offline": { status: 200, body: { id: 7 } },
  };
}

function serve(over: Partial<Server> = {}) {
  const server: Server = { status: () => status(), page: () => results(), ...over };
  const api = mockApi(routes(server));
  return { server, api };
}

const renderSearch = () =>
  renderPage(<SearchPage />, { path: "/indexers/search", route: "/indexers/search" });

/** The params of the last releases request. */
const lastParams = (api: ReturnType<typeof mockApi>) => {
  const calls = api.find("POST", "/search/ab12/releases");
  const last = calls[calls.length - 1];
  return last ? asStrings(last.body) : {};
};

const form = () => screen.getByRole("search", { name: "Manual search" });

async function startSearch(text = "some movie") {
  renderSearch();
  await screen.findByRole("heading", { name: "Manual search" });
  fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: text } });
  fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
  return screen.findByRole("table");
}

// The panel starts closed; the tests that work in it open it first.
const filtersPanel = () => {
  const toggle = screen.getByRole("button", { name: /^Filters/ });
  if (toggle.getAttribute("aria-expanded") === "false") fireEvent.click(toggle);
  return screen.getByRole("complementary", { name: "Filters" });
};
// Generous: the whole suite runs in parallel, and a request is a few round trips through react-query.

// The page remembers itself for the tab and the browser (savedSearch.ts): every test starts fresh.
beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
});

// ---- the model ------------------------------------------------------------------------------

describe("the search model", () => {
  it("sends only numbers the server can read, however large or fractional the box", () => {
    const q = releaseQuery({
      ...DEFAULT_VIEW,
      filters: {
        ...EMPTY_FILTERS,
        minSize: "1e300",
        maxSize: "100000000000",
        sizeUnit: "GB",
        maxAge: "1.5",
        minSeeders: "1e19",
        minGrabs: "1e400",
      },
    });
    // u64 sizes, u32 days, i64 counts: JSON writes 1e20 as "1e+20" and Infinity as null.
    for (const k of ["min_size", "max_size", "min_seeders"] as const) {
      expect(Number.isSafeInteger(q[k]), `${k} = ${q[k]}`).toBe(true);
    }
    expect(q.max_age).toBe(2);
    expect(q.min_grabs).toBeUndefined();
  });

  it("builds the query from the view: only what is set, lists comma separated, sizes in bytes", () => {
    expect(releaseQuery(DEFAULT_VIEW)).toEqual({
      sort: "published",
      dir: "desc",
      offset: 0,
      limit: 50,
      merge: true,
    });
    const q = releaseQuery({
      ...DEFAULT_VIEW,
      text: "  1080p -hdr ",
      offset: 100,
      filters: {
        ...EMPTY_FILTERS,
        indexer: ["1", "2"],
        resolution: ["1080"],
        minSize: "1.5",
        maxSize: "4",
        sizeUnit: "GB",
        maxAge: "7",
        minSeeders: "3",
        minGrabs: "x",
        password: "no",
        playable: true,
      },
    });
    expect(q).toEqual({
      sort: "published",
      dir: "desc",
      offset: 100,
      limit: 50,
      q: "1080p -hdr",
      indexer: "1,2",
      resolution: "1080",
      min_size: 1.5 * 1024 ** 3,
      max_size: 4 * 1024 ** 3,
      max_age: 7,
      min_seeders: 3,
      password: "no",
      playable: true,
      merge: true,
    });
  });

  it("reads typed numbers strictly", () => {
    expect([amount(""), amount(" 12 "), amount("1.5"), amount("-1"), amount("abc")]).toEqual([
      null,
      12,
      1.5,
      null,
      null,
    ]);
  });

  it("names the filters in chips with the facets' labels and removes one at a time", () => {
    const view = {
      ...DEFAULT_VIEW,
      text: "x",
      offset: 50,
      filters: { ...EMPTY_FILTERS, resolution: ["1080", "720"], playable: true },
    };
    const chips = filterChips(view, facets());
    expect(chips.map((c) => c.label)).toEqual([
      "Text: x",
      "Resolution: 1080p",
      "Resolution: 720p",
      "Playable only",
    ]);
    const without = chips[1]?.remove(view);
    expect(without?.filters.resolution).toEqual(["720"]);
    expect(without?.offset).toBe(0);
  });

  it("names why an indexer gave nothing", () => {
    expect(indexerError("not_supported")).toBe("Cannot search this way");
    expect(indexerError("timeout")).toBe("Did not answer in time");
    expect(indexerError("indexer_rate_limited")).toBe(
      "The indexer refused the request: too many in a short time, or its limit is reached.",
    );
    expect(indexerError("something_new")).toBe("something_new");
  });
});

// ---- the flow -------------------------------------------------------------------------------

describe("starting a search", () => {
  it("sends the trimmed form, and shows the rows and the counts once the answer is there", async () => {
    const { api } = serve();
    expect((await startSearch("  some movie ")).querySelectorAll("tbody tr")).toHaveLength(3);
    expect(api.find("POST", "/search")[0]?.body).toEqual({
      q: "some movie",
      kind: "search",
      categories: [],
      indexers: [],
    });
    expect(lastParams(api)).toEqual({
      sort: "published",
      dir: "desc",
      offset: "0",
      limit: "50",
      merge: "true",
    });
    expect(screen.getAllByText("1–3 of 125").length).toBeGreaterThan(0);
  });

  it("lists the newest without text, and sends a TV search with season and episode", async () => {
    const { api } = serve();
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    // No text: the button browses.
    expect(within(form()).getByRole("button", { name: "Show newest" })).toBeTruthy();
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "show" } });
    const button = within(form()).getByRole("button", { name: "Search" });
    expect((button as HTMLButtonElement).disabled).toBe(false);
    const kinds = within(within(form()).getByRole("group", { name: "Search as" }));
    expect((kinds.getByRole("radio", { name: "Anything" }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(kinds.getByRole("radio", { name: "TV" }));
    fireEvent.change(within(form()).getByRole("textbox", { name: "Season" }), {
      target: { value: "2x" },
    });
    fireEvent.change(within(form()).getByRole("textbox", { name: "Episode" }), {
      target: { value: "3" },
    });
    fireEvent.click(button);
    await screen.findByRole("table");
    expect(api.find("POST", "/search")[0]?.body).toEqual({
      q: "show",
      kind: "tv",
      categories: [],
      indexers: [],
      season: 2,
      ep: 3,
    });
  });

  it("searches only the cache when asked, says so, and keeps the choice for the tab", async () => {
    const { api } = serve({
      status: () =>
        status({
          cache_only: true,
          indexers: [progress({ origin: "cache", reported_total: null })],
        }),
    });
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "matrix" } });
    fireEvent.click(within(form()).getByRole("checkbox", { name: "Only cached answers" }));
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await screen.findByRole("table");
    expect(api.find("POST", "/search")[0]?.body).toEqual({
      q: "matrix",
      kind: "search",
      categories: [],
      indexers: [],
      cache_only: true,
    });
    expect(await screen.findByText("250 releases from the cache of 1 indexer")).toBeTruthy();
    const chips = screen.getByRole("list", { name: "Indexers read from the cache" });
    expect(chips.textContent).toContain("NZBs: 250 releases · 3 cached answers");
    expect(loadSaved()?.cacheOnly).toBe(true);
    expect(loadSaved()?.request?.cache_only).toBe(true);
  });

  it("says when the cache has nothing for the search", async () => {
    serve({
      status: () =>
        status({ cache_only: true, total: 0, indexers: [progress({ origin: "cache" })] }),
      page: () => results({ total: 0, matched: 0, releases: [] }),
    });
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.click(within(form()).getByRole("checkbox", { name: "Only cached answers" }));
    fireEvent.click(within(form()).getByRole("button", { name: "Show newest" }));
    expect(await screen.findByText("Nothing found in the cache")).toBeTruthy();
  });

  it("shows why a search could not start", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "POST /search": {
        status: 400,
        body: apiError("invalid_request", "Search for 1–256 characters of text."),
      },
    });
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "x" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    expect(await screen.findByText(/Search for 1–256 characters/)).toBeTruthy();
  });

  it("says when the indexers could not be loaded, and retries", async () => {
    const api = mockApi({
      "GET /indexers": { status: 500, body: apiError("internal", "The list failed.") },
    });
    renderSearch();
    expect(await screen.findByText("The list failed.")).toBeTruthy();
    const asked = api.find("GET", "/indexers").length;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(api.find("GET", "/indexers").length).toBeGreaterThan(asked));
  });

  it("says when no indexer is enabled", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [indexer({ enabled: false })] } });
    renderSearch();
    expect(await screen.findByText("No enabled indexers")).toBeTruthy();
  });
});

describe("while the search runs", () => {
  it("shows each indexer's progress and lets rows appear as pages arrive, then settles", async () => {
    let step = 0;
    const { server } = serve({
      status: () =>
        step === 0
          ? status({
              state: "running",
              finished: null,
              total: 100,
              indexers: [
                progress({ state: "running", pages: 1, releases: 100, reported_total: 250 }),
                progress({ id: 2, name: "Tracker", state: "waiting", pages: 0, releases: 0 }),
              ],
            })
          : status({
              total: 250,
              indexers: [
                progress({ releases: 250, pages: 3 }),
                progress({ id: 2, name: "Tracker", releases: 0, pages: 1, reported_total: 0 }),
              ],
            }),
      page: () =>
        step === 0
          ? results({ total: 100, matched: 100, releases: rows(2) })
          : results({ releases: rows(4) }),
    });
    await startSearch();
    const strip = await screen.findByRole("region", { name: "Search progress" });
    expect(within(strip).getByRole("status").textContent).toBe(
      "Searching 2 indexers… 100 releases so far",
    );
    const asked = within(strip).getByRole("list", { name: "Indexers asked" });
    expect(within(asked).getByText(/NZBs: reading page 2 · 100 releases so far/)).toBeTruthy();
    expect(within(asked).getByText(/Tracker: waiting/)).toBeTruthy();
    expect(within(strip).getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.getAllByRole("row")).toHaveLength(3);

    step = 1;
    await waitFor(() => expect(screen.getAllByRole("row")).toHaveLength(5));
    expect(
      within(screen.getByRole("region", { name: "Search progress" })).getByRole("status")
        .textContent,
    ).toBe("250 releases from 2 indexers");
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    expect(server).toBeTruthy();
  });

  it("names an indexer that stopped early, one that cannot search this way and one with more", async () => {
    serve({
      status: () =>
        status({
          indexers: [
            progress({
              name: "Limited",
              state: "failed",
              error: "indexer_rate_limited",
              releases: 80,
              more: true,
            }),
            progress({
              id: 2,
              name: "Plain",
              state: "skipped",
              error: "not_supported",
              pages: 0,
              releases: 0,
            }),
            progress({ id: 3, name: "Big", releases: 20000, pages: 40, more: true }),
          ],
        }),
    });
    await startSearch();
    const asked = await screen.findByRole("list", { name: "Indexers asked" });
    expect(
      within(asked).getByText(
        /Limited: stopped: The indexer refused the request: too many in a short time, or its limit is reached\. · 80 releases so far/,
      ),
    ).toBeTruthy();
    expect(within(asked).getByText(/Plain: Cannot search this way/)).toBeTruthy();
    expect(within(asked).getByText(/Big: 20,000 releases · 40 pages/)).toBeTruthy();
    expect(within(asked).getAllByText("stopped at the search's limit; it has more")).toHaveLength(
      1,
    );
  });

  it("does not blame a limit when the user stopped the search", async () => {
    serve({
      status: () =>
        status({
          state: "cancelled",
          indexers: [progress({ state: "done", error: "cancelled", more: true })],
        }),
    });
    await startSearch();
    const asked = await screen.findByRole("list", { name: "Indexers asked" });
    expect(within(asked).getByText("stopped by you")).toBeTruthy();
    expect(within(asked).queryByText(/limit/)).toBeNull();
  });

  it("stops the search on the server and keeps what it found", async () => {
    const stops = { count: () => 0 };
    const { api } = serve({
      status: () =>
        stops.count()
          ? status({ state: "cancelled" })
          : status({
              state: "running",
              finished: null,
              indexers: [progress({ state: "running" })],
            }),
    });
    stops.count = () => api.find("POST", "/search/ab12/stop").length;
    await startSearch();
    fireEvent.click(await screen.findByRole("button", { name: "Stop" }));
    await waitFor(() => expect(api.find("POST", "/search/ab12/stop")).toHaveLength(1));
    expect(await screen.findByText(/The search was stopped/)).toBeTruthy();
    expect(api.find("DELETE", "/search/ab12")).toHaveLength(0);
    expect(screen.getByRole("table")).toBeTruthy();
  });

  it("says what is going on before the first row, and when nothing was found", async () => {
    let state: SearchStatus["state"] = "running";
    serve({
      status: () =>
        status({
          state,
          total: 0,
          indexers: [progress({ state: "running", pages: 0, releases: 0 })],
        }),
      page: () => results({ total: 0, matched: 0, releases: [] }),
    });
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "none" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    expect(await screen.findByText("Waiting for the first results")).toBeTruthy();
    state = "done";
    expect(await screen.findByText("Nothing found")).toBeTruthy();
  });
});

// ---- sorting --------------------------------------------------------------------------------

describe("sorting", () => {
  const sortable = COLUMNS.filter((c) => c.sort);
  const withTorrents = () => status({ indexers: [progress({ protocol: "torrent" })] });

  it("starts newest first and marks the column", async () => {
    serve();
    await startSearch();
    const age = screen.getByRole("columnheader", { name: /^Age/ });
    expect(age.getAttribute("aria-sort")).toBe("descending");
    expect(screen.getByRole("columnheader", { name: /^Size/ }).getAttribute("aria-sort")).toBe(
      "none",
    );
    // What cannot be sorted says nothing.
    expect(
      screen.getByRole("columnheader", { name: /Actions/ }).getAttribute("aria-sort"),
    ).toBeNull();
  });

  it.each(sortable.map((c) => [c.label, c.sort, c.first] as const))(
    "sorts by %s (%s) in its natural direction first, then the other way",
    async (label, key, first) => {
      const { api } = serve({ status: withTorrents });
      await startSearch();
      // The columns that are hidden at first are shown through the menu.
      if (!screen.queryByRole("columnheader", { name: new RegExp(`^${label}`) })) {
        fireEvent.click(screen.getByRole("button", { name: /Columns/ }));
        fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: label }));
        fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
      }
      const header = () => screen.getByRole("columnheader", { name: new RegExp(`^${label}`) });
      const click = () => fireEvent.click(within(header()).getByRole("button"));
      const other = first === "asc" ? "desc" : "asc";
      // The default sort is Age (published, newest first): a first click on it flips it.
      if (key === "published") {
        click();
        await waitFor(() =>
          expect(lastParams(api)).toMatchObject({ sort: "published", dir: "asc" }),
        );
        click();
        await waitFor(() =>
          expect(lastParams(api)).toMatchObject({ sort: "published", dir: "desc" }),
        );
        return;
      }
      click();
      await waitFor(() =>
        expect(lastParams(api)).toMatchObject({ sort: key, dir: first, offset: "0" }),
      );
      expect(header().getAttribute("aria-sort")).toBe(first === "asc" ? "ascending" : "descending");
      click();
      await waitFor(() => expect(lastParams(api)).toMatchObject({ sort: key, dir: other }));
      expect(header().getAttribute("aria-sort")).toBe(other === "asc" ? "ascending" : "descending");
    },
  );

  it("goes back to the first page when the order changes", async () => {
    const { api } = serve();
    await startSearch();
    fireEvent.click(screen.getAllByRole("button", { name: "Next page" })[0] as HTMLElement);
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "50" }));
    fireEvent.click(
      within(screen.getByRole("columnheader", { name: /^Size/ })).getByRole("button"),
    );
    await waitFor(() => expect(lastParams(api)).toMatchObject({ sort: "size", offset: "0" }));
  });
});

// ---- the text and the filters -----------------------------------------------------------------

describe("searching and filtering the results", () => {
  const resultsBox = () => screen.getByRole("searchbox", { name: "Search the results" });

  it("sends the text once it settles, with phrases and exclusions as typed", async () => {
    const { api } = serve();
    await startSearch();
    const before = api.find("POST", "/search/ab12/releases").length;
    fireEvent.change(resultsBox(), { target: { value: '"blu ray" -hdr' } });
    // Nothing yet: the box waits for the typing to settle.
    expect(api.find("POST", "/search/ab12/releases").length).toBe(before);
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({ q: '"blu ray" -hdr', offset: "0" }),
    );
    expect(lastParams(api)).toEqual({
      q: '"blu ray" -hdr',
      sort: "published",
      dir: "desc",
      offset: "0",
      limit: "50",
      merge: "true",
    });
    expect(screen.getByRole("list", { name: "Active filters" }).textContent).toContain(
      'Text: "blu ray" -hdr',
    );
  });

  it("filters by facet, shows the server's counts, names the choice and removes it", async () => {
    const { api } = serve();
    await startSearch();
    const panel = within(filtersPanel());
    const box = panel.getByRole("checkbox", { name: /1080p/ });
    expect(box.closest("label")?.textContent).toContain("100");
    fireEvent.click(box);
    await waitFor(() => expect(lastParams(api)).toMatchObject({ resolution: "1080" }));
    fireEvent.click(panel.getByRole("checkbox", { name: /720p/ }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ resolution: "1080,720" }));
    fireEvent.click(panel.getByRole("checkbox", { name: /NZBs/ }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ indexer: "1" }));
    const chips = within(screen.getByRole("list", { name: "Active filters" }));
    expect(chips.getByRole("button", { name: "Remove filter Resolution: 1080p" })).toBeTruthy();
    expect(chips.getByRole("button", { name: "Remove filter Indexer: NZBs" })).toBeTruthy();
    fireEvent.click(chips.getByRole("button", { name: "Remove filter Resolution: 1080p" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ resolution: "720" }));
    fireEvent.click(chips.getByRole("button", { name: "Clear all" }));
    await waitFor(() => {
      const p = lastParams(api);
      expect(p.resolution).toBeUndefined();
      expect(p.indexer).toBeUndefined();
    });
    expect(screen.queryByRole("list", { name: "Active filters" })).toBeNull();
  });

  it("narrows a long facet list with its own box", async () => {
    const many = Array.from({ length: 14 }, (_, i) => facet(`G${i}`, `Group${i}`, 14 - i));
    serve({ page: () => results({ facets: facets({ groups: many }) }) });
    await startSearch();
    const panel = within(filtersPanel());
    expect(panel.getByRole("checkbox", { name: /Group13/ })).toBeTruthy();
    fireEvent.change(panel.getByRole("searchbox", { name: "Narrow the group list" }), {
      target: { value: "group1" },
    });
    expect(panel.queryByRole("checkbox", { name: /Group3/ })).toBeNull();
    expect(panel.getByRole("checkbox", { name: /Group12/ })).toBeTruthy();
  });

  it("offers the seeders box only when an indexer of the search has seeders", async () => {
    serve();
    await startSearch();
    expect(within(filtersPanel()).queryByRole("textbox", { name: "Seeders at least" })).toBeNull();
  });

  it("sends size, age, seeders, grabs, password and playable filters", async () => {
    const { api } = serve({ status: withTorrents });
    await startSearch();
    const panel = within(filtersPanel());
    fireEvent.change(panel.getByRole("textbox", { name: "Size from" }), {
      target: { value: "500" },
    });
    fireEvent.change(panel.getByRole("textbox", { name: "Size up to" }), {
      target: { value: "2" },
    });
    fireEvent.change(panel.getByRole("combobox", { name: "Size unit" }), {
      target: { value: "GB" },
    });
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({
        min_size: String(500 * 1024 ** 3),
        max_size: String(2 * 1024 ** 3),
      }),
    );
    fireEvent.change(panel.getByRole("combobox", { name: "Size unit" }), {
      target: { value: "MB" },
    });
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({
        min_size: String(500 * 1024 ** 2),
        max_size: String(2 * 1024 ** 2),
      }),
    );
    fireEvent.change(panel.getByRole("combobox", { name: "Age" }), { target: { value: "7" } });
    fireEvent.change(panel.getByRole("textbox", { name: "Seeders at least" }), {
      target: { value: "5" },
    });
    fireEvent.change(panel.getByRole("textbox", { name: "Downloads at least" }), {
      target: { value: "2" },
    });
    fireEvent.change(panel.getByRole("combobox", { name: "Password protected" }), {
      target: { value: "no" },
    });
    fireEvent.click(panel.getByRole("checkbox", { name: /Playable only/ }));
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({
        max_age: "7",
        min_seeders: "5",
        min_grabs: "2",
        password: "no",
        playable: "true",
      }),
    );
    const chips = screen.getByRole("list", { name: "Active filters" }).textContent ?? "";
    for (const part of [
      "Size from 500 MB",
      "Size up to 2 MB",
      "Last 7 days",
      "Seeders ≥ 5",
      "Downloads ≥ 2",
      "Not password protected",
      "Playable only",
    ]) {
      expect(chips).toContain(part);
    }
    // Clearing a typed filter through its chip empties its box too.
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Seeders ≥ 5" }));
    await waitFor(() => expect(lastParams(api).min_seeders).toBeUndefined());
    expect(
      (panel.getByRole("textbox", { name: "Seeders at least" }) as HTMLInputElement).value,
    ).toBe("");
  });

  it("goes back to the first page when a filter changes", async () => {
    const { api } = serve();
    await startSearch();
    fireEvent.click(screen.getAllByRole("button", { name: "Next page" })[0] as HTMLElement);
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "50" }));
    fireEvent.click(within(filtersPanel()).getByRole("checkbox", { name: /1080p/ }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ resolution: "1080", offset: "0" }));
  });
});

describe("what the filters leave", () => {
  it("shows an empty state with a way back when nothing matches", async () => {
    const calls: Record<string, string>[] = [];
    mockApi(
      routes({
        status: () => status(),
        page: (p) => {
          calls.push(p);
          return p.resolution
            ? results({ matched: 0, releases: [] })
            : results({ releases: rows(2) });
        },
      }),
    );
    await startSearch();
    fireEvent.click(within(filtersPanel()).getByRole("checkbox", { name: /1080p/ }));
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("table")).toBeTruthy();
    expect(calls[calls.length - 1]?.resolution).toBeUndefined();
  });
});

// ---- the pager --------------------------------------------------------------------------------

describe("the pager", () => {
  const nav = () =>
    within(screen.getAllByRole("navigation", { name: "Pages of results" })[0] as HTMLElement);

  it("shows where the rows are and walks the pages", async () => {
    const { api } = serve({
      page: (p) =>
        results({
          offset: Number(p.offset),
          limit: Number(p.limit),
          releases: rows(Math.min(50, 125 - Number(p.offset)), Number(p.offset) + 1),
          matched: 125,
          total: 300,
        }),
    });
    await startSearch();
    expect(nav().getByText("1–50 of 125 (300 in this search)")).toBeTruthy();
    expect(nav().getByText("Page 1 of 3")).toBeTruthy();
    expect((nav().getByRole("button", { name: "First page" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (nav().getByRole("button", { name: "Previous page" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.click(nav().getByRole("button", { name: "Next page" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "50" }));
    expect(await nav().findByText("Page 2 of 3")).toBeTruthy();
    fireEvent.click(nav().getByRole("button", { name: "Last page" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "100" }));
    expect(await nav().findByText("101–125 of 125 (300 in this search)")).toBeTruthy();
    expect((nav().getByRole("button", { name: "Next page" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(nav().getByRole("button", { name: "Previous page" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "50" }));
    fireEvent.click(nav().getByRole("button", { name: "First page" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "0" }));
  });

  it("changes and remembers the page size", async () => {
    const { api } = serve();
    await startSearch();
    fireEvent.click(screen.getAllByRole("button", { name: "Next page" })[0] as HTMLElement);
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "50" }));
    expect(
      within(nav().getByRole("combobox", { name: "Rows per page" }))
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["25", "50", "100", "250", "500"]);
    fireEvent.change(nav().getByRole("combobox", { name: "Rows per page" }), {
      target: { value: "250" },
    });
    await waitFor(() => expect(lastParams(api)).toMatchObject({ limit: "250", offset: "0" }));
    expect(loadPrefs().limit).toBe(250);
  });

  it("reads the rows again only when the running search has more of them", async () => {
    let total = 3;
    const { api } = serve({
      status: () =>
        status({
          state: "running",
          finished: null,
          total,
          indexers: [progress({ state: "running" })],
        }),
    });
    await startSearch();
    await waitFor(() => expect(api.find("GET", "/search/ab12").length).toBeGreaterThan(3));
    expect(api.find("POST", "/search/ab12/releases")).toHaveLength(1);
    total = 4;
    await waitFor(() => expect(api.find("POST", "/search/ab12/releases")).toHaveLength(2));
  });

  it("moves back to the last page that has rows when the result set shrinks", async () => {
    let matched = 125;
    const { api } = serve({
      status: () =>
        status({
          state: "running",
          finished: null,
          total: matched,
          indexers: [progress({ state: "running" })],
        }),
      page: (p) =>
        results({
          matched,
          total: matched,
          offset: Number(p.offset),
          releases: rows(Math.min(50, Math.max(0, matched - Number(p.offset)))),
        }),
    });
    await startSearch();
    fireEvent.click(screen.getAllByRole("button", { name: "Last page" })[0] as HTMLElement);
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "100" }));
    matched = 30;
    await waitFor(() => expect(lastParams(api)).toMatchObject({ offset: "0" }));
  });
});

// ---- the columns ------------------------------------------------------------------------------

describe("the columns", () => {
  it("shows the usual ones, hides and shows others, and remembers the choice", async () => {
    serve({ status: () => status({ indexers: [progress({ protocol: "torrent" })] }) });
    const first = renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "x" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await screen.findByRole("table");
    const names = () =>
      screen.getAllByRole("columnheader").map((h) => h.textContent?.replace(/[▲▼]/g, "").trim());
    expect(names()).toEqual([
      "Title",
      "Indexer",
      "Age",
      "Size",
      "Resolution",
      "Source",
      "Codec",
      "Group",
      "Downloads",
      "Seeders / peers",
      "Flags",
      "Actions",
    ]);
    fireEvent.click(screen.getByRole("button", { name: /Columns/ }));
    expect(screen.queryByRole("menuitemcheckbox", { name: "Title" })).toBeNull();
    fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: "Codec" }));
    expect(screen.queryByRole("columnheader", { name: /^Codec/ })).toBeNull();
    fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: "Languages" }));
    expect(screen.getByRole("columnheader", { name: "Languages" })).toBeTruthy();
    expect(loadPrefs().columns).toContain("languages");
    expect(loadPrefs().columns).not.toContain("codec");
    first.unmount();
    sessionStorage.clear();

    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "x" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await screen.findByRole("table");
    expect(screen.queryByRole("columnheader", { name: /^Codec/ })).toBeNull();
    expect(screen.getByRole("columnheader", { name: "Languages" })).toBeTruthy();
  });

  it("uses the look every table in the app shares", async () => {
    serve();
    expect((await startSearch()).classList.contains(ui.table as string)).toBe(true);
  });

  it("leaves seeders out of a search no torrent indexer is part of, without forgetting them", async () => {
    serve();
    await startSearch();
    expect(screen.queryByRole("columnheader", { name: /^Seeders/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Columns/ }));
    await screen.findByRole("menuitemcheckbox", { name: "Codec" });
    expect(screen.queryByRole("menuitemcheckbox", { name: /^Seeders/ })).toBeNull();
    expect(loadPrefs().columns).toContain("peers");
  });

  it("lets a long release name wrap between its words and keeps it whole", async () => {
    const title = "Some.Show.S01E02-GRP_x";
    serve({ page: () => results({ releases: [release({ title })] }) });
    const table = await startSearch();
    const link = within(table).getByRole("link", { name: title });
    expect(link.textContent).toBe(title);
    expect(link.querySelectorAll("wbr")).toHaveLength(4);
  });

  it("names the sources as the filters do and keeps an unknown one readable", async () => {
    const source = (id: number, value: string | null) =>
      release({ id, parsed: { ...release().parsed, source: value } });
    serve({
      page: () =>
        results({
          releases: [
            source(1, "web-dl"),
            source(2, "webrip"),
            source(3, "laserdisc"),
            source(4, null),
          ],
        }),
    });
    const table = await startSearch();
    for (const text of ["WEB-DL", "WEBRip", "LASERDISC"]) {
      expect(within(table).getByText(text)).toBeTruthy();
    }
  });

  it("gives every icon action a name and a tooltip", async () => {
    serve({
      page: () => results({ releases: [release({ magnet_url: "magnet:?xt=urn:btih:abc" })] }),
    });
    const table = await startSearch();
    const named = [
      within(table).getByRole("button", { name: /^Download Some.* to this server$/ }),
      within(table).getByRole("link", { name: /^Download Some/ }),
      within(table).getByRole("link", { name: /^Magnet link for Some/ }),
      within(table).getByRole("link", { name: /^Details of Some/ }),
    ];
    expect(named.map((el) => el.getAttribute("title"))).toEqual([
      "Download to this server, to watch it from the NZB library",
      "Download the NZB file",
      "Magnet link",
      "Details",
    ]);
  });

  it("puts what the title says in the cells", async () => {
    serve({
      status: () => status({ indexers: [progress({ protocol: "torrent" })] }),
      page: () =>
        results({
          releases: [
            release({
              passworded: true,
              parsed: {
                ...release().parsed,
                season: 1,
                episode: 2,
                flags: ["proper"],
                languages: ["german", "french"],
              },
            }),
            release({
              id: 2,
              indexer_id: 2,
              indexer: "Tracker",
              protocol: "torrent",
              title: "Torrent.Release",
              seeders: 12,
              peers: 30,
              grabs: null,
              download: "/api/v1/search/download/2/ffee",
              magnet_url: "magnet:?xt=urn:btih:abc",
              parsed: {
                ...release().parsed,
                resolution: null,
                source: null,
                codec: null,
                group: null,
              },
            }),
          ],
        }),
    });
    await startSearch();
    const table = screen.getByRole("table");
    const [first, second] = within(table).getAllByRole("row").slice(1) as [
      HTMLElement,
      HTMLElement,
    ];
    for (const text of [
      "1080p",
      "BluRay",
      "H.264",
      "GRP",
      "7",
      "S01E02",
      "PROPER",
      "Password",
      "NZBs",
    ]) {
      expect(first.textContent).toContain(text);
    }
    expect(first.querySelector("time")).toBeTruthy();
    expect(within(second).getByText("12 / 30")).toBeTruthy();
    expect(
      within(second)
        .getByRole("link", { name: /^Magnet link/ })
        .getAttribute("href"),
    ).toBe("magnet:?xt=urn:btih:abc");
    expect(
      within(first)
        .getByRole("link", { name: /^Download Some/ })
        .getAttribute("href"),
    ).toMatch(/\/api\/v1\/search\/download\/1\/abcd$/);
    expect(
      within(first)
        .getByRole("link", { name: /^Details of Some/ })
        .getAttribute("href"),
    ).toBe("https://nzbs.example/details/1");
  });
});

// ---- playing ----------------------------------------------------------------------------------

describe("downloading a Usenet release to this server", () => {
  const torrent = () =>
    release({
      id: 2,
      indexer_id: 2,
      indexer: "Tracker",
      protocol: "torrent",
      title: "Torrent.Release",
      download: "/api/v1/search/download/2/ffee",
    });

  it("saves the release and queues its download, and plays nothing", async () => {
    const { api } = serve({ page: () => results({ releases: [release(), torrent()] }) });
    const table = await startSearch();
    expect(within(table).queryByRole("button", { name: /^(Play|Watch) / })).toBeNull();
    expect(within(table).getAllByRole("button", { name: / to this server$/ })).toHaveLength(1);
    fireEvent.click(within(table).getByRole("button", { name: /^Download Some\.Movie/ }));
    const link = await within(table).findByRole("link", { name: "Open the NZB library" });
    expect(link.getAttribute("href")).toBe("/nzb-library");
    expect(currentLocation()).toBe("/indexers/search");
    expect(api.find("PUT", "/nzb-library/7/offline")).toHaveLength(1);
    expect(api.find("POST", "/nzb-library")[0]?.body).toEqual({
      indexer: 1,
      token: "abcd",
      alternates: [],
    });
  });

  it("lists a release on several indexers once, and saving it falls back to its copies", async () => {
    const merged = release({
      copies: [
        { id: 7, indexer_id: 3, indexer: "Other", download: "/api/v1/search/download/3/eeff" },
        { id: 8, indexer_id: 4, indexer: "Third", download: null },
      ],
    });
    const { api } = serve({ page: () => results({ releases: [merged] }) });
    const table = await startSearch();
    const chip = within(table).getByText("on 3 indexers");
    expect(within(table).queryByText("Watched")).toBeNull();
    expect(chip.getAttribute("title")).toContain("Other, Third");
    fireEvent.click(within(table).getByRole("button", { name: /^Download Some\.Movie/ }));
    await within(table).findByRole("link", { name: "Open the NZB library" });
    expect(api.find("POST", "/nzb-library")[0]?.body).toEqual({
      indexer: 1,
      token: "abcd",
      alternates: [{ indexer: 3, token: "eeff" }],
    });
  });

  it("shows why a release could not be saved", async () => {
    serve({
      add: {
        status: 409,
        body: apiError("library_full", "The NZB library is full."),
      },
    });
    const table = await startSearch();
    fireEvent.click(
      within(table).getAllByRole("button", { name: / to this server$/ })[0] as HTMLElement,
    );
    expect(await screen.findByText("The NZB library is full.")).toBeTruthy();
    expect(currentLocation()).toBe("/indexers/search");
  });
});

// ---- coming back ------------------------------------------------------------------------------

describe("coming back to the search", () => {
  const queryBox = () => within(form()).getByRole("searchbox") as HTMLInputElement;

  it("restores the form, the filters, the sort and the page, asking the same search again", async () => {
    const { api } = serve();
    const first = renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(queryBox(), { target: { value: "some movie" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await screen.findByRole("table");
    fireEvent.click(within(filtersPanel()).getByRole("checkbox", { name: /1080p/ }));
    fireEvent.click(
      within(screen.getByRole("columnheader", { name: /^Size/ })).getByRole("button"),
    );
    fireEvent.click(screen.getAllByRole("button", { name: "Next page" })[0] as HTMLElement);
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({ resolution: "1080", sort: "size", offset: "50" }),
    );
    const expected = lastParams(api);

    // Leave (visit another page) and come back.
    first.unmount();
    renderSearch();
    expect(queryBox().value).toBe("some movie");
    await screen.findByRole("table");
    expect(api.find("POST", "/search")).toHaveLength(1);
    expect(lastParams(api)).toEqual(expected);
    expect(
      (within(filtersPanel()).getByRole("checkbox", { name: /1080p/ }) as HTMLInputElement).checked,
    ).toBe(true);
    expect(screen.getByRole("columnheader", { name: /^Size/ }).getAttribute("aria-sort")).toBe(
      "descending",
    );
  });

  it("comes back to the rows it was scrolled to, not the top", async () => {
    const { api } = serve();
    const first = renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    fireEvent.change(queryBox(), { target: { value: "some movie" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await screen.findByRole("table");
    expect(api.find("POST", "/search")).toHaveLength(1);
    Object.defineProperty(window, "scrollY", { value: 640, configurable: true });
    fireEvent.scroll(window);
    first.unmount();
    expect(sessionStorage.getItem("predatarr.manual-search.scroll.v1")).toBe("640");

    Object.defineProperty(document.documentElement, "scrollHeight", {
      value: 5000,
      configurable: true,
    });
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => undefined);
    try {
      renderSearch();
      await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 640));
      // Taken once: a later visit that was not a return starts at the top.
      expect(sessionStorage.getItem("predatarr.manual-search.scroll.v1")).toBeNull();
    } finally {
      scrollTo.mockRestore();
      Reflect.deleteProperty(window, "scrollY");
      Reflect.deleteProperty(document.documentElement, "scrollHeight");
    }
  });

  it("runs the saved search again, quietly, once, when the server no longer knows it", async () => {
    sessionStorage.setItem(
      "predatarr.manual-search.v2",
      JSON.stringify({
        q: "old",
        kind: "search",
        season: "",
        ep: "",
        chosen: [],
        categories: [],
        request: { q: "old", kind: "search", categories: [], indexers: [] },
        searchId: "dead",
        text: "beta",
        filters: EMPTY_FILTERS,
        sort: "title",
        dir: "asc",
        offset: 0,
      }),
    );
    let posted = 0;
    // The generic routes come last: the first route that matches answers, so the dead id goes first.
    const { "POST /search": _start, ...rest } = routes({
      status: () => status(),
      page: () => results(),
    });
    mockApi({
      "GET /search/dead": { status: 404, body: apiError("not_found", "Not found.") },
      "GET /search/dead/releases": { status: 404, body: apiError("not_found", "Not found.") },
      "POST /search": () => {
        posted++;
        return { status: 202, body: { id: "ab12" } };
      },
      ...rest,
    });
    renderSearch();
    expect(await screen.findByRole("table")).toBeTruthy();
    expect(posted).toBe(1);
    // No error was shown, and the text filter and the sort came through.
    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      (screen.getByRole("searchbox", { name: "Search the results" }) as HTMLInputElement).value,
    ).toBe("beta");
    expect(loadSaved()?.searchId).toBe("ab12");
  });

  /** What an earlier visit left for the tab. */
  const leave = (over: object) =>
    sessionStorage.setItem(
      "predatarr.manual-search.v2",
      JSON.stringify({
        q: "old",
        kind: "search",
        season: "",
        ep: "",
        chosen: [],
        categories: [],
        request: { q: "old", kind: "search", categories: [], indexers: [] },
        searchId: "dead",
        text: "",
        filters: EMPTY_FILTERS,
        sort: "published",
        dir: "desc",
        offset: 0,
        ...over,
      }),
    );
  /** A server that has forgotten the search `dead`. */
  function forgetful(start: Reply) {
    const { "POST /search": _start, ...rest } = routes({
      status: () => status(),
      page: () => results(),
    });
    return mockApi({
      "GET /search/dead": { status: 404, body: apiError("not_found", "Not found.") },
      "POST /search/dead/releases": { status: 404, body: apiError("not_found", "Not found.") },
      "POST /search": start,
      ...rest,
    });
  }

  it("stops waiting and says why when the quiet run fails", async () => {
    leave({});
    const busy = apiError("searches_busy", "Six searches are already running.");
    const api = forgetful({ status: 429, body: busy });
    renderSearch();
    expect(await screen.findByText("Six searches are already running.")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("region", { name: "Results" })).toBeNull());
    expect(api.find("POST", "/search")).toHaveLength(1);
    // The next visit can try again; the id of a search the server forgot is of no more use.
    expect(loadSaved()?.searchId).toBeNull();
    expect(loadSaved()?.request?.q).toBe("old");
  });

  it("leaves a deleted indexer out of the picker and of the search", async () => {
    leave({ searchId: null, request: null, chosen: ["1", "9"] });
    const { api } = serve();
    renderSearch();
    fireEvent.change(queryBox(), { target: { value: "new" } });
    const picker = await within(form()).findByRole("button", { name: /^Indexers/ });
    await waitFor(() => expect(picker.textContent).toContain("1, 1 selected"));
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    await waitFor(() => expect(api.find("POST", "/search")).toHaveLength(1));
    expect(api.find("POST", "/search")[0]?.body).toMatchObject({ indexers: [1] });
  });

  it("says all indexers when every chosen one is gone", async () => {
    leave({ searchId: null, request: null, chosen: ["9"] });
    serve();
    renderSearch();
    expect(await within(form()).findByRole("button", { name: /^All indexers/ })).toBeTruthy();
  });

  it("runs a saved request again without an indexer that is gone", async () => {
    leave({
      searchId: null,
      request: { q: "old", kind: "search", categories: [], indexers: [1, 9] },
    });
    const { api } = serve();
    renderSearch();
    await screen.findByRole("table");
    expect(api.find("POST", "/search")[0]?.body).toMatchObject({ indexers: [1] });
  });

  it("does the same for a search the server forgot", async () => {
    leave({ request: { q: "old", kind: "search", categories: [], indexers: [1, 9] } });
    const api = forgetful({ status: 202, body: { id: "ab12" } });
    renderSearch();
    await screen.findByRole("table");
    expect(api.find("POST", "/search")[0]?.body).toMatchObject({ indexers: [1] });
  });

  it("does not widen a saved search to every indexer when all it named are gone", async () => {
    const only = { q: "old", kind: "search", categories: [], indexers: [9] };
    leave({ searchId: null, request: only });
    const { api } = serve();
    const first = renderSearch();
    await within(form()).findByRole("button", { name: /^All indexers/ });
    expect(api.find("POST", "/search")).toHaveLength(0);
    first.unmount();

    leave({ request: only });
    const forgot = forgetful({ status: 202, body: { id: "ab12" } });
    renderSearch();
    await waitFor(() => expect(loadSaved()?.searchId).toBeNull());
    expect(screen.queryByRole("region", { name: "Results" })).toBeNull();
    expect(forgot.find("POST", "/search")).toHaveLength(0);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("runs a saved request again when it has no search id", async () => {
    sessionStorage.setItem(
      "predatarr.manual-search.v2",
      JSON.stringify({
        q: "old",
        kind: "search",
        season: "",
        ep: "",
        chosen: [],
        categories: [],
        request: { q: "old", kind: "search", categories: [], indexers: [] },
        searchId: null,
        text: "",
        filters: EMPTY_FILTERS,
        sort: "published",
        dir: "desc",
        offset: 0,
      }),
    );
    const { api } = serve();
    renderSearch();
    await screen.findByRole("table");
    expect(api.find("POST", "/search")).toHaveLength(1);
  });

  it("starts empty on a tab that never searched, and ignores damaged storage", async () => {
    const { api } = serve();
    sessionStorage.setItem("predatarr.manual-search.v2", "{not json");
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    expect(queryBox().value).toBe("");
    expect(api.find("POST", "/search")).toHaveLength(0);
    const good = {
      q: "x",
      kind: "search",
      season: "",
      ep: "",
      chosen: [],
      categories: [],
      request: null,
      searchId: null,
      text: "",
      filters: EMPTY_FILTERS,
      sort: "published",
      dir: "desc",
      offset: 0,
    };
    for (const bad of [
      { q: 5 },
      { ...good, kind: "music" },
      { ...good, sort: "nonsense" },
      { ...good, dir: "sideways" },
      { ...good, offset: -1 },
      { ...good, searchId: "../etc" },
      { ...good, filters: { ...EMPTY_FILTERS, password: "maybe" } },
      { ...good, filters: { ...EMPTY_FILTERS, resolution: [5] } },
    ]) {
      sessionStorage.setItem("predatarr.manual-search.v2", JSON.stringify(bad));
      expect(loadSaved()).toBeNull();
    }
    sessionStorage.setItem("predatarr.manual-search.v2", JSON.stringify(good));
    expect(loadSaved()?.q).toBe("x");
  });

  it("ignores damaged preferences", () => {
    localStorage.setItem(
      "predatarr.manual-search.prefs.v1",
      JSON.stringify({ limit: 7, columns: ["nope", "codec"] }),
    );
    const p = loadPrefs();
    expect(p.limit).toBe(50);
    // Title and the actions are always there.
    expect(p.columns).toEqual(["title", "codec", "actions"]);
  });
});

// ---- accessibility ----------------------------------------------------------------------------

describe("accessibility", () => {
  it("labels the controls, announces progress politely and keeps the filters reachable", async () => {
    serve({ status: withTorrents });
    await startSearch();
    const panel = within(filtersPanel());
    for (const name of ["Size from", "Size up to", "Seeders at least", "Downloads at least"]) {
      expect(panel.getByRole("textbox", { name })).toBeTruthy();
    }
    for (const name of ["Age", "Password protected", "Size unit"]) {
      expect(panel.getByRole("combobox", { name })).toBeTruthy();
    }
    expect(screen.getByRole("searchbox", { name: "Search the results" })).toBeTruthy();
    expect(screen.getByRole("toolbar", { name: "Narrow the results" })).toBeTruthy();
    // The button sits with the other tools of the results and names the panel it opens.
    const tools = within(screen.getByRole("toolbar", { name: "Narrow the results" }));
    const toggle = tools.getByRole("button", { name: /^Filters/ });
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(toggle.getAttribute("aria-controls")).toBe(filtersPanel().id);
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("complementary", { name: "Filters" })).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getAllByRole("navigation", { name: /pages of results/i }).length).toBe(2);
    await act(async () => {});
  });
});

// ---- a narrow page ------------------------------------------------------------------------------

// The stylesheet turns each row into a card on a narrow page (web/e2e-mocked/search.audit.ts looks
// at that in a browser); these are the parts of it that are not CSS.
describe("a narrow page", () => {
  it("opens with the search box, not with a wall of text", async () => {
    serve();
    renderSearch();
    await screen.findByRole("heading", { name: "Manual search" });
    const box = within(form()).getByRole("searchbox", { name: "Search for" });
    expect(box.getAttribute("enterkeyhint")).toBe("search");
    // What the page used to explain above the box is folded away under it.
    const tips = within(form()).getByText("Search tips").closest("details");
    expect(tips?.open).toBe(false);
    expect(tips?.textContent).toContain("{ImdbId:tt0133093}");
    expect(tips?.textContent).toContain("Nothing is sent to Radarr or Sonarr");
    expect(document.querySelector("header p")).toBeNull();
  });

  it("sorts from a menu, since a card has no header to press", async () => {
    const { api } = serve();
    await startSearch();
    const tools = within(screen.getByRole("toolbar", { name: "Narrow the results" }));
    fireEvent.click(tools.getByRole("button", { name: /^Sort: Age.*descending$/ }));
    expect(
      (await screen.findByRole("menuitemradio", { name: "Age" })).getAttribute("aria-checked"),
    ).toBe("true");
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Size" }));
    await waitFor(() =>
      expect(lastParams(api)).toMatchObject({ sort: "size", dir: "desc", offset: "0" }),
    );
    // Choosing the same column again keeps the direction, unlike a press on a header.
    fireEvent.click(tools.getByRole("button", { name: /^Sort: Size.*descending$/ }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "Size" }));
    fireEvent.click(tools.getByRole("button", { name: /^Sort: Size.*descending$/ }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "Ascending" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ sort: "size", dir: "asc" }));
    expect(tools.getByRole("button", { name: /^Sort: Size.*ascending$/ })).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: /^Size/ }).getAttribute("aria-sort")).toBe(
      "ascending",
    );
  });

  it("marks the cells a card leaves out and names the bare numbers", async () => {
    serve({
      page: () =>
        results({
          releases: [
            release({ grabs: 7, parsed: { ...release().parsed, source: null, group: null } }),
          ],
        }),
    });
    const table = await startSearch();
    const cell = (text: string) => within(table).getByText(text).closest("td");
    expect(cell("7")?.getAttribute("data-label")).toBe("Downloads");
    expect(cell("7")?.hasAttribute("data-empty")).toBe(false);
    expect(cell("1080p")?.hasAttribute("data-empty")).toBe(false);
    // Source and group hold only a dash.
    expect(table.querySelectorAll("tbody td[data-empty]").length).toBe(2);
  });

  it("folds the indexers of the search behind a button that says how many failed", async () => {
    serve({
      status: () =>
        status({
          indexers: [
            progress(),
            progress({ id: 2, name: "Slow", state: "failed", error: "timeout" }),
          ],
        }),
    });
    await startSearch();
    const strip = within(screen.getByRole("region", { name: "Search progress" }));
    const toggle = strip.getByRole("button", { name: /^Indexers, 1 failed/ });
    const list = strip.getByRole("list", { name: "Indexers asked" });
    expect(toggle.getAttribute("aria-controls")).toBe(list.id);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(list.hasAttribute("data-folded")).toBe(true);
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(list.hasAttribute("data-folded")).toBe(false);
  });

  it("closes the filters from their end, saying how many releases they leave", async () => {
    serve();
    await startSearch();
    const panel = filtersPanel();
    fireEvent.click(await within(panel).findByRole("button", { name: "Show 125 releases" }));
    expect(screen.queryByRole("complementary", { name: "Filters" })).toBeNull();
    expect(screen.getByRole("button", { name: /^Filters/ }).getAttribute("aria-expanded")).toBe(
      "false",
    );
  });
});

describe("flags and browsing", () => {
  it("shows the indexer's flags as badges and filters on freeleech", async () => {
    const free = release({
      id: 1,
      freeleech: true,
      download_factor: 0,
      upload_factor: 2,
      min_ratio: 1.5,
      min_seed_time: 172_800,
      tags: ["freeleech", "internal"],
    });
    const half = release({ id: 2, title: "Other.2020", download_factor: 0.5, tags: ["scene"] });
    const { api } = serve({
      status: () => withTorrents(),
      page: () => results({ releases: [free, half], total: 2, matched: 2 }),
    });
    renderSearch();
    fireEvent.change(within(form()).getByRole("searchbox"), { target: { value: "x" } });
    fireEvent.click(within(form()).getByRole("button", { name: "Search" }));
    const table = await screen.findByRole("table");
    expect(within(table).getByText("Freeleech")).toBeTruthy();
    expect(within(table).getByText("Upload ×2")).toBeTruthy();
    expect(within(table).getByText("Ratio 1.5")).toBeTruthy();
    expect(within(table).getByText("Seed 2 d")).toBeTruthy();
    expect(within(table).getByText("Download 50%")).toBeTruthy();
    expect(within(table).getByText("internal")).toBeTruthy();
    expect(within(table).getAllByText("scene")).toHaveLength(1);

    fireEvent.click(within(filtersPanel()).getByRole("checkbox", { name: "Freeleech only" }));
    await waitFor(() => expect(lastParams(api)).toMatchObject({ freeleech: "true" }));
  });

  it("describes freeleech as a chip that can be removed", () => {
    const view = {
      ...DEFAULT_VIEW,
      filters: { ...EMPTY_FILTERS, freeleech: true, tag: ["scene"] },
    };
    expect(activeCount(view.filters)).toBe(2);
    const chips = filterChips(view, facets());
    expect(chips.map((c) => c.label)).toEqual(["Tag: scene", "Freeleech only"]);
    expect(chips[1]?.remove(view).filters.freeleech).toBe(false);
    expect(releaseQuery(view)).toMatchObject({ freeleech: true, tag: "scene" });
  });
});

// ---- the pictures in a release's NZB (spec §8.8) ---------------------------------------------

describe("release pictures", () => {
  const picture = (id: number) => ({ id, url: `/api/v1/search/images/${id}`, bytes: 1000 });
  const done = (key: string, ids: number[]) => ({
    key,
    state: "done",
    done: null,
    total: null,
    error: null,
    images: ids.map(picture),
  });
  const state = (key: string, s: string, over = {}) => ({
    key,
    state: s,
    done: null,
    total: null,
    error: null,
    images: [],
    ...over,
  });

  function servePictures(page: FoundRelease[], polls: unknown[]) {
    const server: Server = {
      status: () => status(),
      page: () => results({ releases: page, total: page.length, matched: page.length }),
    };
    let poll = 0;
    const api = mockApi({
      ...routes(server),
      "POST /search/images": (c: Call) => ({
        status: 200,
        body: {
          releases: (c.body as { releases: { token: string }[] }).releases.map((r) =>
            state(`k-${r.token}`, "queued"),
          ),
        },
      }),
      "POST /search/images/state": () => ({
        status: 200,
        body: { releases: [polls[Math.min(poll++, polls.length - 1)]] },
      }),
    });
    return api;
  }

  it("loads one release's pictures, follows them while they load and shows them large", async () => {
    const api = servePictures(rows(2), [
      state("k-t1", "loading", { done: 1, total: 3 }),
      done("k-t1", [7, 8]),
    ]);
    const table = await startSearch();
    fireEvent.click(
      within(table).getByRole("button", { name: "Load pictures of Row.001.2020.1080p-GRP" }),
    );
    await waitFor(() =>
      expect(api.find("POST", "/search/images")[0]?.body).toEqual({
        releases: [{ indexer: 1, token: "t1" }],
      }),
    );
    expect(await within(table).findByText(/Pictures queued|Loading pictures/)).toBeTruthy();
    const first = await within(table).findByRole("button", { name: "Show picture 1 of 2" });
    expect(
      within(table).queryByRole("button", { name: "Load pictures of Row.001.2020.1080p-GRP" }),
    ).toBeNull();
    fireEvent.click(first);
    const dialog = await screen.findByRole("dialog", { name: "Picture 1 of 2" });
    expect(within(dialog).getByRole("img").getAttribute("src")).toMatch(
      /\/api\/v1\/search\/images\/7$/,
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Next" }));
    await screen.findByRole("dialog", { name: "Picture 2 of 2" });
  });

  it("chooses releases, all of a page at once, and loads their pictures in one request", async () => {
    const api = servePictures(rows(3), [done("k-t1", [])]);
    const table = await startSearch();
    fireEvent.click(within(table).getByRole("checkbox", { name: "Choose Row.001.2020.1080p-GRP" }));
    fireEvent.click(within(table).getByRole("checkbox", { name: "Choose Row.003.2020.1080p-GRP" }));
    const bar = screen.getByRole("group", { name: "Chosen releases" });
    expect(within(bar).getByText("2 releases chosen")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Load pictures" }));
    await waitFor(() =>
      expect(api.find("POST", "/search/images")[0]?.body).toEqual({
        releases: [
          { indexer: 1, token: "t1" },
          { indexer: 1, token: "t3" },
        ],
      }),
    );
    expect(within(bar).queryByText(/chosen/)).toBeNull();

    const all = within(bar).getByRole("checkbox", { name: "Choose all on this page" });
    fireEvent.click(all);
    expect(within(bar).getByText("3 releases chosen")).toBeTruthy();
    fireEvent.click(all);
    expect(within(bar).queryByText(/chosen/)).toBeNull();
  });

  it("shows what the server has: cached pictures, a failure to retry, an NZB without any", async () => {
    const shown = [
      done("ka", [3]),
      state("kb", "failed", { error: "no_provider" }),
      done("kc", []),
      state("kd", "failed", { error: "needs_password" }),
    ];
    const page = rows(4).map((r, i) => ({ ...r, images: shown[i] }));
    servePictures(page, [done("kb", [])]);
    const table = await startSearch();
    expect(within(table).getByRole("button", { name: "Show picture 1 of 1" })).toBeTruthy();
    expect(
      within(table).getByText(
        /Pictures not loaded: Set up a Usenet provider in the settings first/,
      ),
    ).toBeTruthy();
    expect(within(table).getByText("No pictures in this NZB.")).toBeTruthy();
    expect(
      within(table).getByText(
        /Pictures not loaded: The archive is encrypted and the indexer gave no password/,
      ),
    ).toBeTruthy();
    // Only the failed ones offer to load again.
    expect(within(table).getAllByRole("button", { name: /^Load pictures of/ })).toHaveLength(2);
    expect(
      within(table).getByRole("button", { name: "Load pictures of Row.002.2020.1080p-GRP" }),
    ).toBeTruthy();
  });

  it("offers nothing for torrents", async () => {
    const torrent = release({
      id: 9,
      protocol: "torrent",
      title: "Torrent.Release.2020-GRP",
      download: "/api/v1/search/download/2/tt",
    });
    servePictures([torrent], []);
    const table = await startSearch();
    expect(within(table).queryByRole("checkbox")).toBeNull();
    expect(within(table).queryByRole("button", { name: /^Load pictures/ })).toBeNull();
    expect(screen.queryByRole("group", { name: "Chosen releases" })).toBeNull();
  });
});
