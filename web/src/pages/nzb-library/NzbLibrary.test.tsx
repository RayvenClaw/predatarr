import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Schemas } from "../../api/client";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { takes } from "./dnd";
import { fits, movesBack, pathTo, subtree, arrange, type NzbEntry, type NzbFolder } from "./model";
import { NzbLibraryPage } from "./NzbLibraryPage";

/** Picks one of a row's actions from its More menu. */
async function pick(user: ReturnType<typeof userEvent.setup>, name: string, item: string) {
  await user.click(await screen.findByRole("button", { name: `More actions for ${name}` }));
  await user.click(screen.getByRole("menuitem", { name: item }));
}

// jsdom has no canvas: image.test.ts covers the encoding, this file what the page does with it.
vi.mock("./image", async (real) => ({
  ...(await real<typeof import("./image")>()),
  posterFrom: async (file: File) => new Blob([await file.arrayBuffer()], { type: "image/webp" }),
}));

/** A copy on this server: only then can an entry be watched. */
const HERE = { state: "done", total: 10, done: 10, missing: 0, bytes: 4_000_000_000, error: null };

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

const folder = (over: Partial<NzbFolder> = {}): NzbFolder => ({
  id: 1,
  parent_id: null,
  name: "Unsorted",
  icon: null,
  image_version: null,
  is_default: true,
  ...over,
});

const sub = (id: number, name: string, parent_id: number | null = null) =>
  folder({ id, name, parent_id, is_default: false });

const FOLDERS = { "GET /nzb-library/folders": { status: 200, body: [folder()] } };

function page(routes: Parameters<typeof mockApi>[0], path = "/nzb-library") {
  const api = mockApi({ ...FOLDERS, ...routes });
  renderPage(<NzbLibraryPage />, { path, route: "/nzb-library" });
  return api;
}

/** Picks one of the open folder's actions from its menu. */
async function pickForFolder(user: ReturnType<typeof userEvent.setup>, item: string) {
  await user.click(await screen.findByRole("button", { name: "Folder options" }));
  await user.click(screen.getByRole("menuitem", { name: item }));
}

/** The browser's drag, as far as jsdom has one: the same events, with a data transfer to fill. */
const dragData = () => ({
  setData: () => {},
  setDragImage: () => {},
  effectAllowed: "",
  dropEffect: "",
});

function drag(from: HTMLElement, to: HTMLElement) {
  const dataTransfer = dragData();
  fireEvent.dragStart(from, { dataTransfer });
  const accepted = !fireEvent.dragOver(to, { dataTransfer });
  if (accepted) fireEvent.drop(to, { dataTransfer });
  fireEvent.dragEnd(from, { dataTransfer });
  return accepted;
}

const treeNode = (name: string) => {
  const link = within(screen.getByRole("complementary", { name: "Folders" })).getByRole("link", {
    name: new RegExp(`^${name}`),
  });
  return link.parentElement as HTMLElement;
};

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

describe("folder limits", () => {
  // a > b > c > d four deep, x > y two deep, z alone.
  const tree = [
    folder(),
    sub(2, "a"),
    sub(3, "b", 2),
    sub(4, "c", 3),
    sub(5, "d", 4),
    sub(6, "x"),
    sub(7, "y", 6),
    sub(8, "z"),
  ];

  it("reads the path and what a folder holds", () => {
    expect(pathTo(tree, 5).map((f) => f.name)).toEqual(["a", "b", "c", "d"]);
    expect(subtree(tree, 3)).toEqual([3, 4, 5]);
  });

  it("goes four levels deep, counting what moves along", () => {
    expect(fits(tree, 8, 4)).toBe(true);
    expect(fits(tree, 8, 5)).toBe(false);
    expect(fits(tree, 6, 3)).toBe(true);
    expect(fits(tree, 6, 4)).toBe(false);
  });

  it("keeps a folder out of itself, and Unsorted where it is", () => {
    expect(fits(tree, 2, 5)).toBe(false);
    expect(fits(tree, 2, 2)).toBe(false);
    expect(fits(tree, 1, 2)).toBe(false);
    expect(fits(tree, 7, 6)).toBe(false);
    expect(fits(tree, 7, null)).toBe(true);
    expect(fits(tree, 8, null)).toBe(false);
  });

  it("takes an entry in any other folder, and not at the top", () => {
    const dragged = { entries: [{ id: 9, folder: 2 }], folders: [] };
    expect(takes(tree, dragged, 3)).toBe(true);
    expect(takes(tree, dragged, 2)).toBe(false);
    expect(takes(tree, dragged, null)).toBe(false);
  });

  it("takes a selection only when all of it can go", () => {
    const z = { id: 8, parent: null };
    const some = { entries: [{ id: 9, folder: 4 }], folders: [z] };
    expect(takes(tree, some, 4)).toBe(true);
    expect(takes(tree, some, 5)).toBe(false);
    expect(takes(tree, some, null)).toBe(false);
    // What sits there already comes along, unless nothing would move.
    expect(takes(tree, { entries: [], folders: [z, { id: 7, parent: 6 }] }, null)).toBe(true);
    expect(takes(tree, { entries: [], folders: [z] }, null)).toBe(false);
  });

  it("knows the way back of a selection from several folders", () => {
    const from = {
      entries: [
        { id: 1, folder: 2 },
        { id: 2, folder: 3 },
      ],
      folders: [{ id: 8, parent: null }],
    };
    expect(movesBack(from)).toEqual([
      { target: null, what: { entries: [], folders: [{ id: 8, parent: null }] } },
      { target: 2, what: { entries: [{ id: 1, folder: 2 }], folders: [] } },
      { target: 3, what: { entries: [{ id: 2, folder: 3 }], folders: [] } },
    ]);
  });
});

