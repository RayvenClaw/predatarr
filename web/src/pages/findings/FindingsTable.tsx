import { useQueryClient } from "@tanstack/react-query";
import {
  defaultRangeExtractor,
  useVirtualizer,
  type Range,
  type VirtualItem,
} from "@tanstack/react-virtual";
import {
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  lazy,
  Suspense,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  type Ref,
} from "react";
import { Link } from "react-router";
import type { ItemSummary } from "../../api/queries";
import { StatusChips } from "../../components/StatusChips";
import { Button, Chip, cx, ErrorText, Lang, RelTime, Spinner } from "../../components/ui";
import { HuntStateChip } from "../../components/HuntChips";
import { itemTitle, plural } from "../../lib/format";
import { PAGE_BARS, pageScroll, usePageTop } from "../../lib/pageScroll";
import s from "./Findings.module.css";
import { useInstances } from "../../api/queries";
import { appOf } from "../../lib/apps";
import { seasonTitle } from "../../lib/format";

/** Loaded when a grouped list first shows a header: most lists never group. */
const GroupHuntButton = lazy(() =>
  import("./GroupHunt").then((m) => ({ default: m.GroupHuntButton })),
);

/** Marks a drawer opened from this list, so closing it can step back instead of adding an entry. */
const DRAWER_STATE = { drawer: true };

/** Rows rendered beyond each end of the window. */
const OVERSCAN = 12;

/**
 * Where the list was scrolled, per history entry: coming Back to Findings (from an instance or
 * target the drawer linked to, or to an earlier filter) puts the list where it was. Kept in the
 * query cache beside the list itself, so it lives as long as the rows it refers to (garbage
 * collected with them, cleared on sign-out) and nowhere else.
 */
const scrollKey = (entry: string) => ["findings-scroll", entry] as const;

/**
 * The offset, and the sizes of the rows measured on the way to it. Rows above the offset are
 * not drawn again, so without their sizes they would count at the estimate, and a phone card
 * taller than that would put the offset that many cards further down.
 */
interface SavedScroll {
  offset: number;
  sizes: VirtualItem[];
}

