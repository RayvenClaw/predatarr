import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { act } from "react";
import { describe, expect, it, vi } from "vitest";
import { indexer, instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import {
  describeQuery,
  errorText,
  PAGE,
  parseRequests,
  RequestsPage,
  writeRequests,
  type LoggedRequest,
} from "./RequestsPage";

function request(id: number, over: Partial<LoggedRequest> = {}): LoggedRequest {
  return {
    id,
    at: 1_700_000_000,
    instance_id: 1,
    instance_name: "Radarr",
    indexer_id: 1,
    indexer_name: "NZBs",
    kind: "search",
    source: "arr",
    query: "t=movie&cat=2000,2040&extended=1&imdbid=0133093&tmdbid=603",
    title: null,
    origin: "hit",
    error: null,
    ms: 3,
    releases: 12,
    filtered: 0,
    extras: 0,
    arr_request_id: null,
    client: null,
    ...over,
  };
}

const page = (requests: LoggedRequest[], next_before: number | null = null) => ({
  status: 200,
  body: { requests, next_before },
});

const renderRequests = (path = "/indexers/requests") =>
  renderPage(<RequestsPage />, { path, route: "/indexers/requests" });

describe("request log helpers", () => {
  it("words the canonical request", () => {
    expect(describeQuery("t=movie&cat=2000,2040&extended=1&imdbid=0133093&tmdbid=603")).toBe(
      "Movie search · categories 2000, 2040 · IMDb 0133093 · TMDB 603",
    );
    expect(describeQuery("t=tvsearch&q=the office&season=2&ep=3")).toBe(
      "TV search · “the office” · season 2 · episode 3",
    );
    expect(describeQuery("t=caps")).toBe("Capabilities");
    expect(describeQuery(null)).toBe("");
    // The log holds the words as they came, so an ampersand is not always a new parameter.
    expect(describeQuery("t=search&q=law & order&cat=5000&extended=1")).toBe(
      "Text search · “law & order” · categories 5000",
    );
    expect(describeQuery("t=search&q=tom&jerry&year=1990")).toBe(
      "Text search · “tom&jerry” · year 1990",
    );
  });

  it("names the error codes, the log's own and the indexer's", () => {
    expect(errorText("grab_limit_reached")).toBe("The day's download limit was spent.");
    expect(errorText("link_expired")).toBe(
      "The *arr came back to this download link after it had expired.",
    );
    expect(errorText("indexer_unreachable")).toBe("predatarr could not reach the indexer.");
    expect(errorText("release_incomplete")).toMatch(/incomplete on your Usenet providers/);
    expect(errorText("grab_audio_missing")).toMatch(/lack the wanted language/);
    expect(errorText("something_new")).toBe("something_new");
    expect(errorText(null)).toBeNull();
  });

  it("reads and writes only valid filters", () => {
    const f = parseRequests(
      new URLSearchParams("indexer=2&instance=-1&kind=grab&origin=bogus&source=prefetch"),
    );
    expect(f).toEqual({
      indexer: 2,
      instance: null,
      kind: "grab",
      origin: "",
      source: "prefetch",
      release: "",
    });
    expect(parseRequests(new URLSearchParams(`release=${"x".repeat(250)}`)).release).toHaveLength(
      200,
    );
    // The server refuses a control character with a 400 that would hide the whole log.
    expect(parseRequests(new URLSearchParams("release=a%09b%07c")).release).toBe("abc");
    const sp = writeRequests({ ...f, kind: "" }, new URLSearchParams("tab=x&kind=grab"));
    expect(sp.toString()).toBe("tab=x&indexer=2&source=prefetch");
  });
});

describe("request log page", () => {
  it("lists requests with where the answer came from, who asked and how long it took", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance()] },
      "GET /indexers/requests": page([
        request(4, {
          kind: "grab",
          query: null,
          title: "Some.Movie.2020.1080p.BluRay.x264-GRP",
          origin: "miss",
          ms: 1250,
          releases: 0,
        }),
        request(3, {
          kind: "rss",
          source: "prefetch",
          instance_id: null,
          instance_name: null,
          query: "t=movie&cat=2000&extended=1",
          origin: "miss",
        }),
        request(2, { origin: "error", error: "indexer_backing_off", releases: 0 }),
        request(1, { filtered: 5, extras: 2, arr_request_id: 77 }),
      ]),
    });
    renderRequests();
    const list = await screen.findByRole("list", { name: "Requests" });
    const rows = within(list)
      .getAllByRole("listitem")
      .filter((li) => li.parentElement === list) as HTMLElement[];
    expect(rows).toHaveLength(4);
    const [grab, prefetch, failed, hit] = rows as [
      HTMLElement,
      HTMLElement,
      HTMLElement,
      HTMLElement,
    ];
    expect(within(grab).getByText("Download")).toBeTruthy();
    expect(within(grab).getByText("From the indexer")).toBeTruthy();
    expect(within(grab).getByText("Some.Movie.2020.1080p.BluRay.x264-GRP")).toBeTruthy();
    expect(within(grab).getByText("1.3 s")).toBeTruthy();
    expect(within(grab).queryByText("Releases")).toBeNull();
    expect(within(grab).getByRole("link", { name: "Radarr" }).getAttribute("href")).toBe(
      "/instances/1",
    );
    expect(within(prefetch).getByText(/RSS prefetch/)).toBeTruthy();
    expect(within(prefetch).getByText("RSS poll")).toBeTruthy();
    expect(within(prefetch).queryByRole("link")).toBeNull();
    expect(within(failed).getByText("Failed")).toBeTruthy();
    expect(
      within(failed).getByText("The indexer was backing off after earlier failures."),
    ).toBeTruthy();
    expect(within(hit).getByText("From the cache")).toBeTruthy();
    expect(
      within(hit).getByText("Movie search · categories 2000, 2040 · IMDb 0133093 · TMDB 603"),
    ).toBeTruthy();
    expect(within(hit).getByText("12")).toBeTruthy();
    expect(within(hit).getByText("5")).toBeTruthy();
    expect(within(hit).getByText("2")).toBeTruthy();
    expect(
      within(hit)
        .getByRole("link", { name: "What Radarr got, release by release" })
        .getAttribute("href"),
    ).toBe("/indexers/requests/arr/77");
    expect(within(failed).queryByRole("link", { name: /release by release/ })).toBeNull();
  });

  it("says a manual search is not logged in detail", async () => {
    mockApi({
      "GET /indexers/requests": page([
        request(1, {
          source: "manual",
          instance_id: null,
          instance_name: null,
          query: null,
        }),
      ]),
    });
    renderRequests();
    const list = await screen.findByRole("list", { name: "Requests" });
    expect(within(list).getByText(/Manual search/)).toBeTruthy();
    expect(within(list).getByText("Search text not logged")).toBeTruthy();
  });

  it("finds the answers that brought a release by its title", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [] },
      "GET /instances": { status: 200, body: [] },
      "GET /indexers/requests": page([]),
    });
    renderRequests();
    await screen.findByText("No requests yet");
    fireEvent.change(screen.getByLabelText("Release title"), {
      target: { value: "  Dune.Part.Two " },
    });
    await waitFor(() => expect(currentLocation()).toBe("/indexers/requests?release=Dune.Part.Two"));
    await waitFor(() =>
      expect(
        api
          .find("GET", "/indexers/requests")
          .some((c) => c.url.searchParams.get("release") === "Dune.Part.Two"),
      ).toBe(true),
    );
  });

  it("keeps the filters in the URL and sends them", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ id: 2, name: "Tracker" })] },
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Films" })] },
      "GET /indexers/requests": page([]),
    });
    renderRequests("/indexers/requests?indexer=2&kind=grab&origin=nope");
    await screen.findByText("Nothing matches");
    const [call] = api.find("GET", "/indexers/requests");
    expect(call?.url.searchParams.get("indexer")).toBe("2");
    expect(call?.url.searchParams.get("kind")).toBe("grab");
    expect(call?.url.searchParams.has("origin")).toBe(false);
    await screen.findByRole("option", { name: "Films" });
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "3" } });
    await waitFor(() =>
      expect(currentLocation()).toBe("/indexers/requests?indexer=2&kind=grab&instance=3"),
    );
    fireEvent.change(screen.getByLabelText("Asked by"), { target: { value: "prefetch" } });
    await waitFor(() => expect(currentLocation()).toContain("source=prefetch"));
    await waitFor(() =>
      expect(
        api.find("GET", "/indexers/requests").some((c) => c.url.searchParams.get("source")),
      ).toBe(true),
    );
    const toolbar = screen.getByRole("toolbar", { name: "Filters" });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/requests"));
  });

  it("says so when nothing was logged yet", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [] },
      "GET /instances": { status: 200, body: [] },
      "GET /indexers/requests": page([]),
    });
    renderRequests();
    expect(await screen.findByText("No requests yet")).toBeTruthy();
  });

  it("loads older requests with the page's next_before", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [] },
      "GET /instances": { status: 200, body: [] },
      "GET /indexers/requests": (c) =>
        c.url.searchParams.get("before")
          ? page([request(1, { query: "t=movie&tmdbid=1" })])
          : page(
              Array.from({ length: PAGE }, (_, i) => request(500 - i)),
              401,
            ),
    });
    renderRequests();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(api.find("GET", "/indexers/requests")).toHaveLength(2));
    const second = api.find("GET", "/indexers/requests")[1];
    expect(second?.url.searchParams.get("before")).toBe("401");
    expect(second?.url.searchParams.get("limit")).toBe(String(PAGE));
    expect(await screen.findByText("Movie search · TMDB 1")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
  });

  it("does not poll a release search, which reads every release in the log", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const api = mockApi({
        "GET /indexers": { status: 200, body: [] },
        "GET /instances": { status: 200, body: [] },
        "GET /indexers/requests": page([request(1)]),
      });
      renderRequests("/indexers/requests?release=dune");
      await waitFor(() => expect(api.find("GET", "/indexers/requests")).toHaveLength(1));
      await act(() => vi.advanceTimersByTimeAsync(90_000));
      expect(api.find("GET", "/indexers/requests")).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("polls the newest requests, and holds still once older ones are loaded", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const api = mockApi({
        "GET /indexers": { status: 200, body: [] },
        "GET /instances": { status: 200, body: [] },
        "GET /indexers/requests": (c) =>
          c.url.searchParams.get("before")
            ? page([request(1)])
            : page(
                Array.from({ length: PAGE }, (_, i) => request(500 - i)),
                401,
              ),
      });
      renderRequests();
      const more = await screen.findByRole("button", { name: "Load more" });
      await act(() => vi.advanceTimersByTimeAsync(31_000));
      expect(api.find("GET", "/indexers/requests")).toHaveLength(2);
      fireEvent.click(more);
      await waitFor(() => expect(api.find("GET", "/indexers/requests")).toHaveLength(3));
      // Polled, both pages would be asked again: 3,000 rows every 30 s for a reader looking back.
      await act(() => vi.advanceTimersByTimeAsync(90_000));
      expect(api.find("GET", "/indexers/requests")).toHaveLength(3);
    } finally {
      vi.useRealTimers();
    }
  });
});
