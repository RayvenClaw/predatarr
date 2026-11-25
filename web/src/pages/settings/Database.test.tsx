import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { SettingsPage } from "./SettingsPage";

const GB = 1 << 30;

const part = (over: Record<string, unknown>) => ({
  id: "x",
  label: "X",
  what: "What X holds.",
  place: "database",
  bytes: 0,
  rows: null,
  counted_bytes: null,
  limit_bytes: null,
  limit_rows: null,
  limit: "No limit of its own.",
  when_full: "Nothing is deleted.",
  ...over,
});

const STORAGE = {
  disk: { total_bytes: 100 * GB, free_bytes: 40 * GB, low: false },
  database_bytes: 3 * GB,
  reusable_bytes: GB / 2,
  total_bytes: 8 * GB,
  when_disk_full: "predatarr reports disk low once free space is under 512.0 MB.",
  parts: [
    part({
      id: "logs",
      label: "Stored warnings and errors",
      bytes: 1000,
      rows: 5,
      limit_rows: 20000,
    }),
    part({
      id: "indexer_cache",
      label: "Indexer answers",
      bytes: 2 * GB,
      counted_bytes: GB / 2,
      limit_bytes: GB,
      limit: "1 GB of answers.",
      when_full: "The answers used least recently are deleted.",
    }),
    part({
      id: "covers",
      label: "Library covers",
      place: "files",
      bytes: 3 * GB,
      when_full: "A cover that cannot be saved is fetched again.",
    }),
  ],
};

const ME = { kind: "user", name: "admin" };

function render() {
  return renderPage(<SettingsPage />, { path: "/settings/database", route: "/settings/:group" });
}

describe("Settings → Database", () => {
  it("lists the parts biggest first with their limits and what happens when they are full", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /system/storage": { status: 200, body: STORAGE },
    });
    render();
    const table = await screen.findByRole("table", { name: "What uses the space" });
    const names = within(table)
      .getAllByRole("rowheader")
      .map((h) => h.textContent ?? "");
    expect(names[0]).toContain("Library covers");
    expect(names[1]).toContain("Indexer answers");
    expect(names[2]).toContain("Stored warnings and errors");
    // A byte limit shows what it counts against the limit, and a meter at that share.
    const cache = within(table).getByRole("progressbar", {
      name: "Indexer answers against its limit",
    });
    expect(cache.getAttribute("aria-valuenow")).toBe(String(GB / 2));
    expect(cache.getAttribute("aria-valuemax")).toBe(String(GB));
    expect(within(table).getByText("512.0 MB of 1.0 GB")).toBeTruthy();
    expect(within(table).getByText("The answers used least recently are deleted.")).toBeTruthy();
    // A row limit counts rows; a part with no limit has no meter.
    expect(within(table).getByText("5 of 20,000")).toBeTruthy();
    expect(within(table).getAllByRole("progressbar")).toHaveLength(2);
    expect(within(table).getAllByText("No limit of its own.")).toHaveLength(1 + 1);
  });

  it("says where each limit is changed, and holds the retention and snapshot cards", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /system/storage": {
        status: 200,
        body: {
          ...STORAGE,
          parts: [part({ id: "audit", label: "Audit log", bytes: 5 })],
        },
      },
      "GET /retention": { status: 200, body: {} },
    });
    render();
    const table = await screen.findByRole("table", { name: "What uses the space" });
    const link = within(table).getByRole("link", { name: "Data retention" });
    expect(link.getAttribute("href")).toContain("#settings-retention");
    expect(await screen.findByRole("region", { name: "Data retention" })).toBeTruthy();
  });

  it("shows the volume and what happens when it runs out", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /system/storage": { status: 200, body: STORAGE },
    });
    render();
    const card = await screen.findByRole("region", { name: "Storage" });
    expect(await within(card).findByText("8.0 GB")).toBeTruthy();
    expect(within(card).getByText(/40\.0 GB free of 100\.0 GB/)).toBeTruthy();
    expect(within(card).getByText(/512\.0 MB is free inside it/)).toBeTruthy();
    expect(within(card).getByText(/reports disk low/)).toBeTruthy();
    expect(
      within(card)
        .getByRole("progressbar", { name: "Data volume in use" })
        .getAttribute("aria-valuenow"),
    ).toBe(String(60 * GB));
  });

  it("says so when the measurement fails", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /system/storage": { status: 500, body: apiError("internal", "Something went wrong.") },
    });
    render();
    expect(await screen.findAllByText("Could not measure the storage")).toHaveLength(2);
  });
});
