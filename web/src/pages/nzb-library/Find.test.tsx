import { act, screen, waitFor, within } from "@testing-library/react";
import { useQueryClient } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { useLocation, useNavigate } from "react-router";
import { currentLocation, renderPage } from "../../test/render";
import { FIND_ROWS, forgetFind, KEPT_NZBS_KEY, stored, type KeptNzb } from "./Find";
import { PAGE } from "./Gallery";
import type { NzbEntry, NzbFolder } from "./model";
import { factsOf, inSize } from "./facts";
import { NzbLibraryPage } from "./NzbLibraryPage";

beforeEach(forgetFind);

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
  offline: null,
  ...over,
});

/** A copy on this server: only then can an entry be watched. */
const HERE = { state: "done", total: 10, done: 10, missing: 0, bytes: 4_000_000_000, error: null };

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
  images: [],
  ...over,
});

const picture = (id: number) => ({ id, url: `/api/v1/search/images/${id}`, bytes: 1000 });

const folder = (over: Partial<NzbFolder> = {}): NzbFolder => ({
  id: 1,
  parent_id: null,
  name: "Unsorted",
  icon: null,
  image_version: null,
  is_default: true,
  ...over,
});

function page(
  entries: NzbEntry[],
  keptNzbs: KeptNzb[],
  more: Parameters<typeof mockApi>[0] = {},
  node: ReactNode = <NzbLibraryPage />,
) {
  const api = mockApi({
    "GET /nzb-library/folders": {
      status: 200,
      body: [folder(), folder({ id: 2, name: "Films", is_default: false })],
    },
    "GET /nzb-library": { status: 200, body: entries },
    "GET /kept-nzbs": { status: 200, body: keptNzbs },
    ...more,
  });
  renderPage(node, { path: "/nzb-library", route: "*" });
  return api;
}

/** A live event stand-in: asks for the kept NZBs again. */
function Refetch() {
  const qc = useQueryClient();
  return (
    <button onClick={() => void qc.invalidateQueries({ queryKey: KEPT_NZBS_KEY })}>refetch</button>
  );
}

async function openSearch(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Search all NZBs" }));
  return screen.findByRole("dialog", { name: "Search all NZBs" });
}

const rowsOf = (dialog: HTMLElement) =>
  [...within(dialog).getByRole("list", { name: "Stored NZBs" }).children] as HTMLElement[];

const names = (dialog: HTMLElement) =>
  rowsOf(dialog).map((li) => li.firstElementChild?.textContent);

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

  it("hands the pictures of a kept NZB to the library entry that replaces it", () => {
    const all = stored(
      [entry({ id: 7 })],
      [kept({ library_id: 7, images: [picture(5), picture(6)] })],
    );
    expect(all).toHaveLength(1);
    expect(all[0]?.images.map((i) => i.id)).toEqual([5, 6]);
  });

  it("keeps a kept NZB whose entry is not in the list", () => {
    expect(stored([], [kept({ library_id: 7 })]).map((n) => n.kind)).toEqual(["kept"]);
  });
});

describe("what a release name says", () => {
  it("reads resolution, source and codec", () => {
    expect(factsOf("Some.Movie.2020.2160p.UHD.BluRay.REMUX.HEVC-GRP")).toEqual({
      resolution: "2160p",
      source: "Remux",
      codec: "HEVC",
    });
    expect(factsOf("Show.S01E02.German.720p.WEB.h264-GRP")).toEqual({
      resolution: "720p",
      source: "WEB-DL",
      codec: "H.264",
    });
    expect(factsOf("Just.A.Name")).toEqual({});
    expect(factsOf("Movie.1080pm.Webster")).toEqual({});
  });

  it("buckets sizes without overlap", () => {
    expect(inSize(1e9, "s1")).toBe(false);
    expect(inSize(1e9, "s2")).toBe(true);
    expect(inSize(60e9, "s5")).toBe(true);
    expect(inSize(1, "")).toBe(true);
  });
});

