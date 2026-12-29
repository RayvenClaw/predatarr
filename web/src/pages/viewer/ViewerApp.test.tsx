import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { expectNoAxeViolations } from "../../test/axe";
import { mockApi } from "../../test/mockApi";
import { renderApp } from "../../test/render";

const entry = (id: number, name: string, folder_id: number) => ({
  id,
  name,
  folder_id,
  saved_at: id,
  posted_bytes: 1,
  poster_version: null,
  offline: { state: "done", total: 1, done: 1, missing: 0, bytes: 1, error: null },
});
const folder = (id: number, name: string, parent_id: number | null = null) => ({
  id,
  name,
  parent_id,
  is_default: id === 1,
});

function server() {
  return mockApi({
    "GET /auth/me": { status: 200, body: { kind: "user", name: "kid", role: "viewer" } },
    "GET /nzb-library": {
      status: 200,
      body: [
        entry(1, "Film One", 1),
        entry(2, "Cartoon", 2),
        { ...entry(3, "Not here", 1), offline: null },
      ],
    },
    "GET /nzb-library/folders": { status: 200, body: [folder(1, "Films"), folder(2, "Kids")] },
    "GET /watch/progress": {
      status: 200,
      body: [{ library_id: 1, seconds: 30, duration: 120, updated_at: 1, watched: false }],
    },
    "GET /auth/2fa": { status: 200, body: { enabled: false } },
    "GET /auth/passkeys": { status: 200, body: [] },
  });
}

describe("the viewer's app", () => {
  it("shows the library to watch from, and nothing of the rest", async () => {
    const api = server();
    renderApp("/");
    const films = await screen.findByRole("list", { name: "Films and episodes" });
    expect(within(films).getAllByRole("link")).toHaveLength(2);
    expect(await screen.findByRole("progressbar", { name: "25% watched" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Findings" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Kids" }));
    await waitFor(() => expect(within(films).queryByText("Film One")).toBeNull());
    const link = screen.getByRole("link", { name: /Cartoon/ });
    expect(link.getAttribute("href")).toBe("/watch/library/2?back=%2Fnzb-library%3Ffolder%3D2");
    fireEvent.change(screen.getByLabelText("Search the library"), { target: { value: "film" } });
    expect(await screen.findByRole("link", { name: /Film One/ })).toBeTruthy();
    // Nothing the server would refuse a viewer is even asked for, the live events included.
    const paths = new Set(api.calls.map((c) => c.path));
    expect([...paths].sort()).toEqual([
      "/auth/me",
      "/nzb-library",
      "/nzb-library/folders",
      "/watch/progress",
    ]);
    await expectNoAxeViolations();
  });

  it("sends any other address to the library, and has their own account", async () => {
    server();
    renderApp("/settings/access");
    expect(await screen.findByRole("list", { name: "Films and episodes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Account" }));
    expect(await screen.findByRole("heading", { name: "Password" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Users" })).toBeNull();
  });
});
