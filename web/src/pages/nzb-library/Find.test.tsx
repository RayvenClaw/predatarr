import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { FIND_ROWS, stored, type KeptNzb } from "./Find";
import type { NzbEntry, NzbFolder } from "./model";
import { NzbLibraryPage } from "./NzbLibraryPage";

const KEY_A = "a".repeat(64);
const KEY_B = "b".repeat(64);

const entry = (over: Partial<NzbEntry> = {}): NzbEntry => ({
  id: 1,
  name: "Some.Movie.2020.1080p",
  indexer: "Geek",
  files: 40,
  posted_bytes: 4_000_000_000,
  nzb_bytes: 90_000,
  saved_at: 1_800_000_000,
  last_played_at: null,
  folder_id: 1,
  poster_version: null,
  posted_at: null,
  age_days: null,
  beyond_retention: false,
  availability: null,
  checked_at: null,
  checked_articles: 0,
  missing_articles: 0,
  ...over,
});

const kept = (over: Partial<KeptNzb> = {}): KeptNzb => ({
  key: KEY_A,
  name: "Other.Show.S01E02.720p",
  indexer: "Planet",
  indexer_id: 3,
  files: 12,
  posted_bytes: 900_000_000,
  nzb_bytes: 40_000,
  kept_at: 1_800_000_500,
  library_id: null,
  ...over,
});

const folder = (over: Partial<NzbFolder> = {}): NzbFolder => ({
  id: 1,
  parent_id: null,
  name: "Unsorted",
  icon: null,
  image_version: null,
  is_default: true,
  ...over,
});

function page(entries: NzbEntry[], keptNzbs: KeptNzb[], more: Parameters<typeof mockApi>[0] = {}) {
  const api = mockApi({
    "GET /nzb-library/folders": {
      status: 200,
      body: [folder(), folder({ id: 2, name: "Films", is_default: false })],
    },
    "GET /nzb-library": { status: 200, body: entries },
    "GET /kept-nzbs": { status: 200, body: keptNzbs },
    ...more,
  });
  renderPage(<NzbLibraryPage />, { path: "/nzb-library", route: "/nzb-library" });
  return api;
}

async function openSearch(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Search all NZBs" }));
  return screen.findByRole("dialog", { name: "Search all NZBs" });
}

const names = (dialog: HTMLElement) =>
  within(within(dialog).getByRole("list", { name: "Stored NZBs" }))
    .getAllByRole("listitem")
    .map((li) => li.firstElementChild?.textContent);

describe("everything stored, as one list", () => {
  it("lists a kept NZB that was saved to the library once, as its entry", () => {
    const all = stored(
      [entry({ id: 7 })],
      [kept({ library_id: 7 }), kept({ key: KEY_B, name: "Kept.Only" })],
    );
    expect(all.map((n) => [n.kind, n.name])).toEqual([
      ["kept", "Kept.Only"],
      ["library", "Some.Movie.2020.1080p"],
    ]);
  });

  it("keeps a kept NZB whose entry is not in the list", () => {
    expect(stored([], [kept({ library_id: 7 })]).map((n) => n.kind)).toEqual(["kept"]);
  });
});