describe("the gallery view", () => {
  it("steps through the pictures of the NZBs left and downloads the one shown", async () => {
    const user = userEvent.setup();
    const api = page(
      [entry({ id: 7, offline: HERE })],
      [
        kept({ images: [picture(11), picture(12)] }),
        kept({ key: KEY_B, name: "Plain.Kept", kept_at: 1_700_000_000 }),
        kept({ key: "c".repeat(64), name: "Saved.One", library_id: 7, images: [picture(21)] }),
      ],
      {
        "POST /kept-nzbs/{key}/save": { status: 201, body: entry({ id: 8 }) as never },
        "PUT /nzb-library/{id}/offline": { status: 200, body: entry({ id: 8 }) as never },
      },
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(3));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    expect(within(dialog).getByRole("list", { name: "NZB gallery" }).children).toHaveLength(3);
    expect(within(dialog).getByText("3 pictures.")).toBeTruthy();
    await user.click(within(dialog).getByRole("checkbox", { name: "With pictures" }));
    expect(within(dialog).getByRole("list", { name: "NZB gallery" }).children).toHaveLength(2);
    await user.click(
      within(dialog).getByRole("button", { name: "Open 2 pictures of Other.Show.S01E02.720p" }),
    );
    // Every picture of the upload is in the one frame.
    const viewer = within(dialog).getByRole("group", { name: "NZB 1 of 2" });
    const srcs = within(viewer)
      .getAllByRole("img")
      .map((i) => i.getAttribute("src"));
    expect(srcs).toHaveLength(2);
    expect(srcs[0]).toMatch(/images\/11$/);
    expect(srcs[1]).toMatch(/images\/12$/);
    await user.click(within(dialog).getByRole("button", { name: "Next" }));
    expect(within(dialog).getAllByRole("img")).toHaveLength(1);
    expect(within(dialog).getByRole("img").getAttribute("src")).toMatch(/images\/21$/);
    await user.keyboard("{ArrowLeft}{ArrowRight}");
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    // In the search above it, an arrow moves the cursor.
    const next = document.activeElement as HTMLElement;
    within(dialog).getByRole("searchbox").focus();
    await user.keyboard("{ArrowLeft}");
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    next.focus();
    expect(within(dialog).getByRole("link", { name: "Watch" }).getAttribute("href")).toBe(
      "/watch/library/7",
    );
    await user.keyboard("{ArrowLeft}");
    await user.click(within(dialog).getByRole("button", { name: "Gallery" }));
    expect(within(dialog).getByRole("list", { name: "NZB gallery" })).toBeTruthy();
    await user.click(
      within(dialog).getAllByRole("button", { name: /Open 2 pictures of Other/ })[0] as HTMLElement,
    );
    await user.click(within(dialog).getByRole("button", { name: "Download to this server" }));
    await waitFor(() => expect(api.find("PUT", "/nzb-library/8/offline")).toHaveLength(1));
    expect(api.find("POST", `/kept-nzbs/${KEY_A}/save`)).toHaveLength(1);
  });

  it("saves a kept NZB to the library from the viewer, and only a kept one", async () => {
    const user = userEvent.setup();
    const api = page(
      [entry({ id: 7 })],
      [
        kept({ images: [picture(11)] }),
        kept({ key: KEY_B, name: "Saved.One", library_id: 7, images: [picture(21)] }),
      ],
      {
        "POST /kept-nzbs/{key}/save": {
          status: 201,
          body: entry({ id: 8, name: "Other.Show.S01E02.720p" }) as never,
        },
      },
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(2));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    await user.click(within(dialog).getByRole("button", { name: /Open 1 picture of Some.Movie/ }));
    expect(within(dialog).queryByRole("button", { name: "Save to library" })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Gallery" }));
    await user.click(
      within(dialog).getByRole("button", { name: /Open 1 picture of Other.Show.S01E02/ }),
    );
    await user.click(within(dialog).getByRole("button", { name: "Save to library" }));
    await waitFor(() => expect(api.find("POST", `/kept-nzbs/${KEY_A}/save`)).toHaveLength(1));
  });

  it("stays on the NZB looked at when the list grows above it, and on it alone says a save failed", async () => {
    const user = userEvent.setup();
    let list: KeptNzb[] = [
      kept({ images: [picture(11)] }),
      kept({ key: KEY_B, name: "Third.Film", kept_at: 1_700_000_000 }),
    ];
    page(
      [],
      [],
      {
        "GET /kept-nzbs": () => ({ status: 200, body: list }),
        "POST /kept-nzbs/{key}/save": {
          status: 500,
          body: apiError("internal", "Could not save it."),
        },
      },
      <>
        <Refetch />
        <NzbLibraryPage />
      </>,
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(2));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    await user.click(within(dialog).getByRole("button", { name: /Open 1 picture of Other.Show/ }));
    await user.click(within(dialog).getByRole("button", { name: "Save to library" }));
    expect(await within(dialog).findByText(/Could not save it/)).toBeTruthy();
    // The next NZB was not the one that failed.
    await user.click(within(dialog).getByRole("button", { name: "Next" }));
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    expect(within(dialog).queryByText(/Could not save it/)).toBeNull();
    // Alt and an arrow is the browser's.
    await user.keyboard("{Alt>}{ArrowLeft}{/Alt}");
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    // A search elsewhere kept a newer one: the viewer goes on showing the same NZB.
    list = [kept({ key: "c".repeat(64), name: "Newest", kept_at: 1_900_000_000 }), ...list];
    screen.getByText("refetch").click();
    const viewer = await within(dialog).findByRole("group", { name: "NZB 3 of 3" });
    expect(viewer.textContent).toContain("Third.Film");
  });

  it("comes back to the picture that was open after watching it", async () => {
    const user = userEvent.setup();
    function Host() {
      const nav = useNavigate();
      return useLocation().pathname.startsWith("/watch") ? (
        <button type="button" onClick={() => void nav(-1)}>
          Back
        </button>
      ) : (
        <NzbLibraryPage />
      );
    }
    page(
      [entry({ id: 7, offline: HERE })],
      [kept({ library_id: 7, images: [picture(11), picture(12)] })],
      {},
      <Host />,
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(1));
    await user.type(within(dialog).getByRole("searchbox"), "Movie");
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    await user.click(within(dialog).getByRole("button", { name: /Open 2 pictures of/ }));
    expect(within(dialog).getByRole("group", { name: /NZB 1 of 1/ })).toBeTruthy();
    await user.click(within(dialog).getByRole("link", { name: "Watch" }));
    await user.click(await screen.findByRole("button", { name: "Back" }));
    const again = await screen.findByRole("dialog", { name: "Search all NZBs" });
    expect(within(again).getByRole("group", { name: /NZB 1 of 1/ })).toBeTruthy();
    expect((within(again).getByRole("searchbox") as HTMLInputElement).value).toBe("Movie");
    // Closing it for good forgets it.
    await user.click(within(again).getAllByRole("button", { name: "Close" }).at(-1) as HTMLElement);
    expect(screen.queryByRole("dialog", { name: "Search all NZBs" })).toBeNull();
  });

  it("stays in full screen while stepping to the next picture", async () => {
    const user = userEvent.setup();
    page(
      [entry()],
      [
        kept({ images: [picture(11)] }),
        kept({ key: KEY_B, name: "Two.Kept", images: [picture(12)] }),
      ],
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(3));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    const exit = vi.fn(() => Promise.resolve());
    let full: Element | null = null;
    Object.defineProperty(document, "fullscreenEnabled", { value: true, configurable: true });
    Object.defineProperty(document, "fullscreenElement", { get: () => full, configurable: true });
    Object.defineProperty(document, "exitFullscreen", { value: exit, configurable: true });
    await user.click(
      within(dialog).getAllByRole("button", { name: /Open 1 picture of/ })[0] as HTMLElement,
    );
    const viewer = within(dialog).getByRole("group", { name: "NZB 1 of 3" });
    const first = within(dialog).getByRole("img").getAttribute("src");
    viewer.requestFullscreen = () => {
      full = viewer;
      document.dispatchEvent(new Event("fullscreenchange"));
      return Promise.resolve();
    };
    try {
      await user.click(within(dialog).getByRole("button", { name: "Full screen" }));
      await user.click(within(dialog).getByRole("button", { name: "Next" }));
      await user.keyboard("{ArrowLeft}");
      expect(within(dialog).getByRole("img").getAttribute("src")).toBe(first);
      expect(exit).not.toHaveBeenCalled();
      expect(within(dialog).getByRole("button", { name: "Exit full screen" })).toBeTruthy();
    } finally {
      full = null;
      Reflect.deleteProperty(document, "fullscreenEnabled");
      Reflect.deleteProperty(document, "fullscreenElement");
      Reflect.deleteProperty(document, "exitFullscreen");
    }
  });

  it("shows an NZB without pictures too, and steps round past either end", async () => {
    const user = userEvent.setup();
    page([entry()], [kept({ images: [picture(11)] })]);
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(2));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    await user.click(within(dialog).getByRole("button", { name: "Open Some.Movie.2020.1080p" }));
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    expect(within(dialog).getByText(/No pictures of this NZB are cached/)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Next" }));
    expect(within(dialog).getByRole("group", { name: "NZB 1 of 2" })).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Previous" }));
    expect(within(dialog).getByRole("group", { name: "NZB 2 of 2" })).toBeTruthy();
    await user.keyboard("{ArrowRight}");
    expect(within(dialog).getByRole("group", { name: "NZB 1 of 2" })).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Gallery" }));
    expect(document.activeElement?.getAttribute("aria-label")).toBe(
      "Open 1 picture of Other.Show.S01E02.720p",
    );
  });

  it("adds tiles as the end of the grid comes near, or on request", async () => {
    const reach: (() => void)[] = [];
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        constructor(private seen: (e: { isIntersecting: boolean }[]) => void) {}
        observe() {
          reach.push(() => this.seen([{ isIntersecting: true }]));
        }
        disconnect() {}
      },
    );
    const user = userEvent.setup();
    const many = Array.from({ length: PAGE * 2 + 5 }, (_, i) =>
      kept({
        key: i.toString(16).padStart(64, "0"),
        name: `Kept.${i}`,
        kept_at: 1_800_000_000 - i,
      }),
    );
    page([], many);
    const dialog = await openSearch(user);
    await waitFor(() => expect(rowsOf(dialog).length).toBeGreaterThan(0));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "View" }), "gallery");
    const tiles = () => within(dialog).getByRole("list", { name: "NZB gallery" }).children.length;
    expect(tiles()).toBe(PAGE);
    act(() => reach.at(-1)?.());
    expect(tiles()).toBe(PAGE * 2);
    await user.click(within(dialog).getByRole("button", { name: "Show more" }));
    expect(tiles()).toBe(PAGE * 2 + 5);
    expect(within(dialog).queryByRole("button", { name: "Show more" })).toBeNull();
    vi.unstubAllGlobals();
  });
});

