/** Data and lifecycle of one stream session (docs/specs/streaming.md §12). */
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { api, ApiError, baseUrl, isTransient, unwrap, type Schemas } from "../../api/client";
import { STUCK_MS } from "./steps";
import { loadPlayer, streamKey } from "./start";

export { streamKey };
export type StreamInfo = Schemas["StreamInfo"];

/**
 * While preparing every 150 ms at first (most streams are ready within a second or two, and the
 * viewer waits for the answer that says so), then every 500 ms; every second until the first picture
 * so its steps move, then every 5 s (which also keeps the server's idle reaper away).
 */
export const EARLY_MS = 150;
export const EARLY_FOR_MS = 5_000;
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
      if (phase !== "ready") {
        const elapsed = q.state.data?.progress.elapsed_ms ?? 0;
        return elapsed < EARLY_FOR_MS ? EARLY_MS : PREPARING_MS;
      }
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

export type PlayerType = typeof import("./Player").Player;

let player: PlayerType | null = null;

/**
 * The player once its code is there, `null` until then. Not `React.lazy`: what a lazy component holds is
 * mounted in a render React may throw away and begin again whenever the page changes meanwhile, and
 * Video.js starts loading while it renders, so every attempt left an engine behind and fetched the
 * playlist anew.
 */
export function usePlayerCode(): PlayerType | null {
  const [code, setCode] = useState<PlayerType | null>(() => player);
  const [failed, setFailed] = useState<{ error: unknown } | null>(null);
  useEffect(() => {
    if (code) return;
    let gone = false;
    loadPlayer().then(
      (m) => {
        player = m.Player;
        if (!gone) setCode(() => m.Player);
      },
      (error: unknown) => {
        if (!gone) setFailed({ error });
      },
    );
    return () => {
      gone = true;
    };
  }, [code]);
  // For the page's error boundary, as a chunk that does not load is anywhere else.
  if (failed) throw failed.error;
  return code;
}

/** A media address of a stream, as hls.js puts it together from the playlists. */
export const mediaUrl = (id: string, file: string, audio: number | null) =>
  `${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/${file}${audio === null ? "" : `?audio=${audio}`}`;

/**
 * Asks for what the player will ask for, all at once. By itself it goes one round trip after another:
 * the master playlist, the media playlist it names, the init segment, the first segment. The browser
 * hands the answers over when hls.js asks (same address, mode and credentials).
 *
 * Only for a player that starts now (`startAt` is known): another file of the release plays under the
 * same addresses, and must not be handed an answer that was kept for this one.
 */
export function usePreloaded(
  id: string,
  audio: number | null | undefined,
  startAt: number | undefined,
) {
  useEffect(() => {
    if (audio === undefined || startAt === undefined) return;
    // Where a film that is resumed begins is only in the playlist.
    const first = startAt === 0 ? ["seg/0.m4s"] : [];
    const links = ["master.m3u8", "index.m3u8", "init.mp4", ...first].map((file) => {
      const link = document.createElement("link");
      link.rel = "preload";
      link.setAttribute("as", "fetch");
      link.crossOrigin = "anonymous";
      link.href = mediaUrl(id, file, audio);
      return link;
    });
    document.head.append(...links);
    return () => links.forEach((link) => link.remove());
  }, [id, audio, startAt]);
}
