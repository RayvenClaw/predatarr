import { useEffect, useEffectEvent, useId, useRef, useState, type FormEvent } from "react";
import { useSearchParams } from "react-router";
import { OwnNzbButton } from "../watch/OwnNzb";
import { CheckMenu } from "../../components/CheckMenu";
import { Menu, MenuItem, MenuSeparator } from "../../components/Menu";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  Card,
  EmptyState,
  NoMatches,
  ErrorState,
  ErrorText,
  PageHeader,
  Skeleton,
  Skeletons,
  cx,
  ui,
} from "../../components/ui";
import { formatCount } from "../../lib/format";
import { FilterPanel, FilterToggle } from "./FilterPanel";
import { Pager } from "./Pager";
import { ProgressStrip } from "./ProgressStrip";
import { askOf, ChooseBar, useReleaseImages, type Ask } from "./releaseImages";
import { ResultsTable } from "./ResultsTable";
import { useIndexers } from "./queries";
import { DEFAULT_COLUMNS, COLUMNS, FIXED, columnOf, type Column } from "./searchColumns";
import {
  DEFAULT_VIEW,
  TEXT_MAX,
  activeCount,
  cleared,
  filterChips,
  type Dir,
  type SearchIn,
  type View,
} from "./searchModel";
import {
  loadPrefs,
  loadSaved,
  savePrefs,
  saveSaved,
  saveScroll,
  takeScroll,
  viewOf,
  type Prefs,
} from "./savedSearch";
import { useSearch } from "./useSearch";
import s from "./Search.module.css";

export { indexerError } from "./ProgressStrip";
export type { SearchIn } from "./searchModel";

const KINDS = [
  { value: "search", label: "Anything" },
  { value: "movie", label: "Movies" },
  { value: "tv", label: "TV" },
] as const;

/** The Newznab main categories; a search in one also finds its subcategories. */
const CATEGORIES: Record<string, string> = {
  "2000": "Movies",
  "5000": "TV",
  "3000": "Audio",
  "7000": "Books",
  "4000": "PC",
  "1000": "Console",
  "6000": "XXX",
  "8000": "Other",
};

const SORTABLE = COLUMNS.filter((c) => c.sort);
const DIRS = [
  { value: "asc", label: "Ascending", arrow: "↑" },
  { value: "desc", label: "Descending", arrow: "↓" },
] as const;

/**
 * The sort as a menu. The table's headers sort it where there is a table; a narrow page shows
 * each release as a card, which has no header to press.
 */
function SortMenu({
  sort,
  dir,
  onSort,
  onDir,
}: {
  sort: View["sort"];
  dir: Dir;
  onSort: (column: Column) => void;
  onDir: (dir: Dir) => void;
}) {
  return (
    <Menu
      align="end"
      button={{
        size: "sm",
        className: s.sortMenu,
        children: (
          <>
            Sort: {columnOf(sort)?.label ?? "Title"}{" "}
            <span aria-hidden="true">{dir === "asc" ? "↑" : "↓"}</span>
            <span className="visually-hidden">, {dir === "asc" ? "ascending" : "descending"}</span>
          </>
        ),
      }}
    >
      {SORTABLE.map((c) => (
        <MenuItem key={c.key} type="radio" checked={c.sort === sort} onSelect={() => onSort(c)}>
          {c.label}
        </MenuItem>
      ))}
      <MenuSeparator />
      {DIRS.map((d) => (
        <MenuItem
          key={d.value}
          type="radio"
          checked={dir === d.value}
          onSelect={() => onDir(d.value)}
        >
          {d.label}
        </MenuItem>
      ))}
    </Menu>
  );
}

const SEARCH_ICON = "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5 20 20";

function SearchIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d={SEARCH_ICON} />
    </svg>
  );
}

const HIDEABLE = COLUMNS.filter((c) => !(FIXED as readonly string[]).includes(c.key));
// A Usenet release has no seeders and no ratio rules: those columns could only hold dashes.
const PEERS_COLUMN = ["peers", "flags"];
const NO_COLUMNS: string[] = [];
const NONE_CHOSEN: ReadonlyMap<number, Ask> = new Map();

