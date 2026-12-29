/**
 * The gallery view of "Search all NZBs": one tile per NZB the filters leave (the first of its
 * pictures, if it has any), more of them as the end comes near, and a viewer that shows all pictures
 * of one NZB together in a frame of a fixed size and steps from NZB to NZB without end (buttons,
 * arrow keys, a swipe on a phone, full screen where the browser allows it). The release can be
 * downloaded to this server from there, and watched once it is.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { Button, buttonClass, ErrorText } from "../../components/ui";
import { pictureUrl } from "../indexers/releaseImages";
import { formatBytes, plural } from "../../lib/format";
import { entryFor, KEPT_NZBS_KEY, type Stored } from "./Find";
import { keepOnServer, onItsWay, onServer } from "./keep";
import { NZB_LIBRARY_KEY } from "./model";
import s from "./NzbLibrary.module.css";

/** Tiles added each time the end of the grid comes near. */
export const PAGE = 60;

/** One NZB's identity: its place in the list is not one, as the list grows at the top. */
const keyOf = (n: Stored) => (n.kind === "library" ? `l${n.entry.id}` : n.kept.key);

/** Pixels of sideways travel that make a swipe. */
const SWIPE = 50;

export function Gallery({
  found,
  at,
  setAt,
  onClose,
}: {
  found: Stored[];
  /** The NZB open in the viewer, if any; kept by the dialog so it survives a visit to the player. */
  at: number | null;
  setAt: (n: number | null) => void;
  /** Leaves the dialog (the viewer's own link to a library entry). */
  onClose: () => void;
}) {
  const [shown, setShown] = useState(PAGE);
  const list = useRef<HTMLUListElement>(null);
  const seen = useRef<number | null>(null);
  const open = at !== null && found[at] !== undefined;
  // Back from the viewer: the tile of the NZB looked at last is focused, which scrolls to it.
  useEffect(() => {
    if (open) {
      seen.current = at;
    } else if (seen.current !== null) {
      list.current?.children[seen.current]?.querySelector("button")?.focus();
      seen.current = null;
    }
  }, [open, at]);
  if (open) {
    return (
      <Viewer
        found={found}
        at={at as number}
        setAt={setAt}
        onClose={onClose}
        onBack={() => {
          setShown((n) => Math.max(n, (Math.floor((at as number) / PAGE) + 1) * PAGE));
          setAt(null);
        }}
      />
    );
  }
  const more = () => setShown((n) => n + PAGE);
  return (
    <>
      <p className={s.hintLine}>
        {plural(
          found.reduce((sum, n) => sum + n.images.length, 0),
          "picture",
          "pictures",
        )}
        .
      </p>
      <ul ref={list} className={s.tiles} aria-label="NZB gallery">
        {found.slice(0, shown).map((n, k) => (
          <li key={keyOf(n)}>
            <button
              type="button"
              className={s.tile}
              onClick={() => setAt(k)}
              aria-label={
                n.images.length > 0
                  ? `Open ${plural(n.images.length, "picture", "pictures")} of ${n.name}`
                  : `Open ${n.name}`
              }
            >
              {n.images[0] ? (
                <img src={pictureUrl(n.images[0])} alt="" loading="lazy" decoding="async" />
              ) : (
                <em className={s.tileNone}>No pictures</em>
              )}
              {n.images.length > 1 && <b className={s.tileCount}>{n.images.length}</b>}
              <span>{n.name}</span>
              <span>{facts(n)}</span>
            </button>
          </li>
        ))}
      </ul>
      {found.length > shown && (
        <>
          <NearEnd key={shown} onReach={more} />
          <p className={s.tilesMore}>
            <Button size="sm" onClick={more}>
              Show more
            </Button>
          </p>
        </>
      )}
    </>
  );
}

/** Calls `onReach` once it is within a screen or so of being scrolled to. */
function NearEnd({ onReach }: { onReach: () => void }) {
  const mark = useRef<HTMLDivElement>(null);
  const reach = useRef(onReach);
  useEffect(() => {
    reach.current = onReach;
  });
  useEffect(() => {
    const el = mark.current;
    if (!el || typeof IntersectionObserver === "undefined") return;
    const watcher = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          watcher.disconnect();
          reach.current();
        }
      },
      { root: scrollParent(el), rootMargin: "600px" },
    );
    watcher.observe(el);
    return () => watcher.disconnect();
  }, []);
  return <div ref={mark} />;
}

function facts(n: Stored): string {
  const [indexer, bytes] =
    n.kind === "kept"
      ? [n.kept.indexer, n.kept.posted_bytes]
      : [n.entry.indexer ?? "Library", n.entry.posted_bytes];
  return `${indexer} · ${formatBytes(bytes)}`;
}

