import { PhoneFold } from "../../components/PhoneFold";
import { RelatedPages } from "../../components/RelatedPages";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { LoadMore } from "../../components/LoadMore";
import { InstanceSelect } from "../../components/InstanceSelect";
import { useMemo } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  Card,
  Chip,
  EmptyState,
  NoMatches,
  ErrorState,
  PageHeader,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  cx,
  ui,
  type Tone,
} from "../../components/ui";
import { SearchBox } from "../../components/SearchBox";
import { formatCount, formatDateTime, formatMs } from "../../lib/format";
import { INDEXER_ERROR, ORIGIN_TEXT, useIndexers } from "./queries";
import s from "./Requests.module.css";

export type LoggedRequest = Schemas["RequestOut"];

export const PAGE = 100;
/** The log has no live event: the newest requests are asked for this often. */
const POLL_MS = 30_000;

const KINDS = [
  { value: "search", label: "Searches" },
  { value: "rss", label: "RSS polls" },
  { value: "grab", label: "Downloads" },
  { value: "caps", label: "Capabilities" },
] as const;

const ORIGINS = Object.entries(ORIGIN_TEXT).map(([value, label]) => ({ value, label }));

const SOURCES = [
  { value: "arr", label: "Radarr and Sonarr" },
  { value: "prefetch", label: "predatarr's RSS prefetch" },
  { value: "manual", label: "Manual search" },
  { value: "client", label: "Client keys" },
] as const;

const KIND_LABEL: Record<string, string> = {
  search: "Search",
  rss: "RSS poll",
  grab: "Download",
  caps: "Capabilities",
};

const ORIGIN_CHIP: Record<string, [Tone, string]> = {
  hit: ["ok", "✓"],
  miss: ["info", "↓"],
  coalesced: ["info", "⇄"],
  stale: ["warn", "!"],
  error: ["danger", "✕"],
};

/** Why a request failed, for the codes the log adds to the indexer's own (INDEXER_ERROR). */
const REQUEST_ERROR: Record<string, string> = {
  indexer_backing_off: "The indexer was backing off after earlier failures.",
  indexer_disabled: "The indexer is switched off or refused the API key.",
  grab_limit_reached: "The day's download limit was spent.",
  link_expired: "The *arr came back to this download link after it had expired.",
  release_incomplete:
    "The release is incomplete on your Usenet providers, so the *arr was told it is gone.",
  grab_other_film: "The release is another film, so the *arr was told it is gone.",
  grab_not_an_upgrade: "The release cannot improve its item, so the *arr was told it is gone.",
  grab_audio_missing:
    "Its audio tracks lack the wanted language, so the *arr was told the release is gone.",
  not_supported: "The indexer does not offer this kind of search.",
  internal_error: "predatarr could not ask the indexer.",
};

export function errorText(code: string | null | undefined): string | null {
  if (!code) return null;
  return REQUEST_ERROR[code] ?? INDEXER_ERROR[code] ?? code;
}

const MODE_LABEL: Record<string, string> = {
  search: "Text search",
  tvsearch: "TV search",
  movie: "Movie search",
  caps: "Capabilities",
};

const PARAM_LABEL: Record<string, string> = {
  q: "text",
  cat: "categories",
  season: "season",
  ep: "episode",
  imdbid: "IMDb",
  tmdbid: "TMDB",
  tvdbid: "TVDB",
  tvmazeid: "TVmaze",
  rid: "TVRage",
  year: "year",
  genre: "genre",
  offset: "from",
  limit: "up to",
  maxage: "max age (days)",
};

/** Where a parameter starts: the log holds a search's words as they came, ampersands and all. */
const NEXT_PARAM = new RegExp(`&(?=(?:t|extended|${Object.keys(PARAM_LABEL).join("|")})=)`);

/**
 * "Movie search · IMDb 0133093 · categories 2000, 2040": the canonical request the log holds
 * (`t=movie&cat=2000,2040&imdbid=0133093`), in words.
 */
export function describeQuery(query: string | null | undefined): string {
  if (!query) return "";
  const parts: string[] = [];
  let mode = "";
  for (const pair of query.split(NEXT_PARAM)) {
    const eq = pair.indexOf("=");
    const k = eq < 0 ? pair : pair.slice(0, eq);
    const v = eq < 0 ? "" : pair.slice(eq + 1);
    if (k === "t") mode = MODE_LABEL[v] ?? v;
    else if (k === "extended") continue;
    else if (k === "q") parts.push(`“${v}”`);
    else if (k === "cat") parts.push(`categories ${v.split(",").join(", ")}`);
    else parts.push(`${PARAM_LABEL[k] ?? k} ${v}`);
  }
  return [mode, ...parts].filter(Boolean).join(" · ");
}

