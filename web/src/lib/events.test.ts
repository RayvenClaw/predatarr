import {
  focusManager,
  InfiniteQueryObserver,
  QueryClient,
  QueryObserver,
  type InfiniteData,
} from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { makeQueryClient } from "../app/App";
import { instance } from "../test/fixtures";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { apiError, mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";
import { onUnauthorized } from "../api/client";
import { connectEvents, liveConnected, liveStaleTime, onLiveLog, type LogEntry } from "./events";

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
  it("keeps an answer current longer while the stream can say when it changes", async () => {
    const { es, qc } = setup();
    const stale = () =>
      new QueryObserver(qc, {
        queryKey: ["items"],
        queryFn: () => [],
        staleTime: liveStaleTime,
      }).getCurrentResult().isStale;
    qc.setQueryData(["items"], [], { updatedAt: Date.now() - 6_000 });
    expect(stale()).toBe(true);

    es.open();
    expect(stale()).toBe(false);
    es.emit("item.updated", {});
    await waitFor(() => expect(stale()).toBe(true));

    qc.setQueryData(["items"], [], { updatedAt: Date.now() - 6_000 });
    expect(stale()).toBe(false);
    es.fail();
    expect(stale()).toBe(true);
  });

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
      "library-title",
      "preflight",
      "stats",
      "stuck",
    ]);
  });

  it("leaves the library counts alone on the run-state heartbeat", async () => {
    const { es, invalidate } = setup();
    es.emit("instance.status", { instance_id: 1 });
    await waitFor(() => expect(families(invalidate)).toEqual(["instances"]));
  });

  it("leaves the library counts alone on a hunt event", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    es.emit("hunt.updated", { instance_id: 1, hunt_id: 10 });
    vi.advanceTimersByTime(300);
    // A hunt changes no status or kind counts; when it changes an item, item.updated says so.
    expect(families(invalidate)).toEqual([
      "facets",
      "hunts",
      "instances",
      "item",
      "items",
      "stuck",
    ]);
  });

  it("refreshes every discovery query on discovery.updated and on reconnect", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    es.emit("discovery.updated", { phase: "run_finished", outcome: "ok" });
    vi.advanceTimersByTime(300);
    expect(families(invalidate)).toEqual(["discovery"]);
    invalidate.mockClear();
    es.open();
    vi.advanceTimersByTime(5_000);
    expect(families(invalidate)).toContain("discovery");
  });

  it("paces what a burst of events reloads, and still shows a lone event at once", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    // An item open in the drawer during a hunt, and the candidates while a run writes to Sonarr.
    for (let i = 0; i < 25; i++) {
      es.emit("item.updated", { instance_id: 1 });
      es.emit("discovery.updated", { phase: "decisions", outcome: null });
      vi.advanceTimersByTime(200);
    }
    expect(count(invalidate, "item")).toBe(1);
    expect(count(invalidate, "discovery")).toBe(1);
    vi.advanceTimersByTime(100);
    expect(count(invalidate, "item")).toBe(2);
    expect(count(invalidate, "discovery")).toBe(2);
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
    expect(families(invalidate)).toEqual(["queue"]);
    // The costly ones were refreshed a second ago, at the first open: they wait out their window.
    vi.advanceTimersByTime(5_000);
    expect(families(invalidate)).toEqual([
      "discovery",
      "facets",
      "hunts",
      "instances",
      "item",
      "items",
      "library",
      "library-title",
      "preflight",
      "queue",
      "stats",
      "stuck",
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
    expect(count(invalidate, "stats")).toBe(1);
    expect(count(invalidate, "item")).toBe(1);
    vi.advanceTimersByTime(1_010);
    expect(count(invalidate, "items")).toBe(2);
    expect(count(invalidate, "facets")).toBe(2);
    expect(count(invalidate, "stats")).toBe(2);
    // A quiet stream lets the next event through at once again.
    vi.advanceTimersByTime(5_000);
    es.emit("hunt.updated", { instance_id: 1, hunt_id: 2 });
    vi.advanceTimersByTime(10);
    expect(count(invalidate, "items")).toBe(3);
  });

  it("reads the instances once per window while a hunt reports, and nothing else", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    for (let i = 0; i < 8; i++) {
      es.emit("instance.status", { instance_id: 1 });
      vi.advanceTimersByTime(500);
    }
    expect(families(invalidate)).toEqual(["instances"]);
    vi.advanceTimersByTime(5_000);
    expect(families(invalidate)).toEqual(["instances", "instances"]);
  });

  it("refreshes the Library's grid for library changes, a title's page for item changes too", () => {
    vi.useFakeTimers();
    const { es, invalidate } = setup();
    es.emit("item.updated", { instance_id: 1 });
    vi.advanceTimersByTime(10);
    expect(count(invalidate, "library-title")).toBe(1);
    expect(count(invalidate, "library")).toBe(0);
    vi.advanceTimersByTime(5_000);
    es.emit("library.updated", { instance_id: 1 });
    vi.advanceTimersByTime(10);
    expect(count(invalidate, "library-title")).toBe(2);
    expect(count(invalidate, "library")).toBe(1);
  });

  it("marks a list scrolled deep stale without fetching all its pages again", async () => {
    vi.useFakeTimers();
    const { es, qc } = setup();
    const fetchPage = vi.fn(() => Promise.resolve("page"));
    const observed = (key: string, pages: number) => {
      qc.setQueryData([key, "list"], { pages: Array(pages).fill("page"), pageParams: [] });
      const o = new InfiniteQueryObserver(qc, {
        queryKey: [key, "list"],
        queryFn: fetchPage,
        initialPageParam: 0,
        getNextPageParam: () => undefined,
        staleTime: Infinity,
      });
      return o.subscribe(() => {});
    };
    const off = observed("items", 40);
    vi.advanceTimersByTime(10_000);
    es.emit("item.updated", { instance_id: 1 });
    await vi.advanceTimersByTimeAsync(20);
    expect(fetchPage).not.toHaveBeenCalled();
    expect(qc.getQueryState(["items", "list"])?.isInvalidated).toBe(true);
    off();
    qc.clear();
    const shallow = observed("items", 3);
    await vi.advanceTimersByTimeAsync(6_000);
    es.emit("item.updated", { instance_id: 1 });
    await vi.advanceTimersByTimeAsync(20);
    expect(fetchPage).toHaveBeenCalled();
    shallow();
  });

  it("does not fetch again what a page fetched just before the first open", async () => {
    vi.useFakeTimers();
    const { es, qc } = setup();
    const fetchIt = vi.fn(() => Promise.resolve([]));
    qc.setQueryData(["instances"], []);
    const off = new QueryObserver(qc, {
      queryKey: ["instances"],
      queryFn: fetchIt,
      staleTime: Infinity,
    }).subscribe(() => {});
    es.open();
    await vi.advanceTimersByTimeAsync(20);
    expect(fetchIt).not.toHaveBeenCalled();
    // A real event after it does refresh.
    es.emit("instance.status", { instance_id: 1 });
    await vi.advanceTimersByTimeAsync(5_020);
    expect(fetchIt).toHaveBeenCalledTimes(1);
    off();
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

  /** An infinite list whose pages each take `pageMs` to answer, with the version asked for. */
  function slowList(qc: QueryClient, family: string, pageMs: number, pages: number) {
    type Page = { page: number; v: number };
    const state = { version: 0, fetches: 0 };
    const observer = new InfiniteQueryObserver<
      Page,
      Error,
      InfiniteData<Page>,
      readonly unknown[],
      number
    >(qc, {
      queryKey: [family, {}],
      initialPageParam: 0,
      getNextPageParam: (_last, all) => (all.length < pages ? all.length : undefined),
      queryFn: ({ pageParam }) => {
        state.fetches++;
        const v = state.version;
        return new Promise<Page>((r) => setTimeout(() => r({ page: pageParam, v }), pageMs));
      },
    });
    return { state, observer, off: observer.subscribe(() => {}) };
  }

  it("lets a refetch longer than the throttle window finish while events keep coming", async () => {
    vi.useFakeTimers();
    installEventSource();
    const qc = new QueryClient();
    stop = connectEvents(qc, { batchMs: 10 });
    const es = MockEventSource.latest();
    // Findings scrolled to 5 pages at 1.4 s a page: a refetch takes 7 s.
    const { state, observer, off } = slowList(qc, "items", 1_400, 5);
    try {
      await vi.advanceTimersByTimeAsync(1_400);
      for (let i = 1; i < 5; i++) {
        void observer.fetchNextPage();
        await vi.advanceTimersByTimeAsync(1_400);
      }
      expect(observer.getCurrentResult().data?.pages).toHaveLength(5);
      state.version = 1;
      // A hunt sends item.updated every second for a minute.
      for (let s = 0; s < 60; s++) {
        es.emit("item.updated", { instance_id: 1 });
        await vi.advanceTimersByTimeAsync(1_000);
      }
      const pages = observer.getCurrentResult().data?.pages ?? [];
      expect(pages.map((p) => p.v)).toEqual(Array(5).fill(1));
    } finally {
      off();
    }
  });

  it("invalidates a family only once its fetch in flight has settled", async () => {
    vi.useFakeTimers();
    installEventSource();
    const qc = new QueryClient();
    stop = connectEvents(qc, { batchMs: 10 });
    const es = MockEventSource.latest();
    // The past downloads list, which is not throttled.
    const { state, observer, off } = slowList(qc, "queue", 1_000, 1);
    try {
      await vi.advanceTimersByTimeAsync(1_000);
      // A refetch (a poll, or an earlier event) asks while the data is still old…
      void observer.refetch();
      await vi.advanceTimersByTimeAsync(100);
      // …and the change it cannot have seen arrives meanwhile.
      state.version = 1;
      es.emit("queue.updated", { instance_id: 1 });
      await vi.advanceTimersByTimeAsync(900);
      expect(observer.getCurrentResult().data?.pages[0]?.v).toBe(0);
      await vi.advanceTimersByTimeAsync(1_100);
      expect(observer.getCurrentResult().data?.pages[0]?.v).toBe(1);
      expect(state.fetches).toBe(3);
    } finally {
      off();
    }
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
    // Nor does the ping every stream opens with.
    MockEventSource.latest().open();
    MockEventSource.latest().emit("ping", {});
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(7_999);
    expect(MockEventSource.instances).toHaveLength(4);
    vi.advanceTimersByTime(1);
    expect(MockEventSource.instances).toHaveLength(5);
    // A stream that delivers an event does…
    MockEventSource.latest().open();
    MockEventSource.latest().emit("ping", {});
    MockEventSource.latest().emit("queue.updated", {});
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(6);
    // …and so does a quiet one that stayed up for its next ping.
    MockEventSource.latest().open();
    MockEventSource.latest().emit("ping", {});
    vi.advanceTimersByTime(15_000);
    MockEventSource.latest().emit("ping", {});
    MockEventSource.latest().fail();
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(7);

    const last = MockEventSource.latest();
    stop?.();
    stop = undefined;
    expect(last.closed).toBe(true);
    vi.advanceTimersByTime(60_000);
    expect(MockEventSource.instances).toHaveLength(7);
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

  it("reconnects a busy stream that goes silent, though no ping came on it", () => {
    vi.useFakeTimers();
    const { es } = setup();
    es.open();
    // A worker hunting sends instance.status every 5 s, never 15 s of quiet for a ping…
    for (let i = 0; i < 120; i++) {
      vi.advanceTimersByTime(5_000);
      es.emit("instance.status", { instance_id: 1 });
    }
    expect(es.closed).toBe(false);
    // …until the laptop sleeps or a NAT drops the connection: no error, only silence.
    vi.advanceTimersByTime(44_999);
    expect(liveConnected()).toBe(true);
    vi.advanceTimersByTime(1);
    expect(es.closed).toBe(true);
    expect(liveConnected()).toBe(false);
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(2);
  });

  it("reconnects a stream that opens but delivers nothing, as through a buffering proxy", () => {
    vi.useFakeTimers();
    const { es } = setup();
    // The headers came through; the ping every stream starts with did not.
    es.open();
    vi.advanceTimersByTime(44_999);
    expect(liveConnected()).toBe(true);
    vi.advanceTimersByTime(1);
    expect(es.closed).toBe(true);
    vi.advanceTimersByTime(1_000);
    expect(MockEventSource.instances).toHaveLength(2);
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