describe("the NZB Library's folders", () => {
  beforeEach(() => sessionStorage.clear());

  it("shows a folder's own entries and folders, Unsorted first", async () => {
    page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [sub(2, "Films"), folder(), sub(3, "Old", 2)],
      },
      "GET /nzb-library": {
        status: 200,
        body: [entry({ name: "In.Unsorted" }), entry({ id: 2, name: "In.Films", folder_id: 2 })],
      },
    });
    expect(await screen.findByRole("rowheader", { name: "In.Unsorted" })).toBeTruthy();
    expect(screen.queryByRole("rowheader", { name: "In.Films" })).toBeNull();

    const user = userEvent.setup();
    await user.click(within(treeNode("Films")).getByRole("link"));
    expect(await screen.findByRole("rowheader", { name: "In.Films" })).toBeTruthy();
    expect(screen.queryByRole("rowheader", { name: "In.Unsorted" })).toBeNull();
    expect(currentLocation()).toBe("/nzb-library?folder=2");
    const old = screen.getByRole("rowheader", { name: "Old" });
    await user.click(within(old).getByRole("link"));
    expect(await screen.findByText("This folder is empty")).toBeTruthy();
    // Up to the top, where the folders of the first level are.
    await user.click(
      within(screen.getByRole("navigation", { name: "Folder path" })).getByRole("link", {
        name: "Library",
      }),
    );
    expect(await screen.findByRole("rowheader", { name: "Unsorted" })).toBeTruthy();
    expect(currentLocation()).toBe("/nzb-library?folder=top");
  });

  it("creates a subfolder in the folder shown, and stops at the fourth level", async () => {
    const user = userEvent.setup();
    const api = page(
      {
        "GET /nzb-library/folders": {
          status: 200,
          body: [folder(), sub(2, "a"), sub(3, "b", 2), sub(4, "c", 3), sub(5, "d", 4)],
        },
        "GET /nzb-library": { status: 200, body: [entry()] },
        "POST /nzb-library/folders": { status: 201, body: sub(6, "new", 3) },
      },
      "/nzb-library?folder=3",
    );
    await user.click(await screen.findByRole("button", { name: "New subfolder" }));
    const dialog = screen.getByRole("dialog");
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), " new ");
    await user.click(within(dialog).getByRole("button", { name: "Create folder" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("POST", "/nzb-library/folders")[0]?.body).toEqual({
      name: "new",
      parent_id: 3,
    });
    await user.click(within(treeNode("d")).getByRole("link"));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "New subfolder" }).hasAttribute("disabled")).toBe(
        true,
      ),
    );
  });

  it("moves an entry by dragging it onto a folder, at once", async () => {
    let held = 1;
    const api = page({
      "GET /nzb-library/folders": { status: 200, body: [folder(), sub(2, "Films")] },
      "GET /nzb-library": () => ({ status: 200, body: [entry({ folder_id: held })] }),
      "POST /nzb-library/move": () => {
        held = 2;
        return { status: 204 };
      },
    });
    const name = await screen.findByRole("rowheader", { name: entry().name });
    expect(drag(name.closest("tr") as HTMLElement, treeNode("Films"))).toBe(true);
    await waitFor(() => expect(screen.getByText("This folder is empty")).toBeTruthy());
    expect(api.find("POST", "/nzb-library/move")[0]?.body).toEqual({
      entries: [1],
      folders: [],
      target: 2,
    });
  });

  it("moves an entry up the path it sits on", async () => {
    const api = page(
      {
        "GET /nzb-library/folders": {
          status: 200,
          body: [folder(), sub(2, "Films"), sub(3, "Old", 2)],
        },
        "GET /nzb-library": { status: 200, body: [entry({ folder_id: 3 })] },
        "POST /nzb-library/move": { status: 204 },
      },
      "/nzb-library?folder=3",
    );
    const name = await screen.findByRole("rowheader", { name: entry().name });
    const crumb = within(screen.getByRole("navigation", { name: "Folder path" })).getByRole(
      "link",
      {
        name: "Films",
      },
    );
    expect(drag(name.closest("tr") as HTMLElement, crumb.parentElement as HTMLElement)).toBe(true);
    await waitFor(() => expect(api.find("POST", "/nzb-library/move")).toHaveLength(1));
  });

  it("moves a folder by dragging, refuses a fifth level, and offers the top level", async () => {
    const api = page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [folder(), sub(2, "a"), sub(3, "b", 2), sub(4, "c", 3), sub(5, "d", 4), sub(6, "x")],
      },
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/move": { status: 204 },
    });
    await screen.findByRole("rowheader", { name: entry().name });
    expect(treeNode("Unsorted").getAttribute("draggable")).toBeNull();
    expect(drag(treeNode("x"), treeNode("d"))).toBe(false);
    expect(api.find("POST", "/nzb-library/move")).toHaveLength(0);
    expect(drag(treeNode("x"), treeNode("c"))).toBe(true);
    await waitFor(() => expect(api.find("POST", "/nzb-library/move")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/move")[0]?.body).toEqual({
      entries: [],
      folders: [6],
      target: 4,
    });

    const dataTransfer = dragData();
    fireEvent.dragStart(treeNode("b"), { dataTransfer });
    expect(await screen.findByText("Top level")).toBeTruthy();
    fireEvent.dragEnd(treeNode("b"), { dataTransfer });
    await waitFor(() => expect(screen.queryByText("Top level")).toBeNull());
  });

  it("says why a move was refused and puts it back", async () => {
    let parent: number | null = null;
    page({
      "GET /nzb-library/folders": () => ({
        status: 200,
        body: [folder(), sub(2, "a"), sub(3, "x", parent)],
      }),
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/move": {
        status: 409,
        body: apiError("folder_too_deep", "Folders go at most four levels deep."),
      },
    });
    await screen.findByRole("rowheader", { name: entry().name });
    parent = null;
    expect(drag(treeNode("x"), treeNode("a"))).toBe(true);
    expect(await screen.findByText(/at most four levels deep/)).toBeTruthy();
    await waitFor(() => expect(treeNode("x").closest("ul")?.parentElement?.tagName).not.toBe("LI"));
  });

  it("moves without dragging, for a keyboard or a touch screen", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [folder(), sub(2, "Films"), sub(3, "Old", 2)],
      },
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/move": { status: 204 },
    });
    await pick(user, entry().name, "Move…");
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole<HTMLInputElement>("radio", { name: "Unsorted" }).disabled).toBe(
      true,
    );
    await user.click(within(dialog).getByRole("radio", { name: "Old" }));
    await user.click(within(dialog).getByRole("button", { name: "Move here" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("POST", "/nzb-library/move")[0]?.body).toEqual({
      entries: [1],
      folders: [],
      target: 3,
    });
  });

  it("renames any folder, Unsorted too", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PATCH /nzb-library/folders/{id}": { status: 200, body: folder({ name: "Inbox" }) },
    });
    await pickForFolder(user, "Rename folder…");
    const input = within(screen.getByRole("dialog")).getByRole("textbox", { name: "Name" });
    await user.clear(input);
    await user.type(input, "Inbox{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PATCH", "/nzb-library/folders/1")[0]?.body).toEqual({ name: "Inbox" });
    await user.click(screen.getByRole("button", { name: "Folder options" }));
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual([
      "Rename folder…",
      "Change icon…",
    ]);
  });

  it("says what deleting a folder does to what it holds", async () => {
    const user = userEvent.setup();
    const api = page(
      {
        "GET /nzb-library/folders": {
          status: 200,
          body: [folder(), sub(2, "Films"), sub(3, "Old", 2)],
        },
        "GET /nzb-library": { status: 200, body: [entry({ folder_id: 3 }), entry({ id: 2 })] },
        "POST /nzb-library/delete": { status: 204 },
      },
      "/nzb-library?folder=2",
    );
    await pickForFolder(user, "Delete folder…");
    const dialog = screen.getByRole("alertdialog");
    expect(within(dialog).getByText(/Films and the 1 folder inside will/)).toBeTruthy();
    expect(within(dialog).getByText(/The 1 NZB in there will move to Unsorted/)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(currentLocation()).toBe("/nzb-library?folder=top"));
    expect(api.find("POST", "/nzb-library/delete")[0]?.body).toEqual({ entries: [], folders: [2] });
  });

  it("picks an icon from the library by searching for it", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PUT /nzb-library/folders/{id}/icon": { status: 200, body: folder({ icon: "Clapperboard" }) },
    });
    await pickForFolder(user, "Change icon…");
    const dialog = screen.getByRole("dialog");
    await user.type(
      await within(dialog).findByRole("searchbox", { name: "Search icons" }),
      "clapper",
    );
    await user.click(await within(dialog).findByRole("button", { name: "clapperboard" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PUT", "/nzb-library/folders/1/icon")[0]?.body).toEqual({
      icon: "Clapperboard",
    });
  });

  it("uploads an image as hex, and shows it", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [folder(), sub(2, "Pics")],
      },
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PUT /nzb-library/folders/{id}/image": { status: 200, body: folder({ image_version: "ab" }) },
    });
    await pickForFolder(user, "Change icon…");
    const dialog = screen.getByRole("dialog");
    const file = new File([new Uint8Array([0x89, 0x50, 0xff])], "a.png", { type: "image/png" });
    await user.upload(within(dialog).getByLabelText("Upload image"), file);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PUT", "/nzb-library/folders/1/image")[0]?.body).toEqual({ data: "8950ff" });
  });

  it("shows an uploaded image and a picked icon in the tree", async () => {
    page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [folder({ image_version: "v1" }), sub(2, "Named")],
      },
      "GET /nzb-library": { status: 200, body: [entry()] },
    });
    await screen.findByRole("rowheader", { name: entry().name });
    const image = treeNode("Unsorted").querySelector("img");
    expect(image?.getAttribute("src")).toMatch(/\/nzb-library\/folders\/1\/image\?v=v1$/);
  });

  it("searches every folder and says where each match sits", async () => {
    const user = userEvent.setup();
    page({
      "GET /nzb-library/folders": {
        status: 200,
        body: [folder(), sub(2, "Films"), sub(3, "Old", 2)],
      },
      "GET /nzb-library": {
        status: 200,
        body: [entry(), entry({ id: 2, name: "Hidden.Movie", folder_id: 3 })],
      },
    });
    await screen.findByRole("rowheader", { name: entry().name });
    await user.type(screen.getByRole("searchbox", { name: "Filter by name" }), "hidden");
    const row = await screen.findByRole("rowheader", { name: /Hidden.Movie/ });
    expect(within(row).getByText("Films / Old")).toBeTruthy();
    expect(screen.getByText("1 of 2 entries, in all folders")).toBeTruthy();
  });
});