describe("Search all NZBs", () => {
  it("filters by indexer, resolution and size, and clears them", async () => {
    const user = userEvent.setup();
    page(
      [entry({ indexer: "Geek" })],
      [
        kept({ name: "A.Show.720p.WEB-DL.x264", posted_bytes: 900_000_000 }),
        kept({
          key: KEY_B,
          name: "B.Show.1080p.BluRay.x265",
          indexer: "Geek",
          posted_bytes: 8_000_000_000,
          kept_at: 1_750_000_000,
        }),
      ],
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(3));
    const pick = (label: string, value: string) =>
      user.selectOptions(within(dialog).getByRole("combobox", { name: label }), value);
    await pick("Indexer", "Geek");
    expect(names(dialog)).toEqual(["Some.Movie.2020.1080p", "B.Show.1080p.BluRay.x265"]);
    await pick("Resolution", "1080p");
    await pick("Source", "BluRay");
    await pick("Codec", "HEVC");
    expect(names(dialog)).toEqual(["B.Show.1080p.BluRay.x265"]);
    await pick("Size", "s3");
    expect(names(dialog)).toEqual(["B.Show.1080p.BluRay.x265"]);
    await pick("Size", "s1");
    expect(within(dialog).getByText(/No stored NZB matches/)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Clear filters" }));
    expect(names(dialog)).toHaveLength(3);
  });

  it("narrows to the ones with pictures and to one kind", async () => {
    const user = userEvent.setup();
    page(
      [entry()],
      [
        kept({ images: [picture(5)] }),
        kept({ key: KEY_B, name: "Plain.Kept", kept_at: 1_750_000_000 }),
      ],
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(3));
    await user.click(within(dialog).getByRole("checkbox", { name: "With pictures" }));
    expect(names(dialog)).toEqual(["Other.Show.S01E02.720p"]);
    expect(within(dialog).getByText("1 of 3 NZBs")).toBeTruthy();
    await user.click(within(dialog).getByRole("checkbox", { name: "With pictures" }));
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Show" }), "library");
    expect(names(dialog)).toEqual(["Some.Movie.2020.1080p"]);
  });

  it("finds library entries of every folder and kept NZBs by the words of their names", async () => {
    const user = userEvent.setup();
    const api = page(
      [
        entry({ offline: HERE }),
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
        .getByRole("link", { name: "Download the NZB file of Some.Movie.2020.720p" })
        .getAttribute("href"),
    ).toMatch(new RegExp(`/api/v1/kept-nzbs/${KEY_B}/download$`));
    expect(
      within(dialog)
        .getByRole("link", { name: "Download the NZB file of Some.Movie.2020.1080p" })
        .getAttribute("href"),
    ).toMatch(/\/api\/v1\/nzb-library\/1\/download$/);

    await user.clear(field);
    await user.type(field, "nothing-like-it");
    expect(within(dialog).getByText(/No stored NZB matches these words and filters/)).toBeTruthy();
  });

  it("shows the cached pictures under a kept NZB and a library entry", async () => {
    const user = userEvent.setup();
    page(
      [entry({ id: 7 })],
      [
        kept({ images: [picture(11), picture(12)] }),
        kept({ key: KEY_B, name: "Saved.One", library_id: 7, images: [picture(21)] }),
        kept({ key: "c".repeat(64), name: "No.Pictures.Here", kept_at: 1_700_000_000 }),
      ],
    );
    const dialog = await openSearch(user);
    await waitFor(() => expect(names(dialog)).toHaveLength(3));
    const [first, second, third] = rowsOf(dialog);
    const srcs = (li: HTMLElement) =>
      [...li.querySelectorAll("img")].map((i) => i.getAttribute("src"));
    expect(srcs(first as HTMLElement)).toEqual([
      expect.stringMatching(/\/api\/v1\/search\/images\/11$/),
      expect.stringMatching(/\/api\/v1\/search\/images\/12$/),
    ]);
    expect(srcs(second as HTMLElement)).toEqual([
      expect.stringMatching(/\/api\/v1\/search\/images\/21$/),
    ]);
    expect(srcs(third as HTMLElement)).toEqual([]);
  });

  it("saves a kept NZB and downloads it to this server, and offers no way to play it", async () => {
    const user = userEvent.setup();
    const api = page([], [kept()], {
      "POST /kept-nzbs/{key}/save": { status: 201, body: entry({ id: 8 }) },
      "PUT /nzb-library/{id}/offline": { status: 200, body: entry({ id: 8 }) },
    });
    const dialog = await openSearch(user);
    const button = await within(dialog).findByRole("button", {
      name: "Download Other.Show.S01E02.720p to this server",
    });
    expect(within(dialog).queryByRole("link", { name: /^Watch/ })).toBeNull();
    await user.click(button);
    await waitFor(() => expect(api.find("PUT", "/nzb-library/8/offline")).toHaveLength(1));
    expect(api.find("POST", `/kept-nzbs/${KEY_A}/save`)).toHaveLength(1);
  });

  it("says why a kept NZB could not be saved and stays open", async () => {
    const user = userEvent.setup();
    page([], [kept()], {
      "POST /kept-nzbs/{key}/save": {
        status: 409,
        body: apiError("library_full", "The NZB library is full."),
      },
    });
    const dialog = await openSearch(user);
    await user.click(
      await within(dialog).findByRole("button", {
        name: "Download Other.Show.S01E02.720p to this server",
      }),
    );
    expect(await within(dialog).findByText(/The NZB library is full/)).toBeTruthy();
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
