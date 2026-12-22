import { fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PHONE } from "../../lib/hooks";
import { indexer } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { IndexersPage } from "./IndexersPage";

afterEach(() => vi.unstubAllGlobals());

function phoneScreen() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE,
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
}

describe("indexers page on a phone", () => {
  it("keeps Add indexer in reach and puts the other actions in a More menu", async () => {
    phoneScreen();
    mockApi({ "GET /indexers": { status: 200, body: [indexer()] } });
    renderPage(<IndexersPage />);
    const header = (await screen.findByRole("heading", { level: 1, name: "Indexers" })).closest(
      "header",
    ) as HTMLElement;
    expect(within(header).getByRole("button", { name: /Add indexer/ })).toBeTruthy();
    // Not four buttons in two rows: the rest are not links in the header.
    expect(within(header).queryByRole("link", { name: "Request log" })).toBeNull();
    fireEvent.click(within(header).getByRole("button", { name: "More" }));
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: "Test all" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Client keys" })).toBeTruthy();
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Request log" }));
    expect(currentLocation()).toBe("/indexers/requests");
  });
});