describe("picking several", () => {
  beforeEach(() => sessionStorage.clear());

  const five = [1, 2, 3, 4, 5].map((id) => entry({ id, name: `Film.${id}`, saved_at: 100 - id }));
  const routes = {
    "GET /nzb-library/folders": {
      status: 200,
      body: [sub(2, "Films"), sub(3, "Inner", 1), folder()],
    },
    "GET /nzb-library": { status: 200, body: five },
    "POST /nzb-library/move": { status: 204 },
    "POST /nzb-library/delete": { status: 204 },
  };
  const rowOf = (name: string) =>
    screen.getByRole("rowheader", { name }).closest("tr") as HTMLElement;
  const checked = () =>
    screen
      .getAllByRole<HTMLInputElement>("checkbox", { name: /^Select (?!all)/ })
      .filter((c) => c.checked)
      .map((c) => c.getAttribute("aria-label")?.slice(7));

  it("picks one by a click, more with Ctrl, a range with Shift, all by the box above", async () => {
    const user = userEvent.setup();
    page(routes);
    await screen.findByRole("rowheader", { name: "Film.1" });
    await user.click(rowOf("Film.2"));
    await user.click(rowOf("Film.1"));
    expect(checked()).toEqual(["Film.1"]);
    await user.keyboard("{Control>}");
    await user.click(rowOf("Film.3"));
    await user.keyboard("{/Control}{Shift>}");
    await user.click(rowOf("Film.5"));
    await user.keyboard("{/Shift}");
    expect(checked()).toEqual(["Film.3", "Film.4", "Film.5"]);
    await user.click(screen.getByRole("checkbox", { name: "Select Film.4" }));
    expect(checked()).toEqual(["Film.3", "Film.5"]);
    expect(screen.getByText("2 NZBs")).toBeTruthy();
    await user.click(screen.getByRole("checkbox", { name: "Select all" }));
    expect(checked()).toEqual(["Inner", "Film.1", "Film.2", "Film.3", "Film.4", "Film.5"]);
    await user.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(checked()).toEqual([]);
  });

  it("drags the whole selection, and any other row alone; Undo puts it back", async () => {
    const user = userEvent.setup();
    const api = page(routes);
    await screen.findByRole("rowheader", { name: "Film.1" });
    await user.click(rowOf("Inner"));
    await user.keyboard("{Shift>}");
    await user.click(rowOf("Film.2"));
    await user.keyboard("{/Shift}");
    expect(drag(rowOf("Film.1"), treeNode("Films"))).toBe(true);
    const moves = () => api.find("POST", "/nzb-library/move").map((c) => c.body);
    await waitFor(() => expect(moves()).toEqual([{ entries: [1, 2], folders: [3], target: 2 }]));
    expect(await screen.findByText(/Moved 1 folder and 2 NZBs to Films/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(moves()[1]).toEqual({ entries: [1, 2], folders: [3], target: 1 }));

    await user.click(rowOf("Film.1"));
    drag(rowOf("Film.4"), rowOf("Inner"));
    await waitFor(() => expect(moves()[2]).toEqual({ entries: [4], folders: [], target: 3 }));
  });

  it("works by keyboard: arrows, cut, paste in another folder, delete", async () => {
    const user = userEvent.setup();
    const api = page(routes);
    await screen.findByRole("rowheader", { name: "Film.1" });
    await user.click(rowOf("Film.1"));
    await user.keyboard("{Shift>}{ArrowDown}{/Shift}");
    expect(checked()).toEqual(["Film.1", "Film.2"]);
    await user.keyboard("{Control>}x{/Control}");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Paste here" }).disabled).toBe(
      true,
    );
    await user.click(within(treeNode("Films")).getByRole("link"));
    await user.keyboard("{Control>}v{/Control}");
    await waitFor(() =>
      expect(api.find("POST", "/nzb-library/move")[0]?.body).toEqual({
        entries: [1, 2],
        folders: [],
        target: 2,
      }),
    );
    await user.click(within(treeNode("Unsorted")).getByRole("link"));
    await screen.findByRole("rowheader", { name: "Film.3" });
    await user.keyboard("{Control>}a{/Control}{Delete}");
    const dialog = screen.getByRole("alertdialog");
    expect(within(dialog).getByText(/Inner will be gone. It holds no NZBs/)).toBeTruthy();
    // The dialog has the keys now: the list behind it does nothing.
    await user.keyboard("{Escape}");
    expect(checked().length).toBeGreaterThan(1);
  });

  it("leaves the keys to a field that is typed in", async () => {
    const user = userEvent.setup();
    page(routes);
    await screen.findByRole("rowheader", { name: "Film.1" });
    await user.click(rowOf("Film.1"));
    await user.type(screen.getByRole("searchbox", { name: "Filter by name" }), "film{Delete}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("speaks for the selection in a right-click's menu, and for one row outside it", async () => {
    const user = userEvent.setup();
    page(routes);
    await screen.findByRole("rowheader", { name: "Film.1" });
    await user.click(rowOf("Film.1"));
    await user.keyboard("{Shift>}");
    await user.click(rowOf("Film.2"));
    await user.keyboard("{/Shift}");
    fireEvent.contextMenu(rowOf("Film.2"));
    expect(screen.getByRole("menuitem", { name: "Move 2 NZBs…" })).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.contextMenu(rowOf("Film.4"));
    expect(checked()).toEqual(["Film.4"]);
    expect(screen.getByRole("menuitem", { name: "Rename…" })).toBeTruthy();
  });

  it("makes a folder in the move dialog and moves there", async () => {
    const user = userEvent.setup();
    let made: NzbFolder[] = [];
    const api = page({
      ...routes,
      "GET /nzb-library/folders": () => ({
        status: 200,
        body: [sub(2, "Films"), folder(), ...made],
      }),
      "POST /nzb-library/folders": () => {
        made = [sub(9, "New", 2)];
        return { status: 201, body: made[0] };
      },
    });
    await pick(user, "Film.1", "Move…");
    const dialog = screen.getByRole("dialog");
    await user.click(within(dialog).getByRole("radio", { name: "Films" }));
    await user.click(within(dialog).getByRole("button", { name: "New folder here" }));
    await user.type(within(dialog).getByLabelText("New folder in Films"), "New{Enter}");
    const place = await within(dialog).findByRole<HTMLInputElement>("radio", { name: "New" });
    expect(place.checked).toBe(true);
    await user.click(within(dialog).getByRole("button", { name: "Move here" }));
    await waitFor(() =>
      expect(api.find("POST", "/nzb-library/move")[0]?.body).toEqual({
        entries: [1],
        folders: [],
        target: 9,
      }),
    );
  });
});

describe("the NZB Library page", () => {
  beforeEach(() => sessionStorage.clear());

  it("keeps the filter across a visit to the player, out of the address", async () => {
    sessionStorage.setItem("predatarr.nzb-library.filter", "movie");
    mockApi({
      ...FOLDERS,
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
    expect(screen.getByText("1 of 2 entries, in all folders")).toBeTruthy();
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
    const download = within(row).getByRole("link", {
      name: `Download the NZB file of ${entry().name}`,
    });
    expect(download.getAttribute("href")).toMatch(/\/api\/v1\/nzb-library\/1\/download$/);
    expect(download.hasAttribute("download")).toBe(true);
  });

  it("shows a poster in its row, lazily, under a URL that names its version", async () => {
    page({
      "GET /nzb-library": {
        status: 200,
        body: [entry({ poster_version: "abc" }), entry({ id: 2, name: "Other.Film" })],
      },
    });
    const button = await screen.findByRole("button", { name: `Poster of ${entry().name}` });
    const image = button.querySelector("img") as HTMLImageElement;
    expect(image.getAttribute("src")).toMatch(/\/api\/v1\/nzb-library\/1\/poster\?v=abc$/);
    expect(image.getAttribute("loading")).toBe("lazy");
    expect(image.getAttribute("draggable")).toBe("false");
    const empty = screen.getByRole("button", { name: "Poster of Other.Film" });
    expect(empty.querySelector("img")).toBeNull();
  });

  it("uploads a poster as hex and shows it in the list at once", async () => {
    const user = userEvent.setup();
    let poster: string | null = null;
    const api = page({
      "GET /nzb-library": () => ({ status: 200, body: [entry({ poster_version: poster })] }),
      "PUT /nzb-library/{id}/poster": () => {
        poster = "v2";
        return { status: 200, body: entry({ poster_version: poster }) };
      },
    });
    await user.click(await screen.findByRole("button", { name: `Poster of ${entry().name}` }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(entry().name)).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Remove poster" })).toBeNull();
    const file = new File([new Uint8Array([0xab, 0x01])], "p.png", { type: "image/png" });
    await user.upload(within(dialog).getByLabelText("Upload image"), file);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PUT", "/nzb-library/1/poster")[0]?.body).toEqual({ data: "ab01" });
    const button = await screen.findByRole("button", { name: `Poster of ${entry().name}` });
    await waitFor(() =>
      expect(button.querySelector("img")?.getAttribute("src")).toMatch(/poster\?v=v2$/),
    );
  });

  it("takes a poster dropped on the dialog", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PUT /nzb-library/{id}/poster": { status: 200, body: entry({ poster_version: "v" }) },
    });
    await user.click(await screen.findByRole("button", { name: `Poster of ${entry().name}` }));
    const zone = screen.getByText(/Drop an image here/).parentElement as HTMLElement;
    const file = new File([new Uint8Array([1])], "p.png", { type: "image/png" });
    fireEvent.drop(zone, { dataTransfer: { files: [file] } });
    await waitFor(() => expect(api.find("PUT", "/nzb-library/1/poster")).toHaveLength(1));
  });

  it("removes a poster, and shows why a change failed", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry({ poster_version: "abc" })] },
      "DELETE /nzb-library/{id}/poster": { status: 400, body: apiError("invalid", "Not now.") },
    });
    await user.click(await screen.findByRole("button", { name: `Poster of ${entry().name}` }));
    await user.click(screen.getByRole("button", { name: "Remove poster" }));
    expect(await screen.findByText(/Not now/)).toBeTruthy();
    expect(api.find("DELETE", "/nzb-library/1/poster")).toHaveLength(1);
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("opens the entry's own watch address, which starts the stream", async () => {
    const user = userEvent.setup();
    const api = page({ "GET /nzb-library": { status: 200, body: [entry({ offline: HERE })] } });
    await user.click(await screen.findByRole("link", { name: `Watch ${entry().name}` }));
    await waitFor(() => expect(currentLocation()).toBe("/watch/library/1"));
    expect(api.find("POST", "/nzb-library/1/stream")).toHaveLength(0);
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
    await pick(user, name, "Rename…");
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
      "POST /nzb-library/delete": () => {
        body = [];
        return { status: 204 };
      },
    });
    await pick(user, entry().name, "Delete…");
    expect(api.find("POST", "/nzb-library/delete")).toHaveLength(0);
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", { name: "Delete" }),
    );
    expect(await screen.findByText("Nothing saved yet")).toBeTruthy();
    expect(api.find("POST", "/nzb-library/delete")).toHaveLength(1);
  });

  it("loads the list again when deleting fails", async () => {
    const user = userEvent.setup();
    let body = [entry()];
    page({
      "GET /nzb-library": () => ({ status: 200, body }),
      "POST /nzb-library/delete": { status: 500, body: apiError("internal") },
    });
    await pick(user, entry().name, "Delete…");
    body = [];
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", { name: "Delete" }),
    );
    expect(await screen.findByText("Nothing saved yet")).toBeTruthy();
  });

  it("counts a name in characters, as the server does", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PATCH /nzb-library/{id}": { status: 200, body: entry() },
    });
    await pick(user, entry().name, "Rename…");
    const dialog = screen.getByRole("dialog");
    const input = within(dialog).getByRole("textbox", { name: "Name" });
    // 200 emoji are 400 UTF-16 units but 200 characters, which the server takes.
    const emoji = "🎬".repeat(200);
    fireEvent.change(input, { target: { value: emoji } });
    expect(input.getAttribute("maxlength")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Save name" }));
    await waitFor(() => expect(api.find("PATCH", "/nzb-library/1")).toHaveLength(1));
    expect(api.find("PATCH", "/nzb-library/1")[0]?.body).toEqual({ name: emoji });
  });

  it("says when a name is too long", async () => {
    const user = userEvent.setup();
    const api = page({ "GET /nzb-library": { status: 200, body: [entry()] } });
    await pick(user, entry().name, "Rename…");
    const dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Name" }), {
      target: { value: "a".repeat(256) },
    });
    expect(within(dialog).getByText("Use at most 255 characters.")).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Save name" }).hasAttribute("disabled")).toBe(
      true,
    );
    expect(api.find("PATCH", "/nzb-library/1")).toHaveLength(0);
  });

  it("refreshes the list when a rename fails because the entry is gone", async () => {
    const user = userEvent.setup();
    let body = [entry()];
    page({
      "GET /nzb-library": () => ({ status: 200, body }),
      "PATCH /nzb-library/{id}": { status: 404, body: apiError("not_found", "Not found.") },
    });
    await pick(user, entry().name, "Rename…");
    body = [];
    const dialog = screen.getByRole("dialog");
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "x");
    await user.click(within(dialog).getByRole("button", { name: "Save name" }));
    expect(await screen.findByText("Nothing saved yet")).toBeTruthy();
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
    expect(screen.getByText("1 of 2 entries, in all folders")).toBeTruthy();
    await user.type(screen.getByRole("searchbox", { name: "Filter by name" }), " zzz");
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("table", { name: "Saved NZB files" })).toBeTruthy();
  });
});

