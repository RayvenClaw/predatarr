/**
 * Moving through a release that holds several videos (a season pack), and on to the next entry of
 * the NZB library folder (docs/specs/streaming.md §30): Previous, Next, and "Play next" when a video
 * ends. A file is switched through the file list's own `play` route; an entry by starting its stream.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { api, unwrap } from "../../api/client";
import { Button, ErrorText, ui } from "../../components/ui";
import { onServer } from "../nzb-library/keep";
import { NZB_LIBRARY_KEY } from "../nzb-library/model";
import { filesKey, type Entry } from "./files";
import {
  inFolder,
  labelOf,
  loadAutoplay,
  positionOf,
  saveAutoplay,
  videosInOrder,
} from "./playlist";
import { streamKey, type StreamInfo } from "./stream";
import s from "./Watch.module.css";

/** Seconds between the end of a video and the start of the next one. */
export const COUNTDOWN_S = 5;

type Target = { kind: "file"; entry: Entry } | { kind: "entry"; id: number; name: string };

export function NextUp({ info, video }: { info: StreamInfo; video: HTMLVideoElement | null }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { search } = useLocation();
  const files = useQuery({
    queryKey: filesKey(info.id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/stream/{id}/files", { params: { path: { id: info.id } }, signal })),
    enabled: info.browsable,
    staleTime: Infinity,
  });
  const library = useQuery({
    queryKey: NZB_LIBRARY_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library", { signal })),
    enabled: info.library_id != null,
  });

  const order = videosInOrder(files.data?.entries ?? []);
  const at = positionOf(order, info.file_name);
  const previous = at > 0 ? order[at - 1] : undefined;
  const nextFile = at >= 0 ? order[at + 1] : undefined;
  const mine = library.data?.find((e) => e.id === info.library_id);
  const siblings = mine
    ? inFolder(
        library.data?.filter(
          (e) => e.folder_id === mine.folder_id && (e.id === mine.id || onServer(e)),
        ) ?? [],
      )
    : [];
  const after = siblings[siblings.findIndex((e) => e.id === mine?.id) + 1];
  const nextEntry = mine ? after : undefined;

  const switchFile = useMutation({
    mutationFn: async (entry: Entry) => {
      // A playing stream goes back to its list, then plays the file: the routes of the file browser.
      await unwrap(api.POST("/api/v1/stream/{id}/browse", { params: { path: { id: info.id } } }));
      return unwrap(
        api.POST("/api/v1/stream/{id}/files/{n}/play", {
          params: { path: { id: info.id, n: entry.id } },
        }),
      );
    },
    onSuccess: (next) => queryClient.setQueryData<StreamInfo>(streamKey(info.id), next),
  });
  const switchEntry = useMutation({
    mutationFn: async (id: number) => {
      // The per-user limit is one: the stream goes first, then the entry's starts.
      await unwrap(api.DELETE("/api/v1/stream/{id}", { params: { path: { id: info.id } } })).catch(
        () => {},
      );
      return id;
    },
    onSuccess: (id) => {
      const back = new URLSearchParams(search).get("back");
      void navigate(`/watch/library/${id}${back ? `?back=${encodeURIComponent(back)}` : ""}`);
    },
  });
  const go = (t: Target) =>
    t.kind === "file" ? switchFile.mutate(t.entry) : switchEntry.mutate(t.id);

  // The end of the video: the next one starts after a few seconds, unless the viewer says no.
  const [autoplay, setAutoplay] = useState(loadAutoplay);
  const target: Target | null = nextFile
    ? { kind: "file", entry: nextFile }
    : nextEntry
      ? { kind: "entry", id: nextEntry.id, name: nextEntry.name }
      : null;
  const [left, setLeft] = useState<number | null>(null);
  const targetKey = target
    ? target.kind === "file"
      ? `f${target.entry.id}`
      : `e${target.id}`
    : "";
  useEffect(() => {
    if (!video || !autoplay || !target) return;
    const ended = () => setLeft(COUNTDOWN_S);
    video.addEventListener("ended", ended);
    return () => {
      video.removeEventListener("ended", ended);
      // Another video, another next one or no autoplay: a countdown under way is off.
      setLeft(null);
    };
    // `target` is read through its key: a new object each render must not rebind the listener.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [video, autoplay, targetKey]);
  useEffect(() => {
    if (left === null || !target) return;
    const tick = setTimeout(() => {
      if (left > 1) return setLeft(left - 1);
      setLeft(null);
      go(target);
    }, 1000);
    return () => clearTimeout(tick);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [left]);

  if (order.length < 2 && !nextEntry) return null;
  const busy = switchFile.isPending || switchEntry.isPending;
  const nameOf = (t: Target) => (t.kind === "file" ? labelOf(t.entry.name) : t.name);
  return (
    <div className={s.nextUp} aria-label="Next video">
      {left !== null && target && (
        <p role="status" className={s.banner}>
          Next: {nameOf(target)} in {left} s.{" "}
          <Button size="sm" variant="primary" onClick={() => go(target)}>
            Play now
          </Button>{" "}
          <Button size="sm" onClick={() => setLeft(null)}>
            Cancel
          </Button>
        </p>
      )}
      <div className={s.actions}>
        {order.length > 1 && at >= 0 && (
          <>
            <Button
              size="sm"
              disabled={!previous || busy}
              onClick={() => previous && go({ kind: "file", entry: previous })}
            >
              Previous
            </Button>
            <span className={s.meta}>
              {labelOf(order[at]?.name ?? "")} · {at + 1} of {order.length}
            </span>
            <Button
              size="sm"
              disabled={!nextFile || busy}
              onClick={() => nextFile && go({ kind: "file", entry: nextFile })}
            >
              Next
            </Button>
          </>
        )}
        {nextEntry && (
          <Button
            size="sm"
            disabled={busy}
            onClick={() => go({ kind: "entry", id: nextEntry.id, name: nextEntry.name })}
          >
            Next in the folder: {nextEntry.name}
          </Button>
        )}
        <label className={ui.inline}>
          <input
            type="checkbox"
            checked={autoplay}
            onChange={(e) => {
              setAutoplay(e.target.checked);
              saveAutoplay(e.target.checked);
            }}
          />
          Play the next one automatically
        </label>
      </div>
      <ErrorText error={switchFile.error ?? switchEntry.error} />
    </div>
  );
}
