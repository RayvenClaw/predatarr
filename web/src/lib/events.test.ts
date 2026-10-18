import { QueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { instance } from "../test/fixtures";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";
import { connectEvents, liveConnected, onLiveLog, type LogEntry } from "./events";

let stop: (() => void) | undefined;
afterEach(() => {
  stop?.();
  stop = undefined;
});

function setup() {
  installEventSource();
  const qc = new QueryClient();
  const invalidate = vi.spyOn(qc, "invalidateQueries");
  stop = connectEvents(qc, { batchMs: 10, minDelayMs: 1_000, maxDelayMs: 8_000 });
  return { qc, invalidate, es: MockEventSource.latest() };
}

const families = (spy: { mock: { calls: unknown[][] } }) =>
  spy.mock.calls.map((c) => (c[0] as { queryKey: string[] }).queryKey[0]).sort();

describe("SSE events", () => {
  it("opens one stream relative to <base href> and reports connected", () => {
    const { es } = setup();
    expect(es.url).toBe("api/v1/events");
    expect(liveConnected()).toBe(false);
    es.open();
    expect(liveConnected()).toBe(true);
  });

  it("invalidates the affected queries, coalescing bursts", async () => {
    const { es, invalidate } = setup();
    es.emit("item.updated", { instance_id: 1 });
    es.emit("item.updated", { instance_id: 1 });
    es.emit("hunt.updated", { instance_id: 1, hunt_id: 9 });
    await waitFor(() => expect(invalidate).toHaveBeenCalled());
    expect(families(invalidate)).toEqual([
      "facets",
      "hunts",
      "instances",
      "item",
      "items",
      "stats",
    ]);
    invalidate.mockClear();
    es.emit("instance.status", { instance_id: 1 });
    await waitFor(() => expect(families(invalidate)).toEqual(["instances", "preflight", "stats"]));
  });

  it("refreshes every discovery query on discovery.updated and on reconnect", async () => {
    const { es, invalidate } = setup();
    es.emit("discovery.updated", { phase: "run_finished", outcome: "ok" });
    await waitFor(() => expect(families(invalidate)).toEqual(["discovery"]));
    invalidate.mockClear();
    es.open();
    await waitFor(() => expect(families(invalidate)).toContain("discovery"));
  });

  it("patches sync progress into the cached instances", () => {
    const { qc, es } = setup();
    qc.setQueryData(["instances"], [instance({ id: 1 }), instance({ id: 2, name: "Other" })]);
    es.emit("sync.progress", { instance_id: 1, phase: "movies", done: 40, total: 200 });
    const list = qc.getQueryData<ReturnType<typeof instance>[]>(["instances"]);
    expect(list?.[0]?.run).toMatchObject({ syncing: true, phase: "movies", done: 40, total: 200 });
    expect(list?.[1]?.run.syncing).toBe(false);
    es.emit("sync.progress", "{not json");
    es.emit("sync.progress", { instance_id: "1", done: 1, total: 2 });
    expect(qc.getQueryData<ReturnType<typeof instance>[]>(["instances"])?.[0]?.run.done).toBe(40);
  });

  it("hands valid log lines to listeners and drops malformed ones", () => {
    const { es } = setup();
    const got: LogEntry[] = [];
    const off = onLiveLog((e) => got.push(e));
    const line = {
      seq: 7,
      ts: 1_700_000_000_000,
      level: "warn",
      target: "hunt",
      message: "x",
      fields: {},
    };
    es.emit("log", line);
    es.emit("log", { seq: "8", message: "bad" });
    es.emit("log", "]]");
    off();
    es.emit("log", { ...line, seq: 8 });
    expect(got).toEqual([line]);
  });

  it("reconnects with exponential backoff and stops for good when closed", () => {
    vi.useFakeTimers();
    const { es } = setup();
    es.open();
    es.fail();
    expect(es.closed).toBe(true);
    expect(liveConnected()).toBe(false);
    expect(MockEventSource.instances).toHaveLength(1);
    vi.advanceTimersByTime(999);
    expect(MockEventSource.instances).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(MockEventSource.instances).toHaveLength(2);
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(1_999);
    expect(MockEventSource.instances).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(MockEventSource.instances).toHaveLength(3);
    // A successful open resets the backoff.
    MockEventSource.latest().open();
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(4);

    const last = MockEventSource.latest();
    stop?.();
    stop = undefined;
    expect(last.closed).toBe(true);
    vi.advanceTimersByTime(60_000);
    expect(MockEventSource.instances).toHaveLength(4);
  });

  it("is opened for the signed-in app and closed on sign-out", async () => {
    installEventSource();
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "POST /auth/logout": { status: 204 },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });
    expect(MockEventSource.instances).toHaveLength(1);
    const es = MockEventSource.latest();
    es.open();
    expect(await screen.findByText("Live updates")).toBeTruthy();
    const [signOut] = screen.getAllByRole("button", { name: "Sign out" });
    fireEvent.click(signOut as HTMLElement);
    await screen.findByLabelText("Username");
    expect(es.closed).toBe(true);
  });
});