/** The nearest ancestor that scrolls (the dialog body), if any. */
function scrollParent(el: HTMLElement | null): HTMLElement | null {
  for (let p = el?.parentElement ?? null; p; p = p.parentElement) {
    const y = getComputedStyle(p).overflowY;
    if ((y === "auto" || y === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

function Viewer({
  found,
  at,
  setAt,
  onClose,
  onBack,
}: {
  found: Stored[];
  at: number;
  setAt: (n: number) => void;
  onClose: () => void;
  onBack: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const start = useRef<number | null>(null);
  const [full, setFull] = useState(false);
  const [failed, setFailed] = useState<ReadonlySet<number>>(new Set());
  const count = found.length;
  const now = found[at] as Stored;
  // Past either end it goes on from the other.
  const go = (to: number) => setAt((to + count) % count);
  // The element may not be fullscreen-capable (iPhone Safari): the button is left out then.
  const canFull = typeof document !== "undefined" && document.fullscreenEnabled === true;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Alt and an arrow is the browser's Back and Forward; in the search and its filters above, an
      // arrow moves the cursor or the choice.
      if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (e.target instanceof Element && e.target.matches("input, select")) return;
      if (e.key === "ArrowLeft") setAt((at - 1 + count) % count);
      if (e.key === "ArrowRight") setAt((at + 1) % count);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [at, count, setAt]);

  // The dialog's search and filters stand above it: opened, all of the viewer is in view, its
  // Previous and Next included.
  useLayoutEffect(() => box.current?.scrollIntoView?.({ block: "nearest" }), []);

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
  // The entry each NZB saved here became.
  const [saved, setSaved] = useState<ReadonlyMap<string, string>>(new Map());
  const save = useMutation({
    mutationFn: async ({ n, keep }: { n: Stored; keep: boolean }) => {
      const entry = await entryFor(n);
      // Known even if the download is refused: the list then shows the entry in its place.
      setSaved((m) => new Map(m).set(keyOf(n), `l${entry.id}`));
      if (keep) await keepOnServer(entry);
    },
    onSettled: async () => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
        queryClient.invalidateQueries({ queryKey: KEPT_NZBS_KEY }),
      ]);
    },
  });
  // The list moves under `at` when an NZB joins it at the top (one saved here, or fetched by a search
  // meanwhile): the one being looked at is followed to its new place, as its entry once saved.
  const key = keyOf(now);
  const looked = useRef({ at, key });
  useLayoutEffect(() => {
    const was = looked.current;
    looked.current = { at, key };
    if (was.at !== at || was.key === key) return;
    const entry = saved.get(was.key);
    const place = (k: string | undefined) => found.findIndex((n) => keyOf(n) === k);
    const to = place(entry) >= 0 ? place(entry) : place(was.key);
    if (to >= 0) setAt(to);
  }, [found, at, key, setAt, saved]);
  // What saving came to belongs to the NZB it was pressed for, not to the next one looked at.
  const mine =
    save.variables !== undefined &&
    [keyOf(save.variables.n), saved.get(keyOf(save.variables.n))].includes(key);
  const busy = (keep: boolean) => save.isPending && mine && save.variables?.keep === keep;

  return (
    <div ref={box} className={s.viewer} role="group" aria-label={`NZB ${at + 1} of ${count}`}>
      <div className={s.viewerBar}>
        <span className={s.viewerName}>
          {now.name}
          <small>
            {" "}
            · {plural(now.images.length, "picture", "pictures")} · {at + 1} of {count}
          </small>
        </span>
        <span className={s.viewerButtons}>
          {now.kind === "library" && onServer(now.entry) ? (
            <Link
              className={buttonClass("primary", "sm")}
              to={`/watch/library/${now.entry.id}`}
              onClick={onClose}
            >
              Watch
            </Link>
          ) : (
            <Button
              variant="primary"
              size="sm"
              busy={busy(true)}
              disabled={save.isPending || (now.kind === "library" && onItsWay(now.entry))}
              onClick={() => save.mutate({ n: now, keep: true })}
            >
              Download to this server
            </Button>
          )}
          {now.kind === "kept" && (
            <Button
              size="sm"
              busy={busy(false)}
              disabled={save.isPending}
              onClick={() => save.mutate({ n: now, keep: false })}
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
      {mine && save.error && <ErrorText error={save.error} />}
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
        <div className={s.frame} data-count={Math.min(now.images.length, 9)}>
          {now.images.length === 0 && (
            <p className={s.frameGone}>No pictures of this NZB are cached. {facts(now)}</p>
          )}
          {now.images.map((image, i) =>
            failed.has(image.id) ? (
              <p key={image.id} role="alert" className={s.frameGone}>
                This picture is no longer cached. Load the pictures again in the manual search.
              </p>
            ) : (
              <a
                key={image.id}
                href={pictureUrl(image)}
                target="_blank"
                rel="noopener noreferrer"
                className={s.framePicture}
                aria-label={`Open picture ${i + 1} of ${now.name} in its own tab`}
              >
                <img
                  src={pictureUrl(image)}
                  alt={`Picture ${i + 1} of ${now.name}`}
                  draggable={false}
                  onError={() => setFailed((f) => new Set(f).add(image.id))}
                />
              </a>
            ),
          )}
        </div>
      </div>
      <div className={s.viewerNav}>
        <Button disabled={count < 2} onClick={() => go(at - 1)}>
          Previous
        </Button>
        <Button disabled={count < 2} onClick={() => go(at + 1)}>
          Next
        </Button>
      </div>
    </div>
  );
}