export interface RequestFilters {
  indexer: number | null;
  instance: number | null;
  kind: string;
  origin: string;
  source: string;
  /** Text in a release title: only answers that brought such a release. */
  release: string;
}

const NONE: RequestFilters = {
  indexer: null,
  instance: null,
  kind: "",
  origin: "",
  source: "",
  release: "",
};

/** The API's limit for `release`. */
const RELEASE_MAX = 200;

const id = (v: string | null) => {
  const n = Number(v);
  return Number.isSafeInteger(n) && n > 0 ? n : null;
};
const oneOf = (v: string | null, opts: readonly { value: string }[]) =>
  opts.some((o) => o.value === v) ? (v as string) : "";

export function parseRequests(sp: URLSearchParams): RequestFilters {
  return {
    indexer: id(sp.get("indexer")),
    instance: id(sp.get("instance")),
    kind: oneOf(sp.get("kind"), KINDS),
    origin: oneOf(sp.get("origin"), ORIGINS),
    source: oneOf(sp.get("source"), SOURCES),
    // The server refuses a control character, and its 400 would hide the whole log.
    release: (sp.get("release") ?? "")
      .replace(/\p{Cc}/gu, "")
      .trim()
      .slice(0, RELEASE_MAX),
  };
}

export function writeRequests(f: RequestFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  for (const k of ["indexer", "instance", "kind", "origin", "source", "release"] as const) {
    const v = f[k];
    if (v === null || v === "") sp.delete(k);
    else sp.set(k, String(v));
  }
  return sp;
}

function RequestRow({ r }: { r: LoggedRequest }) {
  const [tone, icon] = ORIGIN_CHIP[r.origin] ?? ["neutral", "?"];
  const origin = ORIGINS.find((o) => o.value === r.origin)?.label ?? r.origin;
  const error = errorText(r.error);
  return (
    <li className={s.row}>
      <div className={s.head}>
        <Chip tone={tone} icon={icon}>
          {origin}
        </Chip>
        <strong>{KIND_LABEL[r.kind] ?? r.kind}</strong>
        <span className={ui.hint}>
          {r.instance_id !== null ? (
            <Link to={`/instances/${r.instance_id}`}>{r.instance_name ?? "An instance"}</Link>
          ) : r.source === "manual" ? (
            "Manual search"
          ) : r.source === "client" ? (
            `Client ${r.client ?? "key"}`
          ) : (
            "RSS prefetch"
          )}{" "}
          → {r.indexer_name}
        </span>
        <span className={s.when} title={formatDateTime(r.at)}>
          <RelTime at={r.at} />
        </span>
      </div>
      <div className={s.what}>
        {r.source === "manual" ? "Search text not logged" : (r.title ?? describeQuery(r.query))}
      </div>
      <dl className={s.facts}>
        <div>
          <dt>Answered in</dt>
          <dd>{formatMs(r.ms)}</dd>
        </div>
        {r.kind !== "grab" && r.kind !== "caps" && (
          <div>
            <dt>Releases</dt>
            <dd>{formatCount(r.releases)}</dd>
          </div>
        )}
        {r.filtered > 0 && (
          <div>
            <dt>Filtered out</dt>
            <dd>{formatCount(r.filtered)}</dd>
          </div>
        )}
        {r.extras > 0 && (
          <div>
            <dt>Title searches</dt>
            <dd>{formatCount(r.extras)}</dd>
          </div>
        )}
        {error && (
          <div className={s.error}>
            <dt>Why</dt>
            <dd>{error}</dd>
          </div>
        )}
      </dl>
      {r.arr_request_id !== null && r.arr_request_id !== undefined && (
        <Link className={s.detail} to={`/indexers/requests/arr/${r.arr_request_id}`}>
          What {r.instance_name ?? "the instance"} got, release by release
        </Link>
      )}
    </li>
  );
}

