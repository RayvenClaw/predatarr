import { PhoneFold } from "../../components/PhoneFold";
import { useWindowVirtualizer } from "@tanstack/react-virtual";
import { memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { useInstances } from "../../api/queries";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  buttonClass,
  EmptyState,
  NoMatches,
  ErrorState,
  PageHeader,
  Select,
  Skeleton,
  Skeletons,
  cx,
  ui,
} from "../../components/ui";
import {
  FILES,
  SORTS,
  activeFilters,
  anyFilter,
  imageUrl,
  progress,
  readFilters,
  statusLabel,
  type Filters,
  type LibraryEntry,
} from "./model";
import { loadMore } from "../../api/queries";
import { formatCount, plural } from "../../lib/format";
import { LoadMore } from "../../components/LoadMore";
import { FormatsCard } from "./FormatsCard";
import { useLibrary, useLibraryFacets } from "./queries";
import s from "./Library.module.css";
import { fingerprint, LIBRARY_SCROLL_KEY } from "../../lib/traces";
import { appOf, capital, isMovies, wordsOf } from "../../lib/apps";

/** Narrowest a card gets; the grid fits as many columns as the width allows. */
const CARD_MIN = 150;
const CARD_MIN_PHONE = 100;
const GAP = 16;
/** Text under the poster: two title lines, the meta line and the bar. */
const CARD_TEXT = 76;

/** The poster, or the title's initials on a tinted tile while there is none. */
function Cover({ entry }: { entry: LibraryEntry }) {
  const [failed, setFailed] = useState(false);
  const version = entry.images.poster;
  if (!version || failed) {
    const initials = entry.title
      .split(/\s+/)
      .filter((w) => /^[\p{L}\p{N}]/u.test(w))
      .slice(0, 2)
      .map((w) => w[0]?.toUpperCase())
      .join("");
    return (
      <div className={s.noCover} aria-hidden="true">
        {initials || "?"}
      </div>
    );
  }
  return (
    <img
      className={s.cover}
      src={imageUrl(entry.id, "poster", version)}
      alt=""
      loading="lazy"
      decoding="async"
      onError={() => setFailed(true)}
    />
  );
}

/** One title of the grid. Hand-memoized: the virtualized grid is outside the React Compiler. */
const Card = memo(function Card({ entry, title }: { entry: LibraryEntry; title: string }) {
  const p = progress(entry);
  const meta = [entry.year, capital(title), entry.instance_name].filter(Boolean).join(" · ");
  return (
    <Link
      to={`/library/${entry.id}`}
      className={cx(s.card, !entry.monitored && s.unmonitored)}
      aria-label={`${entry.title}${entry.year ? ` (${entry.year})` : ""}, ${p.text}`}
    >
      <div className={s.coverBox}>
        <Cover entry={entry} />
        {!entry.monitored && (
          <span className={s.flag} title="Unmonitored">
            Unmonitored
          </span>
        )}
      </div>
      <div className={s.cardText}>
        <span className={s.cardTitle} title={entry.title}>
          {entry.title}
        </span>
        <span className={s.cardMeta}>{meta}</span>
        <span className={cx(s.bar, s[`bar-${p.tone}`])} title={p.text}>
          <span style={{ width: `${Math.round(p.share * 100)}%` }} />
        </span>
      </div>
    </Link>
  );
});

function useColumns(ref: React.RefObject<HTMLElement | null>) {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    setWidth(el.clientWidth);
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  // Before layout (and in tests) assume a laptop-wide grid.
  const w = width || 1000;
  // Phones get three narrower columns, as the *arr apps show them.
  const min = w < 520 ? CARD_MIN_PHONE : CARD_MIN;
  const columns = Math.max(2, Math.floor((w + GAP) / (min + GAP)));
  const cardWidth = (w - GAP * (columns - 1)) / columns;
  return { columns, rowHeight: Math.round(cardWidth * 1.5 + CARD_TEXT + GAP) };
}

