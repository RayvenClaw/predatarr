import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { mockApi, type Reply } from "../../test/mockApi";
import { renderApp } from "../../test/render";

const LOAD = { timeout: 5_000 };
const STATUS = {
  enabled: true,
  running: false,
  next_run_at: 4_000_000_000,
  last_run: { started_at: 1_700_000_000, finished_at: 1_700_000_100, outcome: "ok", report: null },
  sources: {
    anilist: { last_ok_at: 1_700_000_000 },
    arm: { last_ok_at: 1_600_000_000, last_error_at: 1_700_000_000, last_error: "source_error" },
    kometa: {},
    fribb: {},
    kitsu: {},
    jikan: {},
  },
  lists: [],
  writes_last_24h: 3,
  max_adds_per_day: 25,
  counts: { proposed: 4, added: 2, season_monitored: 1, unmapped: 5, failed: 1, rejected: 6 },
};

function server(
  rules: unknown[],
  status: Reply = { status: 200, body: STATUS },
  instances: unknown[] = [],
) {
  return mockApi({
    "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
    "GET /instances": { status: 200, body: instances },
    "GET /stats": { status: 200, body: [] },
    "GET /discovery/status": status,
    "GET /discovery/rules": { status: 200, body: rules },
  });
}

describe("dashboard discovery card", () => {
  it("summarizes discovery with links into the Upcoming views", async () => {
    server([{ id: 1, position: 0, updated_at: 1, definition: { name: "x", sonarr: {} } }]);
    renderApp("/");
    const review = await screen.findByRole("link", { name: /4\s*To review/ }, LOAD);
    expect(review.getAttribute("href")).toBe("/upcoming");
    expect(screen.getByRole("link", { name: /3\s*Added/ }).getAttribute("href")).toBe(
      "/upcoming?view=done",
    );
    expect(
      screen.getByRole("link", { name: /5\s*Waiting for a mapping/ }).getAttribute("href"),
    ).toBe("/upcoming?view=waiting");
    // Counts what the tab lists: rejected and failed alike.
    expect(screen.getByRole("link", { name: /7\s*Rejected \/ failed/ }).getAttribute("href")).toBe(
      "/upcoming?view=rejected",
    );
    expect(
      screen.getByText("ARM failed on the last attempt. See Discovery for details."),
    ).toBeTruthy();
    expect(screen.getByText("3 / 25 Sonarr and Radarr changes in the last 24 h")).toBeTruthy();
    // The last and next check, each with its exact time.
    const when = screen.getByText(/^Checked/);
    expect([...when.querySelectorAll("time")].map((t) => t.getAttribute("datetime"))).toEqual([
      new Date(STATUS.last_run.started_at * 1000).toISOString(),
      new Date(STATUS.next_run_at * 1000).toISOString(),
    ]);
  });

  it("sits in the instance grid, so it takes a free column beside the instances", async () => {
    server([], undefined, [instance({ id: 1, name: "Movies" })]);
    renderApp("/");
    const card = await screen.findByRole("region", { name: "Upcoming anime" }, LOAD);
    const movies = screen.getByRole("region", { name: "Movies" });
    expect(card.parentElement?.parentElement).toBe(movies.parentElement?.parentElement);
  });

  it("names a check that did not end well in words", async () => {
    server([{ id: 1, position: 0, updated_at: 1, definition: { name: "x", sonarr: {} } }], {
      status: 200,
      body: { ...STATUS, last_run: { ...STATUS.last_run, outcome: "truncated" } },
    });
    renderApp("/");
    expect(await screen.findByText("Last check cut short", undefined, LOAD)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Rules and settings" }).getAttribute("href")).toBe(
      "/discovery",
    );
  });

  it("points to the setup when no rule exists", async () => {
    server([]);
    renderApp("/");
    expect(await screen.findByRole("link", { name: "Set up discovery" }, LOAD)).toBeTruthy();
    expect(screen.queryByRole("link", { name: /To review/ })).toBeNull();
  });

  it("stays out of the way when discovery can't be loaded", async () => {
    server([], {
      status: 500,
      body: { error: { code: "internal", message: "x", request_id: "r" } },
    });
    renderApp("/");
    expect(await screen.findByRole("heading", { name: "Dashboard" }, LOAD)).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole("heading", { name: "Upcoming anime" })).toBeNull(),
    );
  });
});
