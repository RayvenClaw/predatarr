import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { InstanceSelect } from "../../components/InstanceSelect";
import { LoadMore } from "../../components/LoadMore";
import { Segmented } from "../../components/RangePicker";
import { SearchBox } from "../../components/SearchBox";
import {
  Card,
  Chip,
  EmptyState,
  ErrorState,
  Loading,
  NoMatches,
  PageHeader,
  RelTime,
  Select,
  Table,
  Tile,
  Tiles,
  ui,
  type Tone,
} from "../../components/ui";
import { useDebounced } from "../../lib/hooks";
import { formatCount, plural } from "../../lib/format";
import s from "./Downloads.module.css";

type Claim = Schemas["ClaimOut"];
type ClaimCount = Schemas["ClaimCount"];
type Lists = Pick<
  Schemas["ClaimSummary"],
  "markers" | "pairs" | "groups" | "indexers" | "parser_disagrees"
>;

const PAGE = 50;
const SEARCH_MAX = 200;
const RANGES = [
  { value: 7, label: "7 days" },
  { value: 30, label: "30 days" },
  { value: 90, label: "90 days" },
  { value: 365, label: "1 year" },
];

const VERDICTS: Record<string, { label: string; tone: Tone }> = {
  lower: { label: "File lower", tone: "danger" },
  higher: { label: "File higher", tone: "info" },
  differs: { label: "Differs", tone: "warn" },
  agrees: { label: "Agrees", tone: "ok" },
};

const LISTS: { value: keyof Lists; label: string; key: string }[] = [
  { value: "markers", label: "Name words", key: "Word" },
  { value: "pairs", label: "Qualities", key: "Claimed → file" },
  { value: "groups", label: "Groups", key: "Group" },
  { value: "indexers", label: "Indexers", key: "Indexer" },
  { value: "parser_disagrees", label: "Own reading", key: "predatarr → the *arr" },
];

function readFilters(p: URLSearchParams) {
  const instance = Number(p.get("instance"));
  const days = Number(p.get("days"));
  const verdict = p.get("verdict") ?? "";
  return {
    instance: Number.isSafeInteger(instance) && instance > 0 ? instance : null,
    days: RANGES.some((r) => r.value === days) ? days : 90,
    // Own keys only: `in` would also take "constructor" or "toString", which the server refuses.
    verdict: Object.hasOwn(VERDICTS, verdict) ? verdict : "",
    q: (p.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, SEARCH_MAX),
  };
}

function Summary({ instance, days }: { instance: number | null; days: number }) {
  const [list, setList] = useState<keyof Lists>("markers");
  const summary = useQuery({
    queryKey: ["quality-claims", "summary", instance, days],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/queue/quality-claims/summary", {
          params: { query: { days, ...(instance !== null ? { instance } : {}) } },
          signal,
        }),
      ),
    placeholderData: keepPreviousData,
  });
  const d = summary.data;
  const shown = LISTS.find((l) => l.value === list) ?? LISTS[0];
  const rows: ClaimCount[] = d?.[list] ?? [];
  return (
    <Card aria-label="Summary">
      <div className={s.claims}>
        {summary.isPending && <Loading />}
        {summary.isError && (
          <ErrorState
            stale={!!d}
            title="Could not load the summary"
            error={summary.error}
            onRetry={() => void summary.refetch()}
          />
        )}
        {d && (
          <>
            <Tiles label="Files by what their name claimed">
              <Tile
                label="Files compared"
                value={formatCount(d.files)}
                note={`${plural(d.total.downloads, "download")}.`}
              />
              <Tile
                label="File lower"
                value={formatCount(d.total.lower)}
                note="Below the resolution the name claimed."
              />
              <Tile
                label="Agrees"
                value={formatCount(d.total.agrees)}
                note="The name told the truth."
              />
              <Tile
                label="Other"
                value={formatCount(d.total.higher + d.total.differs)}
                note="Higher, or another quality at that resolution."
              />
            </Tiles>
            <label className={ui.inline}>
              <span>Group by</span>
              <Select value={list} onChange={(e) => setList(e.target.value as keyof Lists)}>
                {LISTS.map(({ value, label }) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </Select>
            </label>
            {rows.length === 0 ? (
              <EmptyState title="Nothing to count yet" />
            ) : (
              <div className={ui.tableWrap}>
                <Table aria-label={`Claims by ${shown?.label ?? ""}`}>
                  <thead>
                    <tr>
                      <th scope="col">{shown?.key}</th>
                      <th scope="col" className={ui.num}>
                        Files
                      </th>
                      <th scope="col" className={ui.num}>
                        Downloads
                      </th>
                      <th scope="col" className={ui.num}>
                        Lower
                      </th>
                      <th scope="col" className={ui.num}>
                        Agrees
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((r) => (
                      <tr key={r.key}>
                        <td>{r.key}</td>
                        <td className={ui.num}>{formatCount(r.files)}</td>
                        <td className={ui.num}>{formatCount(r.downloads)}</td>
                        <td className={ui.num}>{formatCount(r.lower)}</td>
                        <td className={ui.num}>{formatCount(r.agrees)}</td>
                      </tr>
                    ))}
                  </tbody>
                </Table>
              </div>
            )}
          </>
        )}
      </div>
    </Card>
  );
}