type Entry =
  | { type: "item"; key: string; item: ItemSummary }
  | {
      type: "series";
      key: string;
      title: string;
      instance: string;
      instanceId: number;
      seriesArrId: number | null;
      count: number;
    }
  | {
      type: "season";
      key: string;
      season: number | null;
      instanceId: number;
      seriesArrId: number | null;
      title: string;
      count: number;
    };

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
          instanceId: item.instance_id,
          seriesArrId: item.series_arr_id ?? null,
          count: 0,
        };
        out.push(seriesHeader);
      }
      const ssk = `${sk}:${item.season ?? "x"}`;
      if (ssk !== seasonKey) {
        seasonKey = ssk;
        seasonHeader = {
          type: "season",
          key: ssk,
          season: item.season ?? null,
          instanceId: item.instance_id,
          seriesArrId: item.series_arr_id ?? null,
          title: item.title,
          count: 0,
        };
        // Albums and books come in no seasons: their artist or author is group enough.
        if (!collapsed.has(sk) && item.season != null) out.push(seasonHeader);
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

const CHECK_CHIP: Record<string, { tone: "ok" | "warn" | "neutral"; icon: string; text: string }> =
  {
    fixable: { tone: "ok", icon: "✓", text: "Fix out there" },
    rejected: { tone: "warn", icon: "!", text: "Fix rejected" },
    nothing_better: { tone: "neutral", icon: "–", text: "Nothing better" },
    no_releases: { tone: "neutral", icon: "–", text: "No releases" },
    unverifiable: { tone: "neutral", icon: "?", text: "Can't tell" },
  };

/** The item's last release check, while it is about the current file and the *arr's setup. */
function CheckChip({ item }: { item: ItemSummary }) {
  const check = item.release_check;
  const chip = check?.current ? CHECK_CHIP[check.verdict] : undefined;
  if (!check || !chip) return null;
  return (
    <Chip tone={chip.tone} icon={chip.icon} title="Release check">
      {chip.text}
    </Chip>
  );
}

function Hunt({ item }: { item: ItemSummary }) {
  return (
    <span className={s.chips}>
      <HuntStateChip state={item.hunt_state} attempts={item.attempts} />
      {item.attempts > 0 && <span className={s.cf}>{item.attempts}×</span>}
      <CheckChip item={item} />
    </span>
  );
}

/** The wide layout's columns. "select" and "title" render their own cells (see `cells`). */
const COLUMNS: { id: string; header: string; cell?: (item: ItemSummary) => ReactNode }[] = [
  { id: "select", header: "Select" },
  { id: "title", header: "Title" },
  { id: "instance", header: "Instance", cell: (item) => item.instance_name },
  {
    id: "status",
    header: "Status",
    cell: (item) => (
      <span className={s.chips}>
        <StatusChips
          status={item.status}
          kinds={item.kinds}
          blocked={item.blocked_reason}
          inferred={item.inferred}
          waived={item.waived}
        />
      </span>
    ),
  },
  { id: "audio", header: "Audio", cell: (item) => <Langs codes={item.audio} /> },
  { id: "subs", header: "Subtitles (in file | external)", cell: (item) => <Subs item={item} /> },
  { id: "quality", header: "Quality", cell: (item) => <Quality item={item} /> },
  { id: "hunt", header: "Hunt", cell: (item) => <Hunt item={item} /> },
  {
    id: "searched",
    header: "Last searched",
    cell: (item) => <RelTime at={item.last_searched_at} />,
  },
];

/** The row that holds the grid's tab stop. */
const tabStopRow = (grid: HTMLElement | null) =>
  grid?.querySelector<HTMLElement>('[role="row"][tabindex="0"]');

/** Selects an item; `range` extends the selection from the last one picked (Shift). */
type Toggle = (item: ItemSummary, range: boolean) => void;

/**
 * A finding's cells, or its card on a phone. Memoized: the table re-renders with every scroll
 * frame of the virtualizer, and a row's content changes only with its item or selection.
 */
const ItemCells = memo(function ItemCells({
  item,
  narrow,
  isSelected,
  itemLink,
  onToggle,
}: {
  item: ItemSummary;
  narrow: boolean;
  isSelected: boolean;
  itemLink: (id: number) => string;
  onToggle: Toggle;
}) {
  const title = itemTitle(item);
  const select = (
    <input
      type="checkbox"
      tabIndex={-1}
      aria-label={`Select ${title}`}
      checked={isSelected}
      onChange={() => {}}
      onClick={(e: MouseEvent<HTMLInputElement>) => {
        e.stopPropagation();
        onToggle(item, e.shiftKey);
      }}
    />
  );
  if (!narrow) {
    return COLUMNS.map(({ id, cell }) => {
      if (id === "select") {
        return (
          <div role="gridcell" key={id} className={s.cellSelect}>
            {select}
          </div>
        );
      }
      if (id === "title") {
        return (
          <div role="gridcell" key={id} className={s.cellTitle}>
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
        <div role="gridcell" key={id} className={cx(s.cell, s[`col_${id}`])}>
          {cell?.(item)}
        </div>
      );
    });
  }
  return (
    <div role="gridcell" className={s.card}>
      <div className={s.cardTop}>
        {/* A finger-sized target around the small box; a near miss must not open the item. */}
        <label className={s.cardSelect}>{select}</label>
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
          waived={item.waived}
        />
      </span>
      <dl className={s.cardFacts}>
        <dt>Audio</dt>
        <dd>
          <Langs codes={item.audio} />
        </dd>
        <dt>Subtitles (in file | external)</dt>
        <dd>
          <Subs item={item} />
        </dd>
        <dt>Quality</dt>
        <dd>
          <Quality item={item} />
        </dd>
        <dt>Instance</dt>
        <dd>{item.instance_name}</dd>
        <dt>Hunt</dt>
        <dd>
          <Hunt item={item} />
        </dd>
        <dt>Last searched</dt>
        <dd>
          <RelTime at={item.last_searched_at} />
        </dd>
      </dl>
    </div>
  );
});

export interface FindingsTableHandle {
  /** Focus the row that holds the grid's tab stop (after the control that had focus went). */
  focusRow: () => void;
}

export function FindingsTable({
  ref,
  items,
  group,
  narrow,
  selected,
  onSelectedChange,
  itemLink,
  onOpen,
  hasMore,
  loadingMore,
  loadError,
  fetching,
  onLoadMore,
  restoreKey,
}: {
  ref?: Ref<FindingsTableHandle>;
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
  /** Why the last next-page request failed; the table then waits for a Retry. */
  loadError: unknown;
  /** The list is being fetched (a refresh, or the next page): the next page waits for it. */
  fetching: boolean;
  onLoadMore: () => void;
  /** The history entry showing this list (location.key), under which its scroll is kept. */
  restoreKey: string;
}) {
  const qc = useQueryClient();
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const instances = useInstances().data;
  const kindOf = (id: number) => instances?.find((i) => i.id === id)?.kind;
  const entries = useMemo(() => buildEntries(items, group, collapsed), [items, group, collapsed]);
  // The row that keeps the roving tab stop, by key: a refresh that adds or drops rows above it
  // must not hand it to a neighbour. Its last position is the fallback once it is gone.
  const [active, setActive] = useState<{ key: string | null; index: number }>({
    key: null,
    index: 0,
  });
  // The item a Shift-click range starts from. An id, not a position: positions mean nothing
  // once the filter or sort changes the list.
  const anchor = useRef<number | null>(null);
  const wantFocus = useRef(false);
  // Whether focus is in the grid. A refresh that drops the focused row (ignored under a status
  // filter, or fixed) takes the focus with it, to <body>, and React passes on no blur for that.
  const [holdsFocus, setHoldsFocus] = useState(false);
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

  const activeIndex = useMemo(() => {
    const found = active.key === null ? -1 : entries.findIndex((e) => e.key === active.key);
    return found >= 0 ? found : Math.min(active.index, Math.max(0, entries.length - 1));
  }, [active, entries]);
  const activate = (index: number) => setActive({ key: entries[index]?.key ?? null, index });
  // While focus is in the grid the active row stays rendered, though scrolled out of the window
  // (wheel, touch): dropping the focused row would take the focus to <body>. Once focus has left,
  // the row goes with the window and the first row in view takes the tab stop (see tabStop).
  const rangeExtractor = useCallback(
    (range: Range) => {
      const rows = defaultRangeExtractor(range);
      if (!holdsFocus || activeIndex >= range.count || rows.includes(activeIndex)) return rows;
      return [...rows, activeIndex].sort((a, b) => a - b);
    },
    [holdsFocus, activeIndex],
  );

  const count = entries.length + (hasMore ? 1 : 0);
  // Read once: the virtualizer takes both when it is made.
  const [saved] = useState(() => qc.getQueryData<SavedScroll>(scrollKey(restoreKey)));
  // A new function makes the virtualizer measure every row again, on each scrolled frame.
  const getItemKey = useCallback((i: number) => entries[i]?.key ?? "more", [entries]);
  // TanStack Virtual returns fresh functions each render; the React Compiler skips this component.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (entries[i]?.type === "item" ? (narrow ? 128 : 48) : 40),
    getItemKey,
    overscan: OVERSCAN,
    rangeExtractor,
    initialRect: { width: 1024, height: 800 },
    // The page keeps its place under a new filter; a box starts at its top.
    initialOffset: () => saved?.offset ?? (narrow ? window.scrollY : 0),
    initialMeasurementsCache: saved?.sizes ?? [],
    scrollMargin: head,
    scrollPaddingStart: narrow ? PAGE_BARS : head,
    scrollPaddingEnd: narrow ? PAGE_BARS : 0,
    ...(narrow && pageScroll),
  });
  const virtualItems = virtualizer.getVirtualItems();
  useEffect(
    () => () => {
      // A new cache entry each time: writing to the old one would leave its garbage collection
      // timed from the first save, which can be long before the list itself goes unused.
      qc.removeQueries({ queryKey: scrollKey(restoreKey), exact: true });
      qc.setQueryData<SavedScroll>(scrollKey(restoreKey), {
        offset: virtualizer.scrollOffset ?? 0,
        sizes: virtualizer.takeSnapshot(),
      });
    },
    [qc, restoreKey, virtualizer],
  );

  // Fetch the next page when the window's last row comes near the end, once no other fetch runs.
  // Not again by itself after a failure: that would repeat a failing request without end. The
  // window, not the rows rendered: a focused row kept below it does not mean the list got there.
  const lastIndex = Math.min((virtualizer.range?.endIndex ?? 0) + OVERSCAN, count - 1);
  const failed = !!loadError;
  useEffect(() => {
    if (hasMore && !fetching && !failed && lastIndex >= entries.length - 15) onLoadMore();
  }, [hasMore, fetching, failed, lastIndex, entries.length, onLoadMore]);

  // Scrolled away from the active row (mouse, touch, browse mode) after focus left the grid, it
  // still needs one row in the tab order: the first one in view.
  const tabStop = virtualItems.some((v) => v.index === activeIndex)
    ? activeIndex
    : (virtualItems.find(
        (v) =>
          v.start >= (virtualizer.scrollOffset ?? 0) + (narrow ? PAGE_BARS : head) &&
          entries[v.index],
      )?.index ?? activeIndex);

  useImperativeHandle(ref, () => ({ focusRow: () => tabStopRow(scrollRef.current)?.focus() }), []);

  // The row that took the place of a focused row a refresh dropped gets the focus instead.
  useLayoutEffect(() => {
    const at = document.activeElement;
    if (holdsFocus && (!at || at === document.body)) {
      tabStopRow(scrollRef.current)?.focus({ preventScroll: true });
    }
  }, [entries, holdsFocus]);

  // Move DOM focus to the active row after keyboard navigation (it may render a frame later).
  useLayoutEffect(() => {
    if (!wantFocus.current) return;
    const el = scrollRef.current?.querySelector<HTMLElement>(`[data-index="${activeIndex}"]`);
    if (el) {
      el.focus({ preventScroll: true });
      wantFocus.current = false;
    }
  });

  // The rows on screen, as a Shift range takes them: never an episode inside a collapsed series or
  // season, which a bulk action would otherwise reach unseen. Over every loaded row, so not on each
  // scroll frame: only when the rows, the groups or the selection change.
  const shown = useMemo(
    () => entries.flatMap((e) => (e.type === "item" ? [e.item.id] : [])),
    [entries],
  );
  const [allSelected, someSelected] = useMemo(() => {
    const all = shown.length > 0 && shown.every((id) => selected.has(id));
    return [all, !all && items.some((i) => selected.has(i.id))];
  }, [shown, items, selected]);
  // In the header row, or above the cards on a phone, where no header is shown.
  const selectAll = (
    <input
      type="checkbox"
      aria-label="Select all shown items"
      checked={allSelected}
      ref={(el) => {
        if (el) el.indeterminate = someSelected;
      }}
      onChange={() => onSelectedChange(allSelected ? new Set() : new Set([...selected, ...shown]))}
    />
  );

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

  // One function for the table's life, so the memoized rows keep it; it calls the latest toggle.
  const latestToggle = useRef(toggle);
  useLayoutEffect(() => {
    latestToggle.current = toggle;
  });
  const onToggle = useCallback<Toggle>((item, range) => latestToggle.current(item, range), []);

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
    activate(to);
    wantFocus.current = true;
    virtualizer.scrollToIndex(to, { align: "auto" });
  }

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    // The row the key was pressed in, read from the DOM: rows are keyed, so after a refresh the
    // focused one carries its new position. Keys on the header checkbox or Load more are theirs.
    // The grid itself (a focusable scroller in some browsers) acts for the active row.
    const target = e.target as HTMLElement;
    const row = target.closest<HTMLElement>('[role="row"][data-index]');
    const index = target === e.currentTarget ? activeIndex : row ? Number(row.dataset.index) : -1;
    const entry = entries[index];
    if (!entry) return;
    // A dialog or a button in a group row (Hunt season) is theirs: its keys are not the grid's.
    if (target.closest("dialog")) return;
    if (entry.type !== "item" && target.closest("button") && (e.key === "Enter" || e.key === " "))
      return;
    const page = Math.max(
      1,
      Math.floor(
        narrow ? window.innerHeight / 128 : (scrollRef.current?.clientHeight ?? 480) / 48,
      ) - 1,
    );
    switch (e.key) {
      case "ArrowDown":
        go(index + 1);
        break;
      case "ArrowUp":
        go(index - 1);
        break;
      case "PageDown":
        go(index + page);
        break;
      case "PageUp":
        go(index - page);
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

  return (
    <div
      ref={scrollRef}
      className={cx(s.scroller, narrow && s.narrow)}
      // Grouped, its series and seasons open and close, which a plain grid's rows may not say.
      role={group ? "treegrid" : "grid"}
      aria-label="Findings"
      aria-rowcount={count + 1}
      aria-multiselectable="true"
      onKeyDown={onKeyDown}
      onFocus={() => setHoldsFocus(true)}
      onBlur={(e) => {
        // The window lost focus (another window, a browser tab): the row is told of a blur to
        // nowhere yet stays the focused element, and gets it back on return if still rendered.
        if (document.activeElement === e.target) return;
        const to = e.relatedTarget;
        if (!(to instanceof Node && e.currentTarget.contains(to))) setHoldsFocus(false);
      }}
    >
      {narrow ? (
        <div ref={headRef} className={s.cardHead} role="row" aria-rowindex={1}>
          <div role="columnheader">
            <label className={s.selectAll}>
              {selectAll}
              Select all
            </label>
          </div>
        </div>
      ) : (
        <div ref={headRef} className={s.headRow} role="row" aria-rowindex={1}>
          {COLUMNS.map(({ id, header }) =>
            id === "select" ? (
              <div role="columnheader" key={id} className={s.cellSelect}>
                {selectAll}
              </div>
            ) : (
              <div
                role="columnheader"
                key={id}
                className={cx(s.cell, id === "title" ? s.cellTitle : s[`col_${id}`])}
              >
                {header}
              </div>
            ),
          )}
        </div>
      )}
      <div ref={bodyRef} className={s.body} style={{ height: virtualizer.getTotalSize() }}>
        {virtualItems.map((vi) => {
          const entry = entries[vi.index];
          const common = {
            "data-index": vi.index,
            ref: virtualizer.measureElement,
            "aria-rowindex": vi.index + 2,
            tabIndex: vi.index === tabStop ? 0 : -1,
            onFocus: () => activate(vi.index),
            style: { transform: `translateY(${vi.start - head}px)` },
          };
          if (!entry) {
            return (
              <div
                key={vi.key}
                role="row"
                {...common}
                tabIndex={-1}
                onFocus={undefined}
                className={s.more}
              >
                <div role="gridcell">
                  {loadingMore ? (
                    <span className={s.loading}>
                      <Spinner /> Loading more…
                    </span>
                  ) : loadError ? (
                    <span className={s.loadError}>
                      <ErrorText error={loadError} />
                      <Button size="sm" onClick={onLoadMore}>
                        Retry
                      </Button>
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
                  activate(vi.index);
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
                    <strong>{seasonTitle(entry.season)}</strong>
                  )}
                  <span className={s.groupMeta}>
                    {plural(entry.count, `loaded ${appOf(kindOf(entry.instanceId)).item}`)}
                  </span>
                  {entry.seriesArrId !== null &&
                    entry.seriesArrId > 0 &&
                    (entry.type === "series" || entry.season !== null) && (
                      <span className={s.groupAction} onClick={(e) => e.stopPropagation()}>
                        <Suspense fallback={null}>
                          <GroupHuntButton
                            instanceId={entry.instanceId}
                            seriesArrId={entry.seriesArrId}
                            season={entry.type === "season" ? entry.season : null}
                            title={entry.title}
                          />
                        </Suspense>
                      </span>
                    )}
                </div>
              </div>
            );
          }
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
                activate(vi.index);
                if ((e.target as HTMLElement).closest("a, input, button, label")) return;
                onOpen(entry.item.id);
              }}
            >
              <ItemCells
                item={entry.item}
                narrow={narrow}
                isSelected={isSelected}
                itemLink={itemLink}
                onToggle={onToggle}
              />
            </div>
          );
        })}
      </div>
    </div>
  );
}