/** The request log (docs/specs/indexer-proxy.md §8.5): every query, download and RSS prefetch. */
export function RequestsPage() {
  const [params, setParams] = useSearchParams();
  const filters = useMemo(() => parseRequests(params), [params]);
  // Each Back undoes one filter; typing does not leave an entry per settled word.
  const update = (f: RequestFilters) =>
    setParams((p) => writeRequests(f, p), { replace: f.release !== filters.release });
  const filtered = JSON.stringify(filters) !== JSON.stringify(NONE);
  const indexers = useIndexers();
  const query = useMemo(
    () => ({
      ...(filters.indexer !== null && { indexer: filters.indexer }),
      ...(filters.instance !== null && { instance: filters.instance }),
      ...(filters.kind && { kind: filters.kind }),
      ...(filters.origin && { origin: filters.origin }),
      ...(filters.source && { source: filters.source }),
      ...(filters.release && { release: filters.release }),
    }),
    [filters],
  );
  const log = useInfiniteQuery({
    queryKey: ["indexer-requests", query],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/indexers/requests", {
          params: { query: { ...query, limit: PAGE, ...(pageParam ? { before: pageParam } : {}) } },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => last.next_before ?? undefined,
    placeholderData: keepPreviousData,
    // A poll refetches every loaded page in turn: up to 30 requests and 3,000 rows each time.
    // Once more pages are loaded the reader is looking back, and the list holds still. So does a
    // release search: it reads every release in the log, which a person can wait for once.
    refetchInterval: (q) =>
      (q.state.data?.pages.length ?? 0) > 1 || filters.release ? false : POLL_MS,
  });
  const rows = log.data?.pages.flatMap((p) => p.requests) ?? [];

  const select = (
    label: string,
    value: string,
    all: string,
    options: readonly { value: string; label: string }[],
    set: (v: string) => void,
  ) => (
    <label className={ui.inline}>
      <span>{label}</span>
      <Select value={value} onChange={(e) => set(e.target.value)}>
        <option value="">{all}</option>
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </Select>
    </label>
  );
  const named = (list: { id: number; name: string }[] | undefined) =>
    (list ?? []).map((x) => ({ value: String(x.id), label: x.name }));

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Request log"
        description="Every request that reached an indexer through predatarr, from Radarr and Sonarr, other tools with a client key, the RSS prefetch and manual search, newest first: where the answer came from and how long it took. Open a request to see each release it brought and what predatarr did with it."
      />
      <RelatedPages current="/indexers/requests" />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox
          id="request-release"
          label="Release title"
          placeholder="Release title contains…"
          value={filters.release}
          onChange={(release) =>
            update({ ...filters, release: release.trim().slice(0, RELEASE_MAX) })
          }
        />
        {filtered && (
          <Button size="sm" variant="ghost" onClick={() => update(NONE)}>
            Clear filters
          </Button>
        )}
        <PhoneFold
          active={
            [
              filters.indexer,
              filters.instance,
              filters.kind,
              filters.origin,
              filters.source,
            ].filter((v) => v !== null && v !== "").length
          }
        >
          <div className={cx(ui.filterGrid, ui.filterGridLabelled)}>
            {select(
              "Indexer",
              filters.indexer === null ? "" : String(filters.indexer),
              "All indexers",
              named(indexers.data),
              (v) => update({ ...filters, indexer: id(v) }),
            )}
            <label className={ui.inline}>
              <span>Instance</span>
              <InstanceSelect
                value={filters.instance}
                onChange={(instance) => update({ ...filters, instance })}
              />
            </label>
            {select("Kind", filters.kind, "All kinds", KINDS, (kind) =>
              update({ ...filters, kind }),
            )}
            {select("Answer", filters.origin, "All answers", ORIGINS, (origin) =>
              update({ ...filters, origin }),
            )}
            {select("Asked by", filters.source, "Anyone", SOURCES, (source) =>
              update({ ...filters, source }),
            )}
          </div>
        </PhoneFold>
      </div>

      {log.isPending && (
        <Skeletons className={s.list} label="Loading requests…">
          <Skeleton height="4.5rem" />
          <Skeleton height="4.5rem" />
        </Skeletons>
      )}
      {log.isError && !log.data && (
        <ErrorState
          title="Could not load the request log"
          error={log.error}
          onRetry={() => void log.refetch()}
        />
      )}
      {log.data && rows.length === 0 && (
        <Card>
          {filtered ? (
            <NoMatches onClear={() => update(NONE)}>
              Clear the filters to see every request.
            </NoMatches>
          ) : (
            <EmptyState title="No requests yet">
              Requests appear here once an instance searches through predatarr. Index sync adds
              predatarr's entries to your instances.
            </EmptyState>
          )}
        </Card>
      )}
      {rows.length > 0 && (
        <ol className={ui.rows} aria-label="Requests">
          {rows.map((r) => (
            <RequestRow key={r.id} r={r} />
          ))}
        </ol>
      )}
      <LoadMore query={log} />
    </>
  );
}
