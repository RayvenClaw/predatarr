import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { Link } from "react-router";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type { LogEntry } from "../../api/queries";
import { mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { stubResizeObserver, watching } from "../../test/resizeObserver";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { connectEvents } from "../../lib/events";
import { levelAtLeast } from "../../lib/format";
import { QueryClient } from "@tanstack/react-query";
import { appendLogs, EMPTY_TAIL, LOG_CAP, LogsPage, matchesQuery, tail } from "./LogsPage";

// Vitest blanks CSS imports and the project has no Node types, so read stylesheets from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};

const line = (seq: number, over: Partial<LogEntry> = {}): LogEntry => ({
  seq,
  ts: 1_700_000_000_000 + seq,
  level: "info",
  target: "predatarr::hunt",
  message: `line ${seq}`,
  fields: {},
  ...over,
});

const renderLogs = (path = "/logs") => renderPage(<LogsPage />, { path, route: "/logs" });

/** The server's answer to GET /logs over `server`: by `level` and `after`, the newest `limit`. */
const serve = (server: LogEntry[]) => (c: Call) => {
  const level = c.url.searchParams.get("level") ?? "info";
  const after = Number(c.url.searchParams.get("after") ?? -1);
  const limit = Number(c.url.searchParams.get("limit") ?? 200);
  return {
    status: 200,
    body: server.filter((e) => e.seq > after && levelAtLeast(e.level, level)).slice(-limit),
  };
};

/** Give the log list the scroll box jsdom lacks: `row` px per line in a 200 px window. */
function scrollBox(list: HTMLElement, row = () => 100) {
  const height = 200;
  const total = () => list.querySelectorAll("li").length * row();
  let top = 0;
  Object.defineProperties(list, {
    clientHeight: { configurable: true, get: () => height },
    scrollHeight: { configurable: true, get: total },
    scrollTop: {
      configurable: true,
      get: () => top,
      set: (v: number) => {
        top = Math.max(0, Math.min(v, total() - height));
      },
    },
  });
  /** The reader scrolls to `to` (clamped like a browser). */
  return (to: number) => {
    list.scrollTop = to;
    fireEvent.scroll(list);
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("log buffer", () => {
  it("keeps only the newest LOG_CAP lines and skips ones already held", () => {
    let buf: LogEntry[] = [];
    buf = appendLogs(
      buf,
      Array.from({ length: LOG_CAP }, (_, i) => line(i)),
    );
    expect(buf).toHaveLength(LOG_CAP);
    buf = appendLogs(buf, [line(LOG_CAP - 1), line(LOG_CAP), line(LOG_CAP + 1)]);
    expect(buf).toHaveLength(LOG_CAP);
    expect(buf[0]?.seq).toBe(2);
    expect(buf[buf.length - 1]?.seq).toBe(LOG_CAP + 1);
    expect(appendLogs(buf, [line(5)])).toBe(buf);
  });

  it("holds lines aside while paused and shows them on resuming", () => {
    const lines = (from: number, to: number) =>
      Array.from({ length: to - from + 1 }, (_, i) => line(from + i));
    let t = tail(EMPTY_TAIL, { type: "seed", lines: lines(1, 10) });
    t = tail(t, { type: "follow", on: false });
    const paused = t.shown;
    t = tail(t, { type: "add", lines: lines(11, 10 + LOG_CAP + 5) });
    // Pure: React may run it twice and must get the same count.
    expect(tail(t, { type: "add", lines: [line(5)] })).toBe(t);
    expect(t.shown).toBe(paused);
    expect(t.unseen).toBe(LOG_CAP + 5);
    expect(t.held).toHaveLength(LOG_CAP);
    t = tail(t, { type: "follow", on: true });
    expect(t.shown).toHaveLength(LOG_CAP);
    expect(t.shown[LOG_CAP - 1]?.seq).toBe(10 + LOG_CAP + 5);
    expect(t.unseen).toBe(0);
    expect(t.held).toHaveLength(0);
  });

  it("follows the tail whenever there is nothing on screen to read", () => {
    let t = tail(EMPTY_TAIL, { type: "seed", lines: [line(1), line(2)] });
    t = tail(t, { type: "follow", on: false });
    t = tail(t, { type: "clear" });
    expect(t.following).toBe(true);
    // Paused over an empty view, the next line shows instead of waiting unseen.
    t = tail(t, { type: "follow", on: false });
    t = tail(t, { type: "add", lines: [line(3)] });
    expect(t.shown.map((e) => e.seq)).toEqual([3]);
    expect(t.following).toBe(true);
    expect(t.unseen).toBe(0);
    // A filter chosen while paused that has nothing to show yet.
    t = tail(t, { type: "follow", on: false });
    expect(tail(t, { type: "seed", lines: [] }).following).toBe(true);
    expect(tail(t, { type: "seed", lines: [line(4)] }).following).toBe(false);
  });

  it("tells a restarted server from lines that came while catching up", () => {
    let t = tail(EMPTY_TAIL, { type: "seed", lines: [line(9), line(10)] });
    // A debug poll brings lines 11 and 12 while the catch-up asked after line 10 is out.
    t = tail(t, { type: "add", lines: [line(11), line(12)] });
    const same = tail(t, {
      type: "catchUp",
      lines: [line(9), line(10), line(11)],
      full: false,
      since: 10,
    });
    expect(same.gap).toBeNull();
    expect(same.shown.map((e) => e.seq)).toEqual([9, 10, 11, 12]);

    const fresh = [line(1, { ts: 1 }), line(2, { ts: 2 })];
    const restarted = tail(t, { type: "catchUp", lines: fresh, full: false, since: 10 });
    expect(restarted.gap).toBe("restarted");
    expect(restarted.shown).toEqual(fresh);
    // Seq 10 again, but another line: the new process got that far already.
    const again = tail(t, {
      type: "catchUp",
      lines: [line(10, { ts: 5 }), line(13, { ts: 6 })],
      full: false,
      since: 10,
    });
    expect(again.gap).toBe("restarted");
  });

  it("tells a restart after Clear view from another filter's older lines", () => {
    let t = tail(EMPTY_TAIL, {
      type: "seed",
      lines: Array.from({ length: 11 }, (_, i) => line(100 + i)),
    });
    t = tail(t, { type: "clear" });
    // Another filter's newest line: below the cleared one, and written before it.
    const older = tail(t, { type: "catchUp", lines: [line(50)], full: false, since: -1 });
    expect(older.gap).toBeNull();
    expect(older.shown).toHaveLength(0);
    // The new process's lines: below the cleared one too, but written after it.
    const fresh = [1, 2, 3].map((seq) => line(seq, { ts: 1_800_000_000_000 + seq }));
    const restarted = tail(t, { type: "catchUp", lines: fresh, full: false, since: -1 });
    expect(restarted.gap).toBe("restarted");
    expect(restarted.shown).toEqual(fresh);
    // The old mark no longer hides the new process's next line.
    const next = tail(restarted, { type: "add", lines: [line(4, { ts: 1_800_000_000_004 })] });
    expect(next.shown.map((e) => e.seq)).toEqual([1, 2, 3, 4]);
  });

  it("takes no line written out of order for a restart after Clear view", () => {
    // Line 2 was stamped before line 1 but numbered after it (both threads raced for the
    // ring), or the clock stepped back between them.
    let t = tail(EMPTY_TAIL, {
      type: "seed",
      lines: [line(1, { ts: 2000 }), line(2, { ts: 1000 })],
    });
    t = tail(t, { type: "clear" });
    const after = tail(t, {
      type: "catchUp",
      lines: [line(1, { ts: 2000 }), line(2, { ts: 1000 }), line(3, { ts: 2001 })],
      full: false,
      since: -1,
    });
    expect(after.gap).toBeNull();
    expect(after.shown.map((e) => e.seq)).toEqual([3]);
  });

  it("matches the search in message or target, ignoring case", () => {
    expect(matchesQuery(line(1, { message: "Sync FAILED" }), "failed")).toBe(true);
    expect(matchesQuery(line(1), "hunt")).toBe(true);
    expect(matchesQuery(line(1), "radarr")).toBe(false);
  });

  it("matches the search in fields too, as the server does", () => {
    const fields = { instance: "Radarr 4K", item_id: 42 } as Record<string, unknown>;
    const e = line(1, { fields: fields as LogEntry["fields"] });
    expect(matchesQuery(e, "radarr 4k")).toBe(true);
    expect(matchesQuery(e, "item_id")).toBe(true);
    expect(matchesQuery(e, '"item_id":42')).toBe(true);
    expect(matchesQuery(e, "sonarr")).toBe(false);
  });
});

describe("logs page", () => {
  it("shows no line of the last filter under a filter that failed", async () => {
    mockApi({
      "GET /logs": (c) =>
        c.url.searchParams.get("level") === "error"
          ? { status: 500, body: { error: { code: "internal", message: "no" } } }
          : { status: 200, body: [line(1, { message: "an info line" })] },
    });
    renderLogs();
    expect(await screen.findByText("an info line")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "error" } });
    await waitFor(() => expect(screen.queryByText("an info line")).toBeNull());
  });

  it("loads with the URL's level and search, then tails live lines that match", async () => {
    installEventSource();
    const api = mockApi({
      "GET /logs": { status: 200, body: [line(1, { level: "warn", message: "queue full" })] },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs("/logs?level=warn&q=queue");
    expect(await screen.findByText("queue full")).toBeTruthy();
    const [call] = api.find("GET", "/logs");
    expect(call?.url.searchParams.get("level")).toBe("warn");
    expect(call?.url.searchParams.get("q")).toBe("queue");

    act(() => {
      es.emit("log", line(2, { level: "info", message: "queue info" }));
      es.emit("log", line(3, { level: "error", message: "other error" }));
      es.emit("log", line(4, { level: "error", message: "queue broken" }));
    });
    expect(await screen.findByText("queue broken")).toBeTruthy();
    expect(screen.queryByText("queue info")).toBeNull();
    expect(screen.queryByText("other error")).toBeNull();
    expect(screen.getByRole("log", { name: "Log lines" }).querySelectorAll("li")).toHaveLength(2);
    stop();
  });

  it("keeps the live lines written while its first answer travels", async () => {
    installEventSource();
    let answer = () => {};
    const gate = new Promise<void>((r) => {
      answer = r;
    });
    const api = mockApi({
      "GET /logs": async () => {
        await gate;
        return { status: 200, body: [line(1)] };
      },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await waitFor(() => expect(api.find("GET", "/logs")).toHaveLength(1));
    // The server took its snapshot at line 1; line 2 comes over the stream before the answer.
    act(() => {
      es.emit("log", line(1));
      es.emit("log", line(2));
    });
    answer();
    expect(await screen.findByText("line 2")).toBeTruthy();
    expect(screen.getByText("line 1")).toBeTruthy();
    act(() => es.emit("log", line(3)));
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.getByRole("log", { name: "Log lines" }).querySelectorAll("li")).toHaveLength(3);
  });

  it("trims the URL's search as the server does before matching live lines", async () => {
    installEventSource();
    const api = mockApi({
      "GET /logs": { status: 200, body: [line(1, { message: "boom" })] },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs("/logs?q=%20boom%20");
    expect(await screen.findByText("boom")).toBeTruthy();
    expect(api.find("GET", "/logs")[0]?.url.searchParams.get("q")).toBe("boom");
    act(() => es.emit("log", line(2, { message: "boom again" })));
    expect(await screen.findByText("boom again")).toBeTruthy();
    stop();
  });

  it("adds a burst of live lines in one update per frame", async () => {
    installEventSource();
    mockApi({ "GET /logs": { status: 200, body: [line(1)] } });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 1");
    const frames: FrameRequestCallback[] = [];
    const raf = vi
      .spyOn(window, "requestAnimationFrame")
      .mockImplementation((cb) => frames.push(cb));
    onTestFinished(() => raf.mockRestore());
    act(() => {
      for (let seq = 2; seq <= 51; seq++) es.emit("log", line(seq));
    });
    expect(frames).toHaveLength(1);
    expect(screen.queryByText("line 2")).toBeNull();

    act(() => frames[0]?.(performance.now()));
    expect(screen.getByText("line 51")).toBeTruthy();
    expect(screen.getByRole("log", { name: "Log lines" }).querySelectorAll("li")).toHaveLength(51);
  });

  it("announces a change of mode, not every new line", async () => {
    installEventSource();
    mockApi({ "GET /logs": { status: 200, body: [line(1)] } });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 1");
    const status = screen.getByText("live");
    expect(status.getAttribute("role")).toBe("status");
    act(() => es.emit("log", line(2)));
    await screen.findByText("line 2");
    expect(screen.getByText(/^2 lines ·/)).toBeTruthy();
    expect(screen.getByText("live")).toBe(status);

    act(() => es.fail());
    await waitFor(() => expect(status.textContent).toBe("refreshing every 5 s"));
  });

  it("formats a line once, not again for each new line or keystroke", async () => {
    installEventSource();
    mockApi({
      "GET /logs": { status: 200, body: Array.from({ length: 500 }, (_, i) => line(i + 1)) },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 500");
    // Every line's time goes through an Intl formatter; count how often one is used. `format`
    // is a getter that returns the bound function, which the DOM types call a method.
    const proto = Intl.DateTimeFormat.prototype as unknown as { format: unknown };
    const format = vi.spyOn(proto, "format", "get");
    onTestFinished(() => format.mockRestore());

    act(() => es.emit("log", line(501)));
    await screen.findByText("line 501");
    fireEvent.change(screen.getByLabelText("Search logs"), { target: { value: "lin" } });
    expect(format.mock.calls.length).toBeGreaterThan(0);
    expect(format.mock.calls.length).toBeLessThan(10);
  });

  it("dates a line from another day and gives each line its exact time", async () => {
    const now = Date.now();
    const before = now - 2 * 86_400_000;
    mockApi({
      "GET /logs": {
        status: 200,
        body: [
          line(1, { ts: before, message: "older" }),
          line(2, { ts: now, message: "newer" }),
          // A safe integer, but past what a Date holds.
          line(3, { ts: 9_000_000_000_000_000, message: "no time" }),
        ],
      },
    });
    renderLogs();
    const timeOf = async (message: string) =>
      (await screen.findByText(message)).closest("li")?.querySelector("time");
    const fmt = (o: Intl.DateTimeFormatOptions, ms: number) =>
      new Intl.DateTimeFormat(undefined, o).format(new Date(ms));
    const clock = { hour: "2-digit", minute: "2-digit", second: "2-digit" } as const;
    const exact = { dateStyle: "medium", timeStyle: "medium" } as const;

    const older = await timeOf("older");
    expect(older?.textContent).toBe(
      `${fmt({ month: "short", day: "numeric" }, before)} ${fmt(clock, before)}`,
    );
    expect(older?.title).toBe(fmt(exact, before));
    const newer = await timeOf("newer");
    expect(newer?.textContent).toBe(fmt(clock, now));
    expect(newer?.title).toBe(fmt(exact, now));
    expect(await timeOf("no time")).toBeNull();
  });

  it("writes the level and debounced search to the URL", async () => {
    mockApi({ "GET /logs": { status: 200, body: [] } });
    renderLogs();
    await screen.findByText("No log lines");
    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "error" } });
    await waitFor(() => expect(currentLocation()).toBe("/logs?level=error"));
    fireEvent.change(screen.getByLabelText("Search logs"), { target: { value: "auth" } });
    await waitFor(() => expect(currentLocation()).toBe("/logs?level=error&q=auth"));
  });

  it("says where debug lines come from", async () => {
    mockApi({ "GET /logs": serve([line(1)]) });
    renderLogs("/logs?level=debug");
    expect(await screen.findByText(/only when it runs with PREDATARR_LOG/)).toBeTruthy();
  });

  it("keeps the poll the only source in debug mode, so no debug line is skipped", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const server = [line(1, { level: "debug" })];
    const api = mockApi({
      "GET /logs": (c) => {
        const after = Number(c.url.searchParams.get("after") ?? -1);
        return { status: 200, body: server.filter((e) => e.seq > after) };
      },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs("/logs?level=debug");
    expect(await screen.findByText("line 1")).toBeTruthy();
    // Debug lines 2–4 are written, then an info line that also goes out over SSE.
    server.push(line(2, { level: "debug" }), line(3, { level: "debug" }), line(4));
    act(() => es.emit("log", line(4)));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 2")).toBeTruthy();
    expect(screen.getByText("line 3")).toBeTruthy();
    const afters = api.find("GET", "/logs").map((c) => c.url.searchParams.get("after"));
    expect(afters).not.toContain("4");
    stop();
  });

  it("fetches the newest lines again when the stream is back", async () => {
    installEventSource();
    const server = [line(1)];
    const api = mockApi({ "GET /logs": serve(server) });
    const stop = connectEvents(new QueryClient(), { batchMs: 1, minDelayMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderLogs();
    await screen.findByText("line 1");
    act(() => MockEventSource.latest().fail());
    // The poll takes over at once and finds nothing new yet.
    await waitFor(() =>
      expect(api.find("GET", "/logs").some((c) => c.url.searchParams.get("after") === "1")).toBe(
        true,
      ),
    );
    // Written after that poll, while the stream reconnects: it never comes over the stream.
    server.push(line(2));
    // The catch-up (500 lines without `after`; an empty poll's look at the newest line asks for
    // one) waits for release().
    let release = () => {};
    const gate = new Promise<void>((r) => (release = r));
    let held = 0;
    const answer = api.fetch.getMockImplementation();
    api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      const url = new URL(req.url);
      const catchUp = !url.searchParams.has("after") && url.searchParams.get("limit") === "500";
      if (url.pathname.endsWith("/logs") && catchUp) {
        held++;
        await gate;
      }
      return answer ? answer(req) : new Response(null, { status: 500 });
    });
    await waitFor(() => expect(MockEventSource.instances).toHaveLength(2));
    act(() => MockEventSource.latest().open());
    await waitFor(() => expect(held).toBe(1));
    // A live line newer than the catch-up waits for it rather than hiding what it brings.
    server.push(line(3));
    act(() => MockEventSource.latest().emit("log", line(3)));
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.queryByText("line 3")).toBeNull();
    release();
    // Well before the next poll would have been due, had it kept going.
    expect(await screen.findByText("line 2")).toBeTruthy();
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("stops waiting for a catch-up that hangs", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({ "GET /logs": serve([line(1)]) });
    const stop = connectEvents(new QueryClient(), { batchMs: 1, minDelayMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderLogs();
    await screen.findByText("line 1");
    // The catch-up's request never answers, as over a connection left half-open by sleep; like
    // fetch, it ends once aborted.
    let aborted = false;
    const answer = api.fetch.getMockImplementation();
    api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      const url = new URL(req.url);
      if (!url.searchParams.has("after") && url.searchParams.get("limit") === "500") {
        return new Promise<Response>((_, reject) =>
          req.signal.addEventListener("abort", () => {
            aborted = true;
            reject(req.signal.reason as Error);
          }),
        );
      }
      return answer ? answer(req) : new Response(null, { status: 500 });
    });
    act(() => MockEventSource.latest().fail());
    await waitFor(() => expect(MockEventSource.instances).toHaveLength(2));
    act(() => MockEventSource.latest().open());
    act(() => MockEventSource.latest().emit("log", line(2)));
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(screen.queryByText("line 2")).toBeNull();

    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(await screen.findByText("line 2")).toBeTruthy();
    expect(aborted).toBe(true);
  });

  it("starts over, and says so, when the server restarted", async () => {
    installEventSource();
    let server = Array.from({ length: 11 }, (_, i) => line(100 + i));
    const api = mockApi({ "GET /logs": (c) => serve(server)(c) });
    const stop = connectEvents(new QueryClient(), { batchMs: 1, minDelayMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderLogs();
    await screen.findByText("line 110");
    // The notice's live region is in place, and empty, before it says anything.
    const notice = screen.getAllByRole("status").find((el) => el.textContent === "");
    expect(notice).toBeTruthy();
    act(() => MockEventSource.latest().fail());
    await waitFor(() =>
      expect(api.find("GET", "/logs").some((c) => c.url.searchParams.get("after") === "110")).toBe(
        true,
      ),
    );
    // The new process numbers its lines from 1 again; `after=110` finds none of them.
    const now = Date.now();
    server = [1, 2, 3].map((seq) => line(seq, { ts: now + seq }));
    await waitFor(() => expect(MockEventSource.instances).toHaveLength(2));
    act(() => MockEventSource.latest().open());
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.queryByText("line 110")).toBeNull();
    expect(notice?.textContent).toContain("The server restarted.");
    const kept = screen.getByRole("link", { name: "kept across restarts" });
    expect(kept.getAttribute("href")).toBe("/logs?source=stored");

    act(() => MockEventSource.latest().emit("log", line(4, { ts: now + 4 })));
    expect(await screen.findByText("line 4")).toBeTruthy();
  });

  it("notices a restart while polling, with no stream to reopen", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let server = Array.from({ length: 11 }, (_, i) => line(100 + i));
    mockApi({ "GET /logs": (c) => serve(server)(c) });
    renderLogs();
    await screen.findByText("line 110");
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.queryByText(/The server restarted/)).toBeNull();

    // The new process numbers its lines from 1 again; `after=110` finds none of them.
    const now = Date.now();
    server = [1, 2, 3].map((seq) => line(seq, { ts: now + seq }));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.getByText("line 1")).toBeTruthy();
    expect(screen.queryByText("line 110")).toBeNull();
    expect(screen.getByText(/The server restarted/)).toBeTruthy();

    server.push(line(4, { ts: now + 4 }));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 4")).toBeTruthy();
  });

  it("notices a restart after Clear view too", async () => {
    installEventSource();
    let server = Array.from({ length: 11 }, (_, i) => line(100 + i));
    const api = mockApi({ "GET /logs": (c) => serve(server)(c) });
    const stop = connectEvents(new QueryClient(), { batchMs: 1, minDelayMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderLogs();
    await screen.findByText("line 110");
    // Cleared, as before reproducing a problem; then the server is restarted.
    fireEvent.click(screen.getByRole("button", { name: "Clear view" }));
    expect(await screen.findByText("No log lines")).toBeTruthy();
    act(() => MockEventSource.latest().fail());
    await waitFor(() =>
      expect(api.find("GET", "/logs").some((c) => c.url.searchParams.get("after") === "110")).toBe(
        true,
      ),
    );
    const now = Date.now();
    server = [1, 2, 3].map((seq) => line(seq, { ts: now + seq }));
    await waitFor(() => expect(MockEventSource.instances).toHaveLength(2));
    act(() => MockEventSource.latest().open());
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.getByText(/The server restarted/)).toBeTruthy();

    act(() => MockEventSource.latest().emit("log", line(4, { ts: now + 4 })));
    expect(await screen.findByText("line 4")).toBeTruthy();
  });

  it("says when a refresh may have left lines out", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const server = [line(1, { level: "debug" })];
    mockApi({
      "GET /logs": (c) => {
        const after = Number(c.url.searchParams.get("after") ?? -1);
        const limit = Number(c.url.searchParams.get("limit"));
        return { status: 200, body: server.filter((e) => e.seq > after).slice(-limit) };
      },
    });
    renderLogs("/logs?level=debug");
    await screen.findByText("line 1");
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.queryByText(/missing here/)).toBeNull();

    for (let seq = 2; seq <= 1201; seq++) server.push(line(seq, { level: "debug" }));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 1201")).toBeTruthy();
    expect(screen.queryByText("line 201")).toBeNull();
    const notice = screen.getByText(/some before the newest are missing here/);
    expect(notice.closest("[role=status]")).toBeTruthy();
  });

  it("keeps a cleared view clear while polling", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const server = [line(1), line(2)];
    mockApi({
      "GET /logs": (c) => {
        const after = Number(c.url.searchParams.get("after") ?? -1);
        return { status: 200, body: server.filter((e) => e.seq > after) };
      },
    });
    renderLogs();
    expect(await screen.findByText("line 2")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear view" }));
    expect(await screen.findByText("No log lines")).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.queryByText("line 1")).toBeNull();
    server.push(line(3));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.queryByText("line 2")).toBeNull();
  });

  it("keeps a cleared view clear when the filter changes", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const server = [line(1, { level: "warn", message: "old warning" }), line(2)];
    const api = mockApi({ "GET /logs": serve(server) });
    renderLogs();
    expect(await screen.findByText("old warning")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear view" }));
    expect(await screen.findByText("No log lines")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "warn" } });
    await waitFor(() =>
      expect(api.find("GET", "/logs").some((c) => c.url.searchParams.get("level") === "warn")).toBe(
        true,
      ),
    );
    expect(await screen.findByText("No log lines")).toBeTruthy();
    expect(screen.queryByText("old warning")).toBeNull();

    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "info" } });
    expect(await screen.findByText("No log lines")).toBeTruthy();
    expect(screen.queryByText("line 2")).toBeNull();

    server.push(line(3));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.queryByText("old warning")).toBeNull();
    expect(screen.queryByText("line 2")).toBeNull();
  });

  it("reloads a filter shown earlier instead of reusing its old lines", async () => {
    installEventSource();
    const server = [line(1)];
    const api = mockApi({ "GET /logs": serve(server) });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    expect(await screen.findByText("line 1")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "error" } });
    expect(await screen.findByText("No log lines")).toBeTruthy();

    // An info line is written while the view shows errors only.
    server.push(line(2));
    act(() => es.emit("log", line(2)));
    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "info" } });
    expect(await screen.findByText("line 2")).toBeTruthy();
    expect(screen.getByText("line 1")).toBeTruthy();
    const infoLoads = api
      .find("GET", "/logs")
      .filter((c) => c.url.searchParams.get("level") === "info");
    expect(infoLoads).toHaveLength(2);
    stop();
  });

  it("pauses and resumes auto-scroll, with a toggle whose name is not contradicted", async () => {
    mockApi({ "GET /logs": { status: 200, body: [line(1)] } });
    renderLogs();
    const pause = await screen.findByRole("button", { name: "Pause auto-scroll" });
    expect(pause.hasAttribute("aria-pressed")).toBe(false);
    fireEvent.click(pause);
    const resume = screen.getByRole("button", { name: "Resume auto-scroll" });
    expect(resume.hasAttribute("aria-pressed")).toBe(false);
    fireEvent.click(resume);
    expect(screen.getByRole("button", { name: "Pause auto-scroll" })).toBeTruthy();
  });

  it("keeps the lines being read while paused, however many come", async () => {
    installEventSource();
    mockApi({
      "GET /logs": { status: 200, body: Array.from({ length: 10 }, (_, i) => line(i + 1)) },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 10");
    fireEvent.click(screen.getByRole("button", { name: "Pause auto-scroll" }));
    const last = 10 + LOG_CAP + 5;
    act(() => {
      for (let seq = 11; seq <= last; seq++) es.emit("log", line(seq));
    });
    expect(
      await screen.findByRole("button", { name: "Resume auto-scroll (2,005 new)" }),
    ).toBeTruthy();
    const list = screen.getByRole("log", { name: "Log lines" });
    expect(screen.getByText("line 1")).toBeTruthy();
    expect(list.querySelectorAll("li")).toHaveLength(10);

    fireEvent.click(screen.getByRole("button", { name: /^Resume auto-scroll/ }));
    expect(await screen.findByText(`line ${last}`)).toBeTruthy();
    expect(list.querySelectorAll("li")).toHaveLength(LOG_CAP);
    expect(screen.queryByText("line 1")).toBeNull();
    stop();
  });

  it("stops following while the reader scrolls up and resumes at the bottom", async () => {
    installEventSource();
    mockApi({
      "GET /logs": { status: 200, body: Array.from({ length: 10 }, (_, i) => line(i + 1)) },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 10");
    const list = screen.getByRole("log", { name: "Log lines" });
    const scrollTo = scrollBox(list);
    scrollTo(800);
    expect(screen.getByRole("button", { name: "Pause auto-scroll" })).toBeTruthy();

    scrollTo(300);
    expect(screen.getByRole("button", { name: "Resume auto-scroll" })).toBeTruthy();
    act(() => es.emit("log", line(11)));
    expect(await screen.findByRole("button", { name: "Resume auto-scroll (1 new)" })).toBeTruthy();
    expect(list.scrollTop).toBe(300);

    scrollTo(900);
    expect(screen.getByRole("button", { name: "Pause auto-scroll" })).toBeTruthy();
    act(() => es.emit("log", line(12)));
    await screen.findByText("line 12");
    expect(list.scrollTop).toBe(1000);
    stop();
  });

  it("finds its end again as lines take their real height, until the reader leaves it", async () => {
    const observed = stubResizeObserver();
    mockApi({
      "GET /logs": { status: 200, body: Array.from({ length: 10 }, (_, i) => line(i + 1)) },
    });
    renderLogs();
    await screen.findByText("line 10");
    const list = screen.getByRole("log", { name: "Log lines" });
    let row = 100;
    const scrollTo = scrollBox(list, () => row);
    const [sizes] = watching(observed, list);
    // The lines at the end wrap: they were guessed at one row each.
    row = 150;
    sizes?.report(0);
    expect(list.scrollTop).toBe(1300);
    fireEvent.scroll(list);
    expect(screen.getByRole("button", { name: "Pause auto-scroll" })).toBeTruthy();

    // Scrolled up, and the lines above grow in the same frame, before the page renders again.
    act(() => {
      scrollTo(300);
      row = 200;
      sizes?.report(0);
    });
    expect(list.scrollTop).toBe(300);
    expect(screen.getByRole("button", { name: "Resume auto-scroll" })).toBeTruthy();
    expect(watching(observed, list)).toHaveLength(0);
  });

  it("shows the next line after Clear view, also when paused before", async () => {
    installEventSource();
    mockApi({ "GET /logs": { status: 200, body: [line(1), line(2)] } });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    const es = MockEventSource.latest();
    act(() => es.open());
    renderLogs();
    await screen.findByText("line 2");
    fireEvent.click(screen.getByRole("button", { name: "Pause auto-scroll" }));
    // The list goes, and with it the scroll back to the bottom that would resume.
    fireEvent.click(screen.getByRole("button", { name: "Clear view" }));
    expect(await screen.findByText("No log lines")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Pause auto-scroll" })).toBeTruthy();

    act(() => es.emit("log", line(3)));
    expect(await screen.findByText("line 3")).toBeTruthy();
    expect(screen.queryByText("No log lines")).toBeNull();
  });

  it("cancels the first load and the poll once the page is left", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const seen: Request[] = [];
    // The first load never answers; then a page whose first load did hangs on its poll.
    let answer = false;
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      if (!answer) return new Promise<Response>(() => {});
      answer = false;
      return Promise.resolve(
        new Response(JSON.stringify([line(1)]), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        }),
      );
    });
    const first = renderLogs();
    await waitFor(() => expect(seen).toHaveLength(1));
    first.unmount();
    expect(seen[0]?.signal.aborted).toBe(true);

    answer = true;
    renderLogs();
    expect(await screen.findByText("line 1")).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    const poll = seen.at(-1);
    expect(poll && new URL(poll.url).searchParams.get("after")).toBe("1");
    expect(poll?.signal.aborted).toBe(false);
    cleanup();
    expect(poll?.signal.aborted).toBe(true);
  });

  it("keeps the search box in step with the URL", async () => {
    const api = mockApi({ "GET /logs": { status: 200, body: [] } });
    renderPage(
      <>
        <Link to="/logs">Logs (sidebar)</Link>
        <LogsPage />
      </>,
      { path: "/logs?q=queue", route: "/logs" },
    );
    const box = screen.getByLabelText("Search logs") as HTMLInputElement;
    expect(box.value).toBe("queue");
    await screen.findByText("No log lines");

    fireEvent.click(screen.getByRole("link", { name: "Logs (sidebar)" }));
    await waitFor(() => expect(currentLocation()).toBe("/logs"));
    expect(box.value).toBe("");
    await waitFor(() =>
      expect(api.find("GET", "/logs").at(-1)?.url.searchParams.has("q")).toBe(false),
    );

    // Text typed after the URL settles stays as typed, trailing space included.
    fireEvent.change(box, { target: { value: "auth " } });
    await waitFor(() => expect(currentLocation()).toBe("/logs?q=auth"));
    expect(box.value).toBe("auth ");
  });
});

