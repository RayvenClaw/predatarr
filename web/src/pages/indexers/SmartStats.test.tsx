import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { indexer, instance } from "../../test/fixtures";
import { currentLocation, renderPage } from "../../test/render";
import { parseAnswers, rangeLabel, writeAnswers } from "./answers";
import type { AnswerCounts, AnswerHour, Answers } from "./queries";
import { SmartStatsPage } from "./SmartStatsPage";

const noLatency = { avg_ms: null, p50_ms: null, p95_ms: null, max_ms: null };

function counts(over: Partial<AnswerCounts> = {}): AnswerCounts {
  return {
    answers: 200,
    hits: 150,
    misses: 30,
    coalesced: 10,
    stale: 4,
    errors: 6,
    releases: 5000,
    filtered: 300,
    extras: 12,
    latency: { avg_ms: 180, p50_ms: 8, p95_ms: 1400, max_ms: 6200 },
    cached_latency: { avg_ms: 6, p50_ms: 4, p95_ms: 20, max_ms: 40 },
    upstream_latency: { avg_ms: 820, p50_ms: 600, p95_ms: 2100, max_ms: 6200 },
    ...over,
  };
}

function series(n: number, over: (i: number) => Partial<AnswerHour> = () => ({})): AnswerHour[] {
  return Array.from({ length: n }, (_, i) => ({
    date: `2026-10-25T${String(i).padStart(2, "0")}`,
    hits: 0,
    misses: 0,
    coalesced: 0,
    stale: 0,
    errors: 0,
    avg_ms: null,
    p95_ms: null,
    cached_avg_ms: null,
    upstream_avg_ms: null,
    ...over(i),
  }));
}

function answers(over: Partial<Answers> = {}): Answers {
  return {
    hours: 24,
    totals: counts(),
    series: series(24, (i) => (i === 23 ? { hits: 150, misses: 30, avg_ms: 180 } : {})),
    by_origin: [
      { origin: "hit", answers: 150, latency: { avg_ms: 6, p50_ms: 4, p95_ms: 20, max_ms: 40 } },
      { origin: "error", answers: 6, latency: noLatency },
    ],
    by_kind: [{ kind: "search", ...counts() }],
    by_instance: [{ id: 1, name: "Radarr", ...counts() }],
    by_indexer: [{ id: 3, name: "NZBs", ...counts({ answers: 120, hits: 60 }) }],
    ...over,
  };
}

const lists = {
  "GET /instances": { status: 200, body: [instance({ id: 1, name: "Radarr" })] },
  "GET /indexers": { status: 200, body: [indexer({ id: 3, name: "NZBs" })] },
};

describe("answer statistics URL state", () => {
  it("reads only known ranges and positive ids, and writes the defaults away", () => {
    expect(parseAnswers(new URLSearchParams("hours=5&instance=-1&indexer=x"))).toEqual({
      hours: 24,
      instance: null,
      indexer: null,
    });
    const f = parseAnswers(new URLSearchParams("hours=168&instance=2&indexer=3"));
    expect(f).toEqual({ hours: 168, instance: 2, indexer: 3 });
    expect(
      writeAnswers({ ...f, hours: 24, indexer: null }, new URLSearchParams("x=1")).toString(),
    ).toBe("x=1&instance=2");
    expect([24, 72, 720].map(rangeLabel)).toEqual(["24 hours", "3 days", "30 days"]);
  });
});