function ColumnsMenu({
  columns,
  hidden,
  onChange,
}: {
  columns: readonly string[];
  /** Not offered for this search. */
  hidden: readonly string[];
  onChange: (columns: string[]) => void;
}) {
  return (
    <Menu
      button={{
        size: "sm",
        children: (
          <>
            Columns <span aria-hidden="true">▾</span>
          </>
        ),
      }}
    >
      {HIDEABLE.filter((c) => !hidden.includes(c.key)).map((c) => (
        <MenuItem
          key={c.key}
          type="checkbox"
          checked={columns.includes(c.key)}
          onSelect={() =>
            onChange(
              COLUMNS.map((x) => x.key).filter((k) =>
                k === c.key ? !columns.includes(k) : columns.includes(k),
              ),
            )
          }
        >
          {c.label}
        </MenuItem>
      ))}
      <MenuSeparator />
      <MenuItem onSelect={() => onChange([...DEFAULT_COLUMNS])}>Reset columns</MenuItem>
    </Menu>
  );
}

/**
 * A manual search of every enabled indexer at once (docs/specs/indexer-proxy.md §8.7). The search
 * runs on the server, paging through each indexer; the table shows what has arrived, sorted,
 * filtered and paged there. Nothing goes to Radarr or Sonarr.
 */
