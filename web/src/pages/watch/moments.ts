/**
 * Moments (docs/specs/moments.md): spots in a saved video its viewer marked, with a note. Here: their
 * data, which one the pointer is at on the seek bar, and the way from the list to the spot.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { streamKey } from "./start";
import type { StreamInfo } from "./stream";

export type Moment = Schemas["Moment"];

/** The list of all moments. */
export const MOMENTS_KEY = ["moments"] as const;
/** The moments of the video that plays; a season pack plays several under one stream. */
export const momentsKey = (stream: string, video: string) =>
  ["stream-moments", stream, video] as const;

/** The server takes no longer one. */
export const NOTE_MAX = 200;

/** How near the pointer must be to a pin to mean it, in pixels. */
export const REACH_PX = 8;

export const byTime = (list: readonly Moment[]) =>
  [...list].sort((a, b) => a.at_ms - b.at_ms || a.id - b.id);

/** Where a moment stands on the seek bar, in percent. */
export const pinAt = (m: Moment, duration: number) =>
  Math.min(100, Math.max(0, m.at_ms / 10 / duration));

/** The moment whose pin is nearest to `x` on a bar `width` pixels wide, if one is in reach. */
export function momentNear(
  list: readonly Moment[],
  duration: number,
  x: number,
  width: number,
): Moment | undefined {
  let best: Moment | undefined;
  let gap = REACH_PX;
  for (const m of list) {
    const d = Math.abs((pinAt(m, duration) / 100) * width - x);
    if (d <= gap) {
      best = m;
      gap = d;
    }
  }
  return best;
}

export const deleteMoment = (id: number) =>
  unwrap(api.DELETE("/api/v1/moments/{id}", { params: { path: { id } } }));

export const saveNote = (id: number, note: string) =>
  unwrap(api.PATCH("/api/v1/moments/{id}", { params: { path: { id } }, body: { note } }));

/** `?moment=` as the list of moments links it. */
function wantedMoment(raw: string | null): number | null {
  return raw !== null && /^[1-9][0-9]{0,14}$/.test(raw) ? Number(raw) : null;
}

/**
 * The way to the moment the address names (`?moment=`). A release with several videos opens on its
 * first one: the moment's own is played instead, through the file list's routes. `at` is where to
 * start once the right video is ready; the address then forgets the moment, so that a reload goes on
 * from where the viewer is.
 */
export function useMomentJump(info: StreamInfo | undefined): {
  at: number | null;
  waiting: boolean;
  lost: boolean;
} {
  const queryClient = useQueryClient();
  const [params, setParams] = useSearchParams();
  const wanted = wantedMoment(params.get("moment"));
  const place = useQuery({
    queryKey: ["moment-place", wanted],
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/moments/{id}", { params: { path: { id: wanted ?? 0 } }, signal })),
    enabled: wanted !== null,
    retry: false,
    staleTime: Infinity,
    gcTime: 0,
  });
  const { mutate, isError, isSuccess } = useMutation({
    mutationFn: async (from: { id: string; playing: boolean; key: string; only: boolean }) => {
      const path = { id: from.id };
      if (from.playing) await unwrap(api.POST("/api/v1/stream/{id}/browse", { params: { path } }));
      const files = await unwrap(api.GET("/api/v1/stream/{id}/files", { params: { path } }));
      const videos = files.entries.filter((e) => e.kind === "video");
      const video = videos.find((e) => e.resume_key === from.key) ?? (from.only && videos[0]);
      if (!video) throw new Error("the video of this moment is not in the release");
      return unwrap(
        api.POST("/api/v1/stream/{id}/files/{n}/play", {
          params: { path: { ...path, n: video.id } },
        }),
      );
    },
    onSuccess: (next, from) => queryClient.setQueryData<StreamInfo>(streamKey(from.id), next),
  });

  const to = wanted === null ? undefined : place.data;
  const playing = info?.phase === "ready";
  const open = playing || info?.phase === "browse";
  const here = playing && !!to && (to.only_video || info.ready?.resume_key === to.resume_key);
  const lost = wanted !== null && (place.isError || isError || (isSuccess && playing && !here));

  const id = info?.id;
  const key = to?.resume_key;
  const only = to?.only_video ?? false;
  const sent = useRef(false);
  useEffect(() => {
    if (!open || here || lost || sent.current || id === undefined || key === undefined) return;
    sent.current = true;
    mutate({ id, playing, key, only });
  }, [open, here, lost, id, key, only, playing, mutate]);
  useEffect(() => {
    if (!here) return;
    setParams(
      (old) => {
        const next = new URLSearchParams(old);
        next.delete("moment");
        return next;
      },
      { replace: true },
    );
  }, [here, setParams]);

  return {
    at: here ? to.at_ms / 1000 : null,
    waiting: wanted !== null && open && !here && !lost,
    lost,
  };
}