describe("answer statistics page", () => {
  it("shows the cache share, predatarr's answer times and where answers came from", async () => {
    const api = mockApi({ ...lists, "GET /indexers/answers": { status: 200, body: answers() } });
    renderPage(<SmartStatsPage />, { path: "/smart-indexing/stats" });
    const tiles = await screen.findByRole("list", { name: "Answer totals" });
    expect(within(tiles).getByText("75%")).toBeTruthy();
    expect(within(tiles).getByText("150 of 200; 10 more shared an indexer call.")).toBeTruthy();
    expect(within(tiles).getByText("6 ms")).toBeTruthy();
    expect(within(tiles).getByText("Waiting for the indexer took 820 ms on average.")).toBeTruthy();
    expect(within(tiles).getByText("Median 8 ms · 95th percentile 1.4 s")).toBeTruthy();
    expect(screen.getByRole("group", { name: /Answers per hour, 200 in total/ })).toBeTruthy();
    expect(
      screen.getByRole("group", { name: /Answer time per hour, 180 ms on average/ }),
    ).toBeTruthy();

    const origins = screen.getByRole("table", { name: "Answers by where they came from" });
    const rows = within(origins).getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).getByRole("rowheader").textContent)).toEqual([
      "From the cache",
      "Failed",
    ]);
    expect(
      within(rows[0] as HTMLElement)
        .getAllByRole("cell")
        .map((c) => c.textContent),
    ).toEqual(["150", "75%", "6 ms", "4 ms", "20 ms", "40 ms"]);
    const sent = api.calls.find((c) => c.path === "/indexers/answers");
    expect(sent?.url.searchParams.toString()).toBe("hours=24");

    // A row narrows the page to its indexer, and the request follows.
    const byIndexer = screen.getByRole("table", { name: "By indexer" });
    fireEvent.click(within(byIndexer).getByRole("link", { name: "NZBs" }));
    await waitFor(() => expect(currentLocation()).toBe("/smart-indexing/stats?indexer=3"));
    await waitFor(() =>
      expect(
        api.calls.some(
          (c) => c.path === "/indexers/answers" && c.url.searchParams.get("indexer") === "3",
        ),
      ).toBe(true),
    );
  });

  it("asks for the chosen range and instance", async () => {
    const api = mockApi({ ...lists, "GET /indexers/answers": { status: 200, body: answers() } });
    renderPage(<SmartStatsPage />, { path: "/smart-indexing/stats?hours=72" });
    await screen.findByRole("list", { name: "Answer totals" });
    fireEvent.change(screen.getByRole("combobox", { name: "Instance" }), {
      target: { value: "1" },
    });
    await waitFor(() =>
      expect(currentLocation()).toBe("/smart-indexing/stats?hours=72&instance=1"),
    );
    await waitFor(() => {
      const last = api.calls.filter((c) => c.path === "/indexers/answers").at(-1);
      expect(last?.url.searchParams.toString()).toBe("hours=72&instance=1");
    });
    // Narrowed to one instance, the by-instance table would hold only it.
    await waitFor(() => expect(screen.queryByRole("table", { name: "By instance" })).toBeNull());
  });

  it("leaves out an indexer or instance from the address that no longer exists", async () => {
    const api = mockApi({
      ...lists,
      "GET /indexers/answers": (c) =>
        c.url.searchParams.has("indexer") || c.url.searchParams.has("instance")
          ? { status: 404, body: apiError("not_found") }
          : { status: 200, body: answers() },
    });
    // A bookmark from before indexer 7 and instance 9 were deleted.
    renderPage(<SmartStatsPage />, { path: "/smart-indexing/stats?indexer=7&instance=9" });
    expect(await screen.findByRole("list", { name: "Answer totals" })).toBeTruthy();
    const last = api.calls.filter((c) => c.path === "/indexers/answers").at(-1);
    expect(last?.url.searchParams.toString()).toBe("hours=24");
    // A range press writes the address afresh, without them.
    fireEvent.click(screen.getByRole("button", { name: /3 days/ }));
    await waitFor(() => expect(currentLocation()).toBe("/smart-indexing/stats?hours=72"));
  });

  it("says when nothing was answered yet", async () => {
    mockApi({
      ...lists,
      "GET /indexers/answers": {
        status: 200,
        body: answers({
          totals: counts({ answers: 0, hits: 0, misses: 0, coalesced: 0, stale: 0, errors: 0 }),
          by_origin: [],
          by_instance: [],
          by_indexer: [],
        }),
      },
    });
    renderPage(<SmartStatsPage />, { path: "/smart-indexing/stats" });
    expect(await screen.findByText("No answers in the last 24 hours")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Set up index sync" }).getAttribute("href")).toBe(
      "/indexers/sync",
    );
  });

  it("offers a retry when the statistics fail to load", async () => {
    mockApi({ ...lists, "GET /indexers/answers": { status: 500, body: apiError("internal") } });
    renderPage(<SmartStatsPage />, { path: "/smart-indexing/stats" });
    expect(await screen.findByRole("button", { name: /Try again|Retry/ })).toBeTruthy();
  });
});
