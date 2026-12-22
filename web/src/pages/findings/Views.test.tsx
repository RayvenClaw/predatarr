import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderApp, renderPage } from "../../test/render";
import { SavedViewsCard } from "../dashboard/SavedViews";
import { ViewsMenu } from "./Views";

const VIEW = {
  id: 3,
  name: "Anime without German",
  query: "status=violation&audio_lacks=deu",
  sidebar: true,
  dashboard: true,
};

describe("Saved views", () => {
  it("saves the filters on screen under a name", async () => {
    const api = mockApi({
      "GET /views": { status: 200, body: [] },
      "POST /views": { status: 201, body: VIEW },
    });
    renderPage(<ViewsMenu query={VIEW.query} />, { path: `/findings?${VIEW.query}` });
    fireEvent.click(screen.getByRole("button", { name: /Views/ }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Save this view…" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByText("Give it a name.")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: " Mine " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("POST", "/views")[0]?.body).toEqual({
      name: "Mine",
      query: VIEW.query,
      sidebar: true,
      dashboard: false,
    });
  });

  it("opens a view, and offers to change the one shown", async () => {
    mockApi({ "GET /views": { status: 200, body: [VIEW] } });
    renderPage(<ViewsMenu query="" />, { path: "/findings" });
    fireEvent.click(screen.getByRole("button", { name: /Views/ }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /Anime without German/ }));
    expect(currentLocation()).toBe(`/findings?${VIEW.query}`);
    fireEvent.click(await screen.findByRole("button", { name: /View: Anime without German/ }));
    expect(screen.getByRole("menuitem", { name: "Change this view…" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Save this view…" })).toBeNull();
  });

  it("shows a pinned view with its count on the dashboard", async () => {
    const api = mockApi({
      "GET /views": { status: 200, body: [VIEW, { ...VIEW, id: 4, name: "x", dashboard: false }] },
      "GET /items/facets": { status: 200, body: { total: 1234 } },
    });
    renderPage(<SavedViewsCard />);
    const link = await screen.findByRole("link", { name: /1,234 Anime without German/ });
    expect(link.getAttribute("href")).toBe(`/findings?${VIEW.query}`);
    const asked = api.find("GET", "/items/facets")[0]?.url.searchParams;
    expect([asked?.get("status"), asked?.get("audio_lacks")]).toEqual(["violation", "deu"]);
  });

  it("lists it in the sidebar and marks it current", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin", role: "admin" } },
      "GET /views": { status: 200, body: [VIEW] },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": {
        status: 200,
        body: { total: 0, status: {}, kind: {}, instance: {}, blocked: 0, subs_unclear: 0 },
      },
    });
    renderApp(`/findings?${VIEW.query}`);
    const list = await screen.findByRole("list", { name: "Saved views" });
    const link = within(list).getByRole("link", { name: "Anime without German" });
    expect(link.getAttribute("aria-current")).toBe("page");
  });
});
