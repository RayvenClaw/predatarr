import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { Link } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LogEntry } from "../../api/queries";
import { mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { connectEvents } from "../../lib/events";
import { levelAtLeast } from "../../lib/format";
import { QueryClient } from "@tanstack/react-query";
import { appendLogs, LOG_CAP, LogsPage, matchesQuery } from "./LogsPage";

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

/** The server's answer to GET /logs over `server`, filtered by `level` and `after`. */
const serve = (server: LogEntry[]) => (c: Call) => {
  const level = c.url.searchParams.get("level") ?? "info";
  const after = Number(c.url.searchParams.get("after") ?? -1);
  return {
    status: 200,
    body: server.filter((e) => e.seq > after && levelAtLeast(e.level, level)),
  };
};

/** Give the log list the scroll box jsdom lacks: 100 px per line in a 200 px window. */
function scrollBox(list: HTMLElement) {
  const height = 200;
  const total = () => list.querySelectorAll("li").length * 100;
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

  it("writes the level and debounced search to the URL", async () => {
    mockApi({ "GET /logs": { status: 200, body: [] } });
    renderLogs();
    await screen.findByText("No log lines");
    fireEvent.change(screen.getByLabelText("Level"), { target: { value: "error" } });
    await waitFor(() => expect(currentLocation()).toBe("/logs?level=error"));
    fireEvent.change(screen.getByLabelText("Search logs"), { target: { value: "auth" } });
    await waitFor(() => expect(currentLocation()).toBe("/logs?level=error&q=auth"));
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

  it("pauses and resumes auto-scroll", async () => {
    mockApi({ "GET /logs": { status: 200, body: [line(1)] } });
    renderLogs();
    const pause = await screen.findByRole("button", { name: "Pause auto-scroll" });
    fireEvent.click(pause);
    expect(
      screen.getByRole("button", { name: /Resume auto-scroll/ }).getAttribute("aria-pressed"),
    ).toBe("true");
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
    const resume = screen.getByRole("button", { name: "Resume auto-scroll" });
    expect(resume.getAttribute("aria-pressed")).toBe("true");
    act(() => es.emit("log", line(11)));
    expect(await screen.findByRole("button", { name: "Resume auto-scroll (1 new)" })).toBeTruthy();
    expect(list.scrollTop).toBe(300);

    scrollTo(900);
    const pause = screen.getByRole("button", { name: "Pause auto-scroll" });
    expect(pause.getAttribute("aria-pressed")).toBe("false");
    act(() => es.emit("log", line(12)));
    await screen.findByText("line 12");
    expect(list.scrollTop).toBe(1000);
    stop();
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
