import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { Link } from "react-router";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { LibraryPage } from "./LibraryPage";
import { TitlePage } from "./TitlePage";
import {
  progress,
  readFilters,
  type LibraryDetail,
  type LibraryEntry,
  type LibraryEpisode,
  type LibraryFile,
} from "./model";

const entry = (over: Partial<LibraryEntry> = {}): LibraryEntry => ({
  id: 1,
  instance_id: 1,
  instance_name: "Radarr",
  media: "movie",
  arr_id: 10,
  title: "Arrival",
  year: 2016,
  monitored: true,
  status: "released",
  genres: ["Drama"],
  quality_profile_id: 1,
  size_on_disk: 8_000_000_000,
  file_count: 1,
  wanted_count: 1,
  rating: 7.9,
  released_at: 1_478_736_000,
  added_at: 1_700_000_000,
  images: { poster: "638" },
  ...over,
});

const FACETS = {
  total: 2,
  movies: 1,
  series: 1,
  monitored: 2,
  missing: 1,
  instances: [
    { id: 1, name: "Radarr", kind: "radarr", count: 1 },
    { id: 2, name: "Sonarr", kind: "sonarr", count: 1 },
  ],
  statuses: [
    { value: "released", count: 1 },
    { value: "continuing", count: 1 },
  ],
  genres: [{ value: "Drama", count: 2 }],
  profiles: [],
};

const SHOW = entry({
  id: 2,
  instance_id: 2,
  instance_name: "Sonarr",
  media: "series",
  title: "The Show",
  year: 2019,
  status: "continuing",
  file_count: 1,
  wanted_count: 3,
  images: { poster: "0", fanart: "5" },
});

const renderGrid = (path = "/library") => renderPage(<LibraryPage />, { path, route: "/library" });

