import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { FilmSeriesPage } from "./FilmSeriesPage";

const part = (tmdb: number, title: string, over = {}) => {
  const { arr_id = null, library_id = null, ...rest } = over as Record<string, unknown>;
  return {
    film: {
      kind: "movie",
      title,
      year: 1999,
      overview: null,
      tmdb_id: tmdb,
      tvdb_id: null,
      imdb_id: null,
      runtime: 136,
      status: "released",
      studio: null,
      genres: [],
      seasons: null,
      rating: null,
      poster: null,
      instances: [
        { instance_id: 1, name: "Radarr", arr_id, library_id },
        { instance_id: 2, name: "Radarr 4K", arr_id: null, library_id: null },
      ],
    },
    out: true,
    owned: arr_id !== null,
    has_file: arr_id !== null,
    ...rest,
  };
};
const MATRIX = {
  tmdb_id: 2344,
  title: "The Matrix Collection",
  owned: 1,
  missing: 1,
  parts: [part(603, "The Matrix", { arr_id: 5, library_id: 9 }), part(604, "The Matrix Reloaded")],
  presets: [
    {
      instance_id: 1,
      root_folder: "/movies/scifi/",
      quality_profile_id: 6,
      minimum_availability: "inCinemas",
      tags: ["german"],
      monitored: false,
    },
  ],
};

function server(collections: unknown[], over = {}, extra = {}) {
  return mockApi({
    "GET /collections": {
      status: 200,
      body: {
        total: collections.length,
        missing: collections.length,
        collections,
        next_offset: null,
        problems: [],
        asked: 2,
        ...over,
      },
    },
    "GET /instances": {
      status: 200,
      body: [instance(), instance({ id: 3, name: "Sonarr", kind: "sonarr" })],
    },
    "GET /discovery/radarr/{id}/options": {
      status: 200,
      body: {
        root_folders: ["/movies", "/movies/scifi"],
        quality_profiles: [
          { id: 1, name: "Any" },
          { id: 6, name: "HD" },
        ],
        tags: [],
      },
    },
    ...extra,
  });
}

const open = (search = "") =>
  renderPage(<FilmSeriesPage />, { path: `/film-series${search}`, route: "/film-series" });

describe("Film series", () => {
  it("shows what is there and adds a missing part the way the others were added", async () => {
    const api = server(
      [MATRIX],
      {},
      {
        "POST /lookup/add": { status: 200, body: { arr_id: 77, added: true, library_id: null } },
      },
    );
    open();
    const card = await screen.findByRole("region", { name: "The Matrix Collection" });
    expect(within(card).getByText("1 of 2 films in the library.")).toBeTruthy();
    expect(within(card).getByRole("link", { name: "The Matrix" }).getAttribute("href")).toBe(
      "/library/9",
    );
    expect(within(card).getAllByRole("button")).toHaveLength(1);
    fireEvent.click(within(card).getByRole("button", { name: "Add The Matrix Reloaded…" }));
    const dialog = await screen.findByRole("dialog", { name: "Add The Matrix Reloaded" });
    await waitFor(() =>
      expect((within(dialog).getByLabelText("Root folder") as HTMLSelectElement).value).toBe(
        "/movies/scifi",
      ),
    );
    expect(within(dialog).getByText(/german/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Add and search" }));
    await within(dialog).findByText(/was added to Radarr\./);
    expect(api.find("POST", "/lookup/add")[0]?.body).toEqual({
      instance_id: 1,
      tmdb_id: 604,
      root_folder: "/movies/scifi",
      quality_profile_id: 6,
      minimum_availability: "inCinemas",
      tags: ["german"],
      search_on_add: true,
    });
  });

  it("offers only Radarrs as a filter and asks for films not out yet when told to", async () => {
    const api = server([MATRIX]);
    open();
    const select = await screen.findByLabelText("Instance");
    await within(select).findByRole("option", { name: "Radarr" });
    expect(within(select).queryByRole("option", { name: "Sonarr" })).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "Include films not out yet" }));
    expect(currentLocation()).toBe("/film-series?upcoming=1");
    await waitFor(() =>
      expect(api.find("GET", "/collections").at(-1)?.url.searchParams.get("upcoming")).toBe("true"),
    );
  });

  it("says why the list is empty", async () => {
    server([], { asked: 0 });
    const none = open();
    expect(await screen.findByText("No Radarr is connected")).toBeTruthy();
    none.unmount();
    server([], { problems: [{ instance_id: 1, name: "Radarr", code: "arr_timeout" }] });
    const failed = open();
    expect(await screen.findByText(/Radarr did not answer \(arr timeout\)/)).toBeTruthy();
    failed.unmount();
    server([]);
    open();
    expect(await screen.findByText(/you have a part of is complete/)).toBeTruthy();
  });
});
