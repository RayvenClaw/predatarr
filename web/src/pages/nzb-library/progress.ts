/** Where the viewer is in each library entry (spec streaming.md §35). */
import { useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";

export type EntryProgress = Schemas["EntryProgress"];

export const PROGRESS_KEY = ["watch-progress"] as const;

/** Entries shown in the Continue watching row. */
export const SHELF_MAX = 8;

export function useProgress() {
  return useQuery({
    queryKey: PROGRESS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/watch/progress", { signal })),
    // A convenience: the library works without it.
    retry: false,
  });
}

/** Entries stopped part way, newest first (the server already orders by time). */
export const shelf = (progress: readonly EntryProgress[]) =>
  progress.filter((p) => !p.watched && p.seconds > 0).slice(0, SHELF_MAX);

/** "41:12 of 2:01:30", or just the position when the length is not known. */
export function where(p: Pick<EntryProgress, "seconds" | "duration">): string {
  const clock = (n: number) => {
    const s = Math.max(0, Math.floor(n));
    const h = Math.floor(s / 3600);
    const m = String(Math.floor((s % 3600) / 60)).padStart(h > 0 ? 2 : 1, "0");
    const sec = String(s % 60).padStart(2, "0");
    return h > 0 ? `${h}:${m}:${sec}` : `${m}:${sec}`;
  };
  return p.duration > 0 ? `${clock(p.seconds)} of ${clock(p.duration)}` : clock(p.seconds);
}
