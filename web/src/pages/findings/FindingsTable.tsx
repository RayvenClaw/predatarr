import {
  flexRender,
  getCoreRowModel,
  useReactTable,
  type ColumnDef,
  type Row,
} from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { Link } from "react-router";
import type { ItemSummary } from "../../api/queries";
import { StatusChips } from "../../components/StatusChips";
import { Button, cx, Lang, Spinner } from "../../components/ui";
import { HuntStateChip } from "../../components/HuntChips";
import { formatRelative, itemTitle } from "../../lib/format";
import s from "./Findings.module.css";

/** Marks a drawer opened from this list, so closing it can step back instead of adding an entry. */
const DRAWER_STATE = { drawer: true };

type Entry =
  | { type: "item"; key: string; item: ItemSummary }
  | { type: "series"; key: string; title: string; instance: string; count: number }
  | { type: "season"; key: string; season: number | null; count: number };

const seriesKeyOf = (item: ItemSummary) =>
  `s:${item.instance_id}:${item.series_arr_id ?? item.title}`;

/**
 * The display order when grouping: every episode of a series moves up to where the series
 * first appears, seasons likewise within it, so each group is one run whatever the sort.
 * Movies and ungrouped lists keep the server's order.
 */
export function groupOrder(items: ItemSummary[], group: boolean): ItemSummary[] {
  if (!group) return items;
  const runs = new Map<string, Map<string, ItemSummary[]>>();
  const order: (ItemSummary | Map<string, ItemSummary[]>)[] = [];
  for (const item of items) {
    if (item.media !== "episode") {
      order.push(item);
      continue;
    }
    const sk = seriesKeyOf(item);
    let seasons = runs.get(sk);
    if (!seasons) {
      seasons = new Map();
      runs.set(sk, seasons);
      order.push(seasons);
    }
    const ssk = String(item.season ?? "x");
    const run = seasons.get(ssk);
    if (run) run.push(item);
    else seasons.set(ssk, [item]);
  }
  return order.flatMap((o) => (o instanceof Map ? [...o.values()].flat() : [o]));
}

/** Collapsible series/season header rows above each group of episodes (see `groupOrder`). */
export function buildEntries(
  unordered: ItemSummary[],
  group: boolean,
  collapsed: Set<string>,
): Entry[] {
  const items = groupOrder(unordered, group);
  const out: Entry[] = [];
  let seriesKey: string | null = null;
  let seasonKey: string | null = null;
  let seriesHeader: Extract<Entry, { type: "series" }> | null = null;
  let seasonHeader: Extract<Entry, { type: "season" }> | null = null;

  items.forEach((item) => {
    if (group && item.media === "episode") {
      const sk = seriesKeyOf(item);
      if (sk !== seriesKey) {
        seriesKey = sk;
        seasonKey = null;
        seriesHeader = {
          type: "series",
          key: sk,
          title: item.title,
          instance: item.instance_name,
          count: 0,
        };
        out.push(seriesHeader);
      }
      const ssk = `${sk}:${item.season ?? "x"}`;
      if (ssk !== seasonKey) {
        seasonKey = ssk;
        seasonHeader = { type: "season", key: ssk, season: item.season ?? null, count: 0 };
        if (!collapsed.has(sk)) out.push(seasonHeader);
      }
      if (seriesHeader) seriesHeader.count++;
      if (seasonHeader) seasonHeader.count++;
      if (collapsed.has(sk) || collapsed.has(ssk)) return;
    } else {
      seriesKey = null;
      seasonKey = null;
    }
    out.push({ type: "item", key: `i:${item.id}`, item });
  });
  return out;
}

function Langs({ codes }: { codes: string[] }) {
  if (codes.length === 0) return <span className={s.none}>—</span>;
  return (
    <span className={s.langs}>
      {codes.map((c) => (
        <Lang key={c} code={c} />
      ))}
    </span>
  );
}

function Subs({ item }: { item: ItemSummary }) {
  return (
    <span className={s.subs}>
      <span>
        <span className="visually-hidden">Embedded: </span>
        <Langs codes={item.subs_embedded} />
      </span>
      <span className={s.pipe} aria-hidden="true">
        |
      </span>
      <span>
        <span className="visually-hidden">External: </span>
        <Langs codes={item.subs_external} />
      </span>
    </span>
  );
}