describe("the way back from a stream", () => {
  it("goes in the link, folder and sort and never the filter", async () => {
    const user = userEvent.setup();
    page(
      {
        "GET /nzb-library": { status: 200, body: [entry({ offline: HERE })] },
      },
      "/nzb-library?sort=size",
    );
    await user.click(await screen.findByRole("link", { name: `Watch ${entry().name}` }));
    await waitFor(() =>
      expect(currentLocation()).toBe("/watch/library/1?back=%2Fnzb-library%3Fsort%3Dsize"),
    );
  });
});

describe("what was watched", () => {
  const progress = (over = {}) => ({
    library_id: 1,
    seconds: 2472,
    duration: 7290,
    watched: false,
    updated_at: 1_800_000_100,
    ...over,
  });

  it("shows where an entry stopped and a Watched chip, with no Continue watching row", async () => {
    page({
      "GET /nzb-library": { status: 200, body: [entry(), entry({ id: 2, name: "Done.Film" })] },
      "GET /watch/progress": {
        status: 200,
        body: [progress(), progress({ library_id: 2, watched: true })],
      },
    });
    expect(await screen.findByText("41:12 of 2:01:30")).toBeTruthy();
    expect((await screen.findAllByText("Watched", { selector: "span" })).length).toBeGreaterThan(0);
    expect(screen.queryByRole("region", { name: "Continue watching" })).toBeNull();
  });

  it("marks an entry watched by hand", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PUT /nzb-library/{id}/watched": { status: 204 },
    });
    await pick(user, entry().name, "Mark watched");
    await waitFor(() => expect(api.find("PUT", "/nzb-library/1/watched")).toHaveLength(1));
    expect(api.find("PUT", "/nzb-library/1/watched")[0]?.body).toEqual({ watched: true });
  });
});

