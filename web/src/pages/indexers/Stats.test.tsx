import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useNavigate } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { indexer } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import type { IndexerLimit, IndexerStats, StatsDay } from "./queries";
import { limitText, parseStats, rangeText, resultsPerAnswer, totals, writeStats } from "./stats";
import { StatsPage } from "./StatsPage";

function days(n: number, over: (i: number) => Partial<StatsDay> = () => ({})): StatsDay[] {
  return Array.from({ length: n }, (_, i) => ({
    date: `2026-10-${String(i + 1).padStart(2, "0")}`,
    queries: 0,
    cache_hits: 0,
    stale_served: 0,
    grabs: 0,
    failed: 0,
    avg_ms: null,
    p95_ms: null,
    ...over(i),
  }));
}

const noLatency = { avg_ms: null, p50_ms: null, p95_ms: null, max_ms: null };

function limit(over: Partial<IndexerLimit> = {}): IndexerLimit {
  return {
    configured: null,
    hits: 0,
    estimate: null,
    low: null,
    high: null,
    last_hit_at: null,
    peak_24h: 0,
    ...over,
  };
}

function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

const noLimits = { searches: limit(), downloads: limit() };

function stats(over: Partial<IndexerStats> = {}): IndexerStats {
  return {
    id: 1,
    name: "NZBs",
    protocol: "usenet",
    enabled: true,
    state: "ok",
    last_ok_at: null,
    last_error: null,
    queries: 30,
    cache_hits: 90,
    stale_served: 2,
    grabs: 4,
    searches_ok: 27,
    searches_failed: 3,
    latency: { avg_ms: 640, p50_ms: 420, p95_ms: 2300, max_ms: 4100 },
    results: 270,
    answers: 20,
    empty_answers: 5,
    grab_check: { checked: 0, incomplete: 0, unchecked: 0 },
    grabs_elsewhere: 0,
    by_kind: [
      {
        kind: "rss",
        ok: 7,
        failed: 0,
        latency: { avg_ms: 300, p50_ms: 280, p95_ms: 600, max_ms: 700 },
      },
      {
        kind: "search",
        ok: 20,
        failed: 3,
        latency: { avg_ms: 760, p50_ms: 500, p95_ms: 2400, max_ms: 4100 },
      },
      {
        kind: "grab",
        ok: 4,
        failed: 1,
        latency: { avg_ms: 1500, p50_ms: 1200, p95_ms: 3000, max_ms: 3100 },
      },
    ],
    errors: [
      { code: "timeout", count: 3 },
      { code: "indexer_error", count: 1 },
    ],
    days: days(7, (i) => ({
      queries: 4,
      cache_hits: 12,
      avg_ms: 600 + i,
      p95_ms: 2000,
      failed: i === 6 ? 3 : 0,
    })),
    limits: {
      searches: limit({
        hits: 3,
        estimate: 2480,
        low: 2400,
        high: 2600,
        last_hit_at: 1_700_000_000,
        peak_24h: 2600,
      }),
      downloads: limit({ peak_24h: 40, configured: 100 }),
    },
    ...over,
  };
}

const quiet = stats({
  id: 2,
  name: "Tracker",
  protocol: "torrent",
  state: "degraded",
  last_error: "indexer_unreachable",
  queries: 0,
  cache_hits: 0,
  stale_served: 0,
  grabs: 0,
  searches_ok: 0,
  searches_failed: 0,
  latency: noLatency,
  results: 0,
  answers: 0,
  empty_answers: 0,
  grab_check: { checked: 0, incomplete: 0, unchecked: 0 },
  grabs_elsewhere: 0,
  by_kind: [],
  errors: [],
  days: days(7),
  limits: noLimits,
});

/** The answer of `GET /indexers/stats`. */
function answer(indexers: IndexerStats[], range: { days?: number; hours?: number } = {}) {
  const hours = range.hours ?? null;
  return {
    status: 200,
    body: {
      days: range.days ?? (hours !== null ? Math.ceil(hours / 24) : 30),
      hours,
      granularity: hours !== null ? "hour" : "day",
      limit_days: 30,
      indexers,
    },
  };
}