function Grid({
  items,
  titleOf,
  hasMore,
  loadMore,
  restoreKey,
}: {
  items: LibraryEntry[];
  titleOf: (e: LibraryEntry) => string;
  hasMore: boolean;
  loadMore: () => void;
  restoreKey: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const { columns, rowHeight } = useColumns(ref);
  const rows = Math.ceil(items.length / columns);
  const [margin, setMargin] = useState(0);
  useLayoutEffect(() => {
    setMargin((ref.current?.getBoundingClientRect().top ?? 0) + window.scrollY);
  }, []);
  // TanStack Virtual returns fresh functions each render; the React Compiler skips this component.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useWindowVirtualizer({
    count: rows,
    estimateSize: () => rowHeight,
    overscan: 3,
    scrollMargin: margin,
    initialRect: { width: 1000, height: 800 },
  });
  useEffect(() => virtualizer.measure(), [rowHeight, virtualizer]);
  const virtualRows = virtualizer.getVirtualItems();
  const last = virtualRows.at(-1)?.index ?? 0;
  // Ask for the next page while a few rows are still left.
  useEffect(() => {
    if (hasMore && last >= rows - 4) loadMore();
  }, [hasMore, last, rows, loadMore]);

  // Back from a title's page lands where the grid was left.
  useEffect(() => {
    // The search text stays out of storage: this cleanup can run after sign-out has cleared it.
    const id = fingerprint(restoreKey);
    const saved = sessionStorage.getItem(LIBRARY_SCROLL_KEY);
    if (saved) {
      const [key, y] = saved.split("|");
      if (key === id) window.scrollTo(0, Number(y));
      sessionStorage.removeItem(LIBRARY_SCROLL_KEY);
    }
    return () => sessionStorage.setItem(LIBRARY_SCROLL_KEY, `${id}|${Math.round(window.scrollY)}`);
  }, [restoreKey]);

  return (
    <div ref={ref} className={s.grid} style={{ height: virtualizer.getTotalSize() }}>
      {virtualRows.map((row) => (
        <div
          key={row.key}
          className={s.row}
          role="list"
          style={{
            transform: `translateY(${row.start - virtualizer.options.scrollMargin}px)`,
            gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
          }}
        >
          {items.slice(row.index * columns, row.index * columns + columns).map((e) => (
            <div role="listitem" key={e.id}>
              <Card entry={e} title={titleOf(e)} />
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}

function FilterSelect({
  label,
  value,
  onChange,
  options,
  initial = "",
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  options: readonly (readonly [string, string])[];
  /** The value that narrows nothing; any other is drawn as an active filter. */
  initial?: string;
}) {
  return (
    <label className={ui.inline}>
      <span className="visually-hidden">{label}</span>
      <Select
        aria-label={label}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className={value !== initial ? ui.activeFilter : undefined}
      >
        {options.map(([v, text]) => (
          <option key={v} value={v}>
            {text}
          </option>
        ))}
      </Select>
    </label>
  );
}

export function LibraryPage() {
  const [params, setParams] = useSearchParams();
  const f = readFilters(params);
  const instances = useInstances();
  const facets = useLibraryFacets();
  const titleOf = (e: LibraryEntry) => {
    const kind = instances.data?.find((i) => i.id === e.instance_id)?.kind;
    return appOf(kind ?? (e.media === "movie" ? "radarr" : "sonarr")).title;
  };
  const holders =
    wordsOf(instances.data?.map((i) => i.kind).filter((k) => !isMovies(k)) ?? [], "titles") ||
    "series";
  const list = useLibrary(f);
  // A sync between two pages can shift a title into the next one; show it once (two cards with
  // one key would also share a virtual row).
  const seen = new Set<number>();
  const items =
    list.data?.pages.flatMap((p) => p.items).filter((e) => !seen.has(e.id) && !!seen.add(e.id)) ??
    [];
  const total = list.data?.pages[0]?.total;

  const set = (key: keyof Filters, value: string) => {
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        if (value && !(key === "sort" && value === "title")) next.set(key, value);
        else next.delete(key);
        // A profile id belongs to one instance.
        if (key === "instance") next.delete("profile");
        return next;
      },
      { replace: key === "q" },
    );
  };
  const clear = () => setParams(f.sort === "title" ? {} : { sort: f.sort });
  // Not again by itself after a failure, which would repeat the request without end: the
  // button below the grid asks. Joining a refresh keeps it, where a new fetch would cancel it.
  const loadNext = () => {
    if (list.hasNextPage && !list.isFetchingNextPage && !list.isFetchNextPageError) {
      void loadMore(list);
    }
  };

  const fc = facets.data;
  const instanceOptions: [string, string][] = [
    ["", "All instances"],
    ...(fc?.instances ?? []).map((i): [string, string] => [
      String(i.id),
      `${i.name} (${formatCount(i.count)})`,
    ]),
  ];
  // A profile id means something only within one instance: the chosen one, or the only one.
  const only = fc?.instances.length === 1 ? (fc.instances[0]?.id ?? null) : null;
  const profileInstance = f.instance ?? only;
  const setProfile = (v: string) =>
    setParams((prev) => {
      const next = new URLSearchParams(prev);
      if (v && profileInstance) {
        next.set("instance", String(profileInstance));
        next.set("profile", v);
      } else next.delete("profile");
      return next;
    });
  const profileOptions: [string, string][] = [
    ["", "Any quality profile"],
    ...(fc?.profiles ?? [])
      .filter((p) => p.instance_id === profileInstance)
      .map((p): [string, string] => [String(p.id), `${p.name} (${formatCount(p.count)})`]),
  ];
  const statusOptions: [string, string][] = [
    ["", "Any status"],
    ...(fc?.statuses ?? []).map((st): [string, string] => [
      st.value,
      `${statusLabel(st.value)} (${formatCount(st.count)})`,
    ]),
  ];
  const genreOptions: [string, string][] = [
    ["", "All genres"],
    ...(fc?.genres ?? []).map((g): [string, string] => [
      g.value,
      `${g.value} (${formatCount(g.count)})`,
    ]),
  ];
  const restoreKey = params.toString();

  return (
    <>
      <PageHeader
        title="Library"
        description={
          fc
            ? `${plural(fc.movies, "movie")} and ${formatCount(fc.series)} ${holders} across ${plural(fc.instances.length, "instance")}, as last reported.`
            : "Everything in the libraries of your instances."
        }
      />
      <FormatsCard />
      <div className={ui.toolbar} role="search" aria-label="Library filters">
        <SearchBox
          id="library-search"
          label="Search titles"
          placeholder="Search titles, alternate titles…"
          value={f.q}
          onChange={(q) => set("q", q)}
        />
        <div className={cx(ui.toolbarEnd, s.sortEnd)}>
          {anyFilter(f) && (
            <Button size="sm" variant="ghost" onClick={clear}>
              Clear filters
            </Button>
          )}
          <FilterSelect
            label="Sort"
            value={f.sort === "title" ? "title" : f.sort}
            initial="title"
            onChange={(v) => set("sort", v)}
            options={SORTS}
          />
        </div>
        <PhoneFold active={activeFilters(f)}>
          <div className={ui.filterGrid}>
            <FilterSelect
              label="Type"
              value={f.media}
              onChange={(v) => set("media", v)}
              options={[
                ["", "Any type"],
                ["movie", `Movies${fc ? ` (${formatCount(fc.movies)})` : ""}`],
                ["series", `${capital(holders)}${fc ? ` (${formatCount(fc.series)})` : ""}`],
              ]}
            />
            {instanceOptions.length > 2 && (
              <FilterSelect
                label="Instance"
                value={f.instance ? String(f.instance) : ""}
                onChange={(v) => set("instance", v)}
                options={instanceOptions}
              />
            )}
            {profileInstance !== null && (profileOptions.length > 1 || f.profile !== null) && (
              <FilterSelect
                label="Quality profile"
                value={f.profile ? String(f.profile) : ""}
                onChange={setProfile}
                options={profileOptions}
              />
            )}
            <FilterSelect
              label="Files"
              value={f.files}
              onChange={(v) => set("files", v)}
              options={FILES}
            />
            <FilterSelect
              label="Release status"
              value={f.status}
              onChange={(v) => set("status", v)}
              options={statusOptions}
            />
            <FilterSelect
              label="Genre"
              value={f.genre}
              onChange={(v) => set("genre", v)}
              options={genreOptions}
            />
            <FilterSelect
              label="Monitored"
              value={f.monitored}
              onChange={(v) => set("monitored", v)}
              options={[
                ["", "Monitored or not"],
                ["true", "Monitored"],
                ["false", "Unmonitored"],
              ]}
            />
          </div>
        </PhoneFold>
      </div>
      {/* Without them the filters offer only "All": say why. */}
      {facets.isError && !facets.data && (
        <ErrorState stale error={facets.error} onRetry={() => void facets.refetch()} />
      )}
      <p className={s.count} aria-live="polite">
        {total === undefined ? " " : plural(total, "title")}
      </p>
      {list.isError && !list.data ? (
        <ErrorState
          title="The library could not be loaded"
          error={list.error}
          onRetry={() => void list.refetch()}
        />
      ) : list.isPending ? (
        <Skeletons className={s.skeletons} label="Loading the library…">
          {Array.from({ length: 12 }, (_, i) => (
            <Skeleton key={i} height="16rem" />
          ))}
        </Skeletons>
      ) : items.length === 0 ? (
        anyFilter(f) ? (
          <NoMatches onClear={clear} />
        ) : instances.data?.length === 0 ? (
          <EmptyState
            title="No instances yet"
            action={
              <Link className={buttonClass("primary")} to="/instances?add=1">
                Add an instance
              </Link>
            }
          >
            Connect Radarr, Sonarr or another app to see its library.
          </EmptyState>
        ) : (
          <EmptyState title="The library is empty">
            It fills on the next sync of an instance.
          </EmptyState>
        )
      ) : (
        <Grid
          items={items}
          titleOf={titleOf}
          hasMore={list.hasNextPage && !list.isFetchNextPageError}
          loadMore={loadNext}
          restoreKey={restoreKey}
        />
      )}
      {list.isFetchNextPageError && <LoadMore query={list} />}
    </>
  );
}
