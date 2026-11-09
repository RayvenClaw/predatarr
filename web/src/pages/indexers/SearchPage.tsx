import { useEffect, useEffectEvent, useRef, useState, type FormEvent } from "react";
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
  ui,
} from "../../components/ui";
import { formatCount } from "../../lib/format";
import { FilterPanel } from "./FilterPanel";
import { Pager } from "./Pager";
import { ProgressStrip } from "./ProgressStrip";
import { ResultsTable } from "./ResultsTable";
import { useIndexers } from "./queries";
import { DEFAULT_COLUMNS, COLUMNS, FIXED, type Column } from "./searchColumns";
import {
  DEFAULT_VIEW,
  TEXT_MAX,
  cleared,
  filterChips,
  type SearchIn,
  type View,
} from "./searchModel";
import { loadPrefs, loadSaved, savePrefs, saveSaved, viewOf, type Prefs } from "./savedSearch";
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

const HIDEABLE = COLUMNS.filter((c) => !(FIXED as readonly string[]).includes(c.key));
// A Usenet release has no seeders and no ratio rules: those columns could only hold dashes.
const PEERS_COLUMN = ["peers", "flags"];
const NO_COLUMNS: string[] = [];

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
  const [saved] = useState(loadSaved);
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  const [q, setQ] = useState(saved?.q ?? "");
  const [kind, setKind] = useState<SearchIn["kind"]>(saved?.kind ?? "search");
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

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Manual search"
        description="Search all your enabled indexers at once, whatever instance, tag or category they are linked with. Write {ImdbId:tt0133093}, {TvdbId:81189} or {TmdbId:603} in the box to search a movie or series by id (as Movies or TV); leave the box empty to list the newest releases. Every release each indexer has for the search is collected, so a big search makes several requests per indexer. Nothing is sent to Radarr or Sonarr. Searches count against each indexer's limits and show in the request log; tick Only cached answers to search what the indexers answered before instead, without asking them."
        actions={<OwnNzbButton />}
      />
      <Card>
        <form className={s.form} role="search" aria-label="Manual search" onSubmit={submit}>
          <div className={s.queryRow}>
            <label className={s.query}>
              <span className="visually-hidden">Search for</span>
              <input
                className={ui.input}
                type="search"
                name="q"
                autoComplete="off"
                placeholder="Title, release name, or {ImdbId:tt0133093}"
                maxLength={TEXT_MAX}
                value={q}
                onChange={(e) => setQ(e.target.value)}
              />
            </label>
            <Button type="submit" variant="primary" busy={search.starting}>
              {text ? "Search" : "Show newest"}
            </Button>
          </div>
          <div className={ui.toolbar}>
            {/* A menu like the indexer and category ones beside it, not a native select with its
                own size, font and arrow on every platform. */}
            <Menu
              button={{
                size: "sm",
                className: kind !== "search" ? ui.activeFilter : undefined,
                children: (
                  <>
                    Search as: {KINDS.find((k) => k.value === kind)?.label}
                    <span aria-hidden="true">▾</span>
                  </>
                ),
              }}
            >
              {KINDS.map((k) => (
                <MenuItem
                  key={k.value}
                  type="radio"
                  checked={kind === k.value}
                  onSelect={() => setKind(k.value)}
                >
                  {k.label}
                </MenuItem>
              ))}
            </Menu>
            {tv && (
              <>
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
              </>
            )}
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
            <label className={ui.check}>
              <input
                type="checkbox"
                checked={cacheOnly}
                onChange={(e) => setCacheOnly(e.target.checked)}
              />
              <span>Only cached answers</span>
            </label>
          </div>
        </form>
      </Card>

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
          <FilterPanel
            view={view}
            facets={results?.facets}
            open={filtersOpen}
            noSeeders={noTorrents}
            onToggle={() => setFiltersOpen((o) => !o)}
            onChange={setView}
          />
          <div className={s.main}>
            <div className={ui.toolbar} role="toolbar" aria-label="Narrow the results">
              <SearchBox
                id="search-filter"
                label="Search the results"
                placeholder={'Title has… "exact phrase", -unwanted'}
                value={view.text}
                onChange={(text) =>
                  setView((v) => ({ ...v, text: text.slice(0, TEXT_MAX), offset: 0 }))
                }
              />
              <ColumnsMenu columns={prefs.columns} hidden={unavailable} onChange={setColumns} />
            </div>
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
                <ResultsTable
                  releases={results.releases}
                  columns={prefs.columns.filter((c) => !unavailable.includes(c))}
                  sort={view.sort}
                  dir={view.dir}
                  onSort={sortBy}
                  busy={search.refreshing}
                  searchId={search.id}
                />
                <Pager
                  offset={view.offset}
                  limit={view.limit}
                  shown={results.releases.length}
                  matched={results.matched}
                  total={results.total}
                  onOffset={(offset) => setView((v) => ({ ...v, offset }))}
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
