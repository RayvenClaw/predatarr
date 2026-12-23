/**
 * The server-sent event stream (GET /api/v1/events) for the signed-in app.
 *
 * One EventSource, opened relative to <base href>. Events invalidate the TanStack
 * queries they affect, sync progress patches the cached instance list in place, and
 * log lines go to whoever listens (the Logs page). On error the source is closed and
 * reopened with exponential backoff, so a restarted server is picked up again. The server
 * starts every stream with a `ping` and sends one every 15 s whatever else it sends, so a
 * stream silent for much longer than that is treated as lost too, from its start on. The
 * server also ends the stream when the session is gone; a lost stream therefore asks
 * /auth/me, whose 401 signs the app out (api/client.ts onUnauthorized) and stops the
 * reconnects.
 *
 * A hidden tab only marks queries stale; the query client's refetchOnWindowFocus fetches
 * the ones on screen when the tab is shown again (app/App.tsx).
 */
import type { Query, QueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { focusManager, useQueryClient } from "@tanstack/react-query";
import { api, ApiError, unwrap, type Schemas } from "../api/client";

type Instance = Schemas["InstanceOut"];
export type LogEntry = Schemas["LogEntry"];
export type LiveStatus = "off" | "connecting" | "open";

let status: LiveStatus = "off";
const statusListeners = new Set<() => void>();
const logListeners = new Set<(e: LogEntry) => void>();

function setStatus(next: LiveStatus) {
  if (status === next) return;
  status = next;
  for (const l of statusListeners) l();
}

export const liveConnected = () => status === "open";

/** How long a fetched answer counts as current without a live stream to say otherwise. */
export const STALE_MS = 5_000;

/**
 * The staleTime of a query an event marks stale when it changes. With the stream up, coming back
 * to a page need not ask again; 30 s still covers what changes without an event (an ignore that
 * runs out, as src/http/counts.rs expires its counts for).
 */
export const liveStaleTime = () => (liveConnected() ? 30_000 : STALE_MS);

export function useLiveStatus(): LiveStatus {
  return useSyncExternalStore(
    (cb) => {
      statusListeners.add(cb);
      return () => statusListeners.delete(cb);
    },
    () => status,
  );
}

/** Receive every `log` event; returns the unsubscribe function. */
export function onLiveLog(listener: (e: LogEntry) => void): () => void {
  logListeners.add(listener);
  return () => logListeners.delete(listener);
}

function parse(data: unknown): Record<string, unknown> | null {
  if (typeof data !== "string" || data.length > 65_536) return null;
  try {
    const v: unknown = JSON.parse(data);
    return typeof v === "object" && v !== null && !Array.isArray(v)
      ? (v as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

const isInt = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v);

export function isLogEntry(
  v: Record<string, unknown> | null,
): v is LogEntry & Record<string, unknown> {
  return (
    !!v &&
    isInt(v.seq) &&
    isInt(v.ts) &&
    typeof v.level === "string" &&
    typeof v.target === "string" &&
    typeof v.message === "string"
  );
}

/** Which query families each event makes stale. */
const INVALIDATES: Record<string, readonly string[]> = {
  // Also the items' preflight counts. Not the Library's grid: it shows the *arr's titles, which
  // library.updated covers. A title's page lists its items' statuses, so that one follows items.
  "item.updated": ["items", "facets", "stats", "item", "library-title", "preflight", "stuck"],
  "library.updated": ["library", "library-title"],
  // Not "stats": they count statuses and kinds, which a hunt does not change. When its grab or
  // import changes an item, item.updated comes too.
  "hunt.updated": ["hunts", "instances", "items", "item", "facets", "stuck"],
  // Sent when a worker's run state changed, and once a minute while it ticks.
  "instance.status": ["instances"],
  "queue.updated": ["queue"],
  // Every discovery query key starts with "discovery" (pages/discovery/queries.ts), except the
  // two Sonarr answers, ["sonarr-options", instanceId] and ["tvdb-suggest", id, instanceId]:
  // they are left out on purpose, as a run or an approval does not change them and a refetch
  // would ask Sonarr (and its rate-limited TVDB lookup) again for nothing.
  "discovery.updated": ["discovery"],
};

/** Whether a query is an infinite list scrolled past {@link LIVE_PAGES}. */
export function deepList(q: { state: { data?: unknown } }): boolean {
  const data = q.state.data as { pages?: unknown } | undefined;
  return Array.isArray(data?.pages) && data.pages.length > LIVE_PAGES;
}

/** What the first open of the stream looks at again: what changes all the time. */
const FIRST_OPEN = ["instances", "stats", "hunts", "discovery"];

/** Events sent while the stream was down are lost, so a reconnect refreshes every family. */
const EVERY_FAMILY = [...new Set(Object.values(INVALIDATES).flat())];

/**
 * Costly to refetch: the Findings and Activity lists reload every page they have loaded, facets
 * and stats (the navigation's badges, on every page) count the whole library, and an instance's
 * preflight counts its items' profiles and languages, the instance list runs some dozen
 * statements, and Why stuck reads every open finding. A hunt cycle sends item and hunt events many times a second, each of which would
 * otherwise read an open item again in full (some ten statements), and a discovery run sends one
 * event per write to Sonarr, each reloading up to LIVE_PAGES pages of candidates. A lone event
 * still goes out within the batch: the window only paces what follows it.
 */
const THROTTLED = new Set([
  "item",
  "discovery",
  "items",
  "facets",
  "stats",
  "hunts",
  "preflight",
  "instances",
  "library",
  "library-title",
  "stuck",
]);

/**
 * A live event refetches an infinite list only up to this many pages. Each page is a request, in
 * sequence, so a list scrolled 100 pages deep would ask 100 times per event. Deeper ones are marked
 * stale instead: they come back with the next filter change or when the tab is shown again.
 */
const LIVE_PAGES = 5;

/** The first open only catches up: what a page fetched this recently is left alone. */
const FRESH_MS = 2_000;

export interface ConnectOptions {
  url?: string;
  minDelayMs?: number;
  maxDelayMs?: number;
  /** Coalesce invalidations arriving within this window. */
  batchMs?: number;
  /**
   * Invalidate the THROTTLED families no sooner than this after their last fetch settled; the
   * rest wait only for the batch (and, like these, for a fetch of theirs in flight).
   */
  throttleMs?: number;
  /** Reconnect after this long without any event, pings included. */
  idleMs?: number;
}

/** Open the stream; returns a function that closes it for good (e.g. on sign-out). */
export function connectEvents(
  qc: QueryClient,
  {
    url = "api/v1/events",
    minDelayMs = 1_000,
    maxDelayMs = 30_000,
    batchMs = 200,
    throttleMs = 5_000,
    idleMs = 45_000,
  }: ConnectOptions = {},
): () => void {
  let source: EventSource | null = null;
  let attempt = 0;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let idle: ReturnType<typeof setTimeout> | undefined;
  let flush: ReturnType<typeof setTimeout> | undefined;
  let flushAt = 0;
  let throttledAt = -Infinity;
  let stopped = false;
  // Set once a stream is lost: events sent until the next open never arrive.
  let missed = false;
  const pending = new Set<string>();
  // Families the first open asked for. An event for one of them takes it out again.
  const catchUp = new Set<string>();

  /** Flush in `ms`, unless a flush already comes sooner. */
  const schedule = (ms: number) => {
    // A monotonic clock: a wall clock set back (by hand, or NTP after a resume) would hold
    // the throttled families back for as long.
    const at = performance.now() + ms;
    if (flush !== undefined && flushAt <= at) return;
    clearTimeout(flush);
    flushAt = at;
    flush = setTimeout(run, ms);
  };

  /** A query of the family is fetching: a refetch, a page's poll, its "Load more". */
  const fetching = (f: string) => qc.isFetching({ queryKey: [f] }) > 0;

  function run() {
    flush = undefined;
    const now = performance.now();
    // The throttle window starts once the costly lists have settled, not when their refetch
    // began: one that takes longer than the window would otherwise run back to back.
    const throttledBusy = [...THROTTLED].some(fetching);
    if (throttledBusy) throttledAt = now;
    const due = throttledAt + throttleMs <= now;
    // A family still fetching waits for that fetch to settle. Invalidating it now would cancel
    // the fetch (an infinite list then starts every loaded page over, so steady events could keep
    // it from ever finishing), or, joining it, be cleared by an answer that may predate the event.
    const busy = [...pending].filter(fetching);
    const stale = [...pending].filter((f) => (due || !THROTTLED.has(f)) && !busy.includes(f));
    if (stale.some((f) => THROTTLED.has(f))) throttledAt = now;
    const refetchType = focusManager.isFocused() ? "active" : "none";
    for (const f of stale) {
      pending.delete(f);
      const older = catchUp.delete(f)
        ? (q: Query) => Date.now() - q.state.dataUpdatedAt >= FRESH_MS
        : () => true;
      // Marked in one step and fetched in another, as the fetch leaves out what is scrolled deep.
      void qc.invalidateQueries(
        { queryKey: [f], refetchType: "none", predicate: older },
        { cancelRefetch: false },
      );
      if (refetchType === "active") {
        void qc.refetchQueries(
          {
            queryKey: [f],
            type: "active",
            stale: true,
            predicate: (q) => older(q) && !deepList(q),
          },
          { cancelRefetch: false },
        );
      }
    }
    if (pending.size === 0) return;
    // A fetch in flight is looked at again after a batch; the rest wait for the throttle window.
    schedule(busy.length > 0 || throttledBusy ? batchMs : throttledAt + throttleMs - now);
  }

  const invalidate = (families: readonly string[]) => {
    for (const f of families) {
      pending.add(f);
      catchUp.delete(f);
    }
    schedule(batchMs);
  };

  const onSyncProgress = (e: MessageEvent) => {
    const d = parse(e.data);
    if (!d || !isInt(d.instance_id) || !isInt(d.done) || !isInt(d.total)) return;
    const phase = typeof d.phase === "string" ? d.phase.slice(0, 64) : null;
    qc.setQueryData<Instance[]>(["instances"], (list) =>
      list?.map((i) =>
        i.id === d.instance_id
          ? {
              ...i,
              run: {
                ...i.run,
                syncing: true,
                phase,
                done: d.done as number,
                total: d.total as number,
              },
            }
          : i,
      ),
    );
  };

  /** Close a failed or silent stream and try again after the backoff. */
  function lost(es: EventSource) {
    es.close();
    if (source !== es) return;
    source = null;
    missed = true;
    clearTimeout(idle);
    if (stopped) return;
    setStatus("connecting");
    const delay = Math.min(maxDelayMs, minDelayMs * 2 ** attempt);
    attempt++;
    retry = setTimeout(open, delay);
    // Not an auth call: its 401 tells the app the session is gone.
    unwrap(api.GET("/api/v1/auth/me")).catch((e: unknown) => {
      if (e instanceof ApiError && e.status === 401) stop();
    });
  }

  function open() {
    if (stopped) return;
    setStatus("connecting");
    const es = new EventSource(url);
    source = es;
    // A half-open connection (after sleep or a network change) or a proxy that buffers the
    // stream never reports an error; only the silence gives it away. The server pings first and
    // then on a beat that its other events do not push back, so this holds for a busy stream
    // too, and for one that never delivers anything.
    const alive = () => {
      if (source !== es) return;
      clearTimeout(idle);
      idle = setTimeout(() => lost(es), idleMs);
    };
    // The ping every stream opens with.
    let greeted = false;
    const on = (name: string, listener: (e: MessageEvent) => void) =>
      es.addEventListener(name, ((e: MessageEvent) => {
        // The stream delivers, so the next loss starts the backoff over. An open and its first
        // ping alone do not: a stream that opens and then fails or stays silent keeps backing off.
        if (name !== "ping" || greeted) attempt = 0;
        greeted = true;
        alive();
        listener(e);
      }) as EventListener);
    alive();
    es.onopen = () => {
      alive();
      setStatus("open");
      // Anything may have changed while we were away, also when the first attempts failed
      // (a query that failed meanwhile is fetched again too). An open without a loss before it
      // follows the pages' own first fetch, so it only catches up on what changes all the time.
      invalidate(missed ? EVERY_FAMILY : FIRST_OPEN);
      if (!missed) for (const f of FIRST_OPEN) catchUp.add(f);
    };
    es.onerror = () => lost(es);
    // Its only job is to be an event: `on` holds off the watchdog.
    on("ping", () => {});
    for (const [name, families] of Object.entries(INVALIDATES)) {
      on(name, () => invalidate(families));
    }
    on("sync.progress", onSyncProgress);
    on("log", (e) => {
      if (logListeners.size === 0) return;
      const entry = parse(e.data);
      if (!isLogEntry(entry)) return;
      for (const l of logListeners) l(entry);
    });
  }

  function stop() {
    stopped = true;
    clearTimeout(retry);
    clearTimeout(flush);
    clearTimeout(idle);
    source?.close();
    source = null;
    setStatus("off");
  }

  open();
  return stop;
}

/** Mount once inside the signed-in app; unmounting (sign-out) closes the stream. */
export function LiveEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    if (typeof EventSource === "undefined") return;
    return connectEvents(qc);
  }, [qc]);
  return null;
}
