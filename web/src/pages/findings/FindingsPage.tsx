import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  keys,
  languageName,
  useInstances,
  useItemQualities,
  useLanguages,
  useTargets,
} from "../../api/queries";
import { LanguagePicker } from "../../components/LanguagePicker";
import { Menu, MenuItem } from "../../components/Menu";
import {
  Badge,
  Button,
  buttonClass,
  Card,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Modal,
  NoMatches,
  Select,
  Skeleton,
  Skeletons,
  PageHeader,
  trackScrollCue,
  ui,
} from "../../components/ui";
import {
  BLOCKED_LABEL,
  formatCount,
  HUNT_STATE_LABEL,
  HUNT_STATES,
  KIND_LABEL,
  KINDS,
  STATUS_LABEL,
  STATUSES,
  plural,
} from "../../lib/format";
import { liveStaleTime } from "../../lib/events";
import { PHONE, useMediaQuery } from "../../lib/hooks";
import {
  bulkCheckText,
  HUNT_CONFIRM_OVER,
  MAX_BULK_CHECKS,
  skippedText,
  useBulkCheck,
  useItemAction,
  type ItemActionName,
} from "./actions";
import {
  activeFilterCount,
  BLOCKED_REASONS,
  clearFilters,
  isNeedsFixing,
  LANG_FILTER_LABEL,
  LANG_FILTERS,
  parseFilters,
  SORT_LABEL,
  SORTS,
  toQuery,
  writeFilters,
  type Filters,
  type Sort,
} from "./filters";
import { FindingsTable, type FindingsTableHandle } from "./FindingsTable";
import { CheckMenu } from "../../components/CheckMenu";
import { SearchBox } from "../../components/SearchBox";
import { IgnoreDialog } from "./IgnoreDialog";
import { ViewsMenu } from "./Views";

import s from "./Findings.module.css";
import { HELP } from "../../app/help";
import { appOf, capital, isMovies, wordsOf } from "../../lib/apps";

/** The kinds of the instances whose items are parts of something: episodes, albums, books. */
const withParts = (list: { kind: Schemas["ArrKind"] }[] | undefined) =>
  list?.map((i) => i.kind).filter((k) => !isMovies(k)) ?? [];

// Only an opened item needs it (its waiver, release check, ignores and hunt history): its own chunk,
// fetched at idle with the other pages (scripts/prefetch-pages.ts), keeps the list's first load small.
const ItemDrawer = lazy(() => import("./ItemDrawer").then((m) => ({ default: m.ItemDrawer })));

const PAGE = 100;

function InstanceMenu({
  value,
  counts,
  onChange,
}: {
  value: number | null;
  counts?: Record<string, number>;
  onChange: (v: number | null) => void;
}) {
  const instances = useInstances();
  const current = instances.data?.find((i) => i.id === value);
  return (
    <Menu
      button={{
        size: "sm",
        className: value !== null ? ui.activeFilter : undefined,
        children: (
          <>
            {current ? `Instance: ${current.name}` : "Instance"}
            <span aria-hidden="true">▾</span>
          </>
        ),
      }}
    >
      <MenuItem type="radio" checked={value === null} onSelect={() => onChange(null)}>
        All instances
      </MenuItem>
      {instances.data?.map((i) => (
        <MenuItem key={i.id} type="radio" checked={value === i.id} onSelect={() => onChange(i.id)}>
          <span>{i.name}</span>
          {counts && <span className={ui.menuCount}>{formatCount(counts[String(i.id)] ?? 0)}</span>}
        </MenuItem>
      ))}
    </Menu>
  );
}