describe("the Watched toggle", () => {
  it("sends one change at a time and shows a failure", async () => {
    let answer: (r: { status: number; body?: unknown }) => void = () => {};
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "PUT /nzb-library/{id}/watched": () =>
        new Promise((r) => {
          answer = r;
        }),
    });
    const user = userEvent.setup();
    await pick(user, entry().name, "Mark watched");
    const button = screen.getByRole("button", { name: `More actions for ${entry().name}` });
    await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
    // While it runs the menu stays shut, so the opposite cannot be sent on top.
    fireEvent.click(button);
    expect(screen.queryByRole("menu")).toBeNull();
    await waitFor(() => expect(api.find("PUT", "/nzb-library/1/watched")).toHaveLength(1));
    answer({ status: 500, body: apiError("internal", "Could not save that.") });
    expect(await screen.findByText("Could not save that.")).toBeTruthy();
    expect(api.find("PUT", "/nzb-library/1/watched")).toHaveLength(1);
  });
});

describe("whether a saved NZB is still on Usenet", () => {
  it("shows what the last check found and an age hint for one never checked", async () => {
    page({
      "GET /nzb-library": {
        status: 200,
        body: [
          entry({ id: 1, name: "Fine.Film", availability: "ok", checked_articles: 40 }),
          entry({
            id: 2,
            name: "Half.Film",
            availability: "partial",
            checked_articles: 40,
            missing_articles: 7,
          }),
          entry({
            id: 3,
            name: "Lost.Film",
            availability: "expired",
            checked_articles: 40,
            missing_articles: 40,
          }),
          entry({ id: 4, name: "Old.Film", beyond_retention: true, age_days: 4000 }),
        ],
      },
    });
    expect(await screen.findByText("Checked: all there")).toBeTruthy();
    expect(screen.getByText("Partly gone").getAttribute("title")).toBe(
      "7 of 40 articles asked about are gone",
    );
    expect(screen.getByText("Gone from Usenet")).toBeTruthy();
    expect(screen.getByText("Older than your provider keeps").getAttribute("title")).toBe(
      "Posted 4000 days ago",
    );
  });

  it("checks an entry on demand and shows the answer", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "POST /nzb-library/{id}/check": {
        status: 200,
        body: entry({ availability: "expired", checked_articles: 12, missing_articles: 12 }),
      },
    });
    await pick(user, entry().name, "Check it is still there");
    await waitFor(() => expect(api.find("POST", "/nzb-library/1/check")).toHaveLength(1));
    expect(await screen.findByText("Gone from Usenet")).toBeTruthy();
  });
});

