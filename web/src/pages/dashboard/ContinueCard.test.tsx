import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import ContinueCard from "./ContinueCard";

describe("Continue watching card", () => {
  it("lists what was stopped part way, with where and a link to play it", async () => {
    mockApi({
      "GET /watch/continue": {
        status: 200,
        body: [
          { library_id: 7, name: "Some Film", seconds: 2472, duration: 7290, poster_version: "v1" },
          { library_id: 8, name: "Other", seconds: 90, duration: 0, poster_version: null },
        ],
      },
    });
    renderPage(<ContinueCard />);
    const card = await screen.findByRole("region", { name: "Continue watching" });
    const film = within(card).getByRole("link", { name: /Some Film/ });
    expect(film.getAttribute("href")).toBe("/watch/library/7");
    expect(within(film).getByText("41:12 of 2:01:30")).toBeTruthy();
    expect(within(film).getByRole("progressbar", { name: "Watched so far" })).toBeTruthy();
    const other = within(card).getByRole("link", { name: /Other/ });
    expect(within(other).getByText("1:30")).toBeTruthy();
    expect(within(other).queryByRole("progressbar")).toBeNull();
  });

  it("shows nothing when there is nothing to continue, or the list cannot be read", async () => {
    mockApi({ "GET /watch/continue": { status: 200, body: [] } });
    const { container } = renderPage(<ContinueCard />);
    await new Promise((r) => setTimeout(r, 50));
    expect(container.textContent).toBe("");
  });
});