function Quality({ item }: { item: ItemSummary }) {
  if (!item.quality) return <span className={s.none}>—</span>;
  return (
    <span className={s.quality}>
      <span>{item.quality}</span>
      {item.cf_score !== null && item.cf_score !== undefined && (
        <span className={s.cf} title="Custom format score">
          CF {item.cf_score}
        </span>
      )}
    </span>
  );
}

function Hunt({ item }: { item: ItemSummary }) {
  return (
    <span className={s.chips}>
      <HuntStateChip state={item.hunt_state} attempts={item.attempts} />
      {item.attempts > 0 && <span className={s.cf}>{item.attempts}×</span>}
    </span>
  );
}

const COLUMNS: ColumnDef<ItemSummary>[] = [
  { id: "select", header: "Select" },
  { id: "title", header: "Title" },
  { id: "instance", header: "Instance", cell: ({ row }) => row.original.instance_name },
  {
    id: "status",
    header: "Status",
    cell: ({ row }) => (
      <span className={s.chips}>
        <StatusChips
          status={row.original.status}
          kinds={row.original.kinds}
          blocked={row.original.blocked_reason}
          inferred={row.original.inferred}
        />
      </span>
    ),
  },
  { id: "audio", header: "Audio", cell: ({ row }) => <Langs codes={row.original.audio} /> },
  { id: "subs", header: "Subtitles (emb | ext)", cell: ({ row }) => <Subs item={row.original} /> },
  { id: "quality", header: "Quality", cell: ({ row }) => <Quality item={row.original} /> },
  { id: "hunt", header: "Hunt", cell: ({ row }) => <Hunt item={row.original} /> },
  {
    id: "searched",
    header: "Last searched",
    cell: ({ row }) => formatRelative(row.original.last_searched_at),
  },
];

