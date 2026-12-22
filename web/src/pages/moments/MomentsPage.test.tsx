import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { MomentsPage } from "./MomentsPage";

const moment = (over = {}) => ({
  id: 5,
  at_ms: 3_723_000,
  note: "The twist",
  created_at: 1_700_000_000,
  library_id: 7,
  name: "Film",
  video: null,
  poster_version: null,
  ...over,
});

function setup(list: unknown[]) {
  let now = list;
  const api = mockApi({
    "GET /moments": () => ({ status: 200, body: now }),
    "PATCH /moments/{id}": { status: 204 },
    "DELETE /moments/{id}": () => {
      now = [];
      return { status: 204 };
    },
  });
  renderPage(<MomentsPage />);
  return api;
}

describe("the list of moments", () => {
  it("links each to its spot and names the episode of a pack", async () => {
    setup([
      moment(),
      moment({ id: 6, note: "", library_id: 8, name: "Pack", video: "dir/Show.S01E02.mkv" }),
    ]);
    const list = await screen.findByRole("list", { name: "Moments" });
    const links = within(list).getAllByRole("link");
    expect(links.map((l) => l.getAttribute("href"))).toEqual([
      "/watch/library/7?from=moments&moment=5",
      "/watch/library/8?from=moments&moment=6",
    ]);
    expect(links[0]?.textContent).toContain("1:02:03 The twist");
    expect(links[1]?.textContent).toContain("No noteShow.S01E02.mkv");
  });

  it("finds by note and name", async () => {
    setup([moment(), moment({ id: 6, note: "Song", name: "Other" })]);
    fireEvent.change(await screen.findByLabelText("Search your moments"), {
      target: { value: "other song" },
    });
    await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(1));
    expect(screen.getByText("Other")).toBeTruthy();
  });

  it("changes a note and deletes after asking", async () => {
    const api = setup([moment()]);
    fireEvent.click(await screen.findByRole("button", { name: /^Change the note/ }));
    const dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Note"), { target: { value: " New " } });
    fireEvent.submit(within(dialog).getByLabelText("Note"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.find("PATCH", "/moments/5")[0]?.body).toEqual({ note: "New" });

    fireEvent.click(screen.getByRole("button", { name: /^Delete the moment/ }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("No moments yet")).toBeTruthy();
    expect(api.find("DELETE", "/moments/5")).toHaveLength(1);
  });
});