function Row({ c }: { c: Claim }) {
  const v = VERDICTS[c.verdict];
  return (
    <tr>
      <td className={ui.cellLong}>
        <code className={s.release}>{c.release_title}</code>
      </td>
      <td className={ui.nowrap}>{c.instance_name}</td>
      <td>{v ? <Chip tone={v.tone}>{v.label}</Chip> : c.verdict}</td>
      <td className={ui.nowrap}>{c.claimed_quality}</td>
      <td className={ui.nowrap}>{c.file_quality}</td>
      <td className={ui.cellLong}>{c.rejections.join(" ")}</td>
      <td>
        <RelTime at={c.last_seen_at} />
      </td>
    </tr>
  );
}

function Claims({
  filters,
  onClear,
}: {
  filters: ReturnType<typeof readFilters>;
  onClear: () => void;
}) {
  const { instance, days, verdict } = filters;
  const q = useDebounced(filters.q.trim(), 250);
  const list = useInfiniteQuery({
    queryKey: ["quality-claims", "list", instance, days, verdict, q],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/queue/quality-claims", {
          params: {
            query: {
              days,
              limit: PAGE,
              ...(instance !== null ? { instance } : {}),
              ...(verdict ? { verdict } : {}),
              ...(q ? { q } : {}),
              ...(pageParam ? { before: pageParam } : {}),
            },
          },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => (last.length === PAGE ? last[last.length - 1]?.id : undefined),
    placeholderData: keepPreviousData,
  });
  const rows = list.data?.pages.flat() ?? [];
  if (list.isPending) return <Loading />;
  if (list.isError && !list.isFetchNextPageError) {
    return (
      <ErrorState
        stale={!!list.data}
        title="Could not load the claims"
        error={list.error}
        onRetry={() => void list.refetch()}
      />
    );
  }
  if (rows.length === 0) {
    // A search or result that matches nothing is not "none yet": say so, and offer the way back.
    if (q || verdict) {
      return <NoMatches onClear={onClear}>Try another search or result, or clear them.</NoMatches>;
    }
    return (
      <EmptyState title="No claims here">
        predatarr compares a download once the *arr holds it back and a scan lists its files.
      </EmptyState>
    );
  }
  return (
    <>
      <div className={ui.tableWrap}>
        <Table aria-label="Downloaded files">
          <thead>
            <tr>
              <th scope="col">Release</th>
              <th scope="col">Instance</th>
              <th scope="col">Result</th>
              <th scope="col">Name claimed</th>
              <th scope="col">File is</th>
              <th scope="col">Why the *arr refused it</th>
              <th scope="col">Last seen</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((c) => (
              <Row key={c.id} c={c} />
            ))}
          </tbody>
        </Table>
      </div>
      <LoadMore query={list} />
    </>
  );
}

/**
 * What release names claimed against what the *arr read from the file
 * (docs/specs/queue-automation.md §10): evidence for a filter rule, nothing is decided on it.
 */
export function QualityClaimsPage() {
  const [params, setParams] = useSearchParams();
  const filters = readFilters(params);
  const set = (key: string, v: string) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (v) next.set(key, v);
        else next.delete(key);
        return next;
      },
      { replace: key === "q" },
    );
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Downloads", to: "/downloads" }]}
        title="Quality claims"
        description="What release names claimed against what Radarr and Sonarr read from the file. This is only evidence: nothing is filtered on it, and only downloads the *arr held back are listed, so it leans towards trouble."
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <label className={ui.inline}>
          <span>Instance</span>
          <InstanceSelect
            value={filters.instance}
            onChange={(v) => set("instance", v === null ? "" : String(v))}
          />
        </label>
        <Segmented
          label="Period"
          options={RANGES}
          value={filters.days}
          onChange={(v) => set("days", v === 90 ? "" : String(v))}
        />
      </div>
      <Summary instance={filters.instance} days={filters.days} />
      <Card aria-label="Files">
        <div className={s.claims}>
          <div className={ui.toolbar} role="toolbar" aria-label="Filters for the files">
            <SearchBox
              id="claims-search"
              label="Search releases"
              placeholder="Search releases…"
              value={filters.q}
              onChange={(q) => set("q", q.slice(0, SEARCH_MAX))}
            />
            <label className={ui.inline}>
              <span>Result</span>
              <Select value={filters.verdict} onChange={(e) => set("verdict", e.target.value)}>
                <option value="">All</option>
                {Object.entries(VERDICTS).map(([value, v]) => (
                  <option key={value} value={value}>
                    {v.label}
                  </option>
                ))}
              </Select>
            </label>
          </div>
          <Claims
            filters={filters}
            onClear={() =>
              setParams((p) => {
                const next = new URLSearchParams(p);
                next.delete("q");
                next.delete("verdict");
                return next;
              })
            }
          />
        </div>
      </Card>
    </>
  );
}
