import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useNavigate } from "react-router";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { AddTitlePage } from "./AddTitlePage";
import { releasesLink, type LookupTitle } from "./queries";

const MATRIX: LookupTitle = {
  kind: "movie",
  title: "The Matrix",
  year: 1999,
  overview: "A hacker learns what the world is.",
  tmdb_id: 603,
  tvdb_id: null,
  imdb_id: "tt0133093",
  runtime: 136,
  status: "released",
  studio: "Warner Bros.",
  genres: ["Action", "Science Fiction"],
  seasons: null,
  rating: 8.2,
  poster: "https://image.tmdb.org/t/p/w342/Matrix.jpg",
  instances: [{ instance_id: 1, name: "Radarr", arr_id: null, library_id: null }],
};

const SHOW: LookupTitle = {
  ...MATRIX,
  kind: "series",
  title: "Matrix: The Series",
  tmdb_id: null,
  tvdb_id: 81189,
  seasons: 2,
  poster: null,
  instances: [{ instance_id: 2, name: "Sonarr", arr_id: 5, library_id: 9 }],
};

const OPTIONS = {
  root_folders: ["/movies", "/movies/anime"],
  quality_profiles: [
    { id: 4, name: "HD-1080p" },
    { id: 1, name: "Any" },
  ],
  tags: [],
};

function server(results: LookupTitle[], extra: Parameters<typeof mockApi>[0] = {}) {
  return mockApi({
    "GET /instances": {
      status: 200,
      body: [instance(), instance({ id: 2, kind: "sonarr", name: "Sonarr" })],
    },
    "GET /lookup": { status: 200, body: { results, problems: [], asked: 2 } },
    "GET /discovery/radarr/{id}/options": { status: 200, body: OPTIONS },
    ...extra,
  });
}

const open = (path = "/add") => renderPage(<AddTitlePage />, { path, route: "/add" });

function Back() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Back</button>;
}