export function SearchPage() {
  const indexers = useIndexers();
  const enabled = (indexers.data ?? []).filter((ix) => ix.enabled);
  // The page as it was left (a stream opened, another page visited): see savedSearch.ts.
  // A link from Add a title names the text and the kind: it starts that search, whatever was left.
  const [params] = useSearchParams();
  const [linked] = useState(() => {
    const text = (params.get("q") ?? "").trim().slice(0, TEXT_MAX);
    const k = params.get("kind");
    return text
      ? { q: text, kind: (k === "movie" || k === "tv" ? k : "search") as SearchIn["kind"] }
      : null;
  });
  const [saved] = useState(() => (linked ? null : loadSaved()));
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  const [q, setQ] = useState(saved?.q ?? linked?.q ?? "");
  const [kind, setKind] = useState<SearchIn["kind"]>(saved?.kind ?? linked?.kind ?? "search");
  const [season, setSeason] = useState(saved?.season ?? "");
  const [ep, setEp] = useState(saved?.ep ?? "");
  const [chosen, setChosen] = useState<string[]>(saved?.chosen ?? []);
  // One that was deleted or switched off since cannot be unticked: it stops counting instead.
  const picked = indexers.data
    ? chosen.filter((id) => enabled.some((ix) => String(ix.id) === id))
    : chosen;
  const [categories, setCategories] = useState<string[]>(saved?.categories ?? []);
  // Read only what the indexers answered before: no request, no limit spent.
  const [cacheOnly, setCacheOnly] = useState(saved?.cacheOnly ?? false);
  const [view, setView] = useState<View>(() =>
    saved ? viewOf(saved, prefs.limit) : { ...DEFAULT_VIEW, limit: prefs.limit },
  );
  // Closed until asked for: the table is what the page is for; chips show what is filtered.
  const [filtersOpen, setFiltersOpen] = useState(false);
  const filtersId = useId();
  const resultsTop = useRef<HTMLDivElement>(null);

  // The same for a saved request, which never widens to every indexer: that spends their limits.
  const fit = (request: SearchIn): SearchIn | null => {
    if (!indexers.data) return request;
    const named = request.indexers ?? [];
    const left = named.filter((id) => enabled.some((ix) => ix.id === id));
    return named.length > 0 && left.length === 0 ? null : { ...request, indexers: left };
  };

  const search = useSearch({
    initialId: saved?.searchId ?? null,
    initialRequest: saved?.request ?? null,
    view,
    ready: !indexers.isPending,
    fit,
    // A new search starts with no text or filters; the sort and the page size stay.
    onFresh: () => setView((v) => cleared(v)),
  });
  const { start: startSearch } = search;

  // Back on the page with a request but no search the server knows: run it again, once.
  const resumed = useRef(false);
  const refit = useEffectEvent((request: SearchIn) => fit(request));
  useEffect(() => {
    if (resumed.current || indexers.isPending) return;
    resumed.current = true;
    const body = saved?.request && !saved.searchId ? refit(saved.request) : null;
    if (body) startSearch(body, false);
  }, [saved, startSearch, indexers.isPending]);

  const linkedStart = useRef(false);
  useEffect(() => {
    if (!linked || linkedStart.current || indexers.isPending) return;
    linkedStart.current = true;
    const body = refit({ q: linked.q, kind: linked.kind, categories: [], indexers: [] });
    if (body) startSearch(body);
  }, [linked, startSearch, indexers.isPending]);

  // Back from a stream (or another page) lands on the rows that were scrolled to, not the top.
  const scrolled = useRef(0);
  useEffect(() => {
    const y = saved ? takeScroll() : null;
    let timer = 0;
    if (y !== null && y > 0) {
      // After the shell's own scroll to the top, and once the results are tall enough to reach it.
      let tries = 0;
      const restore = () => {
        const room = document.documentElement.scrollHeight - window.innerHeight;
        if (room >= y || tries++ >= 40) window.scrollTo(0, Math.min(y, Math.max(0, room)));
        else timer = window.setTimeout(restore, 50);
      };
      timer = window.setTimeout(restore, 0);
    }
    // Not once another page was pushed: its scroll to the top is not where this page was left.
    const here = window.location.pathname;
    const onScroll = () => {
      if (window.location.pathname === here) scrolled.current = window.scrollY;
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("scroll", onScroll);
      saveScroll(scrolled.current);
    };
  }, [saved]);

  useEffect(() => {
    saveSaved({
      q,
      kind,
      season,
      ep,
      chosen,
      categories,
      cacheOnly,
      request: search.request,
      searchId: search.id,
      text: view.text,
      filters: view.filters,
      sort: view.sort,
      dir: view.dir,
      offset: view.offset,
    });
  }, [q, kind, season, ep, chosen, categories, cacheOnly, search.request, search.id, view]);

  // The result set shrank below the page: go to the last page that still has rows.
  const matched = search.results?.matched;
  if (matched !== undefined && view.offset > 0 && view.offset >= matched) {
    const last = matched === 0 ? 0 : Math.floor((matched - 1) / view.limit) * view.limit;
    setView({ ...view, offset: last });
  }

  const names = Object.fromEntries((indexers.data ?? []).map((ix) => [String(ix.id), ix.name]));
  const tv = kind === "tv";
  const text = q.trim();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (search.starting) return;
    // A phone: the keyboard covers half the page, so it goes once the search is on its way.
    if (window.matchMedia?.("(pointer: coarse)").matches) {
      (document.activeElement as HTMLElement | null)?.blur();
    }
    search.start({
      q: text.slice(0, TEXT_MAX),
      kind,
      categories: categories.map(Number),
      indexers: picked.map(Number),
      ...(tv && season !== "" && { season: Number(season) }),
      ...(tv && season !== "" && ep !== "" && { ep: Number(ep) }),
      ...(cacheOnly && { cache_only: true }),
    });
  };

  const sortBy = (c: Column) => {
    if (!c.sort) return;
    setView((v) => ({
      ...v,
      offset: 0,
      sort: c.sort ?? v.sort,
      dir: v.sort === c.sort ? (v.dir === "asc" ? "desc" : "asc") : (c.first ?? "desc"),
    }));
  };
  // From the menu: choosing the column it is sorted by changes nothing, unlike a header.
  const pickSort = (c: Column) => {
    if (c.sort && c.sort !== view.sort) sortBy(c);
  };
  const setDir = (dir: Dir) => setView((v) => ({ ...v, offset: 0, dir }));
  // From the buttons under the list: the next page starts at its top, not at its end.
  const turnPage = (offset: number) => {
    setView((v) => ({ ...v, offset }));
    resultsTop.current?.scrollIntoView?.({ block: "start" });
  };
  const setColumns = (columns: string[]) => {
    const next = { ...prefs, columns };
    setPrefs(next);
    savePrefs(next);
  };
  const setLimit = (limit: number) => {
    const next = { ...prefs, limit };
    setPrefs(next);
    savePrefs(next);
    setView((v) => ({ ...v, limit, offset: 0 }));
  };

  const results = search.results;
  const chips = filterChips(view, results?.facets);
  const filtered = chips.length > 0;
  // Usenet has no seeders: for a search without a torrent indexer the column could only hold dashes.
  const noTorrents = search.status?.indexers.some((i) => i.protocol === "torrent") === false;
  const unavailable = noTorrents ? PEERS_COLUMN : NO_COLUMNS;

  // Pictures of the releases (spec §8.8), and the releases chosen for them. Row ids belong to one
  // search: a new search starts with none chosen.
  const pictures = useReleaseImages(results?.releases ?? []);
  const [choice, setChoice] = useState<{ search: string | null; rows: Map<number, Ask> }>({
    search: null,
    rows: new Map(),
  });
  const chosenRows = choice.search === search.id ? choice.rows : NONE_CHOSEN;
  const choose = (rows: Map<number, Ask>) => setChoice({ search: search.id, rows });
  const choosable = (results?.releases ?? []).flatMap((r) => {
    const ask = askOf(r);
    return ask ? [{ id: r.id, ask }] : [];
  });

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Manual search"
        actions={<OwnNzbButton />}
      />
      <form className={s.form} role="search" aria-label="Manual search" onSubmit={submit}>
        <div className={s.queryRow}>
          <label className={s.query}>
            <span className="visually-hidden">Search for</span>
            <SearchIcon className={s.queryIcon} />
            <input
              className={ui.input}
              type="search"
              name="q"
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              enterKeyHint="search"
              placeholder="Search your indexers"
              maxLength={TEXT_MAX}
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
          </label>
          <Button type="submit" variant="primary" className={s.go} busy={search.starting}>
            {!search.starting && <SearchIcon className={s.goIcon} />}
            <span className={s.goText}>{text ? "Search" : "Show newest"}</span>
          </Button>
        </div>
        <div className={ui.toolbar}>
          {/* What a search engine has under its box: one press, every choice in view. */}
          <fieldset className={s.kinds}>
            <legend className="visually-hidden">Search as</legend>
            {KINDS.map((k) => (
              <label key={k.value} className={s.kind}>
                <input
                  type="radio"
                  name="kind"
                  className="visually-hidden"
                  checked={kind === k.value}
                  onChange={() => setKind(k.value)}
                />
                <span>{k.label}</span>
              </label>
            ))}
          </fieldset>
          <CheckMenu
            label={picked.length ? "Indexers" : "All indexers"}
            options={enabled.map((ix) => String(ix.id))}
            labels={names}
            value={picked}
            onChange={setChosen}
          />
          <CheckMenu
            label={categories.length ? "Categories" : "All categories"}
            options={Object.keys(CATEGORIES)}
            labels={CATEGORIES}
            value={categories}
            onChange={setCategories}
          />
          <label className={cx(ui.check, s.cached)}>
            <input
              type="checkbox"
              checked={cacheOnly}
              onChange={(e) => setCacheOnly(e.target.checked)}
            />
            <span>Only cached answers</span>
          </label>
          {tv && (
            <div className={s.episode}>
              <label className={ui.inline}>
                <span>Season</span>
                <input
                  className={`${ui.input} ${s.short}`}
                  inputMode="numeric"
                  pattern="[0-9]*"
                  maxLength={4}
                  value={season}
                  onChange={(e) => setSeason(e.target.value.replace(/\D/g, ""))}
                />
              </label>
              <label className={ui.inline}>
                <span>Episode{season === "" && " (season first)"}</span>
                <input
                  className={`${ui.input} ${s.short}`}
                  inputMode="numeric"
                  pattern="[0-9]*"
                  maxLength={4}
                  disabled={season === ""}
                  value={ep}
                  onChange={(e) => setEp(e.target.value.replace(/\D/g, ""))}
                />
              </label>
            </div>
          )}
        </div>
        <details className={s.tips}>
          <summary>Search tips</summary>
          <ul>
            <li>
              Every enabled indexer is asked at once, whatever instance, tag or category it is
              linked with. Nothing is sent to Radarr or Sonarr.
            </li>
            <li>
              Search by id as Movies or TV: <code>{"{ImdbId:tt0133093}"}</code>,{" "}
              <code>{"{TvdbId:81189}"}</code> or <code>{"{TmdbId:603}"}</code>.
            </li>
            <li>Leave the box empty to list the newest releases.</li>
            <li>
              Everything each indexer has is collected, so a big search makes several requests per
              indexer. They count against its limits and show in the request log.
            </li>
            <li>
              Only cached answers searches what the indexers answered before, without asking them.
            </li>
          </ul>
        </details>
      </form>

      {/* Without this the picker is just empty, and a search looks like it asks every indexer. */}
      {indexers.isError && !indexers.data && (
        <ErrorState stale error={indexers.error} onRetry={() => void indexers.refetch()} />
      )}
      {indexers.data && enabled.length === 0 && (
        <Card>
          <EmptyState title="No enabled indexers">
            Add an indexer, or enable one, on the indexer list to search it here.
          </EmptyState>
        </Card>
      )}
      {search.startError && <ErrorText error={search.startError} />}
      {search.stopError && <ErrorText error={search.stopError} />}
      {search.status?.state === "cancelled" && (
        <p role="status" className={s.notice}>
          The search was stopped. The table shows what it had found; search again for the rest.
        </p>
      )}
      {search.status && (
        <ProgressStrip status={search.status} onStop={search.stop} stopping={search.stopping} />
      )}
      {search.id && (
        <section className={s.workspace} aria-label="Results">
          <div className={s.main} ref={resultsTop}>
            <div className={cx(ui.toolbar, s.tools)} role="toolbar" aria-label="Narrow the results">
              <FilterToggle
                controls={filtersId}
                open={filtersOpen}
                count={activeCount(view.filters)}
                onToggle={() => setFiltersOpen((o) => !o)}
              />
              <SearchBox
                id="search-filter"
                className={s.refine}
                label="Search the results"
                placeholder={'Words in any order, -unwanted, "exact phrase"'}
                value={view.text}
                onChange={(text) =>
                  setView((v) => ({ ...v, text: text.slice(0, TEXT_MAX), offset: 0 }))
                }
              />
              <SortMenu sort={view.sort} dir={view.dir} onSort={pickSort} onDir={setDir} />
              <ColumnsMenu columns={prefs.columns} hidden={unavailable} onChange={setColumns} />
            </div>
            <FilterPanel
              id={filtersId}
              view={view}
              facets={results?.facets}
              open={filtersOpen}
              noSeeders={noTorrents}
              shown={results?.matched}
              onClose={() => {
                setFiltersOpen(false);
                resultsTop.current?.scrollIntoView?.({ block: "start" });
              }}
              onChange={setView}
            />
            {filtered && (
              <ul className={s.chips} aria-label="Active filters">
                {chips.map((c) => (
                  <li key={c.id}>
                    <button
                      type="button"
                      className={s.filterChip}
                      aria-label={`Remove filter ${c.label}`}
                      onClick={() => setView((v) => c.remove(v))}
                    >
                      {c.label} <span aria-hidden="true">×</span>
                    </button>
                  </li>
                ))}
                <li>
                  <Button size="sm" variant="ghost" onClick={() => setView((v) => cleared(v))}>
                    Clear all
                  </Button>
                </li>
              </ul>
            )}
            {search.error ? (
              <ErrorText error={search.error} />
            ) : results === undefined ? (
              <Skeletons
                className={s.results}
                label={search.status?.cache_only ? "Reading the cache…" : "Asking the indexers…"}
              >
                <Skeleton height="2rem" />
                <Skeleton height="12rem" />
              </Skeletons>
            ) : results.total === 0 ? (
              <Card>
                {search.running ? (
                  <EmptyState title="Waiting for the first results">
                    {search.status?.cache_only
                      ? "The cached answers are being read."
                      : "The indexers are being asked."}{" "}
                    Releases show up here as they arrive.
                  </EmptyState>
                ) : search.status?.cache_only ? (
                  <EmptyState title="Nothing found in the cache">
                    No cached answer has a release for this search. Untick Only cached answers to
                    ask the indexers.
                  </EmptyState>
                ) : (
                  <EmptyState title="Nothing found">
                    No indexer had a release for this search. Try fewer words or another kind.
                  </EmptyState>
                )}
              </Card>
            ) : results.matched === 0 ? (
              <Card>
                <NoMatches onClear={() => setView((v) => cleared(v))}>
                  {results.total === 1
                    ? "The one release"
                    : `All ${formatCount(results.total)} releases`}{" "}
                  of this search are filtered out.
                </NoMatches>
              </Card>
            ) : (
              <>
                <Pager
                  offset={view.offset}
                  limit={view.limit}
                  shown={results.releases.length}
                  matched={results.matched}
                  total={results.total}
                  onOffset={(offset) => setView((v) => ({ ...v, offset }))}
                  onLimit={setLimit}
                />
                <ChooseBar
                  page={choosable}
                  chosen={chosenRows}
                  onChange={choose}
                  pictures={pictures}
                />
                <ResultsTable
                  releases={results.releases}
                  columns={prefs.columns.filter((c) => !unavailable.includes(c))}
                  sort={view.sort}
                  dir={view.dir}
                  onSort={sortBy}
                  busy={search.refreshing}
                  searchId={search.id}
                  pictures={pictures}
                  chosen={chosenRows}
                  onChoose={(r, on) => {
                    const ask = askOf(r);
                    const next = new Map(chosenRows);
                    if (on && ask) next.set(r.id, ask);
                    else next.delete(r.id);
                    choose(next);
                  }}
                />
                <Pager
                  offset={view.offset}
                  limit={view.limit}
                  shown={results.releases.length}
                  matched={results.matched}
                  total={results.total}
                  onOffset={turnPage}
                  onLimit={setLimit}
                  compact
                />
              </>
            )}
          </div>
        </section>
      )}
    </>
  );
}