describe("logs stylesheet", () => {
  // jsdom draws nothing, and a CSS module hands out a class name for any key.
  it("draws the focused log's ring inside it, where the clipping card leaves it visible", () => {
    // Relative to web/, where vitest runs.
    const css = fs.readFileSync("src/pages/logs/Logs.module.css", "utf8");
    expect(css).toMatch(/\.list:focus-visible \{[^}]*outline-offset: -2px;/);
  });
});

/** The files the page saves, and every download it asked the server for. */
function captureDownloads(reply: (url: URL) => Response) {
  const asked: URL[] = [];
  const answer = globalThis.fetch;
  vi.stubGlobal("fetch", (r: Request) => {
    const url = new URL(r.url);
    if (!url.pathname.endsWith("/api/v1/logs/download")) return answer(r);
    asked.push(url);
    return Promise.resolve(reply(url));
  });
  const blobs = new Map<string, Blob>();
  const create = vi.spyOn(URL, "createObjectURL").mockImplementation((b) => {
    const url = `blob:test/${blobs.size + 1}`;
    blobs.set(url, b as Blob);
    return url;
  });
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const saved: { name: string; blob: Blob | undefined }[] = [];
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    saved.push({ name: this.download, blob: blobs.get(this.getAttribute("href") ?? "") });
  });
  onTestFinished(() => {
    create.mockRestore();
    revoke.mockRestore();
    click.mockRestore();
    vi.unstubAllGlobals();
  });
  return { asked, saved };
}

