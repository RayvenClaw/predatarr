import { focusManager, QueryClient, QueryObserver } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { makeQueryClient } from "../app/App";
import { instance } from "../test/fixtures";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { apiError, mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";
import { onUnauthorized } from "../api/client";
import { connectEvents, liveConnected, onLiveLog, type LogEntry } from "./events";

let stop: (() => void) | undefined;
afterEach(() => {
  stop?.();
  stop = undefined;
  focusManager.setFocused(undefined);
});

const ME = { kind: "user", name: "admin" };

function setup() {
  installEventSource();
  // A lost stream asks whether the session still exists.
  const api = mockApi({ "GET /auth/me": { status: 200, body: ME } });
  const qc = new QueryClient();
  const invalidate = vi.spyOn(qc, "invalidateQueries");
  stop = connectEvents(qc, { batchMs: 10, minDelayMs: 1_000, maxDelayMs: 8_000 });
  return { qc, invalidate, api, es: MockEventSource.latest() };
}

const families = (spy: { mock: { calls: unknown[][] } }) =>
  spy.mock.calls.map((c) => (c[0] as { queryKey: string[] }).queryKey[0]).sort();

const count = (spy: { mock: { calls: unknown[][] } }, family: string) =>
  families(spy).filter((f) => f === family).length;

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
    // The run-state heartbeat leaves the whole-library counts alone.
    await waitFor(() => expect(families(invalidate)).toEqual(["instances", "preflight"]));
  });

  it("refreshes every discovery query on discovery.updated and on reconnect", async () => {
    const { es, invalidate } = setup();
    es.emit("discovery.updated", { phase: "run_finished", outcome: "ok" });
    await waitFor(() => expect(families(invalidate)).toEqual(["discovery"]));
    invalidate.mockClear();
    es.open();
    await waitFor(() => expect(families(invalidate)).toContain("discovery"));
  });

  it("refreshes every family after a reconnect, but not the lists on the first open", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    es.open();
    vi.advanceTimersByTime(10);
    expect(families(invalidate)).toEqual(["discovery", "hunts", "instances", "stats"]);
    invalidate.mockClear();
    es.fail();
    vi.advanceTimersByTime(1_000);
    MockEventSource.latest().open();
    vi.advanceTimersByTime(10);
    expect(families(invalidate)).toEqual([
      "discovery",
      "facets",
      "hunts",
      "instances",
      "item",
      "items",
      "preflight",
      "queue",
      "stats",
    ]);
  });

  it("refreshes every family when the first attempt failed before it ever opened", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    // The page loaded while the server restarted: its own first fetches may have failed too.
    es.fail();
    vi.advanceTimersByTime(1_000);
    MockEventSource.latest().open();
    vi.advanceTimersByTime(10);
    expect(families(invalidate)).toEqual(expect.arrayContaining(["facets", "items", "queue"]));
  });

  it("refetches the findings list at most once per throttle window, the rest every batch", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    // A hunt dispatching every 400 ms for 4 s.
    for (let i = 0; i < 10; i++) {
      es.emit("item.updated", { instance_id: 1 });
      vi.advanceTimersByTime(400);
    }
    // The first event went out at once; the rest wait for the end of the 5 s window.
    expect(count(invalidate, "items")).toBe(1);
    expect(count(invalidate, "facets")).toBe(1);
    expect(count(invalidate, "item")).toBe(10);
    vi.advanceTimersByTime(1_010);
    expect(count(invalidate, "items")).toBe(2);
    expect(count(invalidate, "facets")).toBe(2);
    // A quiet stream lets the next event through at once again.
    vi.advanceTimersByTime(5_000);
    es.emit("hunt.updated", { instance_id: 1, hunt_id: 2 });
    vi.advanceTimersByTime(10);
    expect(count(invalidate, "items")).toBe(3);
  });

  it("keeps the throttle window when the wall clock is set back", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    es.emit("item.updated", { instance_id: 1 });
    vi.advanceTimersByTime(10);
    expect(count(invalidate, "items")).toBe(1);
    // A hand-set clock, or an NTP step after a resume, an hour back. Only Date moves.
    vi.setSystemTime(Date.now() - 3_600_000);
    es.emit("item.updated", { instance_id: 1 });
    vi.advanceTimersByTime(5_000);
    expect(count(invalidate, "items")).toBe(2);
  });

  it("only marks queries stale in a hidden tab, and fetches the shown ones on return", async () => {
    installEventSource();
    const qc = makeQueryClient();
    qc.mount();
    stop = connectEvents(qc, { batchMs: 10 });
    const es = MockEventSource.latest();
    const items = vi.fn(() => Promise.resolve(["row"]));
    const targets = vi.fn(() => Promise.resolve(["target"]));
    const observers = [
      new QueryObserver(qc, { queryKey: ["items"], queryFn: items }).subscribe(() => {}),
      new QueryObserver(qc, { queryKey: ["targets"], queryFn: targets }).subscribe(() => {}),
    ];
    try {
      await waitFor(() => expect(qc.getQueryState(["items"])?.status).toBe("success"));
      focusManager.setFocused(false);
      es.emit("item.updated", { instance_id: 1 });
      await waitFor(() => expect(qc.getQueryState(["items"])?.isInvalidated).toBe(true));
      expect(items).toHaveBeenCalledOnce();

      focusManager.setFocused(true);
      await waitFor(() => expect(items).toHaveBeenCalledTimes(2));
      // Nothing marked it stale, so returning does not refetch it.
      expect(targets).toHaveBeenCalledOnce();
    } finally {
      for (const off of observers) off();
      qc.unmount();
    }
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
    // An open alone does not reset the backoff: the stream can fail again before it delivers.
    MockEventSource.latest().open();
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(3_999);
    expect(MockEventSource.instances).toHaveLength(3);
    vi.advanceTimersByTime(1);
    expect(MockEventSource.instances).toHaveLength(4);
    // A stream that delivers an event does.
    MockEventSource.latest().open();
    MockEventSource.latest().emit("queue.updated", {});
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(5);

    const last = MockEventSource.latest();
    stop?.();
    stop = undefined;
    expect(last.closed).toBe(true);
    vi.advanceTimersByTime(60_000);
    expect(MockEventSource.instances).toHaveLength(5);
  });

  it("reconnects a stream that stays silent for 45 s, pings included", () => {
    vi.useFakeTimers();
    const { es } = setup();
    es.open();
    vi.advanceTimersByTime(30_000);
    es.emit("ping", {});
    vi.advanceTimersByTime(30_000);
    es.emit("log", { seq: 1, ts: 1, level: "info", target: "t", message: "m" });
    vi.advanceTimersByTime(44_999);
    expect(es.closed).toBe(false);
    expect(liveConnected()).toBe(true);
    vi.advanceTimersByTime(1);
    expect(es.closed).toBe(true);
    expect(liveConnected()).toBe(false);
    // Through the usual backoff, which the delivered events had reset.
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(2);
    // A source that never opens is given up on the same way.
    vi.advanceTimersByTime(45_000);
    expect(MockEventSource.latest().closed).toBe(true);
    vi.advanceTimersByTime(2_000);
    expect(MockEventSource.instances).toHaveLength(3);
  });

  it("does not judge a server that never pings by its silence", () => {
    vi.useFakeTimers();
    const { es, api } = setup();
    es.open();
    // An older server keeps the stream alive with SSE comments, which never reach script.
    vi.advanceTimersByTime(46_000);
    es.emit("instance.status", { instance_id: 1 });
    vi.advanceTimersByTime(10 * 60_000);
    expect(es.closed).toBe(false);
    expect(liveConnected()).toBe(true);
    expect(MockEventSource.instances).toHaveLength(1);
    expect(api.find("GET", "/auth/me")).toHaveLength(0);
  });

  it("stops reconnecting once the session is gone, and tells the app", async () => {
    vi.useFakeTimers();
    const { es } = setup();
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    const unauthorized = vi.fn();
    const off = onUnauthorized(unauthorized);
    es.open();
    es.fail();
    await vi.waitFor(() => expect(unauthorized).toHaveBeenCalledOnce());
    off();
    vi.advanceTimersByTime(60_000);
    expect(MockEventSource.instances).toHaveLength(1);
    expect(liveConnected()).toBe(false);
  });

  it("asks whether the session still holds and reconnects when it does", async () => {
    vi.useFakeTimers();
    const { es, api } = setup();
    es.open();
    es.fail();
    await vi.waitFor(() => expect(api.find("GET", "/auth/me")).toHaveLength(1));
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(2);
  });

  it("signs out instead of reconnecting when the server ends a revoked session's stream", async () => {
    installEventSource();
    let revoked = false;
    mockApi({
      "GET /auth/me": () =>
        revoked ? { status: 401, body: apiError("unauthorized") } : { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });
    const es = MockEventSource.latest();
    act(() => es.open());
    revoked = true;
    act(() => es.fail());
    expect(await screen.findByLabelText("Username")).toBeTruthy();
    expect(MockEventSource.instances.every((s) => s.closed)).toBe(true);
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
