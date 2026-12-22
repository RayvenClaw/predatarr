import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { formatBytes } from "../../lib/format";
import { StreamsPage } from "./StreamsPage";

const provider = (over = {}) => ({
  name: "news",
  in_use: 3,
  idle: 2,
  max_connections: 20,
  breaker: "closed",
  retry_in_ms: null,
  hold_ms: null,
  throttled: 4,
  dials_ok: 9,
  dials_failed: 1,
  broken_returns: 0,
  last_error_at: null,
  backup: false,
  quota: null,
  ...over,
});

const stream = (over = {}) => ({
  id: "abc",
  phase: "ready",
  created_at: 1_700_000_000,
  ended_at: null,
  ended_by: null,
  failure_code: null,
  failure_message: null,
  bytes_read: 3 * 1024 * 1024,
  packing: "rar",
  on_disk: "none",
  health: "degraded",
  mine: true,
  ...over,
});

const status = (over = {}) => ({
  built: true,
  built_at: 1,
  matches_settings: true,
  streams_per_user: 1,
  streams_total: 4,
  providers: [provider()],
  fetch: {
    fetched: 1200,
    cache_hits: 300,
    missing: 2,
    unavailable: 1,
    retries: 5,
    waits: 6,
    in_flight: 7,
    cache_bytes: 1024,
    cache_capacity_bytes: 2048,
  },
  running: [],
  ended: [],
  ...over,
});

const answer = (body: unknown) => mockApi({ "GET /usenet/status": { status: 200, body } });

