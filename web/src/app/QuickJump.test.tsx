import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../test/fixtures";
import { mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";
import { jumpsFor, type Jump } from "./QuickJump";

const ME = { kind: "user", name: "admin" };

describe("quick jump", () => {
  it("offers a findings search first, then names that contain the query, prefixes first", () => {
    const named: Jump[] = [
      { key: "i:1", label: "Movies 4K", kind: "Instance", to: "/instances/1" },
      { key: "t:1", label: "German household", kind: "Target", to: "/targets/1" },
    ];
    expect(jumpsFor("", named).map((j) => j.label)[0]).toBe("Dashboard");
    const hits = jumpsFor("ho", named);
    expect(hits[0]?.to).toBe("/findings?q=ho");
    expect(hits.map((j) => j.label)).toEqual([
      "Search findings for “ho”",
      // No label starts with "ho"; both contain it.
      "German household",
    ]);
    expect(jumpsFor("mov", named).map((j) => j.label)).toEqual([
      "Search findings for “mov”",
      "Movies 4K",
    ]);
    expect(
      jumpsFor("in", named)
        .map((j) => j.label)
        .slice(1, 4),
    ).toEqual(["Indexers", "Index sync", "Instances"]);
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
    fireEvent.change(box, { target: { value: "fil" } });
    const results = screen.getByRole("listbox", { name: "Results" });
    // The search comes first; Down moves to the instance.
    await within(results).findByRole("option", { name: /Films/ });
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(within(results).getByRole("option", { selected: true }).textContent).toContain("Films");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    fireEvent.change(box, { target: { value: "matrix" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(
      await screen.findByRole("heading", { name: "Findings" }, { timeout: 5_000 }),
    ).toBeTruthy();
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
    const search = await screen.findByLabelText("Search titles", {}, { timeout: 5_000 });
    fireEvent.keyDown(document.body, { key: "/" });
    expect(document.activeElement).toBe(search);
    search.blur();
    const sort = screen.getByLabelText("Sort");
    sort.focus();
    fireEvent.keyDown(sort, { key: "/" });
    expect(document.activeElement).toBe(sort);
  });
});