describe("replacing an entry whose articles are gone", () => {
  const lost = () => entry({ availability: "expired", checked_articles: 12, missing_articles: 12 });
  const search = "c".repeat(32);
  const candidates = [
    { row: 4, title: "A.Copy", indexer: "NZBs", size: 1_000_000_000, published: 1_700_000_000 },
    { row: 7, title: "B.Copy", indexer: "Other", size: 2_000_000_000, published: null },
  ];
  const routes = (replace: (row: number) => { status: number; body?: unknown }) => ({
    "GET /nzb-library": { status: 200, body: [lost()] },
    "POST /nzb-library/{id}/replacement-search": { status: 202, body: { id: search } },
    "GET /search/{id}": { status: 200, body: { id: search, state: "done", indexers: [] } },
    "POST /nzb-library/{id}/replacements": { status: 200, body: candidates },
    "POST /nzb-library/{id}/replace": (c: { body: unknown }) =>
      replace((c.body as { row: number }).row),
  });

  it("is offered only for an entry that is gone, and swaps in the copy picked", async () => {
    const user = userEvent.setup();
    const api = page(routes(() => ({ status: 200, body: { ...lost(), availability: null } })));
    await user.click(
      await screen.findByRole("button", { name: `Find a replacement for ${lost().name}` }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(await within(dialog).findByRole("button", { name: "Use this: B.Copy" }));
    expect(await within(dialog).findByText(/Replaced/)).toBeTruthy();
    expect(api.find("POST", "/nzb-library/1/replace")[0]?.body).toEqual({ search, row: 7 });
    expect(api.find("POST", "/nzb-library/1/replacement-search")).toHaveLength(1);
  });

  it("takes the best: tries the next copy when one is incomplete too", async () => {
    const user = userEvent.setup();
    const api = page(
      routes((row) =>
        row === 4
          ? {
              status: 409,
              body: apiError("incomplete", "Your providers miss part of this release too."),
            }
          : { status: 200, body: { ...lost(), availability: null } },
      ),
    );
    await user.click(
      await screen.findByRole("button", { name: `Find a replacement for ${lost().name}` }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(await within(dialog).findByRole("button", { name: "Take the best" }));
    expect(await within(dialog).findByText(/Replaced/)).toBeTruthy();
    expect(api.find("POST", "/nzb-library/1/replace").map((c) => c.body)).toEqual([
      { search, row: 4 },
      { search, row: 7 },
    ]);
  });

  it("is not offered while the entry is fine", async () => {
    page({ "GET /nzb-library": { status: 200, body: [entry({ availability: "ok" })] } });
    expect(await screen.findByText("Checked: all there")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Find a replacement/ })).toBeNull();
  });
});

describe("suggested names", () => {
  const proposal = {
    id: 1,
    name: "Some.Show.S01E02.1080p.WEB.h264-GRP",
    suggested_name: "Some Show S01E02 1080p WEB-DL",
    kind: "series",
    folder_name: "Some Show",
    folder_id: null,
    poster_title_id: null,
  };

  it("shows what would change and applies only what was left ticked", async () => {
    const user = userEvent.setup();
    const second = {
      ...proposal,
      id: 2,
      name: "Other.Show.S01E01.720p.HDTV-X",
      suggested_name: "Other Show S01E01 720p HDTV",
      folder_name: "Other Show",
    };
    const api = page({
      "GET /nzb-library": {
        status: 200,
        body: [entry({ id: 1, name: proposal.name }), entry({ id: 2, name: second.name })],
      },
      "POST /nzb-library/suggest": {
        status: 200,
        body: { items: [proposal, second], recognised: 2, new_folders: 2 },
      },
      "POST /nzb-library/suggest/apply": {
        status: 200,
        body: { renamed: 1, moved: 1, folders_created: 1, posters: 0, skipped: 0 },
      },
    });
    await user.click(await screen.findByRole("button", { name: "Suggest names" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("Some Show S01E02 1080p WEB-DL")).toBeTruthy();
    expect(within(dialog).getAllByText(/New folder:/)).toHaveLength(2);
    // Nothing was changed by looking.
    expect(api.find("POST", "/nzb-library/suggest/apply")).toHaveLength(0);
    await user.click(within(dialog).getByRole("checkbox", { name: /Other Show S01E01 720p HDTV/ }));
    await user.click(within(dialog).getByRole("button", { name: "Apply to 1 entry" }));
    await waitFor(() => expect(api.find("POST", "/nzb-library/suggest/apply")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/suggest/apply")[0]?.body).toEqual({
      ids: [1],
      movie_folders: "none",
      rename: true,
      folders: true,
      posters: true,
    });
    expect(await within(dialog).findByRole("status")).toHaveProperty(
      "textContent",
      expect.stringContaining("1 entry renamed"),
    );
    // Reloading the library after the apply does not work the preview out again.
    await waitFor(() => expect(api.find("GET", "/nzb-library").length).toBeGreaterThan(1));
    expect(api.find("POST", "/nzb-library/suggest")).toHaveLength(1);
  });

  it("reloads the library after an apply that failed part way", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry({ id: 1, name: proposal.name })] },
      "POST /nzb-library/suggest": {
        status: 200,
        body: { items: [proposal], recognised: 1, new_folders: 1 },
      },
      "POST /nzb-library/suggest/apply": {
        status: 504,
        body: apiError("timeout", "The server took too long."),
      },
    });
    await user.click(await screen.findByRole("button", { name: "Suggest names" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(await within(dialog).findByRole("button", { name: "Apply to 1 entry" }));
    await waitFor(() => expect(api.find("POST", "/nzb-library/suggest/apply")).toHaveLength(1));
    await waitFor(() => expect(api.find("GET", "/nzb-library").length).toBeGreaterThan(1));
  });

  it("asks about one entry from its row", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry({ id: 1, name: proposal.name })] },
      "POST /nzb-library/suggest": {
        status: 200,
        body: { items: [], recognised: 0, new_folders: 0 },
      },
    });
    await pick(user, proposal.name, "Suggest a name…");
    expect(await screen.findByText(/Nothing to suggest/)).toBeTruthy();
    expect(api.find("POST", "/nzb-library/suggest")[0]?.body).toEqual({
      ids: [1],
      movie_folders: "none",
    });
  });
});

