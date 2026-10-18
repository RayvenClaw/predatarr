import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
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
