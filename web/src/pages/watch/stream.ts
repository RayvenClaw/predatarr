/** Data and lifecycle of one stream session (docs/specs/streaming.md §12). */
import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, ApiError, baseUrl, isTransient, unwrap, type Schemas } from "../../api/client";
import { STUCK_MS } from "./steps";

export type StreamInfo = Schemas["StreamInfo"];

export const streamKey = (id: string) => ["stream", id] as const;

/**
 * While preparing every 500 ms, every second until the first picture so its steps move, then every
 * 5 s (which also keeps the server's idle reaper away).
 */
export const PREPARING_MS = 500;
export const STARTING_MS = 1_000;
export const PLAYING_MS = 5_000;

/** The stream no longer exists, or the session that owned it does not. */
export const streamGone = (e: unknown) =>
  e instanceof ApiError && (e.status === 404 || e.status === 401);

/** Nothing is being built and nothing has moved for a while: no step is about to change. */
export const settled = (p: StreamInfo["progress"]) =>
  p.segments_building === 0 && p.quiet_ms >= STUCK_MS;

export function useStream(id: string, playing = false) {
  return useQuery({
    queryKey: streamKey(id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/stream/{id}", { params: { path: { id } }, signal })),
    refetchInterval: (q) => {
      // Only an answer that ends the stream stops the polling. A failed poll must not: these keep
      // the reaper away from a film that is playing fine from its buffer.
      if (streamGone(q.state.error)) return false;
      const phase = q.state.data?.phase;
      // Waiting for a password: without the asking the reaper takes it while it is being typed.
      if (phase === "failed") return q.state.data?.unlockable ? PLAYING_MS : false;
      // A list of files may stay open for hours: asking keeps the reaper away.
      if (phase === "browse") return PLAYING_MS;
      if (phase !== "ready") return PREPARING_MS;
      // A screen with no player yet (a resume question, a browser that cannot play it) may stay open
      // for hours: once nothing is being built and nothing moves, the steps have nothing to show.
      const p = q.state.data?.progress;
      return playing || (p && settled(p)) ? PLAYING_MS : STARTING_MS;
    },
    // The reaper counts requests, not visibility: a film in a hidden tab or in picture in picture
    // must keep asking.
    refetchIntervalInBackground: true,
    retry: (n, e) => isTransient(e) && n < 5,
  });
}

/** `DELETE /stream/{id}`; `keepalive` lets it finish while the page unloads. */
export function stopStream(id: string) {
  void fetch(`${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}`, {
    method: "DELETE",
    headers: { "Content-Type": "application/json" },
    credentials: "same-origin",
    keepalive: true,
  }).catch(() => {});
}

/**
 * `POST /stream/{id}/detach`: the page is closing or reloading. The stream stays for a short grace
 * period on the server, so the same user can come back to it by its id (spec streaming.md §29).
 */
export function detachStream(id: string) {
  void fetch(`${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/detach`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    credentials: "same-origin",
    keepalive: true,
    body: "{}",
  }).catch(() => {});
}

/** How long a page can be gone before its stream is stopped: a quick remount (React's strict mode,
 * a route change to the same page) must not kill it. */
export const LEAVE_GRACE_MS = 1_000;

const pending = new Map<string, ReturnType<typeof setTimeout>>();

/**
 * Stops the stream when the page is left by navigation. When the page is closed or reloaded
 * (`pagehide`) the server keeps it for a grace period instead, and the reloaded page takes it back.
 */
export function useStopOnLeave(id: string) {
  useEffect(() => {
    const waiting = pending.get(id);
    if (waiting !== undefined) {
      clearTimeout(waiting);
      pending.delete(id);
    }
    const onHide = () => detachStream(id);
    window.addEventListener("pagehide", onHide);
    return () => {
      window.removeEventListener("pagehide", onHide);
      pending.set(
        id,
        setTimeout(() => {
          pending.delete(id);
          stopStream(id);
        }, LEAVE_GRACE_MS),
      );
    };
  }, [id]);
}