describe("library grid", () => {
  it("shows a card per title with its cover and how much is on disk", async () => {
    mockApi({
      "GET /library": { status: 200, body: { items: [entry(), SHOW], total: 2, offset: 0 } },
      "GET /library/facets": { status: 200, body: FACETS },
    });
    renderGrid();
    const arrival = await screen.findByRole("link", { name: "Arrival (2016), 1 of 1 on disk" });
    expect(arrival.getAttribute("href")).toBe("/library/1");
    const img = arrival.querySelector("img");
    expect(img?.getAttribute("src")).toBe("api/v1/library/1/images/poster?v=638");
    expect(img?.getAttribute("loading")).toBe("lazy");
    expect(screen.getByRole("link", { name: "The Show (2019), 1 of 3 on disk" })).toBeTruthy();
    expect(screen.getByText("2 titles")).toBeTruthy();
    expect(await screen.findByText(/1 movie and 1 series across 2 instances/)).toBeTruthy();
  });

  it("keeps filters in the address and asks the server for them", async () => {
    const api = mockApi({
      "GET /library": { status: 200, body: { items: [SHOW], total: 1, offset: 0 } },
      "GET /library/facets": { status: 200, body: FACETS },
    });
    renderGrid("/library?files=missing");
    await screen.findByRole("link", { name: /The Show/ });
    expect(api.calls.at(-1)?.url.searchParams.get("files")).toBe("missing");
    fireEvent.change(screen.getByRole("combobox", { name: "Type" }), {
      target: { value: "series" },
    });
    await waitFor(() => expect(currentLocation()).toBe("/library?files=missing&media=series"));
    await waitFor(() =>
      expect(api.calls.some((c) => c.url.searchParams.get("media") === "series")).toBe(true),
    );
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/library"));
  });

  it("filters by quality profile once an instance is chosen", async () => {
    const api = mockApi({
      "GET /library": { status: 200, body: { items: [entry()], total: 1, offset: 0 } },
      "GET /library/facets": {
        status: 200,
        body: {
          ...FACETS,
          profiles: [
            { instance_id: 1, id: 4, name: "HD-1080p", count: 1 },
            { instance_id: 2, id: 6, name: "Any", count: 1 },
          ],
        },
      },
    });
    renderGrid();
    await screen.findByRole("link", { name: /Arrival/ });
    expect(screen.queryByRole("combobox", { name: "Quality profile" })).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "Instance" }), {
      target: { value: "1" },
    });
    const select = await screen.findByRole("combobox", { name: "Quality profile" });
    // Only the chosen instance's profiles.
    expect(
      within(select)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["Any quality profile", "HD-1080p (1)"]);
    fireEvent.change(select, { target: { value: "4" } });
    await waitFor(() => expect(currentLocation()).toBe("/library?instance=1&profile=4"));
    await waitFor(() => expect(api.calls.at(-1)?.url.searchParams.get("profile")).toBe("4"));
    // Another instance drops the profile, which belongs to the first.
    fireEvent.change(screen.getByRole("combobox", { name: "Instance" }), {
      target: { value: "2" },
    });
    await waitFor(() => expect(currentLocation()).toBe("/library?instance=2"));
  });

  it("marks a filter as active, but not the default sort", async () => {
    mockApi({
      "GET /library": { status: 200, body: { items: [SHOW], total: 1, offset: 0 } },
      "GET /library/facets": { status: 200, body: FACETS },
    });
    renderGrid("/library?files=missing");
    await screen.findByRole("link", { name: /The Show/ });
    expect(screen.getByRole("combobox", { name: "Files" }).className).toMatch(/activeFilter/);
    expect(screen.getByRole("combobox", { name: "Type" }).className).not.toMatch(/activeFilter/);
    expect(screen.getByRole("combobox", { name: "Sort" }).className).not.toMatch(/activeFilter/);
  });

  it("says when nothing matches", async () => {
    mockApi({
      "GET /library": { status: 200, body: { items: [], total: 0, offset: 0 } },
      "GET /library/facets": { status: 200, body: FACETS },
    });
    renderGrid("/library?q=zzz");
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    // The way out sits beside the words, as well as in the toolbar.
    expect(screen.getAllByRole("button", { name: "Clear filters" })).toHaveLength(2);
  });

  it("offers to add an instance when there is nothing to sync from", async () => {
    mockApi({
      "GET /library": { status: 200, body: { items: [], total: 0, offset: 0 } },
      "GET /library/facets": { status: 200, body: { ...FACETS, instances: [] } },
      "GET /instances": { status: 200, body: [] },
    });
    renderGrid();
    const add = await screen.findByRole("link", { name: "Add an instance" });
    expect(add.getAttribute("href")).toBe("/instances?add=1");
    expect(screen.queryByText("The library is empty")).toBeNull();
  });

  it("asks once for a next page that failed, and offers it again by hand", async () => {
    const api = mockApi({
      "GET /library/facets": { status: 200, body: FACETS },
      "GET /library": (c) =>
        c.url.searchParams.get("offset") === "0"
          ? { status: 200, body: { items: [SHOW], total: 200, offset: 0 } }
          : { status: 500, body: { error: { code: "internal", message: "no" } } },
    });
    renderGrid();
    expect(await screen.findByRole("button", { name: "Load more" })).toBeTruthy();
    const asked = api
      .find("GET", "/library")
      .filter((c) => c.url.searchParams.get("offset") !== "0");
    expect(asked).toHaveLength(1);
    await act(() => new Promise((r) => setTimeout(r, 100)));
    expect(
      api.find("GET", "/library").filter((c) => c.url.searchParams.get("offset") !== "0"),
    ).toHaveLength(1);
  });

  it("shows a title once when a sync shifted it into the next page", async () => {
    mockApi({
      "GET /library/facets": { status: 200, body: FACETS },
      "GET /library": (c) =>
        c.url.searchParams.get("offset") === "0"
          ? { status: 200, body: { items: [entry(), SHOW], total: 3, offset: 0 } }
          : {
              status: 200,
              body: { items: [SHOW, entry({ id: 3, title: "Third" })], total: 3, offset: 2 },
            },
    });
    renderGrid();
    // The grid asks for the next page by itself once its end is in view.
    expect(await screen.findByRole("link", { name: /^Third/ })).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /^The Show/ })).toHaveLength(1);
  });

  it("says when the filter choices could not be loaded", async () => {
    mockApi({
      "GET /library": { status: 200, body: { items: [SHOW], total: 1, offset: 0 } },
      "GET /library/facets": { status: 500, body: apiError("internal", "Facets failed.") },
    });
    renderGrid("/library");
    expect(await screen.findByText("Facets failed.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

const now = Math.floor(Date.now() / 1000);

const detail = (over: Partial<LibraryDetail> = {}): LibraryDetail => ({
  ...SHOW,
  instance_kind: "sonarr",
  overview: "A show about things.",
  original_title: null,
  original_language: "English",
  runtime: 50,
  certification: "TV-MA",
  studio: "HBO",
  series_type: "standard",
  path: "/tv/The Show",
  imdb_id: "tt0903747",
  tmdb_id: 1396,
  tvdb_id: 81189,
  collection: null,
  youtube_trailer_id: null,
  website: null,
  in_cinemas: null,
  digital_release: null,
  physical_release: null,
  first_aired: 1_546_300_800,
  last_aired: null,
  next_airing: null,
  ratings: [{ source: "sonarr", value: 8.4, votes: 10 }],
  alternate_titles: ["Die Show"],
  quality_profile: { id: 1, name: "HD-1080p" },
  tags: [{ id: 3, name: "anime" }],
  seasons: [
    {
      number: 1,
      monitored: true,
      episode_count: 3,
      file_count: 1,
      total_episode_count: 3,
      size_on_disk: 500,
    },
  ],
  episodes: [
    {
      item_id: 11,
      arr_id: 101,
      season: 1,
      episode: 1,
      title: "Pilot",
      air_date: 1_546_300_800,
      monitored: true,
      file_id: 501,
      quality: "Bluray-1080p",
      status: "ok",
    },
    {
      item_id: 12,
      arr_id: 102,
      season: 1,
      episode: 2,
      title: "Second",
      air_date: 1_546_905_600,
      monitored: true,
      file_id: null,
      quality: null,
      status: "missing",
    },
  ],
  files: [
    {
      id: 501,
      season: 1,
      relative_path: "Season 01/The Show - S01E01.mkv",
      size: 1_073_741_824,
      quality: "Bluray-1080p",
      resolution: 1080,
      languages: ["English"],
      audio_languages: "eng",
      subtitles: "eng/ger",
      video_codec: "x265",
      video_dynamic_range: "HDR10",
      video_bit_depth: 10,
      audio_codec: "EAC3",
      audio_channels: 5.1,
      media_resolution: "1920x1080",
      run_time: "52:10",
      release_group: "GRP",
      scene_name: null,
      edition: null,
      date_added: 1_700_000_000,
      custom_format_score: 100,
      cutoff_not_met: false,
    },
  ],
  item_id: null,
  item_status: null,
  targets: [{ id: 4, name: "German household" }],
  arr_url: "http://sonarr.lan/series/the-show",
  fresh_at: now,
  ...over,
});

const renderTitle = (id = 2) =>
  renderPage(<TitlePage />, { path: `/library/${id}`, route: "/library/:id" });

describe("title page", () => {
  it("shows a series' seasons, episodes and their files", async () => {
    const api = mockApi({ "GET /library/2": { status: 200, body: detail() } });
    renderTitle();
    expect(await screen.findByRole("heading", { level: 1, name: "The Show" })).toBeTruthy();
    expect(screen.getByText("A show about things.")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open in Sonarr" }).getAttribute("href")).toBe(
      "http://sonarr.lan/series/the-show",
    );
    expect(screen.getByRole("link", { name: "Drama" }).getAttribute("href")).toBe(
      "/library?genre=Drama",
    );
    const details = screen.getByRole("region", { name: "Details" });
    expect(within(details).getByText("HD-1080p")).toBeTruthy();
    expect(within(details).getByRole("link", { name: "TheTVDB" }).getAttribute("href")).toContain(
      "81189",
    );

    const season = screen.getByText("Season 1").closest("details") as HTMLDetailsElement;
    expect(season.open).toBe(true);
    expect(within(season).getAllByText("Missing").length).toBeGreaterThan(0);
    // As the bar and the title above count it: what is wanted, not every episode listed.
    expect(within(season).getByText(/^1 of 3 on disk/)).toBeTruthy();
    expect(
      within(season)
        .getByRole("link", { name: "Meets target, open in Findings" })
        .getAttribute("href"),
    ).toBe("/findings?item=11");
    fireEvent.click(within(season).getByRole("button", { name: "Pilot" }));
    expect(within(season).getByText("x265 · 1920x1080 · HDR10 · 10-bit")).toBeTruthy();
    expect(within(season).getByText("EAC3 · 5.1 · eng")).toBeTruthy();
    // Fresh: nothing is read again from Sonarr.
    expect(api.calls.some((c) => c.method === "POST")).toBe(false);
  });

  it("hunts a series or one season, and leads to the search and the target", async () => {
    const api = mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "POST /items/group-hunt": { status: 200, body: { items: 1, searches: 1, queued: 0 } },
    });
    renderTitle();
    await screen.findByRole("button", { name: "Hunt this series of The Show" });
    expect(screen.getByRole("link", { name: "Search releases" }).getAttribute("href")).toBe(
      "/indexers/search?q=The+Show&kind=tv",
    );
    const details = screen.getByRole("region", { name: "Details" });
    expect(
      within(details).getByRole("link", { name: "German household" }).getAttribute("href"),
    ).toBe("/targets/4");
    expect(
      within(details)
        .getByRole("link", { name: "Change which target applies" })
        .getAttribute("href"),
    ).toBe("/instances/2?tab=assignments");
    fireEvent.click(screen.getByRole("button", { name: "Hunt season 1 of The Show" }));
    const dialog = await screen.findByRole("alertdialog");
    await within(dialog).findByText(/1 episode of season 1 need/);
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt" }));
    await waitFor(() =>
      expect(api.find("POST", "/items/group-hunt").at(-1)?.body).toEqual({
        instance_id: 2,
        series_arr_id: 10,
        season: 1,
        dry_run: false,
      }),
    );
  });

  it("offers no hunt when nothing of the title needs a fix", async () => {
    const d = detail();
    mockApi({
      "GET /library/2": { status: 200, body: { ...d, episodes: d.episodes.slice(0, 1) } },
    });
    renderTitle();
    await screen.findByRole("link", { name: "Search releases" });
    expect(screen.queryByRole("button", { name: /^Hunt/ })).toBeNull();
  });

  it("hunts a movie below its target", async () => {
    const api = mockApi({
      "GET /library/1": {
        status: 200,
        body: detail({
          ...entry(),
          instance_kind: "radarr",
          episodes: [],
          seasons: [],
          item_id: 77,
          item_status: "violation",
        }),
      },
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    renderTitle(1);
    fireEvent.click(await screen.findByRole("button", { name: "Hunt now" }));
    await screen.findByText("Hunt queued. It still obeys the search limits.");
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({ action: "hunt", item_ids: [77] });
    expect(screen.getByRole("link", { name: "Search releases" }).getAttribute("href")).toBe(
      "/indexers/search?q=Arrival+2016&kind=movie",
    );
  });

  it("points out the episode that differs from its season, also while the season is closed", async () => {
    const base = detail();
    const season = (number: number) =>
      [1, 2, 3, 4].map((n) => ({
        ...(base.episodes[0] as LibraryEpisode),
        item_id: number * 100 + n,
        arr_id: number * 100 + n,
        season: number,
        episode: n,
        title: `S${number} part ${n}`,
        file_id: number * 100 + n,
      }));
    const episodes = [...season(2), ...season(1), ...season(0)];
    mockApi({
      "GET /library/2": {
        status: 200,
        body: detail({
          episodes,
          // The fourth file of every season, the specials' too, is of another quality.
          files: episodes.map((e) => ({
            ...(base.files[0] as LibraryFile),
            id: e.file_id,
            season: e.season,
            quality: e.episode === 4 ? "HDTV-720p" : "Bluray-1080p",
          })),
        }),
      },
    });
    renderTitle();
    const open = (await screen.findByText("Season 2")).closest("details") as HTMLElement;
    expect(within(open).getByText("1 episode differs")).toBeTruthy();
    const row = within(open).getByRole("button", { name: "S2 part 4" }).closest("tr");
    const text = "Differs from the season: quality HDTV-720p instead of Bluray-1080p";
    expect(row?.nextElementSibling?.textContent).toBe(text);
    expect(within(open).getAllByText(/^Differs from/)).toHaveLength(1);
    const closed = screen.getByText("Season 1").closest("details") as HTMLDetailsElement;
    expect(closed.open).toBe(false);
    expect(within(closed).getByText("1 episode differs")).toBeTruthy();
    const specials = screen.getByText("Specials").closest("details") as HTMLElement;
    expect(within(specials).queryByText("1 episode differs")).toBeNull();
  });

  it("builds a closed season's rows only once it is opened", async () => {
    const d = detail();
    const newer = { ...d.episodes[0], arr_id: 901, season: 2, episode: 1, title: "Return" };
    mockApi({
      "GET /library/2": { status: 200, body: { ...d, episodes: [newer, ...d.episodes] } },
    });
    renderTitle();
    const closed = (await screen.findByText("Season 1")).closest("details") as HTMLDetailsElement;
    expect(closed.open).toBe(false);
    expect(within(closed).queryByRole("table")).toBeNull();
    closed.open = true;
    fireEvent(closed, new Event("toggle"));
    expect(await within(closed).findByRole("table")).toBeTruthy();
  });

  it("reads an old page again from the *arr once", async () => {
    const api = mockApi({
      "GET /library/2": { status: 200, body: detail({ fresh_at: now - 3600 }) },
      "POST /library/2/refresh": { status: 202 },
    });
    renderTitle();
    await screen.findByRole("heading", { level: 1, name: "The Show" });
    await waitFor(() => expect(api.calls.filter((c) => c.method === "POST")).toHaveLength(1));
    expect(api.calls.find((c) => c.method === "POST")?.path).toBe("/library/2/refresh");
  });

  it("starts over on another title, whose old page is read again too", async () => {
    const api = mockApi({
      "GET /library/2": { status: 200, body: detail({ fresh_at: now - 3600 }) },
      "POST /library/2/refresh": {
        status: 409,
        body: apiError("instance_paused", "The instance is paused."),
      },
      "GET /library/3": {
        status: 200,
        body: detail({ id: 3, title: "Other", fresh_at: now - 3600 }),
      },
      "POST /library/3/refresh": { status: 202 },
    });
    renderPage(
      <>
        <Link to="/library/3">Next title</Link>
        <TitlePage />
      </>,
      { path: "/library/2", route: "/library/:id" },
    );
    await screen.findByRole("heading", { level: 1, name: "The Show" });
    await waitFor(() => expect(api.find("POST", "/library/2/refresh")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await screen.findByText("The instance is paused.");
    fireEvent.click(screen.getByRole("link", { name: "Next title" }));
    await screen.findByRole("heading", { level: 1, name: "Other" });
    await waitFor(() => expect(api.find("POST", "/library/3/refresh")).toHaveLength(1));
    expect(screen.queryByText("The instance is paused.")).toBeNull();
  });

  it("shows a movie's file and links its finding", async () => {
    mockApi({
      "GET /library/1": {
        status: 200,
        body: detail({
          ...entry(),
          instance_kind: "radarr",
          episodes: [],
          seasons: [],
          item_id: 7,
          item_status: "violation",
          arr_url: null,
        }),
      },
    });
    renderTitle(1);
    const file = await screen.findByRole("region", { name: "File" });
    expect(within(file).getByText("Season 01/The Show - S01E01.mkv")).toBeTruthy();
    expect(within(file).getByText("Below target")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Open in/ })).toBeNull();
  });

  it("says when a title does not exist", async () => {
    mockApi({
      "GET /library/9": {
        status: 404,
        body: { error: { code: "not_found", message: "Not found." } },
      },
    });
    renderTitle(9);
    expect(await screen.findByRole("heading", { level: 1, name: "Title not found" })).toBeTruthy();
    expect(screen.getByText("No title has this address")).toBeTruthy();
    expect(screen.getByRole("link", { name: "All titles" }).getAttribute("href")).toBe("/library");
  });

  it("does not call a title missing when it just could not be loaded", async () => {
    mockApi({
      "GET /library/2": { status: 500, body: { error: { code: "internal", message: "Failed." } } },
    });
    renderTitle();
    expect(await screen.findByRole("heading", { level: 1, name: "Library title" })).toBeTruthy();
    expect(screen.getByText("Could not load this title")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

describe("library model", () => {
  it("drops filter values it does not know", () => {
    const f = readFilters(
      new URLSearchParams("media=episode&files=x&instance=-3&sort=evil&status=released&q=a"),
    );
    expect(f).toMatchObject({
      media: "",
      files: "",
      instance: null,
      sort: "title",
      status: "released",
      q: "a",
    });
  });

  it("drops what the server refuses from a pasted address instead of failing the grid", () => {
    // The server answers 400 to a control character in q and to a comma in genre.
    const f = readFilters(new URLSearchParams("q=Ma%07tr%09ix&genre=Action,Drama"));
    expect(f.q).toBe("Matrix");
    expect(f.genre).toBe("ActionDrama");
  });

  it("colours progress by how much of what is wanted is on disk", () => {
    expect(progress({ file_count: 3, wanted_count: 3, monitored: true }).tone).toBe("ok");
    expect(progress({ file_count: 1, wanted_count: 3, monitored: true }).tone).toBe("warn");
    expect(progress({ file_count: 0, wanted_count: 3, monitored: true }).tone).toBe("danger");
    expect(progress({ file_count: 0, wanted_count: 0, monitored: false }).text).toBe(
      "Nothing wanted yet",
    );
  });
});

describe("dubs", () => {
  const report = (state: string) => ({
    mode: "on",
    search_days: 3,
    retry_after: 5_184_000,
    scopes: [
      {
        season: -1,
        search_days: 0,
        last_search_at: null,
        languages: [
          { lang: "deu", name: "German", state: "unknown", release: null, seen_at: null },
        ],
      },
      {
        season: 2,
        search_days: 3,
        last_search_at: now,
        languages: [{ lang: "deu", name: "German", state, release: null, seen_at: null }],
      },
    ],
  });

  it("shows what is known per season and sends a person's say", async () => {
    const api = mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "GET /library/2/dubs": { status: 200, body: report("none_found") },
      "PUT /library/2/dubs": { status: 200, body: report("marked_available") },
    });
    renderTitle();
    const panel = await screen.findByRole("region", { name: "Audio languages" });
    expect(within(panel).getByText("None found")).toBeTruthy();
    expect(within(panel).getByText(/Searched on 3 days/)).toBeTruthy();
    const select = within(panel).getByRole("combobox", { name: "German, Season 2" });
    fireEvent.change(select, { target: { value: "yes" } });
    await waitFor(() => expect(api.find("PUT", "/library/2/dubs")).toHaveLength(1));
    expect(api.find("PUT", "/library/2/dubs")[0]?.body).toEqual({
      season: 2,
      lang: "deu",
      available: true,
    });
    expect(await within(panel).findByText("Marked as available")).toBeTruthy();
  });

  it("calls season 0 Specials, as the episode list does", async () => {
    const scope = report("unknown").scopes[1];
    mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "GET /library/2/dubs": {
        status: 200,
        body: { ...report("unknown"), scopes: [{ ...scope, season: 0 }] },
      },
    });
    renderTitle();
    const panel = await screen.findByRole("region", { name: "Audio languages" });
    expect(within(panel).getByRole("rowheader", { name: "Specials" })).toBeTruthy();
  });

  it("says when what is known could not be loaded, and asks again on request", async () => {
    let up = false;
    mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "GET /library/2/dubs": () =>
        up
          ? { status: 200, body: report("seen") }
          : { status: 400, body: apiError("invalid", "No languages.") },
    });
    renderTitle();
    await screen.findByText("No languages.");
    up = true;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Release seen")).toBeTruthy();
  });

  it("stays away from a title without any", async () => {
    const api = mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "GET /library/2/dubs": { status: 404, body: apiError("not_found", "Not found.") },
    });
    renderTitle();
    await screen.findByRole("heading", { level: 1, name: "The Show" });
    await waitFor(() => expect(api.find("GET", "/library/2/dubs")).toHaveLength(1));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("stays away when the instance does not use it", async () => {
    mockApi({
      "GET /library/2": { status: 200, body: detail() },
      "GET /library/2/dubs": { status: 200, body: { ...report("unknown"), mode: "off" } },
    });
    renderTitle();
    expect(await screen.findByRole("heading", { level: 1, name: "The Show" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Audio languages" })).toBeNull();
  });
});
