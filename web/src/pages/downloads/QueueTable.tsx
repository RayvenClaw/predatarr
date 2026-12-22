import { defaultRangeExtractor, useVirtualizer, type Range } from "@tanstack/react-virtual";
import { memo, useCallback, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import type { QueueEntry } from "../../api/queries";
import { Chip, cx, RelTime, ui, type Tone } from "../../components/ui";
import {
  formatBytes,
  formatDateTime,
  label,
  QUEUE_ARR_BLOCK_LABEL,
  QUEUE_CLASS_LABEL,
  QUEUE_NOTE_LABEL,
} from "../../lib/format";
import { PAGE_BARS, pageScroll, usePageTop } from "../../lib/pageScroll";
import s from "./Downloads.module.css";
import { EntryActions } from "./EntryActions";

export const CLASS_TONE: Record<string, Tone> = {
  healthy: "neutral",
  failed: "danger",
  stalled: "warn",
  import_wait: "info",
};

export const entryKey = (e: QueueEntry) => `${e.instance_id}-${e.queue_id}`;

/** What the linked download client says about it, in words. */
export function clientText(e: QueueEntry): string | null {
  const c = e.client;
  if (!c) return null;
  switch (c.state) {
    case "paused":
      return "The download client is paused";
    case "disk_full":
      return "The download client is out of disk space";
    case "slot_paused":
      return "Paused in the download client";
    case "queued":
      return `Number ${c.position ?? "?"} in the download client, ${formatBytes(c.bytes_ahead ?? 0)} ahead of it`;
    case "downloading":
      return "First in the download client's queue";
    case "not_in_client":
      return "Not in the download client's queue";
    default:
      return "The download client could not be read";
  }
}

/** The one-line reason a download waits: the *arr's block first, then predatarr's note. */
function why(e: QueueEntry) {
  if (e.arr_block) return label(QUEUE_ARR_BLOCK_LABEL, e.arr_block);
  if (e.note) return label(QUEUE_NOTE_LABEL, e.note);
  if (e.no_progress) return clientText(e) ?? "Made no progress for a while";
  return e.status;
}

function InstanceLink({ e }: { e: QueueEntry }) {
  // A deleted instance has no name.
  if (!e.instance_name) return <span className={ui.muted}>—</span>;
  return (
    <Link to={`/instances/${e.instance_id}`} tabIndex={-1}>
      {e.instance_name}
    </Link>
  );
}

function Details({ e }: { e: QueueEntry }) {
  const lines = e.arr_message?.split("\n").filter(Boolean) ?? [];
  return (
    <div className={s.qDetails}>
      <span className={s.qFullTitle}>{e.title}</span>
      {e.arr_block && <span>{label(QUEUE_ARR_BLOCK_LABEL, e.arr_block)}</span>}
      {lines.length > 0 && (
        <ul className={s.messages} aria-label="What the *arr says">
          {lines.map((m, i) => (
            <li key={i}>{m}</li>
          ))}
        </ul>
      )}
      {e.note && <span className={ui.muted}>{label(QUEUE_NOTE_LABEL, e.note)}</span>}
      {e.client && <span className={ui.muted}>{clientText(e)}</span>}
      <span className={ui.muted}>
        The *arr reports “{e.status}”{e.bytes_left ? ` · ${formatBytes(e.bytes_left)} left` : ""}
        {e.blocked_since ? ` · waiting since ${formatDateTime(e.blocked_since)}` : ""}
      </span>
      <EntryActions e={e} />
    </div>
  );
}

/**
 * A download's cells, or its card on a phone. Memoized: the table re-renders with every scroll
 * frame of the virtualizer, and a row's content changes only with its download.
 */
const QueueCells = memo(function QueueCells({ e, narrow }: { e: QueueEntry; narrow: boolean }) {
  const chip = (
    <>
      <Chip tone={CLASS_TONE[e.class] ?? "neutral"}>{label(QUEUE_CLASS_LABEL, e.class)}</Chip>
      {e.no_progress && <Chip tone="warn">No progress</Chip>}
      {e.left && <Chip tone="neutral">Left alone</Chip>}
    </>
  );
  const seen = <RelTime at={e.first_seen_at} />;
  const progress = (
    <>
      {e.bytes_left ? `${formatBytes(e.bytes_left)} · ` : ""}
      <RelTime at={e.last_progress_at} />
    </>
  );
  if (narrow) {
    return (
      <div role="gridcell" className={s.qCard}>
        <div className={s.qCardTop}>
          {chip}
          <span className={s.qWhen}>Seen {seen}</span>
        </div>
        <strong className={s.qCardTitle}>{e.title}</strong>
        <span className={ui.muted}>
          <InstanceLink e={e} /> · {why(e)}
        </span>
        <span className={ui.muted}>Last progress: {progress}</span>
      </div>
    );
  }
  return (
    <>
      <div role="gridcell" className={s.qCell}>
        {chip}
      </div>
      <div role="gridcell" className={cx(s.qCell, s.qTitle)} title={e.title}>
        {e.title}
      </div>
      <div role="gridcell" className={cx(s.qCell, s.qClip)}>
        <InstanceLink e={e} />
      </div>
      <div role="gridcell" className={cx(s.qCell, s.qClip, ui.muted)} title={why(e)}>
        {why(e)}
      </div>
      <div role="gridcell" className={cx(s.qCell, ui.muted)}>
        {seen}
      </div>
      <div role="gridcell" className={cx(s.qCell, s.qClip, ui.muted)}>
        {progress}
      </div>
    </>
  );
});

/**
 * The whole queue as a grid. It is all in memory already; only the rows in view are rendered,
 * so End and PageDown reach every row.
 */
export function QueueTable({ entries, narrow }: { entries: QueueEntry[]; narrow: boolean }) {
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  // The row that takes Tab, held by its download: a refresh that drops rows above it keeps it.
  // Its index is the fallback once that download has left.
  const [active, setActive] = useState({ key: "", index: 0 });
  const wantFocus = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const headRef = useRef<HTMLDivElement>(null);
  // The sticky header sits in the scroller above the rows. The virtualizer counts it in, as a
  // scroll margin, so a row it scrolls to (arrow keys) lands wholly in view below the header.
  const [headHeight, setHead] = useState(0);
  useLayoutEffect(() => {
    setHead(headRef.current?.offsetHeight ?? 0);
  }, [narrow]);
  // On a phone the rows are part of the page, and the margin is all of the page above them.
  const bodyRef = useRef<HTMLDivElement>(null);
  const pageTop = usePageTop(bodyRef, narrow);
  const head = narrow ? pageTop : headHeight;
  // A phone's cards have no header row, so the rows count from 1 there.
  const headRows = narrow ? 0 : 1;

  const count = entries.length;
  const found = entries.findIndex((e) => entryKey(e) === active.key);
  const activeIndex = found >= 0 ? found : Math.min(active.index, Math.max(0, count - 1));
  const activate = (i: number) => {
    const e = entries[i];
    if (e && (entryKey(e) !== active.key || i !== active.index)) {
      setActive({ key: entryKey(e), index: i });
    }
  };
  // The active row is rendered even when scrolled far out of view, so the grid keeps its tab stop.
  const rangeExtractor = useCallback(
    (range: Range) => {
      const rows = defaultRangeExtractor(range);
      if (activeIndex >= range.count || rows.includes(activeIndex)) return rows;
      return [...rows, activeIndex].sort((a, b) => a - b);
    },
    [activeIndex],
  );
  // A new function makes the virtualizer measure every row again, on each scrolled frame.
  const getItemKey = useCallback((i: number) => (entries[i] ? entryKey(entries[i]) : i), [entries]);
  // TanStack Virtual returns fresh functions each render; the React Compiler skips this component.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => (narrow ? 112 : 48),
    getItemKey,
    overscan: 12,
    rangeExtractor,
    initialRect: { width: 1024, height: 800 },
    scrollMargin: head,
    scrollPaddingStart: narrow ? PAGE_BARS : head,
    scrollPaddingEnd: narrow ? PAGE_BARS : 0,
    ...(narrow && pageScroll),
  });
  const virtualItems = virtualizer.getVirtualItems();

  // Move DOM focus to the active row after keyboard navigation (it may render a frame later).
  useLayoutEffect(() => {
    if (!wantFocus.current) return;
    const el = scrollRef.current?.querySelector<HTMLElement>(`[data-index="${activeIndex}"]`);
    if (el) {
      el.focus({ preventScroll: true });
      wantFocus.current = false;
    }
  });

  function toggle(key: string) {
    setOpen((o) => {
      const next = new Set(o);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  }

  function go(i: number) {
    const to = Math.max(0, Math.min(i, entries.length - 1));
    activate(to);
    wantFocus.current = true;
    virtualizer.scrollToIndex(to, { align: "auto" });
  }

  function onKeyDown(ev: KeyboardEvent<HTMLDivElement>) {
    const e = entries[activeIndex];
    if (!e) return;
    // A dialog (a portal, but its events bubble through the React tree) and the buttons and
    // links in an open row's details act on their own keys: Enter there is not the row's.
    const target = ev.target as HTMLElement;
    if (target.closest("dialog")) return;
    if (
      (ev.key === "Enter" || ev.key === " ") &&
      target.closest("a, button, input, select, textarea")
    )
      return;
    const page = Math.max(
      1,
      Math.floor(
        narrow ? window.innerHeight / 128 : (scrollRef.current?.clientHeight ?? 480) / 48,
      ) - 1,
    );
    switch (ev.key) {
      case "ArrowDown":
        go(activeIndex + 1);
        break;
      case "ArrowUp":
        go(activeIndex - 1);
        break;
      case "PageDown":
        go(activeIndex + page);
        break;
      case "PageUp":
        go(activeIndex - page);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(entries.length - 1);
        break;
      case "Enter":
      case " ":
        toggle(entryKey(e));
        break;
      default:
        return;
    }
    ev.preventDefault();
  }

  return (
    <div
      ref={scrollRef}
      className={cx(s.qScroller, narrow && s.qNarrow)}
      // Its rows open: a plain grid's row may not say so.
      role="treegrid"
      aria-label="Queue entries"
      aria-rowcount={count + headRows}
      onKeyDown={onKeyDown}
    >
      {!narrow && (
        <div ref={headRef} className={s.qHeadRow} role="row" aria-rowindex={1}>
          <div role="columnheader" className={s.qCell}>
            Status
          </div>
          <div role="columnheader" className={s.qCell}>
            Download
          </div>
          <div role="columnheader" className={s.qCell}>
            Instance
          </div>
          <div role="columnheader" className={s.qCell}>
            Why it waits
          </div>
          <div role="columnheader" className={s.qCell}>
            Seen
          </div>
          <div role="columnheader" className={s.qCell}>
            Left · last progress
          </div>
        </div>
      )}
      <div ref={bodyRef} className={s.qBody} style={{ height: virtualizer.getTotalSize() }}>
        {virtualItems.map((vi) => {
          const e = entries[vi.index];
          if (!e) return null;
          const common = {
            "data-index": vi.index,
            ref: virtualizer.measureElement,
            "aria-rowindex": vi.index + 1 + headRows,
            style: { transform: `translateY(${vi.start - head}px)` },
          };
          const key = entryKey(e);
          const expanded = open.has(key);
          return (
            <div
              key={vi.key}
              role="row"
              {...common}
              tabIndex={vi.index === activeIndex ? 0 : -1}
              onFocus={() => activate(vi.index)}
              aria-expanded={expanded}
              className={cx(s.qRow, expanded && s.qOpen)}
              onClick={(ev) => {
                activate(vi.index);
                if ((ev.target as HTMLElement).closest("a, button, dialog")) return;
                toggle(key);
              }}
            >
              <QueueCells e={e} narrow={narrow} />
              {expanded && (
                <div role="gridcell" className={s.qDetailCell}>
                  <Details e={e} />
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