describe("Add a title", () => {
  it("builds the manual search for a title from its id", () => {
    expect(releasesLink(MATRIX)).toBe(
      `/indexers/search?q=${encodeURIComponent("The Matrix {TmdbId:603}").replaceAll("%20", "+")}&kind=movie`,
    );
    const link = new URLSearchParams(releasesLink(SHOW).split("?")[1]);
    expect(link.get("q")).toBe("Matrix: The Series {TvdbId:81189}");
    expect(link.get("kind")).toBe("tv");
  });

  it("asks nothing until a title is searched for, then shows posters and facts", async () => {
    const api = server([MATRIX, SHOW]);
    open();
    await screen.findByRole("search", { name: "Find a title" });
    expect(api.find("GET", "/lookup")).toHaveLength(0);
    fireEvent.change(screen.getByRole("searchbox", { name: "Title" }), {
      target: { value: "matrix" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Look for" }), {
      target: { value: "movie" },
    });
    fireEvent.submit(screen.getByRole("search", { name: "Find a title" }));
    const list = await screen.findByRole("list", { name: "Titles" });
    expect(currentLocation()).toBe("/add?q=matrix&kind=movie");
    expect(api.find("GET", "/lookup")[0]?.url.searchParams.get("kind")).toBe("movie");
    const film = within(list).getByRole("listitem", { name: "The Matrix" });
    expect(
      within(film).getByText(/1999 · Movie · 136 min · Warner Bros\. · released · ★ 8\.2/),
    ).toBeTruthy();
    expect(film.querySelector("img")?.getAttribute("src")).toBe(
      "api/v1/lookup/cover?u=https%3A%2F%2Fimage.tmdb.org%2Ft%2Fp%2Fw342%2FMatrix.jpg",
    );
    // A title the instance has: where it is and what can be done with it, not an Add.
    const show = within(list).getByRole("listitem", { name: "Matrix: The Series" });
    expect(within(show).getByText("In Sonarr")).toBeTruthy();
    expect(within(show).queryByRole("button", { name: "Add…" })).toBeNull();
    expect(within(show).getByRole("link", { name: "Open" }).getAttribute("href")).toBe(
      "/library/9",
    );
    expect(within(show).getByRole("link", { name: "Find releases" }).getAttribute("href")).toMatch(
      /^\/indexers\/search\?q=Matrix%3A\+The\+Series\+%7BTvdbId%3A81189%7D&kind=tv$/,
    );
  });

  it("names the search shown again after Back", async () => {
    server([MATRIX]);
    renderPage(
      <>
        <Back />
        <AddTitlePage />
      </>,
      { path: "/add?q=matrix&kind=movie", route: "/add" },
    );
    const box = await screen.findByRole<HTMLInputElement>("searchbox", { name: "Title" });
    const kind = screen.getByRole<HTMLSelectElement>("combobox", { name: "Look for" });
    fireEvent.change(box, { target: { value: "dark" } });
    fireEvent.change(kind, { target: { value: "series" } });
    fireEvent.submit(screen.getByRole("search", { name: "Find a title" }));
    await waitFor(() => expect(currentLocation()).toBe("/add?q=dark&kind=series"));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() => expect(currentLocation()).toBe("/add?q=matrix&kind=movie"));
    expect([box.value, kind.value]).toEqual(["matrix", "movie"]);
  });

  it("says that an instance has no folder or profile, instead of loading for ever", async () => {
    server([MATRIX], {
      "GET /discovery/radarr/{id}/options": {
        status: 200,
        body: { root_folders: [], quality_profiles: [], tags: [] },
      },
    });
    open("/add?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: "Add…" }));
    const dialog = await screen.findByRole("dialog", { name: "Add The Matrix" });
    for (const list of ["Root folder", "Quality profile"]) {
      await waitFor(() =>
        expect(within(dialog).getByLabelText(list).textContent).toBe("None there yet"),
      );
    }
  });

  it("adds a film to the chosen folder and profile and starts the search", async () => {
    const api = server([MATRIX], {
      "POST /lookup/add": { status: 200, body: { arr_id: 77, added: true, library_id: null } },
    });
    open("/add?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: "Add…" }));
    const dialog = await screen.findByRole("dialog", { name: "Add The Matrix" });
    await waitFor(() =>
      expect((within(dialog).getByLabelText("Root folder") as HTMLSelectElement).value).toBe(
        "/movies",
      ),
    );
    fireEvent.change(within(dialog).getByLabelText("Root folder"), {
      target: { value: "/movies/anime" },
    });
    fireEvent.change(within(dialog).getByLabelText("Quality profile"), { target: { value: "1" } });
    fireEvent.change(within(dialog).getByLabelText("Available when"), {
      target: { value: "inCinemas" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add and search" }));
    await within(dialog).findByText(/was added to Radarr\. It searches for releases now\./);
    expect(api.find("POST", "/lookup/add")[0]?.body).toEqual({
      instance_id: 1,
      tmdb_id: 603,
      root_folder: "/movies/anime",
      quality_profile_id: 1,
      search_on_add: true,
      minimum_availability: "inCinemas",
    });
    expect(within(dialog).getByRole("link", { name: "Find releases yourself" })).toBeTruthy();
  });

  it("adds without a search when asked not to", async () => {
    const api = server([MATRIX], {
      "POST /lookup/add": { status: 200, body: { arr_id: 77, added: true, library_id: 4 } },
    });
    open("/add?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: "Add…" }));
    const dialog = await screen.findByRole("dialog", { name: "Add The Matrix" });
    await waitFor(() =>
      expect((within(dialog).getByLabelText("Root folder") as HTMLSelectElement).value).toBe(
        "/movies",
      ),
    );
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /Search for it right away/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(await within(dialog).findByRole("link", { name: "Open in the library" })).toBeTruthy();
    expect(api.find("POST", "/lookup/add")[0]?.body).toMatchObject({ search_on_add: false });
  });

  it("starts a search in an instance that has the title", async () => {
    const api = server([SHOW], { "POST /lookup/search": { status: 204 } });
    open("/add?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: "Search now" }));
    await screen.findByText(/The search has started/);
    expect(api.find("POST", "/lookup/search")[0]?.body).toEqual({ instance_id: 2, arr_id: 5 });
  });

  it("shows why an add failed and keeps the dialog", async () => {
    server([MATRIX], {
      "POST /lookup/add": {
        status: 502,
        body: apiError("arr_rejected", "The instance refused to add this title."),
      },
    });
    open("/add?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: "Add…" }));
    const dialog = await screen.findByRole("dialog", { name: "Add The Matrix" });
    await waitFor(() =>
      expect((within(dialog).getByLabelText("Root folder") as HTMLSelectElement).value).toBe(
        "/movies",
      ),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Add and search" }));
    expect(await within(dialog).findByRole("alert")).toBeTruthy();
    expect(within(dialog).getByText(/The instance refused to add this title/)).toBeTruthy();
  });

  it("names an instance that did not answer and says when nothing was found", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /lookup": {
        status: 200,
        body: {
          results: [],
          problems: [{ instance_id: 1, name: "Radarr", code: "instance_unreachable" }],
          asked: 1,
        },
      },
    });
    open("/add?q=zzzz");
    expect(await screen.findByText(/Radarr did not answer/)).toBeTruthy();
    expect(screen.getByText(/Nothing found for/)).toBeTruthy();
  });

  it("offers to connect an instance when none is", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    open();
    expect(await screen.findByText("No Radarr or Sonarr is connected")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Connect one" }).getAttribute("href")).toBe(
      "/instances",
    );
  });
});