describe("sending a release on", () => {
  const targets = (over: Partial<Schemas["SendTargets"]> = {}) => ({
    status: 200,
    body: { clients: [], arrs: [], origin: "https://predatarr.lan:9797", ...over },
  });

  it("shows no Send button until something is set up to send to", async () => {
    page({ "GET /nzb-library": { status: 200, body: [entry()] }, "GET /send-targets": targets() });
    const user = userEvent.setup();
    await user.click(
      await screen.findByRole("button", { name: `More actions for ${entry().name}` }),
    );
    expect(screen.getByRole("menuitem", { name: "Rename…" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Send…" })).toBeNull();
  });

  it("sends an entry to a download client", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "GET /send-targets": targets({ clients: [{ id: 3, name: "SAB", kind: "sabnzbd" }] }),
      "POST /nzb-library/{id}/send": {
        status: 200,
        body: {
          ok: true,
          code: null,
          message: "Sent. The download client has it.",
          approved: null,
          rejections: [],
          entry_id: null,
        },
      },
    });
    await pick(user, entry().name, "Send…");
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByText(/skips the \*arr/)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Send" }));
    expect(await within(dialog).findByText(/The download client has it/)).toBeTruthy();
    expect(api.find("POST", "/nzb-library/1/send")[0]?.body).toEqual({
      target: { kind: "client", id: 3 },
    });
  });

  it("warns that a push skips the *arr's choice and shows its reasons", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": { status: 200, body: [entry()] },
      "GET /send-targets": targets({ arrs: [{ id: 2, name: "Radarr", kind: "radarr" }] }),
      "POST /nzb-library/{id}/send": {
        status: 200,
        body: {
          ok: true,
          code: null,
          message: "The *arr did not take the release.",
          approved: false,
          rejections: ["Not an upgrade"],
          entry_id: 1,
        },
      },
    });
    await pick(user, entry().name, "Send…");
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/skips the \*arr/)).toBeTruthy();
    expect(within(dialog).getByLabelText(/Address the \*arr reaches/)).toHaveProperty(
      "value",
      "https://predatarr.lan:9797",
    );
    await user.click(within(dialog).getByRole("button", { name: "Send" }));
    expect(await within(dialog).findByText("Not an upgrade")).toBeTruthy();
    expect(api.find("POST", "/nzb-library/1/send")[0]?.body).toEqual({
      target: { kind: "arr", id: 2, origin: null },
    });
    // A refusal is not done: it can be sent again, or elsewhere, and it reads as a warning.
    expect(within(dialog).getByRole("button", { name: "Send" })).toBeTruthy();
    expect(within(dialog).getByLabelText("Send to")).toHaveProperty("disabled", false);
    const status = within(dialog).getByRole("status");
    expect(status.className).toMatch(/tone-warn/);
  });
});