export function FindingsTable({
  items,
  group,
  narrow,
  selected,
  onSelectedChange,
  itemLink,
  onOpen,
  hasMore,
  loadingMore,
  onLoadMore,
}: {
  items: ItemSummary[];
  group: boolean;
  narrow: boolean;
  selected: Set<number>;
  onSelectedChange: (next: Set<number>) => void;
  /** The URL (search part) that opens the drawer for an item. */
  itemLink: (id: number) => string;
  onOpen: (id: number) => void;
  hasMore: boolean;
  loadingMore: boolean;
  onLoadMore: () => void;
}) {
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const entries = useMemo(() => buildEntries(items, group, collapsed), [items, group, collapsed]);
  const [active, setActive] = useState(0);
  // The item a Shift-click range starts from. An id, not a position: positions mean nothing
  // once the filter or sort changes the list.
  const anchor = useRef<number | null>(null);
  const wantFocus = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  // TanStack Table returns fresh functions each render; the React Compiler skips this component.
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: items,
    columns: COLUMNS,
    getCoreRowModel: getCoreRowModel(),
    getRowId: (r) => String(r.id),
  });
  const rowsById = table.getRowModel().rowsById;

  const count = entries.length + (hasMore ? 1 : 0);
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (entries[i]?.type === "item" ? (narrow ? 128 : 48) : 40),
    getItemKey: (i) => entries[i]?.key ?? "more",
    overscan: 12,
    initialRect: { width: 1024, height: 800 },
  });
  const virtualItems = virtualizer.getVirtualItems();

  // Fetch the next page when the last rendered row comes near the end.
  const lastIndex = virtualItems[virtualItems.length - 1]?.index ?? 0;
  useEffect(() => {
    if (hasMore && !loadingMore && lastIndex >= entries.length - 15) onLoadMore();
  }, [hasMore, loadingMore, lastIndex, entries.length, onLoadMore]);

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

  const allSelected = items.length > 0 && items.every((i) => selected.has(i.id));
  const someSelected = !allSelected && items.some((i) => selected.has(i.id));

  function toggle(item: ItemSummary, range: boolean) {
    const next = new Set(selected);
    // The rows on screen: a range never reaches into a collapsed series or season.
    const ordered = entries.flatMap((e) => (e.type === "item" ? [e.item] : []));
    const from = range ? ordered.findIndex((it) => it.id === anchor.current) : -1;
    if (from >= 0) {
      const to = ordered.findIndex((it) => it.id === item.id);
      for (const it of ordered.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(it.id);
    } else if (next.has(item.id)) {
      next.delete(item.id);
    } else {
      next.add(item.id);
    }
    anchor.current = item.id;
    onSelectedChange(next);
  }

  function toggleGroup(key: string, open?: boolean) {
    setCollapsed((c) => {
      const next = new Set(c);
      const isOpen = !next.has(key);
      if (open === undefined ? isOpen : !open) next.add(key);
      else next.delete(key);
      return next;
    });
  }

  function go(i: number) {
    const to = Math.max(0, Math.min(i, entries.length - 1));
    setActive(to);
    wantFocus.current = true;
    virtualizer.scrollToIndex(to, { align: "auto" });
  }

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    const entry = entries[activeIndex];
    if (!entry) return;
    const page = Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 480) / 48) - 1);
    switch (e.key) {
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
        if (entry.type === "item") onOpen(entry.item.id);
        else toggleGroup(entry.key);
        break;
      case " ":
        if (entry.type === "item") toggle(entry.item, e.shiftKey);
        else toggleGroup(entry.key);
        break;
      case "ArrowLeft":
        if (entry.type !== "item") toggleGroup(entry.key, false);
        else return;
        break;
      case "ArrowRight":
        if (entry.type !== "item") toggleGroup(entry.key, true);
        else return;
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  function cellFor(row: Row<ItemSummary>, entry: Extract<Entry, { type: "item" }>) {
    const item = entry.item;
    const title = itemTitle(item);
    return row.getVisibleCells().map((cell) => {
      const id = cell.column.id;
      if (id === "select") {
        return (
          <div role="gridcell" key={cell.id} className={s.cellSelect}>
            <input
              type="checkbox"
              tabIndex={-1}
              aria-label={`Select ${title}`}
              checked={selected.has(item.id)}
              onChange={() => {}}
              onClick={(e: MouseEvent<HTMLInputElement>) => {
                e.stopPropagation();
                toggle(item, e.shiftKey);
              }}
            />
          </div>
        );
      }
      if (id === "title") {
        return (
          <div role="gridcell" key={cell.id} className={s.cellTitle}>
            <Link
              to={{ search: itemLink(item.id) }}
              state={DRAWER_STATE}
              tabIndex={-1}
              className={s.titleLink}
              title={title}
            >
              {title}
            </Link>
          </div>
        );
      }
      return (
        <div role="gridcell" key={cell.id} className={cx(s.cell, s[`col_${id}`])}>
          {flexRender(cell.column.columnDef.cell, cell.getContext())}
        </div>
      );
    });
  }

  function card(entry: Extract<Entry, { type: "item" }>) {
    const item = entry.item;
    const title = itemTitle(item);
    return (
      <div role="gridcell" className={s.card}>
        <div className={s.cardTop}>
          <input
            type="checkbox"
            tabIndex={-1}
            aria-label={`Select ${title}`}
            checked={selected.has(item.id)}
            onChange={() => {}}
            onClick={(e: MouseEvent<HTMLInputElement>) => {
              e.stopPropagation();
              toggle(item, e.shiftKey);
            }}
          />
          <Link
            to={{ search: itemLink(item.id) }}
            state={DRAWER_STATE}
            tabIndex={-1}
            className={s.cardTitle}
          >
            {title}
          </Link>
        </div>
        <span className={s.chips}>
          <StatusChips
            status={item.status}
            kinds={item.kinds}
            blocked={item.blocked_reason}
            inferred={item.inferred}
          />
        </span>
        <dl className={s.cardFacts}>
          <dt>Audio</dt>
          <dd>
            <Langs codes={item.audio} />
          </dd>
          <dt>Subs</dt>
          <dd>
            <Subs item={item} />
          </dd>
          <dt>Quality</dt>
          <dd>
            <Quality item={item} />
          </dd>
          <dt>Instance</dt>
          <dd>{item.instance_name}</dd>
        </dl>
      </div>
    );
  }

  return (
    <div
      ref={scrollRef}
      className={cx(s.scroller, narrow && s.narrow)}
      role="grid"
      aria-label="Findings"
      aria-rowcount={count + 1}
      aria-multiselectable="true"
      onKeyDown={onKeyDown}
    >
      {!narrow && (
        <div className={s.headRow} role="row" aria-rowindex={1}>
          {table.getHeaderGroups()[0]?.headers.map((h) =>
            h.column.id === "select" ? (
              <div role="columnheader" key={h.id} className={s.cellSelect}>
                <input
                  type="checkbox"
                  aria-label="Select all loaded items"
                  checked={allSelected}
                  ref={(el) => {
                    if (el) el.indeterminate = someSelected;
                  }}
                  onChange={() =>
                    onSelectedChange(allSelected ? new Set() : new Set(items.map((i) => i.id)))
                  }
                />
              </div>
            ) : (
              <div
                role="columnheader"
                key={h.id}
                className={cx(
                  s.cell,
                  h.column.id === "title" ? s.cellTitle : s[`col_${h.column.id}`],
                )}
              >
                {flexRender(h.column.columnDef.header, h.getContext())}
              </div>
            ),
          )}
        </div>
      )}
      <div className={s.body} style={{ height: virtualizer.getTotalSize() }}>
        {virtualItems.map((vi) => {
          const entry = entries[vi.index];
          const common = {
            "data-index": vi.index,
            ref: virtualizer.measureElement,
            "aria-rowindex": vi.index + 2,
            tabIndex: vi.index === activeIndex ? 0 : -1,
            onFocus: () => setActive(vi.index),
            style: { transform: `translateY(${vi.start}px)` },
          };
          if (!entry) {
            return (
              <div key={vi.key} role="row" {...common} tabIndex={-1} className={s.more}>
                <div role="gridcell">
                  {loadingMore ? (
                    <span className={s.loading}>
                      <Spinner /> Loading more…
                    </span>
                  ) : (
                    <Button size="sm" onClick={onLoadMore}>
                      Load more
                    </Button>
                  )}
                </div>
              </div>
            );
          }
          if (entry.type !== "item") {
            const open = !collapsed.has(entry.key);
            return (
              <div
                key={vi.key}
                role="row"
                {...common}
                aria-expanded={open}
                aria-level={entry.type === "series" ? 1 : 2}
                className={cx(s.groupRow, entry.type === "season" && s.seasonRow)}
                onClick={() => {
                  setActive(vi.index);
                  toggleGroup(entry.key);
                }}
              >
                <div role="gridcell" className={s.groupCell}>
                  <span className={s.caret} aria-hidden="true">
                    {open ? "▾" : "▸"}
                  </span>
                  {entry.type === "series" ? (
                    <>
                      <strong>{entry.title}</strong>
                      <span className={s.groupMeta}>{entry.instance}</span>
                    </>
                  ) : (
                    <strong>
                      {entry.season === 0 ? "Specials" : `Season ${entry.season ?? "?"}`}
                    </strong>
                  )}
                  <span className={s.groupMeta}>
                    {entry.count} loaded {entry.count === 1 ? "episode" : "episodes"}
                  </span>
                </div>
              </div>
            );
          }
          const row = rowsById[String(entry.item.id)];
          const isSelected = selected.has(entry.item.id);
          return (
            <div
              key={vi.key}
              role="row"
              {...common}
              aria-selected={isSelected}
              className={cx(
                s.row,
                isSelected && s.selected,
                entry.type === "item" && group && entry.item.media === "episode" && s.indented,
              )}
              onClick={(e) => {
                setActive(vi.index);
                if ((e.target as HTMLElement).closest("a, input, button")) return;
                onOpen(entry.item.id);
              }}
            >
              {narrow ? card(entry) : row && cellFor(row, entry)}
            </div>
          );
        })}
      </div>
    </div>
  );
}
