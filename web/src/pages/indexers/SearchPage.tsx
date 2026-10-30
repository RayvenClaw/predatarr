import { useMutation } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useNavigate } from "react-router";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import { CheckMenu } from "../../components/CheckMenu";
import {
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorText,
  PageHeader,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  ui,
  type Tone,
} from "../../components/ui";
import { SearchBox } from "../../components/SearchBox";
import { formatBytes, formatCount, formatMs, plural } from "../../lib/format";
import { errorText } from "./RequestsPage";
import { useIndexers } from "./queries";
import { loadSaved, saveSaved } from "./savedSearch";
import s from "./Search.module.css";

export type SearchIn = Schemas["SearchIn"];
export type SearchOut = Schemas["SearchOut"];
export type FoundRelease = Schemas["SearchRelease"];

/** Rows shown at first and added by "Show more": up to 100 per indexer can come back. */
export const ROWS = 200;
const Q_MAX = 256;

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

const SORTS = [
  { value: "new", label: "Newest first" },
  { value: "seeders", label: "Most seeders" },
  { value: "size", label: "Largest first" },
  { value: "title", label: "Title" },
] as const;
type Sort = (typeof SORTS)[number]["value"];

/** Why an indexer gave nothing, beyond the request log's codes. */
const SEARCH_ERROR: Record<string, string> = {
  not_supported: "Cannot search this way",
  timeout: "Did not answer in time",
};

export function indexerError(code: string): string {
  return SEARCH_ERROR[code] ?? errorText(code) ?? code;
}

/** Releases matching `filter` (every word, in any order, ignoring case), sorted by `sort`. */
export function arrange(releases: FoundRelease[], filter: string, sort: Sort): FoundRelease[] {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  const kept = words.length
    ? releases.filter((r) => {
        const t = r.title.toLowerCase();
        return words.every((w) => t.includes(w));
      })
    : releases;
  const by: Record<Sort, (a: FoundRelease, b: FoundRelease) => number> = {
    new: (a, b) => (b.published ?? 0) - (a.published ?? 0),
    seeders: (a, b) => (b.seeders ?? -1) - (a.seeders ?? -1),
    size: (a, b) => b.size - a.size,
    title: (a, b) => a.title.localeCompare(b.title),
  };
  return [...kept].sort(by[sort]);
}

function IndexerChips({ result }: { result: SearchOut }) {
  return (
    <ul className={s.indexers} aria-label="Indexers asked">
      {result.indexers.map((ix) => {
        const tone: Tone = ix.error
          ? ix.error === "not_supported"
            ? "neutral"
            : "danger"
          : ix.releases > 0
            ? "ok"
            : "outline";
        return (
          <li key={ix.id}>
            <Chip tone={tone}>
              {ix.name}: {ix.error ? indexerError(ix.error) : plural(ix.releases, "release")}
            </Chip>
            <span className={ui.hint}> {ix.origin === "hit" ? "cached" : formatMs(ix.ms)}</span>
          </li>
        );
      })}
    </ul>
  );
}

function ReleaseRow({ r, indexer, usenet }: { r: FoundRelease; indexer: string; usenet: boolean }) {
  const navigate = useNavigate();
  // The release token is the last part of its download link.
  const token = r.download?.split("/").pop();
  const play = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/stream", { body: { indexer: r.indexer_id, token: token ?? "" } })),
    onSuccess: (stream) => void navigate(`/watch/${encodeURIComponent(stream.id)}`),
  });
  return (
    <tr>
      <th scope="row" className={s.title}>
        {r.info_url ? (
          <a href={r.info_url} target="_blank" rel="noopener noreferrer nofollow">
            {r.title}
          </a>
        ) : (
          r.title
        )}
      </th>
      <td>{indexer}</td>
      <td className={s.num}>{formatBytes(r.size)}</td>
      <td>
        <RelTime at={r.published} empty="–" />
      </td>
      <td className={s.num}>
        {r.seeders === null || r.seeders === undefined
          ? "–"
          : `${formatCount(r.seeders)}${r.peers !== null && r.peers !== undefined ? ` / ${formatCount(r.peers)}` : ""}`}
      </td>
      <td className={s.get}>
        {usenet && token && (
          <>
            <Button
              size="sm"
              busy={play.isPending}
              onClick={() => play.mutate()}
              aria-label={`Play ${r.title}`}
            >
              Play
            </Button>{" "}
            {play.error && <ErrorText error={play.error} />}
          </>
        )}
        {r.download && (
          <a href={`${baseUrl()}${r.download}`} download aria-label={`Download ${r.title}`}>
            Download
          </a>
        )}
        {r.magnet_url && (
          <a href={r.magnet_url} aria-label={`Magnet link for ${r.title}`}>
            Magnet
          </a>
        )}
      </td>
    </tr>
  );
}