describe("streams page", () => {
  it("links a running stream to its player and describes it", async () => {
    answer(status({ running: [stream()] }));
    renderPage(<StreamsPage />, { path: "/streams" });
    const card = await screen.findByRole("region", { name: "Running streams" });
    const link = within(card).getByRole("link", { name: "Playing" });
    expect(link.getAttribute("href")).toBe("/watch/abc");
    expect(within(card).getByText("RAR")).toBeTruthy();
    expect(within(card).getByText("Gaps")).toBeTruthy();
    expect(within(card).getByText("3.0 MB")).toBeTruthy();
  });

  it("does not link another user's stream, which only its owner can open", async () => {
    answer(status({ running: [stream({ mine: false })] }));
    renderPage(<StreamsPage />, { path: "/streams" });
    const card = await screen.findByRole("region", { name: "Running streams" });
    expect(within(card).getByText("Playing")).toBeTruthy();
    expect(within(card).queryByRole("link")).toBeNull();
  });

  it("says what a provider is doing, in words", async () => {
    answer(
      status({
        providers: [
          provider({ name: "main", hold_ms: 4_000 }),
          provider({ name: "fill", breaker: "open", retry_in_ms: 30_000 }),
          provider({
            name: "spare",
            quota: {
              limit_bytes: 500_000_000_000,
              used_bytes: 460_000_000_000,
              period_s: 2_592_000,
              started: 1,
              standing: "near",
            },
          }),
        ],
      }),
    );
    renderPage(<StreamsPage />, { path: "/streams" });
    const card = await screen.findByRole("region", { name: "Usenet providers" });
    expect(
      within(card).getByText(
        new RegExp(`${formatBytes(460_000_000_000)} of ${formatBytes(500_000_000_000)}`),
      ),
    ).toBeTruthy();
    expect(within(card).getByText("Last resort")).toBeTruthy();
    expect(within(card).getAllByText("No quota")).toHaveLength(2);
    expect(within(card).getByText(/Asked to try later, 4 s left/)).toBeTruthy();
    expect(within(card).getByText(/Not answering, next try in 30 s/)).toBeTruthy();
    expect(within(card).getByText("Working")).toBeTruthy();
    expect(within(card).getAllByText("3 of 20")).toHaveLength(3);
    const table = within(card).getByRole("table", { name: "Provider connections" });
    // Ten columns are wider than the card on a 1280 px screen: they scroll inside it.
    expect(table.parentElement?.className).toMatch(/tableWrap/);
    const head = within(table)
      .getAllByRole("columnheader")
      .map((h) => h.getAttribute("data-long") ?? h.textContent);
    const cells = within(within(table).getAllByRole("row")[1] as HTMLElement)
      .getAllByRole("cell")
      .map((c) => c.textContent);
    const at = (name: string) => cells[head.indexOf(name)];
    expect([
      at("Idle"),
      at("Connections opened"),
      at("Failed to open"),
      at("Broke in use"),
    ]).toEqual(["2", "9", "1", "0"]);
    const tiles = within(card).getByRole("list", {
      name: "Articles since the connections were made",
    });
    expect(within(tiles).getByText("1,200")).toBeTruthy();
    expect(within(tiles).getByText("2 missing, 1 unavailable.")).toBeTruthy();
    expect(within(tiles).getByText("5 retries.")).toBeTruthy();
  });

  it("counts failed articles as asked for", async () => {
    const fetch = { ...status().fetch, fetched: 0, cache_hits: 0, missing: 3, unavailable: 2 };
    answer(status({ fetch }));
    renderPage(<StreamsPage />, { path: "/streams" });
    expect(await screen.findByText("3 missing, 2 unavailable.")).toBeTruthy();
    expect(screen.queryByText("Nothing asked yet.")).toBeNull();
  });

  it("says when the connections are not there yet, or are out of date", async () => {
    answer(status({ built: false, providers: [], fetch: null }));
    const first = renderPage(<StreamsPage />, { path: "/streams" });
    expect(await screen.findByText("No connections yet")).toBeTruthy();
    first.unmount();
    answer(status({ matches_settings: false }));
    renderPage(<StreamsPage />, { path: "/streams" });
    expect(await screen.findByText(/provider settings changed/)).toBeTruthy();
  });

  it("gives a failed stream's reason, and how the others ended", async () => {
    answer(
      status({
        ended: [
          stream({
            id: "a",
            phase: "failed",
            ended_at: 1_700_000_100,
            ended_by: "retried",
            failure_code: "usenet_unavailable",
            failure_message: "Usenet is not answering right now.",
          }),
          stream({ id: "b", ended_at: 1_700_000_050, ended_by: "stopped" }),
          stream({ id: "c", ended_at: 1_700_000_040, ended_by: "something_new" }),
        ],
      }),
    );
    renderPage(<StreamsPage />, { path: "/streams" });
    const card = await screen.findByRole("region", { name: "Ended streams" });
    expect(within(card).getByText("Usenet is not answering right now.")).toBeTruthy();
    expect(within(card).getByText("Stopped")).toBeTruthy();
    expect(within(card).getByText("something_new")).toBeTruthy();
  });

  it("names every way a stream ends and is packed, and marks backup providers", async () => {
    answer(
      status({
        providers: [provider({ name: "main" }), provider({ name: "spare", backup: true })],
        ended: [
          stream({ id: "a", ended_at: 3, ended_by: "left", packing: "zip", on_disk: "all" }),
          stream({ id: "b", ended_at: 2, ended_by: "replaced", on_disk: "part" }),
        ],
      }),
    );
    renderPage(<StreamsPage />, { path: "/streams" });
    const ended = await screen.findByRole("region", { name: "Ended streams" });
    expect(within(ended).getByText("Page closed")).toBeTruthy();
    expect(within(ended).getByText("Page closed, another stream started")).toBeTruthy();
    expect(within(ended).getByText("ZIP")).toBeTruthy();
    expect(within(ended).getByText("This server")).toBeTruthy();
    expect(within(ended).getByText("This server and Usenet")).toBeTruthy();
    const providers = screen.getByRole("region", { name: "Usenet providers" });
    const rows = within(providers).getAllByRole("row");
    expect(within(rows[1] as HTMLElement).queryByText("Backup")).toBeNull();
    expect(within(rows[2] as HTMLElement).getByText("Backup")).toBeTruthy();
  });

  it("says so when nothing ran, and shows a failure to load", async () => {
    answer(status());
    const first = renderPage(<StreamsPage />, { path: "/streams" });
    expect(await screen.findByText("Nothing is playing")).toBeTruthy();
    expect(screen.getByText("No stream has ended yet")).toBeTruthy();
    first.unmount();
    mockApi({ "GET /usenet/status": { status: 500, body: apiError("internal") } });
    renderPage(<StreamsPage />, { path: "/streams" });
    expect(await screen.findByText("Could not load the streams")).toBeTruthy();
  });
});
