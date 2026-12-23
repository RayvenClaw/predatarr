import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { StuckPage } from "./StuckPage";

const title = (over = {}) => ({
  instance_id: 1,
  instance_name: "Sonarr",
  media: "series",
  title: "Kite Club",
  year: null,
  series_arr_id: 7,
  items: 29,
  seasons: [1],
  untagged: 0,
  searches: 87,
  last_searched_at: null,
  item_ids: [11, 12],
  ...over,
});
const CAUSES = [
  { cause: "long_shot", blocked: false, items: 300, titles: 40, searches: 900 },
  { cause: "no_dub", blocked: true, items: 60, titles: 9, searches: 0 },
  { cause: "looping", blocked: false, items: 54, titles: 3, searches: 162 },
];

function server(titles: Record<string, unknown[]>, extra = {}) {
  return mockApi({
    "GET /stuck": (c: Call) => ({
      status: 200,
      body: {
        total: 414,
        causes: CAUSES,
        titles: titles[c.url.searchParams.get("cause") ?? ""] ?? [],
        next_offset: null,
      },
    }),
    "GET /instances": { status: 200, body: [] },
    "GET /languages": { status: 200, body: [{ code: "deu", name: "German" }] },
    ...extra,
  });
}

const open = (cause?: string) =>
  renderPage(<StuckPage />, { path: `/stuck${cause ? `?cause=${cause}` : ""}`, route: "/stuck" });

describe("Why stuck", () => {
  it("counts the findings per reason and lists the titles of the one picked", async () => {
    server({ no_dub: [title({ title: "Dubless" })] });
    open();
    expect(await screen.findByText(/414 open findings/)).toBeTruthy();
    const causes = screen.getByRole("group", { name: "Causes" });
    expect(within(causes).getAllByRole("button")).toHaveLength(3);
    fireEvent.click(within(causes).getByRole("button", { name: /No release in the wanted/ }));
    expect(await screen.findByRole("link", { name: /Dubless/ })).toBeTruthy();
    expect(currentLocation()).toBe("/stuck?cause=no_dub");
    expect(screen.getByRole("link", { name: "Open in the Library" }).getAttribute("href")).toBe(
      "/library?q=Dubless",
    );
  });

  it("offers a loop of untagged files the one answer that ends it", async () => {
    const api = server(
      { looping: [title({ untagged: 29 }), title({ title: "Other", series_arr_id: 8 })] },
      { "PUT /items/{id}/audio-language": { status: 200, body: { files: 29 } } },
    );
    open("looping");
    expect(await screen.findByRole("button", { name: "Try again: Other" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Set the audio language of Kite Club" }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByRole("option", { name: "German" });
    fireEvent.change(within(dialog).getByLabelText("The untagged audio is"), {
      target: { value: "deu" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Kite Club: 29 files updated.")).toBeTruthy();
    expect(api.find("PUT", "/items/11/audio-language")[0]?.body).toEqual({
      language: "deu",
      scope: "title",
    });
  });

  it("tries the items of a title again", async () => {
    const api = server(
      { looping: [title()] },
      { "POST /items/actions": { status: 200, body: { affected: 2 } } },
    );
    open("looping");
    fireEvent.click(await screen.findByRole("button", { name: "Try again: Kite Club" }));
    await waitFor(() =>
      expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
        action: "reset",
        item_ids: [11, 12],
      }),
    );
    // What it says is out of date now.
    await waitFor(() => expect(api.find("GET", "/stuck")).toHaveLength(2));
  });

  it("ignores a series as a whole and a movie by itself", async () => {
    const api = server(
      {
        long_shot: [
          title(),
          title({ media: "movie", title: "Film", series_arr_id: null, seasons: [], item_ids: [5] }),
        ],
      },
      {
        "PUT /instances/{id}/series/{series}/ignore": { status: 200, body: {} },
        "POST /items/actions": { status: 200, body: { affected: 1 } },
      },
    );
    open("long_shot");
    for (const name of ["Kite Club", "Film"]) {
      fireEvent.click(await screen.findByRole("button", { name: `Ignore ${name}` }));
      const dialog = await screen.findByRole("dialog");
      fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
      expect(await screen.findByText(`${name} is ignored.`)).toBeTruthy();
    }
    expect(api.find("PUT", "/instances/1/series/7/ignore")).toHaveLength(1);
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
      action: "ignore",
      item_ids: [5],
    });
  });
});
