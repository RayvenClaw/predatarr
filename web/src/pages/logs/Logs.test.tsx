import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LogEntry } from "../../api/queries";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { connectEvents } from "../../lib/events";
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

  it("pauses and resumes auto-scroll", async () => {
    mockApi({ "GET /logs": { status: 200, body: [line(1)] } });
    renderLogs();
    const pause = await screen.findByRole("button", { name: "Pause auto-scroll" });
    fireEvent.click(pause);
    expect(
      screen.getByRole("button", { name: /Resume auto-scroll/ }).getAttribute("aria-pressed"),
    ).toBe("true");
  });
});