describe("statistics helpers", () => {
  it("keeps defaults out of the URL and rejects nonsense", () => {
    expect(parseStats(new URLSearchParams("days=7&indexer=2"))).toEqual({
      days: 7,
      hours: null,
      indexer: 2,
    });
    expect(parseStats(new URLSearchParams("days=8&hours=5&indexer=-1"))).toEqual({
      days: 30,
      hours: null,
      indexer: null,
    });
    expect(
      writeStats({ days: 30, hours: null, indexer: null }, new URLSearchParams("x=1&days=7")),
    ).toEqual(new URLSearchParams("x=1"));
  });

  it("keeps an hourly range in the URL in place of the days", () => {
    const f = parseStats(new URLSearchParams("days=7&hours=72"));
    expect(f).toEqual({ days: 7, hours: 72, indexer: null });
    expect(writeStats(f, new URLSearchParams("hours=24&days=90")).toString()).toBe("hours=72");
    expect(rangeText(f)).toBe("the last 72 hours");
    expect(rangeText({ ...f, hours: null })).toBe("the last 7 days");
  });

  it("words an estimated limit by what the indexer answered", () => {
    const hit = limitText(
      limit({ hits: 3, estimate: 2480, low: 2400, high: 2600, peak_24h: 2600 }),
      "searches",
    );
    expect(hit.short).toBe("≈ 2,480");
    expect(hit.note).toBe("Reached 3 times, after 2,400–2,600 searches in the 24 hours before.");
    expect(
      limitText(limit({ hits: 1, estimate: 90, low: 90, high: 90, configured: 100 }), "downloads")
        .note,
    ).toBe(
      "Reached 1 time, after 90 downloads in the 24 hours before. predatarr's own cap is 100 a day.",
    );
    const early = limitText(limit({ hits: 2 }), "searches");
    expect([early.short, early.value]).toEqual(["Reached", "Reached"]);
    const never = limitText(limit({ peak_24h: 1900 }), "searches");
    expect([never.short, never.value, never.note]).toEqual([
      "≥ 1,900",
      "Not reached",
      "Up to 1,900 searches in 24 hours went through.",
    ]);
    expect(limitText(limit(), "downloads")).toEqual({
      short: "—",
      value: "—",
      note: "No downloads yet.",
    });
  });

  it("weights the average by how many searches each indexer answered", () => {
    const t = totals([
      stats(),
      stats({ id: 3, searches_ok: 3, searches_failed: 0, latency: { ...noLatency, avg_ms: 100 } }),
      quiet,
    ]);
    expect(t.searches).toBe(33);
    expect(t.failed).toBe(3);
    expect(t.avgMs).toBe((640 * 27 + 100 * 3) / 30);
    expect(totals([quiet]).avgMs).toBeNull();
    expect(resultsPerAnswer(stats())).toBe(13.5);
    expect(resultsPerAnswer(quiet)).toBeNull();
  });
});