/**
 * A manual search of every enabled indexer at once (`POST /api/v1/search`). Nothing goes to
 * Radarr or Sonarr; the links and tags of the indexer sync do not apply here.
 */
export function SearchPage() {
  const indexers = useIndexers();
  // The page as it was left (a stream opened, another page visited): see savedSearch.ts.
  const [saved] = useState(loadSaved);
  const [q, setQ] = useState(saved?.q ?? "");
  const [kind, setKind] = useState<SearchIn["kind"]>(saved?.kind ?? "search");
  const [season, setSeason] = useState(saved?.season ?? "");
  const [ep, setEp] = useState(saved?.ep ?? "");
  const [chosen, setChosen] = useState<string[]>(saved?.chosen ?? []);
  const [categories, setCategories] = useState<string[]>(saved?.categories ?? []);
  const [filter, setFilter] = useState(saved?.filter ?? "");
  const [sort, setSort] = useState<Sort>(
    SORTS.find((o) => o.value === saved?.sort)?.value ?? "new",
  );
  const [shown, setShown] = useState(saved?.shown ?? ROWS);
  const [lastRequest, setLastRequest] = useState<SearchIn | null>(saved?.request ?? null);
  // True while the remembered search is being run again: its answer keeps the filter and the rows.
  const restoring = useRef(false);
  const restarted = useRef(false);

  const search = useMutation({
    mutationFn: (body: SearchIn) => unwrap(api.POST("/api/v1/search", { body })),
    onSuccess: () => {
      if (restoring.current) {
        restoring.current = false;
        return;
      }
      setFilter("");
      setShown(ROWS);
    },
    onError: () => {
      restoring.current = false;
    },
  });
  const { mutate: runSearch } = search;

  // Back on the page: run the last search again. The server answers it from its cache, and the
  // answer carries fresh release links (the old ones expire).
  useEffect(() => {
    if (!saved?.request || restarted.current) return;
    restarted.current = true;
    restoring.current = true;
    runSearch(saved.request);
  }, [saved, runSearch]);

  useEffect(() => {
    saveSaved({
      q,
      kind,
      season,
      ep,
      chosen,
      categories,
      filter,
      sort,
      shown,
      request: lastRequest,
    });
  }, [q, kind, season, ep, chosen, categories, filter, sort, shown, lastRequest]);

  const enabled = (indexers.data ?? []).filter((ix) => ix.enabled);
  const names = Object.fromEntries((indexers.data ?? []).map((ix) => [String(ix.id), ix.name]));
  const tv = kind === "tv";
  const text = q.trim();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!text || search.isPending) return;
    const body: SearchIn = {
      q: text.slice(0, Q_MAX),
      kind,
      categories: categories.map(Number),
      indexers: chosen.map(Number),
      ...(tv && season !== "" && { season: Number(season) }),
      ...(tv && season !== "" && ep !== "" && { ep: Number(ep) }),
    };
    search.mutate(body, { onSuccess: () => setLastRequest(body) });
  };

  const result = search.data;
  const rows = result ? arrange(result.releases, filter, sort) : [];
  const resultNames = Object.fromEntries((result?.indexers ?? []).map((ix) => [ix.id, ix.name]));
  const usenetIds = new Set(
    (result?.indexers ?? []).filter((ix) => ix.protocol === "usenet").map((ix) => ix.id),
  );

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Manual search"
        description="Search all your enabled indexers at once, whatever instance, tag or category they are linked with. Nothing is sent to Radarr or Sonarr: download the release file yourself. Searches count against each indexer's limits and show in the request log."
      />
      <Card>
        <form className={s.form} role="search" aria-label="Manual search" onSubmit={submit}>
          <label className={s.query}>
            <span className="visually-hidden">Search for</span>
            <input
              className={ui.input}
              type="search"
              name="q"
              placeholder="Title, release name, anything…"
              maxLength={Q_MAX}
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
          </label>
          <div className={ui.toolbar}>
            <label className={ui.inline}>
              <span>Kind</span>
              <Select value={kind} onChange={(e) => setKind(e.target.value as SearchIn["kind"])}>
                {KINDS.map((k) => (
                  <option key={k.value} value={k.value}>
                    {k.label}
                  </option>
                ))}
              </Select>
            </label>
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
                  <span>Episode</span>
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
              label={chosen.length ? "Indexers" : "All indexers"}
              options={enabled.map((ix) => String(ix.id))}
              labels={names}
              value={chosen}
              onChange={setChosen}
            />
            <CheckMenu
              label={categories.length ? "Categories" : "All categories"}
              options={Object.keys(CATEGORIES)}
              labels={CATEGORIES}
              value={categories}
              onChange={setCategories}
            />
            <div className={ui.toolbarEnd}>
              <Button type="submit" variant="primary" busy={search.isPending} disabled={!text}>
                Search
              </Button>
            </div>
          </div>
        </form>
      </Card>

      {indexers.data && enabled.length === 0 && (
        <Card>
          <EmptyState title="No enabled indexers">
            Add an indexer, or enable one, on the indexer list to search it here.
          </EmptyState>
        </Card>
      )}
      {search.isError && <ErrorText error={search.error} />}
      {search.isPending && (
        <Skeletons className={s.results} label="Asking the indexers…">
          <Skeleton height="2rem" />
          <Skeleton height="12rem" />
        </Skeletons>
      )}
      {result && !search.isPending && (
        <section className={s.results} aria-label="Results">
          <IndexerChips result={result} />
          {result.releases.length === 0 ? (
            <Card>
              <EmptyState title="Nothing found">
                No indexer had a release for this search. Try fewer words or another kind.
              </EmptyState>
            </Card>
          ) : (
            <>
              <div className={ui.toolbar} role="toolbar" aria-label="Narrow the results">
                <SearchBox
                  id="search-filter"
                  label="Filter results"
                  placeholder="Title contains…"
                  value={filter}
                  onChange={(v) => {
                    setFilter(v.slice(0, Q_MAX));
                    setShown(ROWS);
                  }}
                />
                <label className={ui.inline}>
                  <span>Sort</span>
                  <Select value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
                    {SORTS.map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.label}
                      </option>
                    ))}
                  </Select>
                </label>
                <span className={ui.hint} aria-live="polite">
                  {rows.length === result.releases.length
                    ? plural(rows.length, "release")
                    : `${formatCount(rows.length)} of ${formatCount(result.releases.length)} releases`}
                </span>
              </div>
              <div className={ui.tableWrap}>
                <table className={ui.table}>
                  <thead>
                    <tr>
                      <th scope="col">Release</th>
                      <th scope="col">Indexer</th>
                      <th scope="col">Size</th>
                      <th scope="col">Age</th>
                      <th scope="col">Seeders / peers</th>
                      <th scope="col">
                        <span className="visually-hidden">Get</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.slice(0, shown).map((r) => (
                      <ReleaseRow
                        key={`${r.indexer_id}:${r.download ?? `${r.title}:${r.size}`}`}
                        r={r}
                        indexer={resultNames[r.indexer_id] ?? names[String(r.indexer_id)] ?? "?"}
                        usenet={usenetIds.has(r.indexer_id)}
                      />
                    ))}
                  </tbody>
                </table>
              </div>
              {rows.length > shown && (
                <div className={s.more}>
                  <Button onClick={() => setShown((n) => n + ROWS)}>Show more</Button>
                </div>
              )}
            </>
          )}
        </section>
      )}
    </>
  );
}