const logFile = () =>
  new Response('{"msg":"x"}\n', {
    status: 200,
    headers: {
      "Content-Type": "application/x-ndjson",
      "Content-Disposition": 'attachment; filename="predatarr-logs-20261105T010203.ndjson"',
    },
  });

describe("log download", () => {
  it("saves the file for what the page shows, and the stored warnings", async () => {
    mockApi({ "GET /logs": serve([line(1)]) });
    const { asked, saved } = captureDownloads(logFile);
    renderLogs("/logs?level=warn&q=auth");
    const pick = async (item: string) => {
      fireEvent.click(await screen.findByRole("button", { name: "Download" }));
      fireEvent.click(screen.getByRole("menuitem", { name: item }));
    };
    await pick("The lines shown here");
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(asked[0]?.search).toBe("?level=warn&q=auth");
    expect(saved[0]?.name).toBe("predatarr-logs-20261105T010203.ndjson");
    expect(await saved[0]?.blob?.text()).toBe('{"msg":"x"}\n');
    await pick("Stored warnings");
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(asked[1]?.search).toBe("?source=stored&level=warn&q=auth");
  });

  it("downloads the stored errors alone under the Errors level", async () => {
    mockApi({ "GET /logs": serve([line(1)]) });
    const { asked, saved } = captureDownloads(logFile);
    renderLogs("/logs?level=error");
    fireEvent.click(await screen.findByRole("button", { name: "Download" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Stored warnings" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(asked[0]?.search).toBe("?source=stored&level=error");
  });

  it("offers one download in the stored view: the lines it shows", async () => {
    mockApi({ "GET /logs/stored": { status: 200, body: [line(1)] } });
    const { asked, saved } = captureDownloads(logFile);
    renderLogs("/logs?source=stored&q=auth");
    fireEvent.click(await screen.findByRole("button", { name: "Download" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(asked[0]?.search).toBe("?source=stored&level=warn&q=auth");
    expect(screen.queryByRole("menuitem")).toBeNull();
  });

  it("shows why instead of saving an error answer or a sign-in page", async () => {
    mockApi({ "GET /logs": serve([line(1)]) });
    const { saved } = captureDownloads((url) =>
      url.searchParams.get("source") === "stored"
        ? new Response("<html>Sign in</html>", {
            status: 200,
            headers: { "Content-Type": "text/html" },
          })
        : new Response(
            JSON.stringify({
              error: { code: "unauthorized", message: "Sign in again.", request_id: "r-1" },
            }),
            { status: 401, headers: { "Content-Type": "application/json" } },
          ),
    );
    renderLogs("/logs?level=warn");
    fireEvent.click(await screen.findByRole("button", { name: "Download" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "The lines shown here" }));
    expect(await screen.findByText("Sign in again.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Stored warnings" }));
    expect(await screen.findByText(/The answer was not a log file/)).toBeTruthy();
    expect(saved).toHaveLength(0);
  });
});

describe("kept log lines", () => {
  /** GET /logs/stored over rows 1..total, newest last, as the server pages them. */
  const kept = (total: number) => (c: Call) => {
    const before = Number(c.url.searchParams.get("before") ?? total + 1);
    const limit = Number(c.url.searchParams.get("limit") ?? 200);
    const ids = Array.from({ length: total }, (_, i) => i + 1).filter((id) => id < before);
    return {
      status: 200,
      body: ids.slice(-limit).map((id) => line(id, { level: "warn", message: `kept ${id}` })),
    };
  };

  it("switches to the lines kept across restarts and pages back with before=", async () => {
    const api = mockApi({ "GET /logs": serve([line(1)]), "GET /logs/stored": kept(250) });
    renderLogs("/logs?q=auth");
    await screen.findByText("line 1");
    fireEvent.click(screen.getByRole("button", { name: "Kept across restarts" }));
    expect(await screen.findByText("kept 250")).toBeTruthy();
    expect(currentLocation()).toBe("/logs?q=auth&source=stored");
    const [first] = api.find("GET", "/logs/stored");
    expect(first?.url.searchParams.get("level")).toBe("warn");
    expect(first?.url.searchParams.get("q")).toBe("auth");
    expect(first?.url.searchParams.get("before")).toBeNull();
    expect(screen.queryByText("kept 50")).toBeNull();
    // The live view's controls do not apply here.
    expect(screen.queryByRole("button", { name: "Pause auto-scroll" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Load older lines" }));
    expect(await screen.findByText("kept 50")).toBeTruthy();
    expect(api.find("GET", "/logs/stored")[1]?.url.searchParams.get("before")).toBe("51");
    const items = screen.getByRole("log", { name: "Log lines" }).querySelectorAll("li");
    expect(items).toHaveLength(250);
    expect(items[0]?.textContent).toContain("kept 1");
    expect(screen.queryByRole("button", { name: "Load older lines" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Live" }));
    expect(await screen.findByText("line 1")).toBeTruthy();
  });

  it("starts the kept lines at their end, and those of another search too", async () => {
    const observed = stubResizeObserver();
    mockApi({ "GET /logs/stored": kept(10) });
    renderLogs("/logs?source=stored");
    await screen.findByText("kept 10");
    const list = screen.getByRole("log", { name: "Log lines" });
    const scrollTo = scrollBox(list);
    watching(observed, list)[0]?.report(0);
    expect(list.scrollTop).toBe(800);
    scrollTo(100);
    expect(watching(observed, list)).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "error" } });
    await waitFor(() => expect(currentLocation()).toContain("level=error"));
    await screen.findByText("kept 10");
    const next = screen.getByRole("log", { name: "Log lines" });
    scrollBox(next);
    watching(observed, next)[0]?.report(0);
    expect(next.scrollTop).toBe(800);
  });

  it("asks for errors alone and says when nothing is kept", async () => {
    const api = mockApi({ "GET /logs/stored": { status: 200, body: [] } });
    renderLogs("/logs?source=stored&level=error");
    // Warnings may well be kept: only errors were asked for.
    expect(await screen.findByText("No error is kept.")).toBeTruthy();
    expect(api.find("GET", "/logs/stored")[0]?.url.searchParams.get("level")).toBe("error");
  });

  it("offers to clear a search that matches nothing, live or stored", async () => {
    mockApi({
      "GET /logs": (c) => ({ status: 200, body: c.url.searchParams.has("q") ? [] : [line(1)] }),
      "GET /logs/stored": (c) => ({
        status: 200,
        body: c.url.searchParams.has("q") ? [] : [line(7, { level: "warn" })],
      }),
    });
    const { unmount } = renderLogs("/logs?q=nothing");
    expect(await screen.findByText("Nothing matches this search.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    await waitFor(() => expect(currentLocation()).toBe("/logs"));
    expect(await screen.findByText("line 1")).toBeTruthy();
    unmount();

    renderLogs("/logs?source=stored&q=nothing");
    expect(await screen.findByText("Nothing matches this search.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    await waitFor(() => expect(currentLocation()).toBe("/logs?source=stored"));
    expect(await screen.findByText("line 7")).toBeTruthy();
  });
});
