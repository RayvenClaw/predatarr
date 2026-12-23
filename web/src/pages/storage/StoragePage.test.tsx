import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { StoragePage } from "./StoragePage";

const GB = 1024 ** 3;
const title = (over = {}) => ({
  id: 6,
  instance_id: 1,
  instance_name: "Radarr",
  media: "movie",
  title: "Huge",
  year: 2001,
  qualities: ["Bluray-1080p"],
  files: 1,
  bytes: 60 * GB,
  bytes_per_hour: 30 * GB,
  times_usual: 5,
  extra_bytes: 48 * GB,
  ...over,
});
const group = (id: number | null, name: string, gb: number) => ({
  id,
  name,
  files: 3,
  bytes: gb * GB,
  bytes_per_hour: 6 * GB,
});

function server(titles: unknown[] = [title()], over = {}) {
  return mockApi({
    "GET /library/storage": {
      status: 200,
      body: {
        files: 8,
        bytes: 195 * GB,
        bytes_per_hour: 7 * GB,
        total: titles.length,
        instances: [group(1, "Radarr", 120)],
        qualities: [group(null, "Bluray-1080p", 120), group(null, "HDTV-720p", 50)],
        targets: [group(0, "No target", 135), group(3, "German", 60)],
        titles,
        next_offset: null,
        ...over,
      },
    },
    "GET /instances": { status: 200, body: [] },
  });
}

const open = (search = "") =>
  renderPage(<StoragePage />, { path: `/storage${search}`, route: "/storage" });

describe("Storage", () => {
  it("speaks of a single file in the singular", async () => {
    server([title()], { files: 1, bytes: 60 * GB });
    open();
    expect(await screen.findByText(/^1 file takes 60\.0 GB, /)).toBeTruthy();
  });

  it("lists the largest titles and says how far above the usual size each is", async () => {
    server([title(), title({ id: 7, title: "Plain", times_usual: 1.1, extra_bytes: GB })]);
    open();
    const table = await screen.findByRole("table", { name: "Titles" });
    const row = (name: RegExp) => within(within(table).getByRole("row", { name }));
    expect(row(/Huge/).getByRole("link", { name: "Huge (2001)" }).getAttribute("href")).toBe(
      "/library/6",
    );
    expect(row(/Huge/).getByText("5× usual")).toBeTruthy();
    expect(row(/Huge/).getByText("48.0 GB more")).toBeTruthy();
    expect(row(/Plain/).getByText("Usual size")).toBeTruthy();
    expect(screen.getByText("8 files take 195.0 GB, 7.0 GB per hour of video.")).toBeTruthy();
    // One instance needs no list of its own.
    expect(screen.queryByRole("region", { name: "By instance" })).toBeNull();
  });

  it("filters by the quality or target pressed, and clears it when pressed again", async () => {
    const api = server();
    open();
    const none = await screen.findByRole("button", { name: /^No target/ });
    fireEvent.click(none);
    expect(currentLocation()).toBe("/storage?target=0");
    await waitFor(() =>
      expect(api.find("GET", "/library/storage").at(-1)?.url.searchParams.get("target")).toBe("0"),
    );
    fireEvent.click(await screen.findByRole("button", { name: /^HDTV-720p/ }));
    expect(currentLocation()).toBe("/storage?target=0&quality=HDTV-720p");
    const pressed = await screen.findByRole("button", { name: /^No target/, pressed: true });
    fireEvent.click(pressed);
    expect(currentLocation()).toBe("/storage?quality=HDTV-720p");
  });

  it("shows the six largest groups first, the chosen one always, and the rest on request", async () => {
    const qualities = Array.from({ length: 9 }, (_, i) => group(null, `Q${i}`, 90 - i));
    server([title()], { qualities });
    open("?quality=Q8");
    const list = await screen.findByRole("region", { name: "By quality" });
    expect(within(list).getAllByRole("button", { name: /^Q/ })).toHaveLength(7);
    expect(within(list).getByRole("button", { name: /^Q8/, pressed: true })).toBeTruthy();
    fireEvent.click(within(list).getByRole("button", { name: "Show all 9" }));
    expect(within(list).getAllByRole("button", { name: /^Q/ })).toHaveLength(9);
  });

  it("keeps the order in the address", async () => {
    const api = server();
    open();
    fireEvent.change(await screen.findByLabelText("Order"), { target: { value: "extra" } });
    expect(currentLocation()).toBe("/storage?sort=extra");
    await waitFor(() =>
      expect(api.find("GET", "/library/storage").at(-1)?.url.searchParams.get("sort")).toBe(
        "extra",
      ),
    );
  });

  it("tells an empty library from a filter without a match", async () => {
    const empty = { files: 0, bytes: 0, bytes_per_hour: null, qualities: [], targets: [] };
    server([], empty);
    const { unmount } = open();
    expect(await screen.findByText("No files yet")).toBeTruthy();
    unmount();
    open("?q=zzz");
    expect(await screen.findByText("No file matches")).toBeTruthy();
  });
});
