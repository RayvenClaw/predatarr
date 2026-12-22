import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Modal } from "../components/ui";
import { useLeaveGuard } from "../lib/hooks";
import { instance } from "../test/fixtures";
import { mockApi } from "../test/mockApi";
import { currentLocation, renderApp, renderPage } from "../test/render";
import type { LibraryEntry } from "../pages/library/model";
import { jumpsFor, QuickJump, type Jump } from "./QuickJump";

const ME = { kind: "user", name: "admin" };

const title = (id: number, name: string, over: Partial<LibraryEntry> = {}) =>
  ({
    id,
    title: name,
    year: 1999,
    media: "movie",
    instance_id: 1,
    instance_name: "Radarr",
    ...over,
  }) as LibraryEntry;

describe("quick jump", () => {
  it("offers names that start with the query, then a findings search, then other matches", () => {
    const named: Jump[] = [
      { key: "i:1", label: "Movies 4K", kind: "Instance", to: "/instances/1" },
      { key: "t:1", label: "German household", kind: "Target", to: "/targets/1" },
    ];
    // Nothing typed: every page and action, Settings included.
    const all = jumpsFor("", named).map((j) => j.label);
    expect(all[0]).toBe("Dashboard");
    expect(all).toContain("Settings");
    expect(all).toContain("Add an instance");
    expect(all).not.toContain("Movies 4K");
    // No label starts with "ho": the search comes first.
    expect(jumpsFor("ho", named).map((j) => j.label)).toEqual([
      "Search findings for “ho”",
      "German household",
    ]);
    expect(jumpsFor("ho", named)[0]?.to).toBe("/findings?q=ho");
    // A page name wins over a findings search, so "set" + Enter opens Settings.
    expect(jumpsFor("set", named)[0]?.to).toBe("/settings");
    // Pages with no item in the navigation are found too.
    expect(jumpsFor("request", named)[0]?.to).toBe("/indexers/requests");
    expect(jumpsFor("prowlarr i", named)[0]?.to).toBe("/indexers/import");
    // So are the pages of Settings, by name and by what is on them.
    expect(jumpsFor("conn", named)[0]?.to).toBe("/settings/connections");
    expect(jumpsFor("backups", named).map((j) => j.to)).toContain("/settings/data");
    expect(jumpsFor("password", named).map((j) => j.to)).toContain("/settings/account");
    // A page whose description has a word starting with the query comes after the search.
    expect(jumpsFor("mov", named).map((j) => j.label)).toEqual([
      "Movies 4K",
      "Search findings for “mov”",
      "Library",
      "Findings",
      "Add a title",
    ]);
    expect(jumpsFor("subtitle", named).map((j) => j.label)).toContain("Targets");
    expect(
      jumpsFor("in", named)
        .map((j) => j.label)
        .slice(0, 5),
    ).toEqual([
      "Indexers",
      "Index sync",
      "Indexer statistics",
      "Instances",
      "Search findings for “in”",
    ]);
  });

  it("lists library titles under the findings search, and the rest of a long result", () => {
    const named: Jump[] = [{ key: "t:1", label: "Matrix fans", kind: "Target", to: "/targets/1" }];
    const items = [
      title(7, "The Matrix"),
      title(8, "Matrix Show", { media: "series", year: null, instance_name: "Sonarr" }),
    ];
    const jumps = jumpsFor("matrix", named, { items, total: 2 });
    expect(jumps.map((j) => j.label)).toEqual([
      "Matrix fans",
      "Search findings for “matrix”",
      "The Matrix (1999)",
      "Matrix Show",
    ]);
    expect(jumps[2]).toMatchObject({ kind: "Movie", hint: "Radarr", to: "/library/7" });
    expect(jumps[3]).toMatchObject({ kind: "Series", hint: "Sonarr", to: "/library/8" });

    const more = jumpsFor("a b", [], { items, total: 40 }).at(-1);
    expect(more?.label).toBe("All 40 matches in the Library");
    expect(more?.to).toBe("/library?q=a+b");
  });

  it("finds a library title and keeps the highlight on its option as titles arrive", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Azebra" })] },
      "GET /targets": { status: 200, body: [] },
      "GET /library": { status: 200, body: { items: [title(7, "Zebra")], total: 1, offset: 0 } },
    });
    renderPage(<QuickJump open onOpenChange={() => {}} />, { path: "/history" });
    const box = await screen.findByRole("combobox", { name: "Go to" });
    await screen.findByRole("option", { name: /Dashboard/ });
    fireEvent.change(box, { target: { value: "zeb" } });
    await screen.findByRole("option", { name: "Azebra" });
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(screen.getByRole("option", { selected: true }).textContent).toContain("Azebra");

    await screen.findByRole("option", { name: "Zebra (1999)" });
    expect(screen.getByRole("option", { selected: true }).textContent).toContain("Azebra");
    const asked = api.find("GET", "/library")[0]?.url.searchParams;
    expect(asked?.get("q")).toBe("zeb");
    expect(asked?.get("sort")).toBe("match");

    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(screen.getByRole("option", { selected: true }).textContent).toContain("Zebra");
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(currentLocation()).toBe("/library/7"));
  });

  it("asks the library nothing for one character", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<QuickJump open onOpenChange={() => {}} />, { path: "/history" });
    const box = await screen.findByRole("combobox", { name: "Go to" });
    fireEvent.change(box, { target: { value: "f" } });
    await new Promise((done) => setTimeout(done, 300));
    expect(api.find("GET", "/library")).toEqual([]);
  });

  it("opens with Ctrl+K and goes where Enter points, by keyboard alone", async () => {
    const api = mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Films" })] },
      "GET /stats": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { total: 0, status: {}, kind: {}, instance: {} } },
      "GET /languages": { status: 200, body: [] },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const box = await screen.findByRole("combobox", { name: "Go to" });
    fireEvent.change(box, { target: { value: "films" } });
    const results = screen.getByRole("listbox", { name: "Results" });
    // The instance whose name starts with it comes first; Down moves to the search.
    await within(results).findByRole("option", { name: /Films/ });
    expect(within(results).getByRole("option", { selected: true }).textContent).toContain("Films");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(within(results).getByRole("option", { selected: true }).textContent).toContain(
      "Search findings",
    );
    fireEvent.change(box, { target: { value: "matrix" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(await screen.findByRole("heading", { name: "Findings" })).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Go to" })).toBeNull();
    await waitFor(() =>
      expect(api.find("GET", "/items").some((c) => c.url.searchParams.get("q") === "matrix")).toBe(
        true,
      ),
    );
  });

  it("focuses the page's search with /, but not while typing elsewhere", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { total: 0, status: {}, kind: {}, instance: {} } },
      "GET /languages": { status: 200, body: [] },
    });
    renderApp("/findings");
    const search = await screen.findByLabelText("Search titles");
    fireEvent.keyDown(document.body, { key: "/" });
    expect(document.activeElement).toBe(search);
    search.blur();
    const sort = screen.getByLabelText("Sort");
    sort.focus();
    fireEvent.keyDown(sort, { key: "/" });
    expect(document.activeElement).toBe(sort);
  });

  describe("keyboard", () => {
    afterEach(() => vi.restoreAllMocks());

    async function open() {
      mockApi({
        "GET /instances": { status: 200, body: [] },
        "GET /targets": { status: 200, body: [] },
      });
      renderPage(<QuickJump open onOpenChange={() => {}} />, { path: "/history" });
      return screen.findByRole("combobox", { name: "Go to" });
    }

    it("keeps the highlighted option in view", async () => {
      const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
      const box = await open();
      // Up from the first option wraps to the last, below the fold on a short screen.
      fireEvent.keyDown(box, { key: "ArrowUp" });
      const last = screen.getByRole("option", { selected: true });
      expect(last.textContent).toContain("New target");
      expect(scroll.mock.contexts.at(-1)).toBe(last);
      expect(scroll).toHaveBeenLastCalledWith({ block: "nearest" });
    });

    it("leaves keys to an IME while it composes", async () => {
      const box = await open();
      fireEvent.change(box, { target: { value: "set" } });
      fireEvent.keyDown(box, { key: "Enter", isComposing: true });
      fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
      fireEvent.keyDown(box, { key: "ArrowDown", isComposing: true });
      expect(currentLocation()).toBe("/history");
      expect(screen.getByRole("option", { selected: true }).textContent).toContain("Settings");
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(currentLocation()).toBe("/settings"));
    });

    it("keeps focus in the input, off the scrolling list", async () => {
      await open();
      const list = screen.getByRole("listbox", { name: "Results" });
      // Not a Tab stop of its own (browsers make a scrolling box one)…
      expect(list.getAttribute("tabindex")).toBe("-1");
      // …and a press on it (an option, the scrollbar) does not move focus there.
      expect(fireEvent.mouseDown(list)).toBe(false);
    });
  });

  describe("with unsaved changes", () => {
    afterEach(() => vi.restoreAllMocks());

    function DirtyForm() {
      useLeaveGuard(true);
      const [open, setOpen] = useState(true);
      return <QuickJump open={open} onOpenChange={setOpen} />;
    }

    async function jump(query: string) {
      mockApi({
        "GET /instances": { status: 200, body: [] },
        "GET /targets": { status: 200, body: [] },
      });
      renderPage(<DirtyForm />, { path: "/targets/new" });
      const box = await screen.findByRole("combobox", { name: "Go to" });
      fireEvent.change(box, { target: { value: query } });
      fireEvent.keyDown(box, { key: "Enter" });
    }

    it.each([
      ["Stay", "/targets/new"],
      ["Leave", "/settings"],
    ])("asks before jumping away (%s)", async (answer, where) => {
      await jump("set");
      fireEvent.click(await screen.findByRole("button", { name: answer }));
      await waitFor(() => expect(currentLocation()).toBe(where));
      expect(screen.queryByRole("combobox", { name: "Go to" })).toBeNull();
    });

    it("does not ask for a jump to the page it is on", async () => {
      await jump("new target");
      await waitFor(() => expect(screen.queryByRole("combobox", { name: "Go to" })).toBeNull());
      expect(screen.queryByRole("alertdialog", { name: /Leave without saving/ })).toBeNull();
    });

    /** A form in a dialog held in the query string, as "Add an instance" is, with input typed. */
    function DirtyDialog() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <Modal open onOpenChange={() => {}} title="Add an instance" dirty>
            <input aria-label="API key" defaultValue="abc" />
          </Modal>
          <QuickJump open={open} onOpenChange={setOpen} />
        </>
      );
    }

    async function jumpFromDialog(query: string) {
      mockApi({
        "GET /instances": { status: 200, body: [] },
        "GET /targets": { status: 200, body: [] },
      });
      renderPage(<DirtyDialog />, { path: "/instances?add=1" });
      const box = await screen.findByRole("combobox", { name: "Go to" });
      fireEvent.change(box, { target: { value: query } });
      fireEvent.keyDown(box, { key: "Enter" });
    }

    it("asks before a jump drops a dialog's unsaved input", async () => {
      await jumpFromDialog("dashboard");
      fireEvent.click(await screen.findByRole("button", { name: "Stay" }));
      await waitFor(() => expect(screen.queryByRole("combobox", { name: "Go to" })).toBeNull());
      expect(currentLocation()).toBe("/instances?add=1");
    });

    it("asks before a jump to the same page drops the query string that holds a dialog", async () => {
      await jumpFromDialog("instances");
      fireEvent.click(await screen.findByRole("button", { name: "Leave" }));
      await waitFor(() => expect(currentLocation()).toBe("/instances"));
    });

    it("does not ask for a jump to the very address it is on", async () => {
      await jumpFromDialog("add an instance");
      await waitFor(() => expect(screen.queryByRole("combobox", { name: "Go to" })).toBeNull());
      expect(screen.queryByRole("alertdialog", { name: /Leave without saving/ })).toBeNull();
    });
  });
});