describe("Search all NZBs", () => {
  it("finds library entries of every folder and kept NZBs by the words of their names", async () => {
    const user = userEvent.setup();
    const api = page(
      [
        entry(),
        entry({ id: 2, name: "Some.Movie.1999.2160p", folder_id: 2, saved_at: 1_700_000_000 }),
      ],
      [kept(), kept({ key: KEY_B, name: "Some.Movie.2020.720p", kept_at: 1_750_000_000 })],
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(4));
    // Newest first, whatever holds them.
    expect(names(dialog)).toEqual([
      "Other.Show.S01E02.720p",
      "Some.Movie.2020.1080p",
      "Some.Movie.2020.720p",
      "Some.Movie.1999.2160p",
    ]);
    const field = within(dialog).getByRole("searchbox", { name: "Search by name" });
    expect(document.activeElement).toBe(field);
    await user.type(field, "MOVIE 2020");
    expect(names(dialog)).toEqual(["Some.Movie.2020.1080p", "Some.Movie.2020.720p"]);
    expect(within(dialog).getByText("2 of 4 NZBs")).toBeTruthy();
    // The words never leave the browser: one request for the list, none per keystroke.
    expect(api.find("GET", "/kept-nzbs")).toHaveLength(1);
    expect(api.calls.every((c) => !/movie/i.test(c.url.href))).toBe(true);

    const saved = within(dialog).getByRole("link", { name: "Watch Some.Movie.2020.1080p" });
    expect(saved.getAttribute("href")).toBe("/watch/library/1");
    expect(
      within(dialog)
        .getByRole("link", { name: "Download Some.Movie.2020.720p" })
        .getAttribute("href"),
    ).toMatch(new RegExp(`/api/v1/kept-nzbs/${KEY_B}/download$`));
    expect(
      within(dialog)
        .getByRole("link", { name: "Download Some.Movie.2020.1080p" })
        .getAttribute("href"),
    ).toMatch(/\/api\/v1\/nzb-library\/1\/download$/);

    await user.clear(field);
    await user.type(field, "nothing-like-it");
    expect(within(dialog).getByText(/No stored NZB has all of these words/)).toBeTruthy();
  });

  it("plays a kept NZB without a search and opens its stream", async () => {
    const user = userEvent.setup();
    const api = page([], [kept()], {
      "POST /kept-nzbs/{key}/stream": { status: 200, body: { id: "abc123" } },
    });
    const dialog = await openSearch(user);
    await user.click(
      await within(dialog).findByRole("button", { name: "Watch Other.Show.S01E02.720p" }),
    );
    await waitFor(() => expect(currentLocation()).toBe("/watch/abc123?from=library"));
    expect(api.find("POST", `/kept-nzbs/${KEY_A}/stream`)).toHaveLength(1);
  });

  it("says why a kept NZB did not start and stays open", async () => {
    const user = userEvent.setup();
    page([], [kept()], {
      "POST /kept-nzbs/{key}/stream": {
        status: 429,
        body: apiError("stream_limit", "You already have a stream running. Stop it first."),
      },
    });
    const dialog = await openSearch(user);
    await user.click(
      await within(dialog).findByRole("button", { name: "Watch Other.Show.S01E02.720p" }),
    );
    expect(await within(dialog).findByText(/You already have a stream running/)).toBeTruthy();
    expect(currentLocation()).toBe("/nzb-library");
  });

  it("leads to the folder of a library entry", async () => {
    const user = userEvent.setup();
    page([entry({ folder_id: 2 })], []);
    const dialog = await openSearch(user);
    await user.click(await within(dialog).findByRole("link", { name: "Films" }));
    await waitFor(() => expect(currentLocation()).toBe("/nzb-library?folder=2"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows the library's entries when the kept ones cannot be loaded", async () => {
    const user = userEvent.setup();
    page([entry()], [], { "GET /kept-nzbs": { status: 500, body: apiError("internal") } });
    const dialog = await openSearch(user);
    expect(
      await within(dialog).findByText("The NZBs kept from searches could not be loaded"),
    ).toBeTruthy();
    expect(names(dialog)).toEqual(["Some.Movie.2020.1080p"]);
  });

  it("draws the newest rows of a long list and asks for more words", async () => {
    const user = userEvent.setup();
    const many = Array.from({ length: FIND_ROWS + 5 }, (_, i) =>
      kept({
        key: i.toString(16).padStart(64, "0"),
        name: `Release.${i}`,
        kept_at: 1_800_000_000 + i,
      }),
    );
    page([], many);
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(FIND_ROWS));
    expect(names(dialog)[0]).toBe(`Release.${FIND_ROWS + 4}`);
    expect(within(dialog).getByText(/Type more of the name/)).toBeTruthy();
  });

  it("is offered with nothing in the library, and says so when nothing is stored at all", async () => {
    const user = userEvent.setup();
    page([], []);
    const dialog = await openSearch(user);
    expect(await within(dialog).findByText(/Nothing is stored yet/)).toBeTruthy();
  });
});
