/**
 * The gallery view of "Search all NZBs": the pictures of every NZB the filters leave, one tile each,
 * and a viewer that steps through them (buttons, arrow keys, a swipe on a phone, full screen where the
 * browser allows it). The release a picture belongs to can be watched from there.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { Button, buttonClass, ErrorText } from "../../components/ui";
import { pictureUrl } from "../indexers/releaseImages";
import { formatCount, plural } from "../../lib/format";
import { KEPT_NZBS_KEY, type Stored } from "./Find";
import { NZB_LIBRARY_KEY } from "./model";
import s from "./NzbLibrary.module.css";

/** Tiles drawn at most; the viewer still steps through all of them. */
export const TILES = 120;

/** Pixels of sideways travel that make a swipe. */
const SWIPE = 50;

export function Gallery({
  found,
  busyKey,
  at,
  setAt,
  onWatch,
  onClose,
}: {
  found: Stored[];
  /** The picture open in the viewer, if any; kept by the dialog so it survives a visit to the player. */
  at: number | null;
  setAt: (n: number | null) => void;
  /** The NZB whose stream is starting, if any. */
  busyKey: string | null;
  onWatch: (n: Stored) => void;
  /** Leaves the dialog (the viewer's own link to a library entry). */
  onClose: () => void;
}) {
  const slides = found.flatMap((n) => n.images.map((image, i) => ({ n, image, i })));
  if (slides.length === 0) {
    return (
      <p className={s.findEmpty}>
        No stored NZB with pictures matches these words and filters. Load a release's pictures in
        the manual search and they show up here.
      </p>
    );
  }
  if (at !== null && slides[at]) {
    return (
      <Viewer
        slides={slides}
        at={at}
        setAt={setAt}
        busyKey={busyKey}
        onWatch={onWatch}
        onClose={onClose}
        onBack={() => setAt(null)}
      />
    );
  }
  return (
    <>
      <p className={s.hintLine}>
        {plural(slides.length, "picture", "pictures")} from{" "}
        {plural(new Set(slides.map((sl) => sl.n)).size, "NZB", "NZBs")}.
      </p>
      <ul className={s.tiles} aria-label="Pictures">
        {slides.slice(0, TILES).map((sl, k) => (
          <li key={sl.image.id}>
            <button
              type="button"
              className={s.tile}
              onClick={() => setAt(k)}
              aria-label={`Open picture ${sl.i + 1} of ${sl.n.name}`}
            >
              <img src={pictureUrl(sl.image)} alt="" loading="lazy" decoding="async" />
              <span>{sl.n.name}</span>
            </button>
          </li>
        ))}
      </ul>
      {slides.length > TILES && (
        <p className={s.hintLine}>
          {formatCount(TILES)} tiles are drawn. Open one to step through all{" "}
          {formatCount(slides.length)}, or narrow the filters.
        </p>
      )}
    </>
  );
}

