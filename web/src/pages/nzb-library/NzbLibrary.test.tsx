import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { arrange, type NzbEntry } from "./model";
import { NzbLibraryPage } from "./NzbLibraryPage";

const entry = (over: Partial<NzbEntry> = {}): NzbEntry => ({
  id: 1,
  name: "Some.Movie.2020.1080p",
  indexer: "Geek",
  files: 40,
  posted_bytes: 4_000_000_000,
  nzb_bytes: 90_000,
  saved_at: 1_800_000_000,
  last_played_at: null,
  ...over,
});

function page(routes: Parameters<typeof mockApi>[0]) {
  const api = mockApi(routes);
  renderPage(<NzbLibraryPage />, { path: "/nzb-library", route: "/nzb-library" });
  return api;
}

describe("arrange", () => {
  const a = entry({ id: 1, name: "Beta Film", posted_bytes: 5, saved_at: 3, last_played_at: 1 });
  const b = entry({ id: 2, name: "alpha film", posted_bytes: 9, saved_at: 1, last_played_at: 9 });
  const c = entry({ id: 3, name: "Gamma", posted_bytes: 1, saved_at: 2, last_played_at: null });
  const ids = (e: NzbEntry[]) => e.map((x) => x.id);

  it("keeps entries with every word, in any order and any case", () => {
    expect(ids(arrange([a, b, c], "FILM beta", "new"))).toEqual([1]);
    expect(ids(arrange([a, b, c], "  ", "new"))).toEqual([1, 3, 2]);
  });

  it("sorts, with what was never watched last", () => {
    expect(ids(arrange([a, b, c], "", "name"))).toEqual([2, 1, 3]);
    expect(ids(arrange([a, b, c], "", "size"))).toEqual([2, 1, 3]);
    expect(ids(arrange([a, b, c], "", "played"))).toEqual([2, 1, 3]);
  });
});

describe("the NZB Library page", () => {
  beforeEach(() => sessionStorage.clear());

  it("keeps the filter across a visit to the player, out of the address", async () => {
    sessionStorage.setItem("predatarr.nzb-library.filter", "movie");
    mockApi({
      "GET /nzb-library": {
        status: 200,
        body: [entry(), entry({ id: 2, name: "Other.Show.S01" })],
      },
    });
    renderPage(<NzbLibraryPage />, { path: "/nzb-library?sort=name", route: "/nzb-library" });
    expect(await screen.findByRole("searchbox", { name: "Filter by name" })).toHaveProperty(
      "value",
      "movie",
    );
    expect(screen.getByText("1 of 2 entries")).toBeTruthy();
    expect(screen.getByLabelText("Sort")).toHaveProperty("value", "name");
  });

  it("says how to fill an empty library", async () => {
    page({ "GET /nzb-library": { status: 200, body: [] } });
    expect(await screen.findByText("Nothing saved yet")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Go to the manual search" })).toBeTruthy();
  });

  it("offers each entry's actions, and the download goes to the file", async () => {
    page({ "GET /nzb-library": { status: 200, body: [entry()] } });
    const name = await screen.findByRole("rowheader", { name: entry().name });
    const row = name.closest("tr") as HTMLElement;
    expect(within(row).getByText("Geek")).toBeTruthy();
    expect(within(row).getByText("never")).toBeTruthy();
    const download = within(row).getByRole("link", { name: `Download ${entry().name}` });
    expect(download.getAttribute("href")).toMatch(/\/api\/v1\/nzb-library\/1\/download$/);
    expect(download.hasAttribute("download")).toBe(true);
  });

  it("starts a stream that knows it came from the library", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/{id}/stream": { status: 200, body: { id: "abc" } },
    });
    await user.click(await screen.findByRole("button", { name: `Watch ${entry().name}` }));
    await waitFor(() => expect(currentLocation()).toBe("/watch/abc?from=library"));
    expect(api.find("POST", "/nzb-library/1/stream")).toHaveLength(1);
  });

  it("shows why a stream could not start and stays on the page", async () => {
    const user = userEvent.setup();
    page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/{id}/stream": {
        status: 429,
        body: {
          error: {
            code: "stream_limit",
            message: "You already have a stream running.",
            request_id: "r",
          },
        },
      },
    });
    await user.click(await screen.findByRole("button", { name: `Watch ${entry().name}` }));
    expect(await screen.findByText(/You already have a stream running/)).toBeTruthy();
  });

  it("renames an entry, trimmed, and refuses an empty name", async () => {
    const user = userEvent.setup();
    let name = entry().name;
    const api = page({
      "GET /nzb-library": () => ({ status: 200, body: [entry({ name })] }),
      "PATCH /nzb-library/{id}": () => {
        name = "My film";
        return { status: 200, body: entry({ name }) };
      },
    });
    await user.click(await screen.findByRole("button", { name: `Rename ${name}` }));
    const dialog = screen.getByRole("dialog");
    const input = within(dialog).getByRole("textbox", { name: "Name" });
    await user.clear(input);
    expect(within(dialog).getByRole("button", { name: "Save name" }).hasAttribute("disabled")).toBe(
      true,
    );
    await user.type(input, "  My film ");
    await user.click(within(dialog).getByRole("button", { name: "Save name" }));
    expect(await screen.findByRole("rowheader", { name: "My film" })).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PATCH", "/nzb-library/1")[0]?.body).toEqual({ name: "My film" });
  });

  it("deletes only after the confirmation", async () => {
    const user = userEvent.setup();
    let body = [entry()];
    const api = page({
      "GET /nzb-library": () => ({ status: 200, body }),
      "DELETE /nzb-library/{id}": () => {
        body = [];
        return { status: 204 };
      },
    });
    await user.click(await screen.findByRole("button", { name: `Delete ${entry().name}` }));
    expect(api.find("DELETE", "/nzb-library/1")).toHaveLength(0);
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", { name: "Delete" }),
    );
    expect(await screen.findByText("Nothing saved yet")).toBeTruthy();
    expect(api.find("DELETE", "/nzb-library/1")).toHaveLength(1);
  });

  it("filters, and says so when nothing is left", async () => {
    const user = userEvent.setup();
    page({
      "GET /nzb-library": {
        status: 200,
        body: [entry(), entry({ id: 2, name: "Other.Show.S01" })],
      },
    });
    await screen.findByRole("rowheader", { name: "Other.Show.S01" });
    await user.type(screen.getByRole("searchbox", { name: "Filter by name" }), "movie");
    await waitFor(() =>
      expect(screen.queryByRole("rowheader", { name: "Other.Show.S01" })).toBeNull(),
    );
    expect(screen.getByText("1 of 2 entries")).toBeTruthy();
    await user.type(screen.getByRole("searchbox", { name: "Filter by name" }), " zzz");
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("table", { name: "Saved NZB files" })).toBeTruthy();
  });
});
