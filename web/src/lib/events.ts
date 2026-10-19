/**
 * The server-sent event stream (GET /api/v1/events) for the signed-in app.
 *
 * One EventSource, opened relative to <base href>. Events invalidate the TanStack
 * queries they affect, sync progress patches the cached instance list in place, and
 * log lines go to whoever listens (the Logs page). On error the source is closed and
 * reopened with exponential backoff, so a restarted server is picked up again.
 */
import type { QueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { Schemas } from "../api/client";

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
  "item.updated": ["items", "facets", "stats", "item"],
  "hunt.updated": ["hunts", "instances", "items", "item", "facets", "stats"],
  "instance.status": ["instances", "stats", "preflight"],
  "queue.updated": ["queue"],
  // Every discovery query key starts with "discovery" (pages/discovery/queries.ts).
  "discovery.updated": ["discovery"],
};

export interface ConnectOptions {
  url?: string;
  minDelayMs?: number;
  maxDelayMs?: number;
  /** Coalesce invalidations arriving within this window. */
  batchMs?: number;
}

/** Open the stream; returns a function that closes it for good (e.g. on sign-out). */
export function connectEvents(
  qc: QueryClient,
  {
    url = "api/v1/events",
    minDelayMs = 1_000,
    maxDelayMs = 30_000,
    batchMs = 200,
  }: ConnectOptions = {},
): () => void {
  let source: EventSource | null = null;
  let attempt = 0;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let flush: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  const pending = new Set<string>();

  const invalidate = (families: readonly string[]) => {
    for (const f of families) pending.add(f);
    if (flush !== undefined) return;
    flush = setTimeout(() => {
      flush = undefined;
      const stale = [...pending];
      pending.clear();
      for (const f of stale) void qc.invalidateQueries({ queryKey: [f] });
    }, batchMs);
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

  function open() {
    if (stopped) return;
    setStatus("connecting");
    const es = new EventSource(url);
    source = es;
    es.onopen = () => {
      attempt = 0;
      setStatus("open");
      // Anything may have changed while we were away.
      invalidate(["instances", "stats", "hunts", "discovery"]);
    };
    es.onerror = () => {
      es.close();
      if (source === es) source = null;
      if (stopped) return;
      setStatus("connecting");
      const delay = Math.min(maxDelayMs, minDelayMs * 2 ** attempt);
      attempt++;
      retry = setTimeout(open, delay);
    };
    for (const [name, families] of Object.entries(INVALIDATES)) {
      es.addEventListener(name, () => invalidate(families));
    }
    es.addEventListener("sync.progress", onSyncProgress as EventListener);
    es.addEventListener("log", ((e: MessageEvent) => {
      const entry = parse(e.data);
      if (!isLogEntry(entry)) return;
      for (const l of logListeners) l(entry);
    }) as EventListener);
  }

  open();
  return () => {
    stopped = true;
    clearTimeout(retry);
    clearTimeout(flush);
    source?.close();
    source = null;
    setStatus("off");
  };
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