describe("a copy on this server", () => {
  const copy = (over: Partial<NonNullable<NzbEntry["offline"]>>) => ({
    state: "done",
    total: 100,
    done: 100,
    missing: 0,
    bytes: 4_000_000_000,
    error: null,
    ...over,
  });

  it("is what an entry needs to be watched: without one, its button downloads it", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": {
        status: 200,
        body: [
          entry(),
          entry({ id: 2, name: "Here", offline: copy({}) }),
          entry({ id: 3, name: "Coming", offline: copy({ state: "downloading", done: 42 }) }),
        ],
      },
      "PUT /nzb-library/{id}/offline": { status: 200, body: entry() },
    });
    expect(await screen.findByRole("link", { name: "Watch Here" })).toBeTruthy();
    expect(screen.getAllByRole("link", { name: /^Watch / })).toHaveLength(1);
    const coming = screen.getByRole<HTMLButtonElement>("button", {
      name: "Download Coming to this server",
    });
    expect(coming.disabled).toBe(true);
    await user.click(
      screen.getByRole("button", { name: `Download ${entry().name} to this server` }),
    );
    await waitFor(() => expect(api.find("PUT", "/nzb-library/1/offline")).toHaveLength(1));
  });

  it("is asked for and removed from the entry's menu", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": {
        status: 200,
        body: [entry(), entry({ id: 2, name: "Kept.Film", offline: copy({}) })],
      },
      "PUT /nzb-library/{id}/offline": { status: 200, body: entry() },
      "DELETE /nzb-library/{id}/offline": { status: 204 },
    });
    expect(await screen.findByText(/^On this server · /)).toBeTruthy();
    await pick(user, "Some.Movie.2020.1080p", "Download to this server");
    await waitFor(() => expect(api.find("PUT", "/nzb-library/1/offline")).toHaveLength(1));
    await pick(user, "Kept.Film", "Remove from this server");
    await waitFor(() => expect(api.find("DELETE", "/nzb-library/2/offline")).toHaveLength(1));
  });

  it("shows how far it is, what it lacks and why it failed, and offers to try again", async () => {
    const user = userEvent.setup();
    const api = page({
      "GET /nzb-library": {
        status: 200,
        body: [
          entry({ id: 1, name: "A", offline: copy({ state: "downloading", done: 42 }) }),
          entry({ id: 2, name: "B", offline: copy({ state: "queued", done: 0 }) }),
          entry({ id: 3, name: "C", offline: copy({ missing: 3 }) }),
          entry({ id: 4, name: "D", offline: copy({ state: "failed", error: "disk_full" }) }),
        ],
      },
      "PUT /nzb-library/{id}/offline": { status: 200, body: entry() },
    });
    expect(await screen.findByText("Downloading 42%")).toBeTruthy();
    expect(screen.getByText("Waiting to download")).toBeTruthy();
    expect(screen.getByText("On this server, 3 of 100 articles missing")).toBeTruthy();
    expect(screen.getByText("Download failed: the disk is full")).toBeTruthy();
    await pick(user, "D", "Try the download again");
    await waitFor(() => expect(api.find("PUT", "/nzb-library/4/offline")).toHaveLength(1));
  });
});