describe("indexer statistics page", () => {
  it("lists one indexer's days against its daily limits once opened", async () => {
    const day = (n: number, queries: number, grabs: number) => ({
      day_start: 1_793_577_600 + n * 86_400,
      queries,
      cache_hits: 7,
      stale_served: 1,
      grabs,
      errors: 2,
    });
    const api = mockApi({
      "GET /indexers/stats": answer([stats(), quiet], { days: 7 }),
      "GET /indexers/{id}/usage": {
        status: 200,
        body: { queries_per_day: 100, grabs_per_day: null, days: [day(0, 40, 3), day(1, 100, 9)] },
      },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?days=7&indexer=1" });
    const card = await screen.findByRole("region", { name: "Use per day" });
    expect(api.find("GET", "/indexers/1/usage")).toHaveLength(0);
    const details = card.querySelector("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const table = await within(card).findByRole("table", { name: "Use per day" });
    const rows = within(table).getAllByRole("row").slice(1);
    // Newest first, and the day that used up its limit says so.
    expect(rows.map((r) => within(r).getAllByRole("cell")[1]?.textContent)).toEqual([
      "100 of 100 Limit reached",
      "40 of 100",
    ]);
    expect(within(rows[0] as HTMLElement).getAllByRole("cell")[2]?.textContent).toBe("9");
    expect(api.find("GET", "/indexers/1/usage")[0]?.url.searchParams.get("days")).toBe("7");
  });

  it("compares the days only with limits that count per day", async () => {
    const day = {
      day_start: 1_793_577_600,
      queries: 100,
      cache_hits: 0,
      stale_served: 0,
      grabs: 9,
      errors: 0,
    };
    mockApi({
      "GET /indexers/stats": answer([stats(), quiet], { days: 7 }),
      "GET /indexers/{id}/usage": {
        status: 200,
        body: { queries_per_day: 100, grabs_per_day: 5, days: [day] },
      },
      "GET /indexers": {
        status: 200,
        body: [indexer({ queries_unit: "hour", grabs_unit: "day" })],
      },
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?days=7&indexer=1" });
    const card = await screen.findByRole("region", { name: "Use per day" });
    const details = card.querySelector("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const table = await within(card).findByRole("table", { name: "Use per day" });
    const cells = within(within(table).getAllByRole("row")[1] as HTMLElement).getAllByRole("cell");
    await waitFor(() => expect(cells[2]?.textContent).toBe("9 of 5 Limit reached"));
    expect(cells[1]?.textContent).toBe("100");
    expect(within(card).getByText(/query limit counts per hour/)).toBeTruthy();
  });

  it("adds the completeness checks and grabs served elsewhere when there are any", async () => {
    const day = {
      day_start: 1_793_577_600,
      queries: 1,
      cache_hits: 0,
      stale_served: 0,
      grabs: 5,
      errors: 0,
      grab_checks: 4,
      grab_incomplete: 1,
      grab_unchecked: 0,
      grab_elsewhere: 2,
    };
    mockApi({
      "GET /indexers/stats": answer([stats(), quiet], { days: 7 }),
      "GET /indexers/{id}/usage": {
        status: 200,
        body: { queries_per_day: null, grabs_per_day: null, days: [day] },
      },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?days=7&indexer=1" });
    const card = await screen.findByRole("region", { name: "Use per day" });
    const details = card.querySelector("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const table = await within(card).findByRole("table", { name: "Use per day" });
    const heads = within(table)
      .getAllByRole("columnheader")
      .map((h) => h.textContent);
    expect(heads).toContain("Checked");
    expect(heads).toContain("Incomplete");
    expect(heads).toContain("From another indexer");
    expect(heads).not.toContain("Unchecked");
    const cells = within(within(table).getAllByRole("row")[1] as HTMLElement).getAllByRole("cell");
    expect(cells.slice(-3).map((c) => c.textContent)).toEqual(["4", "1", "2"]);
  });

  it("leaves the days out of the hourly view", async () => {
    mockApi({ "GET /indexers/stats": answer([stats(), quiet], { hours: 24 }) });
    renderPage(<StatsPage />, { path: "/indexers/stats?hours=24&indexer=1" });
    await screen.findByRole("list", { name: "Indexer figures" });
    expect(screen.queryByRole("region", { name: "Use per day" })).toBeNull();
  });

  it("compares every indexer and opens one", async () => {
    const api = mockApi({
      "GET /indexers/stats": answer([stats(), quiet], { days: 30 }),
    });
    renderPage(<StatsPage />, { path: "/indexers/stats" });
    const table = await screen.findByRole("table", { name: /Every indexer/ });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    const [, first, second] = rows;
    if (!first || !second) throw new Error("missing rows");
    const nzbs = within(first)
      .getAllByRole("cell")
      .map((c) => c.textContent);
    // The state chip draws its icon beside the word, as on the indexer list.
    expect(nzbs).toEqual([
      "Working",
      "30",
      "90%",
      "640 ms",
      "2.3 s",
      "75%",
      "4",
      "13.5",
      "≈ 2,480",
      "≥ 40",
    ]);
    const tracker = within(second)
      .getAllByRole("cell")
      .map((c) => c.textContent);
    expect(tracker).toEqual(["Backing off", "0", "—", "—", "—", "—", "0", "—", "—", "—"]);
    const tiles = screen.getByRole("list", { name: "Indexer totals" });
    expect(within(tiles).getByText("3 failed (10%).")).toBeTruthy();
    expect(api.calls.find((c) => c.path === "/indexers/stats")?.url.searchParams.get("days")).toBe(
      "30",
    );

    fireEvent.click(within(first).getByRole("link", { name: "NZBs" }));
    expect(await screen.findByRole("region", { name: "Indexer status" })).toBeTruthy();
    expect(currentLocation()).toBe("/indexers/stats?indexer=1");
  });

  it("shows one indexer's response times, kinds of call and failures", async () => {
    mockApi({
      "GET /indexers/stats": answer([stats(), quiet], { days: 7 }),
    });
    renderPage(
      <>
        <BackButton />
        <StatsPage />
      </>,
      { path: "/indexers/stats?days=7&indexer=1" },
    );
    const figures = await screen.findByRole("list", { name: "Indexer figures" });
    expect(within(figures).getByText("640 ms")).toBeTruthy();
    expect(within(figures).getByText("Median 420 ms · 95th percentile 2.3 s")).toBeTruthy();
    expect(within(figures).getByText("90%")).toBeTruthy();
    expect(within(figures).getByText("25% of answers were empty.")).toBeTruthy();
    expect(screen.getByRole("group", { name: /response time per day/ })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Failures per day" })).toBeTruthy();
    const kinds = within(screen.getByRole("region", { name: "Calls by kind" })).getAllByRole("row");
    expect(kinds.slice(1).map((r) => within(r).getByRole("rowheader").textContent)).toEqual([
      "Searches",
      "RSS polls",
      "Release downloads",
    ]);
    const reasons = screen.getByRole("region", { name: "Failures by reason" });
    expect(within(reasons).getByText("Timed out")).toBeTruthy();
    expect(within(reasons).getByText("3 calls")).toBeTruthy();
    expect(within(reasons).getByText("Error answer")).toBeTruthy();
    const limits = screen.getByRole("list", { name: "Estimated limits" });
    expect(within(limits).getByText("≈ 2,480")).toBeTruthy();
    expect(within(limits).getByText("Not reached")).toBeTruthy();
    expect(within(limits).getByText(/predatarr's own cap is 100 a day\./)).toBeTruthy();
    expect(within(limits).getByText(/Last/).querySelector("time")?.dateTime).toBe(
      new Date(1_700_000_000_000).toISOString(),
    );
    // The range changes the request and the URL.
    fireEvent.click(screen.getByRole("button", { name: "90 days" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/stats?days=90&indexer=1"));
    // Each filter is one step of Back, as on History, Activity and Requests.
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/stats?days=7&indexer=1"));
  });

  it("switches to hours, and asks for them", async () => {
    const hourly = days(24).map((d, i) => ({
      ...d,
      date: `2026-10-25T${String(i).padStart(2, "0")}`,
      queries: 2,
      avg_ms: 300,
      p95_ms: 900,
    }));
    const api = mockApi({
      "GET /indexers/stats": (call) => {
        const hours = Number(call.url.searchParams.get("hours"));
        return hours
          ? answer([stats({ days: hourly.slice(-hours) })], { hours })
          : answer([stats()], { days: 7 });
      },
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?days=7&indexer=1" });
    await screen.findByRole("group", { name: /response time per day/ });
    fireEvent.click(screen.getByRole("button", { name: "Hourly" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/stats?hours=24&indexer=1"));
    expect(await screen.findByRole("group", { name: /response time per hour/ })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Answers per hour" })).toBeTruthy();
    expect(screen.getByText(/Hours are UTC/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hourly" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    const asked = api.calls.filter((c) => c.path === "/indexers/stats").at(-1);
    expect(asked?.url.searchParams.get("hours")).toBe("24");
    expect(asked?.url.searchParams.has("days")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "3 days" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/stats?hours=72&indexer=1"));
    // The URL holds hours or days, so back to daily is the default range, as on History.
    fireEvent.click(screen.getByRole("button", { name: "Daily" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers/stats?indexer=1"));
  });

  it("words an indexer's state as the indexer list and the cache page do", async () => {
    const off = stats({ id: 3, name: "Old", enabled: false });
    mockApi({
      "GET /indexers/stats": answer([off], { days: 30 }),
    });
    const page = renderPage(<StatsPage />, { path: "/indexers/stats" });
    const table = await screen.findByRole("table", { name: /Every indexer/ });
    const row = within(table).getByRole("rowheader", { name: "Old" }).closest("tr");
    if (!row) throw new Error("missing row");
    // Switched off keeps its "ok" state; it must not read as working.
    expect(within(row).getByText("Off")).toBeTruthy();
    expect(within(row).queryByText("Working")).toBeNull();
    page.unmount();

    renderPage(<StatsPage />, { path: "/indexers/stats?indexer=3" });
    const status = await screen.findByRole("region", { name: "Indexer status" });
    const chip = within(status).getByText("Off");
    expect(chip.querySelector("svg[aria-hidden='true']")).not.toBeNull();
  });

  it("tells the response time lines apart without colour", async () => {
    mockApi({
      "GET /indexers/stats": answer([stats()], { days: 7 }),
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?days=7&indexer=1" });
    const chart = await screen.findByRole("group", { name: /response time per day/ });
    const dashes = (lines: Iterable<Element>) =>
      [...lines].map((l) => l.getAttribute("stroke-dasharray"));
    // Solid average, dashed 95th percentile: the lines, their legend keys and tooltip keys alike.
    const drawn = [null, "6 6"];
    expect(dashes(chart.querySelectorAll("path"))).toEqual(drawn);
    const legend = within(chart.parentElement ?? chart).getByRole("list", { name: "Legend" });
    expect(dashes(legend.querySelectorAll("line"))).toEqual(drawn);
    chart.focus();
    fireEvent.keyDown(chart, { key: "End" });
    expect(dashes(chart.querySelectorAll("svg[width='18'] line"))).toEqual(drawn);
  });

  it("gives the exact time of the last answer", async () => {
    mockApi({
      "GET /indexers/stats": answer([stats({ last_ok_at: 1_700_000_000 })]),
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?indexer=1" });
    const status = await screen.findByRole("region", { name: "Indexer status" });
    expect(
      within(status)
        .getByText(/Last answer/)
        .querySelector("time")?.dateTime,
    ).toBe(new Date(1_700_000_000_000).toISOString());
  });

  it("says when an indexer has no calls yet", async () => {
    mockApi({
      "GET /indexers/stats": answer([quiet], { days: 30 }),
    });
    renderPage(<StatsPage />, { path: "/indexers/stats?indexer=2" });
    expect(await screen.findByText("No searches reached this indexer in this period")).toBeTruthy();
    expect(screen.getByText("No calls to this indexer in this period")).toBeTruthy();
    expect(screen.getByText("No failed calls in this period")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Failures per day" })).toBeNull();
    expect(screen.getByText("predatarr could not reach the indexer.")).toBeTruthy();
  });

  it("announces its first load", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));
    renderPage(<StatsPage />, { path: "/indexers/stats" });
    const status = await screen.findByRole("status");
    await waitFor(() => expect(status.textContent).toBe("Loading…"));
    // aria-busy on a live region would let screen readers hold the announcement back.
    expect(status.getAttribute("aria-busy")).toBeNull();
  });

  it("handles no indexers, a removed indexer and a failed request", async () => {
    const api = mockApi({
      "GET /indexers/stats": answer([], { days: 30 }),
    });
    const first = renderPage(<StatsPage />, { path: "/indexers/stats" });
    expect(await screen.findByText("No indexers yet")).toBeTruthy();
    // The same button as the indexer list's own.
    expect(screen.getByRole("link", { name: "Add indexer" }).getAttribute("href")).toBe(
      "/indexers",
    );
    first.unmount();

    api.calls.length = 0;
    mockApi({ "GET /indexers/stats": answer([stats()], { days: 30 }) });
    const second = renderPage(<StatsPage />, { path: "/indexers/stats?indexer=9" });
    expect(await screen.findByText("This indexer no longer exists")).toBeTruthy();
    second.unmount();

    mockApi({ "GET /indexers/stats": { status: 500, body: apiError("internal") } });
    renderPage(<StatsPage />, { path: "/indexers/stats" });
    expect(await screen.findByRole("button", { name: /Try again|Retry/ })).toBeTruthy();
  });
});