function MoreFilters({
  filters,
  blockedCount,
  reasonCounts,
  onChange,
}: {
  filters: Filters;
  blockedCount?: number;
  /** Blocked items per reason, whatever the Blocked filter says. */
  reasonCounts?: Record<string, number>;
  onChange: (f: Filters) => void;
}) {
  const partKinds = withParts(useInstances().data);

  const [open, setOpen] = useState(false);
  const languages = useLanguages();
  const targets = useTargets();
  const qualities = useItemQualities(filters.instance, open);
  const n =
    (filters.target !== null ? 1 : 0) +
    (filters.quality !== null ? 1 : 0) +
    (filters.media ? 1 : 0) +
    (filters.blocked !== null || filters.blocked_reason ? 1 : 0) +
    LANG_FILTERS.filter((k) => filters[k]).length;
  return (
    <>
      <Button size="sm" className={n ? ui.activeFilter : undefined} onClick={() => setOpen(true)}>
        More filters
        {n > 0 && <Badge count={n} label="active" />}
      </Button>
      <Modal
        open={open}
        onOpenChange={setOpen}
        title="More filters"
        description="Changes apply immediately."
        footer={<Button onClick={() => setOpen(false)}>Done</Button>}
      >
        <div className={s.moreGrid}>
          <Field label="Target">
            {(p) => (
              <Select
                {...p}
                value={filters.target === null ? "" : String(filters.target)}
                onChange={(e) =>
                  onChange({
                    ...filters,
                    target: e.target.value === "" ? null : Number(e.target.value),
                  })
                }
              >
                <option value="">Any target</option>
                {/* A target from the URL that is not listed (yet) stays selectable. */}
                {filters.target !== null && !targets.data?.some((t) => t.id === filters.target) && (
                  <option value={filters.target}>Target #{filters.target}</option>
                )}
                {targets.data?.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Quality" hint="Of the file the item has now.">
            {(p) => (
              <Select
                {...p}
                value={filters.quality ?? ""}
                onChange={(e) =>
                  onChange({ ...filters, quality: e.target.value === "" ? null : e.target.value })
                }
              >
                <option value="">Any quality</option>
                {/* A quality from the URL that no file has (now) stays selectable. */}
                {filters.quality !== null &&
                  !qualities.data?.some((q) => q.name === filters.quality) && (
                    <option value={filters.quality}>{filters.quality}</option>
                  )}
                {qualities.data?.map((q) => (
                  <option key={q.name} value={q.name}>
                    {q.name} ({formatCount(q.items)})
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Media type">
            {(p) => (
              <Select
                {...p}
                value={filters.media ?? ""}
                onChange={(e) =>
                  onChange({
                    ...filters,
                    media: e.target.value === "" ? null : (e.target.value as "movie" | "episode"),
                  })
                }
              >
                <option value="">Every type</option>
                <option value="movie">Movies</option>
                <option value="episode">
                  {capital(wordsOf(partKinds, "items")) || "Episodes"}
                </option>
              </Select>
            )}
          </Field>
          <Field label="Blocked">
            {(p) => (
              <Select
                {...p}
                value={
                  filters.blocked_reason ??
                  (filters.blocked === null ? "" : String(filters.blocked))
                }
                onChange={(e) => {
                  const v = e.target.value;
                  const reason = BLOCKED_REASONS.find((r) => r === v) ?? null;
                  onChange({
                    ...filters,
                    blocked: v === "" || reason ? null : v === "true",
                    blocked_reason: reason,
                  });
                }}
              >
                <option value="">Any</option>
                <option value="true">
                  Blocked{blockedCount !== undefined ? ` (${formatCount(blockedCount)})` : ""}
                </option>
                <option value="false">Not blocked</option>
                <optgroup label="Blocked because">
                  {/* Only reasons that occur, and the chosen one. */}
                  {BLOCKED_REASONS.filter(
                    (r) => reasonCounts?.[r] || r === filters.blocked_reason,
                  ).map((r) => (
                    <option key={r} value={r}>
                      {BLOCKED_LABEL[r]} ({formatCount(reasonCounts?.[r] ?? 0)})
                    </option>
                  ))}
                </optgroup>
              </Select>
            )}
          </Field>
          {LANG_FILTERS.map((k) => (
            <LanguagePicker
              key={k}
              label={LANG_FILTER_LABEL[k]}
              languages={languages.data ?? []}
              max={1}
              value={filters[k] ? [filters[k]] : []}
              onChange={(v) => onChange({ ...filters, [k]: v[0] ?? null })}
            />
          ))}
        </div>
      </Modal>
    </>
  );
}

function ActiveChips({ filters, onChange }: { filters: Filters; onChange: (f: Filters) => void }) {
  const instances = useInstances();
  const partKinds = withParts(instances.data);
  const languages = useLanguages();
  const targets = useTargets();
  const chips: { key: string; text: string; clear: Filters }[] = [];
  for (const st of filters.status)
    chips.push({
      key: `status-${st}`,
      text: `Status: ${STATUS_LABEL[st] ?? st}`,
      clear: { ...filters, status: filters.status.filter((x) => x !== st) },
    });
  for (const k of filters.kind)
    chips.push({
      key: `kind-${k}`,
      text: `Problem: ${KIND_LABEL[k] ?? k}`,
      clear: { ...filters, kind: filters.kind.filter((x) => x !== k) },
    });
  for (const h of filters.hunt_state)
    chips.push({
      key: `hunt-${h}`,
      text: `Hunt state: ${HUNT_STATE_LABEL[h] ?? h}`,
      clear: { ...filters, hunt_state: filters.hunt_state.filter((x) => x !== h) },
    });
  if (filters.instance !== null)
    chips.push({
      key: "instance",
      text: `Instance: ${instances.data?.find((i) => i.id === filters.instance)?.name ?? `#${filters.instance}`}`,
      // The series filter needs its instance.
      clear: { ...filters, instance: null, series: null },
    });
  if (filters.instance !== null && filters.series !== null)
    chips.push({
      key: "series",
      text: `One ${appOf(instances.data?.find((i) => i.id === filters.instance)?.kind).title}`,
      clear: { ...filters, series: null },
    });
  if (filters.target !== null)
    chips.push({
      key: "target",
      text: `Target: ${targets.data?.find((t) => t.id === filters.target)?.name ?? `#${filters.target}`}`,
      clear: { ...filters, target: null },
    });
  if (filters.quality !== null)
    chips.push({
      key: "quality",
      text: `Quality: ${filters.quality}`,
      clear: { ...filters, quality: null },
    });
  if (filters.blocked !== null)
    chips.push({
      key: "blocked",
      text: filters.blocked ? "Blocked" : "Not blocked",
      clear: { ...filters, blocked: null },
    });
  if (filters.blocked_reason)
    chips.push({
      key: "blocked_reason",
      text: `Blocked: ${BLOCKED_LABEL[filters.blocked_reason]}`,
      clear: { ...filters, blocked_reason: null },
    });
  if (filters.media)
    chips.push({
      key: "media",
      text:
        filters.media === "movie" ? "Movies" : capital(wordsOf(partKinds, "items")) || "Episodes",
      clear: { ...filters, media: null },
    });
  for (const k of LANG_FILTERS) {
    const v = filters[k];
    if (v)
      chips.push({
        key: k,
        text: `${LANG_FILTER_LABEL[k]} ${languageName(languages.data, v)}`,
        clear: { ...filters, [k]: null },
      });
  }
  if (filters.q.trim())
    chips.push({ key: "q", text: `“${filters.q.trim()}”`, clear: { ...filters, q: "" } });
  if (filters.subs_unclear)
    chips.push({
      key: "subs_unclear",
      text: "Decided by unclear subtitle data",
      clear: { ...filters, subs_unclear: false },
    });
  if (chips.length === 0) return null;
  return (
    <ul className={s.activeChips} aria-label="Active filters">
      {chips.map((c) => (
        <li key={c.key} className={s.activeChip}>
          <span>{c.text}</span>
          <Button
            variant="ghost"
            icon
            size="sm"
            className={s.chipRemove}
            aria-label={`Remove filter ${c.text}`}
            onClick={() => onChange(c.clear)}
          >
            ✕
          </Button>
        </li>
      ))}
      <li>
        <Button size="sm" variant="ghost" onClick={() => onChange(clearFilters(filters))}>
          Clear filters
        </Button>
      </li>
    </ul>
  );
}

function BulkBar({ ids, onClear }: { ids: number[]; onClear: () => void }) {
  const action = useItemAction();
  const check = useBulkCheck();
  const [ignoring, setIgnoring] = useState(false);
  const [confirmHunt, setConfirmHunt] = useState(false);
  const [running, setRunning] = useState<ItemActionName | null>(null);
  const [note, setNote] = useState("");
  // The note answers the last action. A new selection begins the next one, so clearing that
  // selection must not bring the old note (and its announcement) back.
  if (ids.length > 0 && note) setNote("");
  const done = (name: ItemActionName, verb: string) => (affected: number) => {
    const skipped = skippedText(name, ids.length - affected);
    setNote(
      `${verb} ${formatCount(affected)} ${affected === 1 ? "item" : "items"}.${skipped ? ` ${skipped}` : ""}`,
    );
    setIgnoring(false);
    setConfirmHunt(false);
    onClear();
  };
  const run = (name: ItemActionName, verb: string) => {
    setRunning(name);
    setNote("");
    action.mutate({ action: name, ids }, { onSuccess: done(name, verb) });
  };
  const hunt = () => run("hunt", "Hunt queued for");
  // Closing a dialog drops the error it showed. Not a running action: the browser can close the
  // dialog regardless (a phone's Back), and a reset then would detach the action's
  // own done(), so its items would change while the selection stayed and no note told of it.
  const closed = (open: boolean) => {
    if (!open && !action.isPending) action.reset();
  };
  // With the selection went what the error was about: the next one starts clean.
  const { isError, reset } = action;
  const { isError: checkFailed, reset: resetCheck } = check;
  useEffect(() => {
    if (ids.length === 0 && isError) reset();
    if (ids.length === 0 && checkFailed) resetCheck();
  }, [ids.length, isError, reset, checkFailed, resetCheck]);
  return (
    <>
      {ids.length > 0 && (
        <div className={s.bulk} role="region" aria-label="Bulk actions">
          <strong>{formatCount(ids.length)} selected</strong>
          <div className={cx(ui.actions, s.bulkActions)} ref={trackScrollCue}>
            <Button
              size="sm"
              variant="primary"
              busy={action.isPending && running === "hunt" && !confirmHunt}
              disabled={action.isPending}
              title="Manual hunts still obey the search limits."
              onClick={() => (ids.length > HUNT_CONFIRM_OVER ? setConfirmHunt(true) : hunt())}
            >
              Hunt now
            </Button>
            <Button
              size="sm"
              busy={check.isPending}
              disabled={action.isPending || check.isPending}
              title={`Asks ${ids.length > MAX_BULK_CHECKS ? `the first ${MAX_BULK_CHECKS} items'` : "each item's"} *arr for releases, one at a time. Each counts as one search toward your limits. Nothing is grabbed.`}
              onClick={() => {
                setNote("");
                check.mutate(ids, {
                  onSuccess: (r) => {
                    setNote(bulkCheckText(r, ids.length));
                    onClear();
                  },
                });
              }}
            >
              Check releases
            </Button>
            <Button
              size="sm"
              busy={action.isPending && running === "rescan"}
              disabled={action.isPending}
              onClick={() => run("rescan", "Rescan requested for")}
            >
              Rescan
            </Button>
            <Confirm
              trigger={
                <Button
                  size="sm"
                  busy={action.isPending && running === "reset"}
                  disabled={action.isPending}
                  title="Clears attempts, cooldown, Given up and an upgrade loop."
                >
                  Reset
                </Button>
              }
              title={`Reset ${plural(ids.length, "item")}?`}
              description="Clears their attempts, cooldown, Given up and any upgrade loop, so they can be hunted again."
              confirmLabel="Reset"
              onConfirm={() => {
                setRunning("reset");
                setNote("");
                // A failure shows in the bar, like every other action's.
                return action
                  .mutateAsync({ action: "reset", ids }, { onSuccess: done("reset", "Reset") })
                  .catch(() => {});
              }}
            />
            {/* Busy once the browser closed its dialog while the ignore runs, as Hunt is. */}
            <Button
              size="sm"
              busy={action.isPending && running === "ignore" && !ignoring}
              disabled={action.isPending}
              onClick={() => setIgnoring(true)}
            >
              Ignore…
            </Button>
            <Button
              size="sm"
              busy={action.isPending && running === "unignore"}
              disabled={action.isPending}
              onClick={() => run("unignore", "Unignored")}
            >
              Unignore
            </Button>
            <Button size="sm" variant="ghost" onClick={onClear}>
              Clear selection
            </Button>
          </div>
          <span className={ui.hint}>Manual hunts still obey the search limits.</span>
          {!ignoring && !confirmHunt && <ErrorText error={action.error ?? check.error} />}
        </div>
      )}
      {/* Visible where the bar was: the selection, and with it the bar, is gone after an action. */}
      <p className={cx(ui.hint, s.bulkNote)} role="status">
        {ids.length === 0 ? note : ""}
      </p>
      {confirmHunt && (
        <Modal
          open={confirmHunt}
          onOpenChange={(o) => {
            setConfirmHunt(o);
            closed(o);
          }}
          title={`Hunt ${formatCount(ids.length)} items?`}
          description="They are queued ahead of the regular cycle. Manual hunts still obey the hourly and daily search limits, so a large batch is sent over several cycles."
          busy={action.isPending}
          footer={
            <>
              <Button disabled={action.isPending} onClick={() => setConfirmHunt(false)}>
                Cancel
              </Button>
              <Button variant="primary" busy={action.isPending} onClick={hunt}>
                Hunt {formatCount(ids.length)} items
              </Button>
            </>
          }
        >
          <ErrorText error={action.error} />
        </Modal>
      )}
      {ignoring && (
        <IgnoreDialog
          count={ids.length}
          open={ignoring}
          onOpenChange={(o) => {
            setIgnoring(o);
            closed(o);
          }}
          busy={action.isPending}
          error={action.error}
          onConfirm={(options) => {
            setRunning("ignore");
            action.mutate(
              { action: "ignore", ids, options },
              { onSuccess: done("ignore", "Ignored") },
            );
          }}
        />
      )}
    </>
  );
}

/** One-click views by status, the first being what predatarr is still hunting for. */
const VIEWS = [
  { value: "fix", label: "Needs fixing", status: ["violation", "missing"] },
  { value: "unknown", label: "Can't tell", status: ["unknown"] },
  { value: "all", label: "Everything", status: [] },
] as const;

function QuickViews({
  status,
  counts,
  onChange,
}: {
  status: string[];
  counts?: Record<string, number>;
  onChange: (status: string[]) => void;
}) {
  const current = VIEWS.find((v) => v.status.join() === status.join())?.value;
  const count = (v: (typeof VIEWS)[number]) => {
    if (!counts) return null;
    const keys = v.status.length ? v.status : Object.keys(counts);
    return keys.reduce((n, k) => n + (counts[k] ?? 0), 0);
  };
  return (
    <div className={s.views} role="group" aria-label="Quick views" ref={trackScrollCue}>
      {VIEWS.map((v) => {
        const n = count(v);
        return (
          <button
            key={v.value}
            type="button"
            className={cx(s.view, v.value === current && s.viewOn)}
            aria-pressed={v.value === current}
            onClick={() => onChange([...v.status])}
          >
            {v.label}
            {n !== null && <span className={s.viewCount}>{formatCount(n)}</span>}
          </button>
        );
      })}
    </div>
  );
}

export function FindingsPage() {
  const [params, setParams] = useSearchParams();
  const filters = useMemo(() => parseFilters(params), [params]);
  const query = useMemo(() => toQuery(filters), [filters]);
  const queryKey = JSON.stringify(query);
  const narrow = useMediaQuery(PHONE);
  const instances = useInstances();
  const partKinds = withParts(instances.data);
  const itemParam = Number(params.get("item"));
  const openItem = Number.isSafeInteger(itemParam) && itemParam > 0 ? itemParam : null;
  const location = useLocation();
  const navigate = useNavigate();

  // A replace keeps the entry's marker: a search that settles just after an item was opened
  // lands on the drawer's entry, and closing the drawer must still go back.
  const update = useCallback(
    (f: Filters, replace = false) =>
      setParams((p) => writeFilters(f, p), {
        replace,
        state: replace ? location.state : undefined,
      }),
    [setParams, location.state],
  );

  const items = useInfiniteQuery({
    queryKey: [...keys.items, query],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/items", {
          params: { query: { ...query, limit: PAGE, ...(pageParam ? { cursor: pageParam } : {}) } },
          signal,
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    placeholderData: keepPreviousData,
    staleTime: liveStaleTime,
  });
  const facetQuery = useMemo(() => {
    const { sort: _sort, ...rest } = query;
    void _sort;
    return rest;
  }, [query]);
  const facets = useQuery({
    queryKey: [...keys.facets, facetQuery],
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/items/facets", { params: { query: facetQuery }, signal })),
    placeholderData: keepPreviousData,
    staleTime: liveStaleTime,
  });

  // Each item once: by "Recently searched", one searched again while paging comes back at the end
  // of the list (src/db/items.rs, Cursor::t), and the place it was shown in first stays.
  const rows = useMemo(() => {
    const seen = new Set<number>();
    return (items.data?.pages ?? [])
      .flatMap((p) => p.items)
      .filter((i) => {
        if (seen.has(i.id)) return false;
        seen.add(i.id);
        return true;
      });
  }, [items.data]);

  // Selection belongs to one filter: a new filter starts empty, a new sort of it keeps it.
  const selectionKey = JSON.stringify(facetQuery);
  const [selection, setSelection] = useState<{ key: string; ids: Set<number> }>({
    key: selectionKey,
    ids: new Set(),
  });
  const selected = useMemo(
    () => (selection.key === selectionKey ? selection.ids : new Set<number>()),
    [selection, selectionKey],
  );
  const setSelected = useCallback(
    (ids: Set<number>) => setSelection({ key: selectionKey, ids }),
    [selectionKey],
  );
  // Only loaded rows count and are acted on: a refresh can drop a selected item (fixed, or
  // ignored elsewhere), and a new sort may not have loaded it yet.
  const selectedIds = useMemo(
    () => rows.filter((r) => selected.has(r.id)).map((r) => r.id),
    [rows, selected],
  );

  // A finished bulk action and Clear selection remove the bar, and with it the focused button
  // (or a dialog's opener). Focus goes back to the grid instead of <body>, unless something else
  // took it. A closing dialog leaves it there; if its hand-off came first, focus is on the page.
  const table = useRef<FindingsTableHandle>(null);
  const [cleared, setCleared] = useState(0);
  useEffect(() => {
    if (!cleared) return;
    const at = document.activeElement;
    if (!at || at === document.body || at.id === "main") table.current?.focusRow();
  }, [cleared]);
  const clearSelection = useCallback(() => {
    setSelected(new Set());
    setCleared((n) => n + 1);
  }, [setSelected]);

  const withItem = useCallback(
    (id: number) => {
      const p = new URLSearchParams(params);
      p.set("item", String(id));
      return `?${p.toString()}`;
    },
    [params],
  );
  // Opening from the list adds one history entry, so Back closes the drawer. Closing removes
  // that entry again, so Back afterwards leaves Findings instead of reopening the item. A drawer
  // reached through a link (?item= from another page) is closed by replacing its entry.
  const openedHere = (location.state as { drawer?: boolean } | null)?.drawer === true;
  const openDrawer = useCallback(
    (id: number) => {
      const switching = params.has("item");
      setParams(
        (p) => {
          const next = new URLSearchParams(p);
          next.set("item", String(id));
          return next;
        },
        { replace: switching, state: switching ? location.state : { drawer: true } },
      );
    },
    [params, setParams, location.state],
  );
  const closeDrawer = () => {
    if (openedHere) {
      void navigate(-1);
      return;
    }
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        next.delete("item");
        return next;
      },
      { replace: true },
    );
  };
  // A closing drawer gives focus back to the row it opened from. One its action took out of the
  // list (ignored under a status filter) is gone, and the drawer sends focus to the page: it goes
  // to the grid's current row instead. After the drawer's own hand-off, which waits for the
  // closing commit to finish; however the drawer closed (✕, Escape, Back).
  const drawerOpen = openItem !== null;
  const drawerWasOpen = useRef(drawerOpen);
  useEffect(() => {
    const closed = drawerWasOpen.current && !drawerOpen;
    drawerWasOpen.current = drawerOpen;
    if (!closed) return;
    const timer = setTimeout(() => {
      const at = document.activeElement;
      if (!at || at === document.body || at.id === "main") table.current?.focusRow();
    });
    return () => clearTimeout(timer);
  }, [drawerOpen]);

  const { fetchNextPage, hasNextPage, isFetchingNextPage, isFetching } = items;
  // Which request the error came from. A refresh started after a failed next page no longer
  // says it was the next page, but the error stays until the refresh settles: it still belongs
  // in the table's last row, not above it as a failed refresh.
  const [pageError, setPageError] = useState<Error | null>(null);
  if (items.isFetchNextPageError && pageError !== items.error) setPageError(items.error);
  const nextPageFailed = items.isError && items.error === pageError;
  // A running refresh is not cancelled for the next page: that would drop the refresh, and the
  // table asks again once it is done.
  const loadMore = useCallback(() => void fetchNextPage({ cancelRefetch: false }), [fetchNextPage]);
  // The previous filter's count and rows stay up while the new ones load: the count is not
  // given as the new one, and the rows are dimmed (as on History) until they are replaced.
  const total = facets.isPlaceholderData ? undefined : facets.data?.total;
  const dimmed = items.isFetching && items.isPlaceholderData;
  const noInstances = instances.data?.length === 0;

  // The status facet leaves the status filter out: it says whether anything was checked at all.
  const needsFixing = isNeedsFixing(filters);
  const anyChecked = Object.values(facets.data?.status ?? {}).some((n) => n > 0);

  let content: ReactNode;
  // An empty list kept from the last filter says nothing of the new one: no empty state for it yet.
  if (
    items.isPending ||
    (items.isPlaceholderData && rows.length === 0) ||
    (needsFixing && rows.length === 0 && facets.isPending)
  ) {
    content = (
      <Skeletons className={s.skeletons} label="Loading findings…">
        {Array.from({ length: 8 }, (_, i) => (
          <Skeleton key={i} height="2.5rem" />
        ))}
      </Skeletons>
    );
  } else if (items.isError && !items.data) {
    // Only a first load that failed has nothing to show; a failed refresh or next page keeps
    // the rows loaded so far (see below and the table's last row).
    content = (
      <ErrorState
        title="Could not load the findings"
        error={items.error}
        onRetry={() => void items.refetch()}
      />
    );
  } else if (rows.length === 0) {
    content = noInstances ? (
      <EmptyState
        title="No instances yet"
        action={
          <Link className={buttonClass("primary")} to="/instances?add=1">
            Add an instance
          </Link>
        }
      >
        Connect Radarr, Sonarr or another app to see its findings.
      </EmptyState>
    ) : needsFixing && anyChecked ? (
      <EmptyState
        title="Nothing needs fixing"
        action={<Button onClick={() => update({ ...filters, status: [] })}>Show everything</Button>}
      >
        Nothing is below target or without a file.
      </EmptyState>
    ) : activeFilterCount(filters) && !(needsFixing && facets.data) ? (
      <NoMatches onClear={() => update(clearFilters(filters))} />
    ) : (
      <EmptyState title="No findings yet">Findings appear after a sync.</EmptyState>
    );
  } else {
    // One table per result set: a new filter or sort starts at the top, with no active row,
    // range anchor or collapsed group carried over from the last one.
    content = (
      <FindingsTable
        key={queryKey}
        ref={table}
        items={rows}
        group={filters.group}
        narrow={narrow}
        selected={selected}
        onSelectedChange={setSelected}
        itemLink={withItem}
        onOpen={openDrawer}
        hasMore={!!hasNextPage}
        loadingMore={isFetchingNextPage}
        loadError={nextPageFailed ? items.error : null}
        fetching={isFetching}
        onLoadMore={loadMore}
        restoreKey={location.key}
      />
    );
  }

  return (
    <div className={s.page}>
      <PageHeader
        title="Findings"
        help={HELP.findings}
        description={
          <>
            {/* Announced: the result of a filter. Not the rows loaded, which change with every
                page scrolled in and would interrupt reading the list. */}
            <span role="status">
              {total === undefined
                ? facets.isError
                  ? "Could not count them"
                  : "Counting…"
                : `${formatCount(total)} ${total === 1 ? "item" : "items"} match${total === 1 ? "es" : ""}`}
            </span>
            {rows.length > 0 && total !== undefined && rows.length < total && (
              <span> · {formatCount(rows.length)} loaded</span>
            )}
          </>
        }
      />

      <QuickViews
        status={filters.status}
        counts={facets.data?.status}
        onChange={(status) => update({ ...filters, status })}
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox
          id="findings-search"
          label="Search titles"
          placeholder="Search titles…"
          value={filters.q}
          onChange={(q) => update({ ...filters, q }, true)}
        />
        {/* One row a phone swipes sideways; on a wide screen the buttons are the toolbar's own. */}
        <div className={s.filterRow}>
          <CheckMenu
            label="Status"
            options={STATUSES}
            labels={STATUS_LABEL}
            value={filters.status}
            counts={facets.data?.status}
            onChange={(status) => update({ ...filters, status })}
          />
          <CheckMenu
            label="Problem"
            options={KINDS}
            labels={KIND_LABEL}
            value={filters.kind}
            counts={facets.data?.kind}
            onChange={(kind) => update({ ...filters, kind })}
          />
          <CheckMenu
            label="Hunt state"
            options={HUNT_STATES}
            labels={HUNT_STATE_LABEL}
            value={filters.hunt_state}
            onChange={(hunt_state) => update({ ...filters, hunt_state })}
          />
          <InstanceMenu
            value={filters.instance}
            counts={facets.data?.instance}
            onChange={(instance) => update({ ...filters, instance, series: null })}
          />
          <MoreFilters
            filters={filters}
            blockedCount={facets.data?.blocked}
            reasonCounts={facets.data?.blocked_reasons}
            onChange={(f) => update(f)}
          />
        </div>
        <div className={ui.toolbarEnd}>
          <ViewsMenu query={writeFilters(filters).toString()} />
          <label className={ui.inline}>
            <span>Sort</span>
            <Select
              value={filters.sort}
              onChange={(e) => update({ ...filters, sort: e.target.value as Sort })}
            >
              {SORTS.map((o) => (
                <option key={o} value={o}>
                  {SORT_LABEL[o]}
                </option>
              ))}
            </Select>
          </label>
          <label className={ui.inline}>
            <input
              type="checkbox"
              checked={filters.group}
              onChange={(e) => update({ ...filters, group: e.target.checked })}
            />
            <span>Group by {wordsOf(partKinds, "titles") || "series"}</span>
          </label>
        </div>
      </div>

      <ActiveChips filters={filters} onChange={(f) => update(f)} />
      {!filters.subs_unclear && !!facets.data?.subs_unclear && (
        <p className={ui.muted}>
          {plural(facets.data.subs_unclear, "item")} here{" "}
          {facets.data.subs_unclear === 1 ? "is" : "are"} decided only by unclear subtitle data (a
          track without a language label, or external files not read yet).{" "}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => update({ ...filters, subs_unclear: true })}
          >
            Show {facets.data.subs_unclear === 1 ? "it" : "them"}
          </Button>
        </p>
      )}
      <BulkBar ids={selectedIds} onClear={clearSelection} />
      {facets.isError && (
        <ErrorState stale error={facets.error} onRetry={() => void facets.refetch()} />
      )}
      {items.isRefetchError && !nextPageFailed && (
        <div className={s.refreshError}>
          <ErrorText error={items.error} />
          <Button size="sm" onClick={() => void items.refetch()}>
            Retry
          </Button>
        </div>
      )}

      <Card className={cx(s.tableCard, dimmed && s.dimmed)} aria-busy={dimmed || undefined}>
        {content}
      </Card>
      <p className={s.keys}>
        <kbd className={ui.kbd}>↑</kbd> <kbd className={ui.kbd}>↓</kbd> move ·{" "}
        <kbd className={ui.kbd}>Space</kbd> select (<kbd className={ui.kbd}>Shift</kbd> for a range)
        · <kbd className={ui.kbd}>Enter</kbd> details · <kbd className={ui.kbd}>/</kbd> search
      </p>

      {openItem !== null && (
        <Suspense fallback={null}>
          <ItemDrawer id={openItem} onClose={closeDrawer} />
        </Suspense>
      )}
    </div>
  );
}