/** The nearest ancestor that scrolls (the dialog body), if any. */
function scrollParent(el: HTMLElement | null): HTMLElement | null {
  for (let p = el?.parentElement ?? null; p; p = p.parentElement) {
    const y = getComputedStyle(p).overflowY;
    if ((y === "auto" || y === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

type Slide = { n: Stored; image: Stored["images"][number]; i: number };

function Viewer({
  slides,
  at,
  setAt,
  busyKey,
  onWatch,
  onClose,
  onBack,
}: {
  slides: Slide[];
  at: number;
  setAt: (n: number) => void;
  busyKey: string | null;
  onWatch: (n: Stored) => void;
  onClose: () => void;
  onBack: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const start = useRef<number | null>(null);
  const [full, setFull] = useState(false);
  const [failed, setFailed] = useState<number | null>(null);
  const last = slides.length - 1;
  const now = slides[at] as Slide;
  const go = (to: number) => setAt(Math.max(0, Math.min(last, to)));
  // The element may not be fullscreen-capable (iPhone Safari): the button is left out then.
  const canFull = typeof document !== "undefined" && document.fullscreenEnabled === true;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "ArrowLeft") setAt(Math.max(0, at - 1));
      if (e.key === "ArrowRight") setAt(Math.min(last, at + 1));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [at, last, setAt]);

  // Registered once: leaving full screen here on every step is what used to drop it on each swipe.
  useEffect(() => {
    const el = box.current;
    const scroller = scrollParent(el);
    let saved = { top: 0, win: 0 };
    const onFull = () => {
      const on = document.fullscreenElement === el;
      setFull(on);
      if (on) {
        saved = { top: scroller?.scrollTop ?? 0, win: window.scrollY };
        return;
      }
      // Leaving full screen makes the browser re-lay the page out and jump to the top.
      const back = () => {
        if (scroller) scroller.scrollTop = saved.top;
        window.scrollTo(0, saved.win);
      };
      back();
      requestAnimationFrame(back);
    };
    document.addEventListener("fullscreenchange", onFull);
    return () => {
      document.removeEventListener("fullscreenchange", onFull);
      if (document.fullscreenElement === el) void document.exitFullscreen();
    };
  }, []);

  const toggleFull = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void box.current?.requestFullscreen?.().catch(() => undefined);
  };
  const queryClient = useQueryClient();
  // Once saved, the NZB is listed as its library entry (newest first), so the list moves under `at`:
  // the picture being looked at is followed to its new place.
  const following = useRef<number | null>(null);
  const save = useMutation({
    mutationFn: (key: string) =>
      unwrap(api.POST("/api/v1/kept-nzbs/{key}/save", { params: { path: { key } } })),
    onSuccess: async () => {
      following.current = now.image.id;
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
        queryClient.invalidateQueries({ queryKey: KEPT_NZBS_KEY }),
      ]);
    },
  });
  useEffect(() => {
    const id = following.current;
    if (id === null) return;
    if (now.n.kind === "library" && now.image.id === id) {
      following.current = null;
      return;
    }
    const k = slides.findIndex((sl) => sl.n.kind === "library" && sl.image.id === id);
    if (k >= 0) setAt(k);
  }, [slides, now, setAt]);
  const watching = busyKey === (now.n.kind === "kept" ? now.n.kept.key : null);

  return (
    <div
      ref={box}
      className={s.viewer}
      role="group"
      aria-label={`Picture ${at + 1} of ${slides.length}`}
    >
      <div className={s.viewerBar}>
        <span className={s.viewerName}>
          {now.n.name}
          <small>
            {" "}
            · picture {now.i + 1} of {now.n.images.length} · {at + 1} of {slides.length} overall
          </small>
        </span>
        <span className={s.viewerButtons}>
          {now.n.kind === "library" ? (
            <Link
              className={buttonClass("primary", "sm")}
              to={`/watch/library/${now.n.entry.id}`}
              onClick={onClose}
            >
              Watch
            </Link>
          ) : (
            <Button
              variant="primary"
              size="sm"
              busy={watching}
              disabled={busyKey !== null}
              onClick={() => onWatch(now.n)}
            >
              Watch
            </Button>
          )}
          {now.n.kind === "kept" && (
            <Button
              size="sm"
              busy={save.isPending}
              disabled={save.isPending}
              onClick={() => save.mutate(now.n.kind === "kept" ? now.n.kept.key : "")}
            >
              Save to library
            </Button>
          )}
          {canFull && (
            <Button size="sm" onClick={toggleFull}>
              {full ? "Exit full screen" : "Full screen"}
            </Button>
          )}
          <Button size="sm" onClick={onBack}>
            Gallery
          </Button>
        </span>
      </div>
      {save.error && <ErrorText error={save.error} />}
      <div
        className={s.viewerStage}
        onPointerDown={(e) => (start.current = e.clientX)}
        onPointerUp={(e) => {
          const from = start.current;
          start.current = null;
          if (from === null) return;
          const dx = e.clientX - from;
          if (dx <= -SWIPE) go(at + 1);
          else if (dx >= SWIPE) go(at - 1);
        }}
        onPointerCancel={() => (start.current = null)}
      >
        {failed === now.image.id ? (
          <p role="alert" className={s.findEmpty}>
            This picture is no longer cached. Load the pictures again in the manual search.
          </p>
        ) : (
          <img
            key={now.image.id}
            src={pictureUrl(now.image)}
            alt={`Picture ${now.i + 1} of ${now.n.name}`}
            draggable={false}
            onError={() => setFailed(now.image.id)}
          />
        )}
      </div>
      <div className={s.viewerNav}>
        <Button disabled={at === 0} onClick={() => go(at - 1)}>
          Previous
        </Button>
        <Button disabled={at === last} onClick={() => go(at + 1)}>
          Next
        </Button>
      </div>
    </div>
  );
}
