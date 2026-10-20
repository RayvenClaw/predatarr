import * as Menu from "@radix-ui/react-dropdown-menu";
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, languageName, useInstances, useLanguages } from "../../api/queries";
import { LanguagePicker } from "../../components/LanguagePicker";
import {
  Button,
  buttonClass,
  Card,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Modal,
  Select,
  Skeleton,
  PageHeader,
  ui,
} from "../../components/ui";
import { formatCount, KIND_LABEL, KINDS, STATUS_LABEL, STATUSES } from "../../lib/format";
import { useDebounced, useMediaQuery } from "../../lib/hooks";
import { HUNT_CONFIRM_OVER, skippedText, useItemAction, type ItemActionName } from "./actions";
import {
  activeFilterCount,
  EMPTY_FILTERS,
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
import { FindingsTable } from "./FindingsTable";
import { IgnoreDialog } from "./IgnoreDialog";
import { ItemDrawer } from "./ItemDrawer";
import s from "./Findings.module.css";

const PAGE = 100;

function MultiMenu({
  label,
  options,
  value,
  counts,
  onChange,
}: {
  label: string;
  options: readonly string[];
  value: string[];
  counts?: Record<string, number>;
  onChange: (v: string[]) => void;
}) {
  const labels = label === "Status" ? STATUS_LABEL : KIND_LABEL;
  return (
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button size="sm" className={value.length ? ui.activeFilter : undefined}>
          {label}
          {value.length > 0 && <span className={ui.badge}>{value.length}</span>}
          <span aria-hidden="true">▾</span>
        </Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className={ui.menu} align="start" sideOffset={4}>
          {options.map((o) => (
            <Menu.CheckboxItem
              key={o}
              className={ui.menuItem}
              checked={value.includes(o)}
              onSelect={(e) => e.preventDefault()}
              onCheckedChange={(c) => onChange(c ? [...value, o] : value.filter((x) => x !== o))}
            >
              <Menu.ItemIndicator className={ui.menuCheck}>✓</Menu.ItemIndicator>
              <span>{labels[o] ?? o}</span>
              {counts && <span className={ui.menuCount}>{formatCount(counts[o] ?? 0)}</span>}
            </Menu.CheckboxItem>
          ))}
          {value.length > 0 && (
            <>
              <Menu.Separator className={ui.menuSep} />
              <Menu.Item className={ui.menuItem} onSelect={() => onChange([])}>
                Clear
              </Menu.Item>
            </>
          )}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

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
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button size="sm" className={value !== null ? ui.activeFilter : undefined}>
          {current ? `Instance: ${current.name}` : "Instance"}
          <span aria-hidden="true">▾</span>
        </Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className={ui.menu} align="start" sideOffset={4}>
          <Menu.RadioGroup
            value={value === null ? "" : String(value)}
            onValueChange={(v) => onChange(v ? Number(v) : null)}
          >
            <Menu.RadioItem value="" className={ui.menuItem}>
              <Menu.ItemIndicator className={ui.menuCheck}>✓</Menu.ItemIndicator>
              All instances
            </Menu.RadioItem>
            {instances.data?.map((i) => (
              <Menu.RadioItem key={i.id} value={String(i.id)} className={ui.menuItem}>
                <Menu.ItemIndicator className={ui.menuCheck}>✓</Menu.ItemIndicator>
                <span>{i.name}</span>
                {counts && (
                  <span className={ui.menuCount}>{formatCount(counts[String(i.id)] ?? 0)}</span>
                )}
              </Menu.RadioItem>
            ))}
          </Menu.RadioGroup>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

function MoreFilters({
  filters,
  blockedCount,
  onChange,
}: {
  filters: Filters;
  blockedCount?: number;
  onChange: (f: Filters) => void;
}) {
  const [open, setOpen] = useState(false);
  const languages = useLanguages();
  const n =
    (filters.media ? 1 : 0) +
    (filters.blocked !== null ? 1 : 0) +
    LANG_FILTERS.filter((k) => filters[k]).length;
  return (
    <>
      <Button size="sm" className={n ? ui.activeFilter : undefined} onClick={() => setOpen(true)}>
        More filters
        {n > 0 && <span className={ui.badge}>{n}</span>}
      </Button>
      <Modal
        open={open}
        onOpenChange={setOpen}
        title="More filters"
        description="Changes apply immediately."
        footer={<Button onClick={() => setOpen(false)}>Done</Button>}
      >
        <div className={s.moreGrid}>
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
                <option value="">Movies and episodes</option>
                <option value="movie">Movies</option>
                <option value="episode">Episodes</option>
              </Select>
            )}
          </Field>
          <Field label="Fixability">
            {(p) => (
              <Select
                {...p}
                value={filters.blocked === null ? "" : String(filters.blocked)}
                onChange={(e) =>
                  onChange({
                    ...filters,
                    blocked: e.target.value === "" ? null : e.target.value === "true",
                  })
                }
              >
                <option value="">Any</option>
                <option value="true">
                  Blocked{blockedCount !== undefined ? ` (${formatCount(blockedCount)})` : ""}
                </option>
                <option value="false">Not blocked</option>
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
  const languages = useLanguages();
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
      text: `Kind: ${KIND_LABEL[k] ?? k}`,
      clear: { ...filters, kind: filters.kind.filter((x) => x !== k) },
    });
  if (filters.instance !== null)
    chips.push({
      key: "instance",
      text: `Instance: ${instances.data?.find((i) => i.id === filters.instance)?.name ?? `#${filters.instance}`}`,
      clear: { ...filters, instance: null },
    });
  if (filters.blocked !== null)
    chips.push({
      key: "blocked",
      text: filters.blocked ? "Blocked" : "Not blocked",
      clear: { ...filters, blocked: null },
    });
  if (filters.media)
    chips.push({
      key: "media",
      text: filters.media === "movie" ? "Movies" : "Episodes",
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
  if (chips.length === 0) return null;
  return (
    <ul className={s.activeChips} aria-label="Active filters">
      {chips.map((c) => (
        <li key={c.key} className={s.activeChip}>
          <span>{c.text}</span>
          <button
            type="button"
            className={s.chipRemove}
            aria-label={`Remove filter ${c.text}`}
            onClick={() => onChange(c.clear)}
          >
            ✕
          </button>
        </li>
      ))}
      <li>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => onChange({ ...EMPTY_FILTERS, sort: filters.sort, group: filters.group })}
        >
          Clear all
        </Button>
      </li>
    </ul>
  );
}

function SearchBox({ value, onChange }: { value: string; onChange: (q: string) => void }) {
  const [text, setText] = useState(value);
  const [synced, setSynced] = useState(value);
  const debounced = useDebounced(text, 300);
  // Follow the URL (back/forward, chip removal) without clobbering text typed since the
  // last debounced update.
  if (value !== synced) {
    setSynced(value);
    if (value !== debounced) setText(value);
  }
  useEffect(() => {
    if (debounced !== synced) onChange(debounced);
    // Only a settled new value is pushed to the URL.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [debounced]);
  return (
    <div className={ui.search}>
      <label htmlFor="findings-search" className="visually-hidden">
        Search titles
      </label>
      <input
        id="findings-search"
        data-page-search
        className={ui.input}
        type="search"
        placeholder="Search titles…"
        maxLength={200}
        value={text}
        onChange={(e) => setText(e.target.value)}
      />
    </div>
  );
}

function BulkBar({ ids, onClear }: { ids: number[]; onClear: () => void }) {
  const action = useItemAction();
  const [ignoring, setIgnoring] = useState(false);
  const [confirmHunt, setConfirmHunt] = useState(false);
  const [running, setRunning] = useState<ItemActionName | null>(null);
  const [note, setNote] = useState("");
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
  const hunt = () => run("hunt", "Queued a hunt for");
  return (
    <>
      {ids.length > 0 && (
        <div className={s.bulk} role="region" aria-label="Bulk actions">
          <strong>{formatCount(ids.length)} selected</strong>
          <div className={ui.actions}>
            <Button
              size="sm"
              variant="primary"
              busy={action.isPending && running === "hunt" && !confirmHunt}
              disabled={action.isPending}
              title="Manual hunts still obey the search caps."
              onClick={() => (ids.length > HUNT_CONFIRM_OVER ? setConfirmHunt(true) : hunt())}
            >
              Hunt
            </Button>
            <Button
              size="sm"
              busy={action.isPending && running === "rescan"}
              disabled={action.isPending}
              onClick={() => run("rescan", "Requested a rescan of")}
            >
              Rescan
            </Button>
            <Button
              size="sm"
              busy={action.isPending && running === "reset"}
              disabled={action.isPending}
              title="Clears attempts, cooldown and exhausted state."
              onClick={() => run("reset", "Reset")}
            >
              Reset
            </Button>
            <Button size="sm" disabled={action.isPending} onClick={() => setIgnoring(true)}>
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
          <span className={ui.hint}>Manual hunts still obey the search caps.</span>
          {!ignoring && !confirmHunt && <ErrorText error={action.error} />}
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
            if (!o) action.reset();
          }}
          title={`Hunt ${formatCount(ids.length)} items?`}
          description="They are queued ahead of the regular cycle. Manual hunts still obey the hourly and daily search caps, so a large batch is sent over several cycles."
          footer={
            <>
              <Button onClick={() => setConfirmHunt(false)}>Cancel</Button>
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
            if (!o) action.reset();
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

export function FindingsPage() {
  const [params, setParams] = useSearchParams();
  const filters = useMemo(() => parseFilters(params), [params]);
  const query = useMemo(() => toQuery(filters), [filters]);
  const queryKey = JSON.stringify(query);
  const narrow = useMediaQuery("(max-width: 639px)");
  const instances = useInstances();
  const itemParam = Number(params.get("item"));
  const openItem = Number.isSafeInteger(itemParam) && itemParam > 0 ? itemParam : null;

  const update = useCallback(
    (f: Filters, replace = false) => setParams((p) => writeFilters(f, p), { replace }),
    [setParams],
  );

  const items = useInfiniteQuery({
    queryKey: [...keys.items, query],
    queryFn: ({ pageParam }) =>
      unwrap(
        api.GET("/api/v1/items", {
          params: { query: { ...query, limit: PAGE, ...(pageParam ? { cursor: pageParam } : {}) } },
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    placeholderData: keepPreviousData,
  });
  const facetQuery = useMemo(() => {
    const { sort: _sort, ...rest } = query;
    void _sort;
    return rest;
  }, [query]);
  const facets = useQuery({
    queryKey: [...keys.facets, facetQuery],
    queryFn: () => unwrap(api.GET("/api/v1/items/facets", { params: { query: facetQuery } })),
    placeholderData: keepPreviousData,
  });

  const rows = useMemo(() => items.data?.pages.flatMap((p) => p.items) ?? [], [items.data]);

  // Selection belongs to one result set; a new filter starts empty.
  const [selection, setSelection] = useState<{ key: string; ids: Set<number> }>({
    key: queryKey,
    ids: new Set(),
  });
  const selected = selection.key === queryKey ? selection.ids : new Set<number>();
  const setSelected = useCallback(
    (ids: Set<number>) => setSelection({ key: queryKey, ids }),
    [queryKey],
  );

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
  const location = useLocation();
  const navigate = useNavigate();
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

  const { fetchNextPage, hasNextPage, isFetchingNextPage } = items;
  const loadMore = useCallback(() => void fetchNextPage(), [fetchNextPage]);
  const total = facets.data?.total;
  const noInstances = instances.data?.length === 0;

  let content: ReactNode;
  if (items.isPending) {
    content = (
      <div className={s.skeletons} aria-busy="true">
        {Array.from({ length: 8 }, (_, i) => (
          <Skeleton key={i} height="2.5rem" />
        ))}
      </div>
    );
  } else if (items.isError) {
    content = <ErrorState error={items.error} onRetry={() => void items.refetch()} />;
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
        Connect a Radarr or Sonarr to see its findings.
      </EmptyState>
    ) : (
      <EmptyState
        title={activeFilterCount(filters) ? "Nothing matches these filters" : "No findings yet"}
        action={
          activeFilterCount(filters) ? (
            <Button onClick={() => update({ ...EMPTY_FILTERS, sort: filters.sort })}>
              Clear filters
            </Button>
          ) : undefined
        }
      >
        {activeFilterCount(filters) ? "Try removing a filter." : "Findings appear after a sync."}
      </EmptyState>
    );
  } else {
    content = (
      <FindingsTable
        items={rows}
        group={filters.group}
        narrow={narrow}
        selected={selected}
        onSelectedChange={setSelected}
        itemLink={withItem}
        onOpen={openDrawer}
        hasMore={!!hasNextPage}
        loadingMore={isFetchingNextPage}
        onLoadMore={loadMore}
      />
    );
  }

  return (
    <div className={s.page}>
      <PageHeader
        title="Findings"
        description={
          <span role="status">
            {total === undefined
              ? "Counting…"
              : `${formatCount(total)} ${total === 1 ? "item" : "items"} match${total === 1 ? "es" : ""}`}
            {rows.length > 0 && total !== undefined && rows.length < total
              ? ` · ${formatCount(rows.length)} loaded`
              : ""}
          </span>
        }
      />

      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox value={filters.q} onChange={(q) => update({ ...filters, q }, true)} />
        <MultiMenu
          label="Status"
          options={STATUSES}
          value={filters.status}
          counts={facets.data?.status}
          onChange={(status) => update({ ...filters, status })}
        />
        <MultiMenu
          label="Kind"
          options={KINDS}
          value={filters.kind}
          counts={facets.data?.kind}
          onChange={(kind) => update({ ...filters, kind })}
        />
        <InstanceMenu
          value={filters.instance}
          counts={facets.data?.instance}
          onChange={(instance) => update({ ...filters, instance })}
        />
        <MoreFilters
          filters={filters}
          blockedCount={facets.data?.blocked}
          onChange={(f) => update(f)}
        />
        <div className={ui.toolbarEnd}>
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
            <span>Group by series</span>
          </label>
        </div>
      </div>

      <ActiveChips filters={filters} onChange={(f) => update(f)} />
      <BulkBar ids={[...selected]} onClear={() => setSelected(new Set())} />
      {facets.isError && <ErrorText error={facets.error} />}

      <Card className={s.tableCard}>{content}</Card>
      <p className={s.keys}>
        <kbd className={ui.kbd}>↑</kbd> <kbd className={ui.kbd}>↓</kbd> move ·{" "}
        <kbd className={ui.kbd}>Space</kbd> select (<kbd className={ui.kbd}>Shift</kbd> for a range)
        · <kbd className={ui.kbd}>Enter</kbd> details · <kbd className={ui.kbd}>/</kbd> search
      </p>

      <ItemDrawer id={openItem} onClose={closeDrawer} />
    </div>
  );
}
