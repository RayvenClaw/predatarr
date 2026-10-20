import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import type { QueueEntry } from "../../api/queries";
import { Button, Chip, cx, type Tone } from "../../components/ui";
import {
  formatBytes,
  formatDateTime,
  formatRelative,
  label,
  QUEUE_ARR_BLOCK_LABEL,
  QUEUE_CLASS_LABEL,
  QUEUE_NOTE_LABEL,
} from "../../lib/format";
import s from "./Downloads.module.css";

export const CLASS_TONE: Record<string, Tone> = {
  healthy: "neutral",
  failed: "danger",
  stalled: "warn",
  import_wait: "info",
};

export const entryKey = (e: QueueEntry) => `${e.instance_id}-${e.queue_id}`;

/** The one-line reason a download waits: the *arr's block first, then predatarr's note. */
function why(e: QueueEntry) {
  if (e.arr_block) return label(QUEUE_ARR_BLOCK_LABEL, e.arr_block);
  if (e.note) return label(QUEUE_NOTE_LABEL, e.note);
  return e.status;
}

function InstanceLink({ e }: { e: QueueEntry }) {
  // A deleted instance has no name.
  if (!e.instance_name) return <span className={s.muted}>—</span>;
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
      {e.note && <span className={s.muted}>{label(QUEUE_NOTE_LABEL, e.note)}</span>}
      <span className={s.muted}>
        The *arr reports “{e.status}”{e.bytes_left ? ` · ${formatBytes(e.bytes_left)} left` : ""}
        {e.blocked_since ? ` · waiting since ${formatDateTime(e.blocked_since)}` : ""}
      </span>
    </div>
  );
}

export function QueueTable({
  entries,
  narrow,
  hasMore,
  onLoadMore,
}: {
  entries: QueueEntry[];
  narrow: boolean;
  hasMore: boolean;
  onLoadMore: () => void;
}) {
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  const [active, setActive] = useState(0);
  const wantFocus = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  const count = entries.length + (hasMore ? 1 : 0);
  // TanStack Virtual returns fresh functions each render; the React Compiler skips this component.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => (narrow ? 112 : 48),
    getItemKey: (i) => (entries[i] ? entryKey(entries[i]) : "more"),
    overscan: 12,
    initialRect: { width: 1024, height: 800 },
  });
  const virtualItems = virtualizer.getVirtualItems();

  // Show the next page when the last rendered row comes near the end.
  const lastIndex = virtualItems[virtualItems.length - 1]?.index ?? 0;
  useEffect(() => {
    if (hasMore && lastIndex >= entries.length - 15) onLoadMore();
  }, [hasMore, lastIndex, entries.length, onLoadMore]);

  const activeIndex = Math.min(active, Math.max(0, entries.length - 1));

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
    setActive(to);
    wantFocus.current = true;
    virtualizer.scrollToIndex(to, { align: "auto" });
  }

  function onKeyDown(ev: KeyboardEvent<HTMLDivElement>) {
    const e = entries[activeIndex];
    if (!e) return;
    const page = Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 480) / 48) - 1);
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
      role="grid"
      aria-label="Queue entries"
      aria-rowcount={count + 1}
      onKeyDown={onKeyDown}
    >
      {!narrow && (
        <div className={s.qHeadRow} role="row" aria-rowindex={1}>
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
        </div>
      )}
      <div className={s.qBody} style={{ height: virtualizer.getTotalSize() }}>
        {virtualItems.map((vi) => {
          const e = entries[vi.index];
          const common = {
            "data-index": vi.index,
            ref: virtualizer.measureElement,
            "aria-rowindex": vi.index + 2,
            style: { transform: `translateY(${vi.start}px)` },
          };
          if (!e) {
            return (
              <div key={vi.key} role="row" {...common} className={s.qMore}>
                <div role="gridcell">
                  <Button size="sm" onClick={onLoadMore}>
                    Show more
                  </Button>
                </div>
              </div>
            );
          }
          const key = entryKey(e);
          const expanded = open.has(key);
          const chip = (
            <Chip tone={CLASS_TONE[e.class] ?? "neutral"}>{label(QUEUE_CLASS_LABEL, e.class)}</Chip>
          );
          const seen = (
            <span title={formatDateTime(e.first_seen_at)}>{formatRelative(e.first_seen_at)}</span>
          );
          return (
            <div
              key={vi.key}
              role="row"
              {...common}
              tabIndex={vi.index === activeIndex ? 0 : -1}
              onFocus={() => setActive(vi.index)}
              aria-expanded={expanded}
              className={cx(s.qRow, expanded && s.qOpen)}
              onClick={(ev) => {
                setActive(vi.index);
                if ((ev.target as HTMLElement).closest("a, button")) return;
                toggle(key);
              }}
            >
              {narrow ? (
                <div role="gridcell" className={s.qCard}>
                  <div className={s.qCardTop}>
                    {chip}
                    <span className={s.qWhen}>seen {seen}</span>
                  </div>
                  <strong className={s.qCardTitle}>{e.title}</strong>
                  <span className={s.muted}>
                    <InstanceLink e={e} /> · {why(e)}
                  </span>
                </div>
              ) : (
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
                  <div role="gridcell" className={cx(s.qCell, s.qClip, s.muted)} title={why(e)}>
                    {why(e)}
                  </div>
                  <div role="gridcell" className={cx(s.qCell, s.muted)}>
                    {seen}
                  </div>
                </>
              )}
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
