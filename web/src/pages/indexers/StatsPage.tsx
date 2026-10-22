import type { ReactNode } from "react";
import { Link, useSearchParams } from "react-router";
import { RangePicker } from "../../components/RangePicker";
import { TimeChart, type Series } from "../../components/TimeChart";
import {
  Card,
  Chip,
  cx,
  EmptyState,
  ErrorState,
  PageHeader,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  Tile,
  Tiles,
  ui,
} from "../../components/ui";
import { dayLabel } from "../../lib/chart";
import { formatCount, formatMs, formatShare, plural } from "../../lib/format";
import {
  CALL_KIND_TEXT,
  FAILURE_TEXT,
  INDEXER_ERROR,
  STATE_TEXT,
  useIndexerStats,
  type IndexerStats,
  type StatsDay,
} from "./queries";
import { parseStats, resultsPerAnswer, STATS_RANGES, totals, writeStats } from "./stats";
import s from "./Indexers.module.css";

const RESPONSE: Series<StatsDay>[] = [
  { key: "avg", label: "Average", tone: "s1", value: (d) => d.avg_ms ?? null },
  { key: "p95", label: "95th percentile", tone: "s2", value: (d) => d.p95_ms ?? null },
];
const ANSWERS: Series<StatsDay>[] = [
  { key: "queries", label: "From the indexer", tone: "s1", value: (d) => d.queries },
  { key: "cache", label: "From the cache", tone: "s2", value: (d) => d.cache_hits },
];
const FAILED: Series<StatsDay>[] = [
  { key: "failed", label: "Failed searches", tone: "s1", value: (d) => d.failed },
];

const stateTone = (state: string) =>
  state === "ok" ? "ok" : state === "degraded" ? "warn" : "danger";

function StateChip({ i }: { i: IndexerStats }) {
  if (!i.enabled) return <Chip>Off</Chip>;
  return <Chip tone={stateTone(i.state)}>{STATE_TEXT[i.state] ?? i.state}</Chip>;
}

function ChartBox({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <Card aria-label={title}>
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>{title}</h2>
        <p className={cx(ui.hint, ui.flush)}>{description}</p>
        {children}
      </div>
    </Card>
  );
}

function Comparison({ list, days }: { list: IndexerStats[]; days: number }) {
  const t = totals(list);
  const [params] = useSearchParams();
  return (
    <>
      <Tiles label="Indexer totals">
        <Tile
          label="Upstream searches"
          value={formatCount(t.searches)}
          note={
            t.failed > 0
              ? `${formatCount(t.failed)} failed (${formatShare(t.failed, t.searches)}).`
              : "None failed."
          }
        />
        <Tile
          label="Average response"
          value={formatMs(t.avgMs)}
          note="Successful searches, every indexer."
        />
        <Tile
          label="Answered from the cache"
          value={formatShare(t.cacheHits, t.cacheHits + t.queries)}
          note={`${formatCount(t.cacheHits)} of ${formatCount(t.cacheHits + t.queries)} answers.`}
        />
        <Tile
          label="Release downloads"
          value={formatCount(t.grabs)}
          note="Fetched from indexers."
        />
      </Tiles>
      <Card aria-label="Indexer comparison">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>By indexer</h2>
          <div className={ui.tableWrap}>
            <table className={ui.table}>
              <caption className="visually-hidden">
                Every indexer over the last {plural(days, "day")}
              </caption>
              <thead>
                <tr>
                  <th scope="col">Indexer</th>
                  <th scope="col">State</th>
                  <th scope="col">Searches</th>
                  <th scope="col">Worked</th>
                  <th scope="col">Average</th>
                  <th scope="col">95th pct.</th>
                  <th scope="col">From cache</th>
                  <th scope="col">Downloads</th>
                  <th scope="col">Results per search</th>
                </tr>
              </thead>
              <tbody>
                {list.map((i) => {
                  const searches = i.searches_ok + i.searches_failed;
                  return (
                    <tr key={i.id}>
                      <th scope="row">
                        <Link
                          to={{
                            search: writeStats(
                              { days, indexer: i.id },
                              new URLSearchParams(params),
                            ).toString(),
                          }}
                        >
                          {i.name}
                        </Link>
                      </th>
                      <td>
                        <StateChip i={i} />
                      </td>
                      <td>{formatCount(searches)}</td>
                      <td>{formatShare(i.searches_ok, searches)}</td>
                      <td>{formatMs(i.latency.avg_ms)}</td>
                      <td>{formatMs(i.latency.p95_ms)}</td>
                      <td>{formatShare(i.cache_hits, i.cache_hits + i.queries)}</td>
                      <td>{formatCount(i.grabs)}</td>
                      <td>{resultsPerAnswer(i)?.toLocaleString() ?? "—"}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      </Card>
    </>
  );
}

function Detail({ i, days }: { i: IndexerStats; days: number }) {
  const searches = i.searches_ok + i.searches_failed;
  const answers = i.cache_hits + i.queries;
  const perAnswer = resultsPerAnswer(i);
  const timed = i.days.some((d) => d.avg_ms != null);
  const failed = i.days.some((d) => d.failed > 0);
  const kinds = Object.keys(CALL_KIND_TEXT)
    .map((k) => i.by_kind.find((b) => b.kind === k))
    .filter((k) => k !== undefined);
  return (
    <>
      <Card aria-label="Indexer status">
        <div className={s.actions}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>{i.name}</h2>
          <StateChip i={i} />
          <span className={ui.muted}>
            Last answer <RelTime at={i.last_ok_at} />
          </span>
          {i.last_error && i.state !== "ok" && (
            <span className={ui.muted}>{INDEXER_ERROR[i.last_error] ?? i.last_error}</span>
          )}
        </div>
      </Card>
      <Tiles label="Indexer figures">
        <Tile
          label="Average response"
          value={formatMs(i.latency.avg_ms)}
          note={`Median ${formatMs(i.latency.p50_ms)} · 95th percentile ${formatMs(i.latency.p95_ms)}`}
        />
        <Tile
          label="Slowest answer"
          value={formatMs(i.latency.max_ms)}
          note="Of the searches that worked."
        />
        <Tile
          label="Searches that worked"
          value={formatShare(i.searches_ok, searches)}
          note={`${formatCount(i.searches_ok)} of ${formatCount(searches)} upstream searches.`}
        />
        <Tile
          label="Answered from the cache"
          value={formatShare(i.cache_hits, answers)}
          note={`${formatCount(i.cache_hits)} of ${formatCount(answers)} answers${
            i.stale_served > 0 ? `, ${formatCount(i.stale_served)} stale while it failed` : ""
          }.`}
        />
        <Tile
          label="Results per search"
          value={perAnswer?.toLocaleString() ?? "—"}
          note={
            i.answers > 0
              ? `${formatShare(i.empty_answers, i.answers)} of answers were empty.`
              : "No answers yet."
          }
        />
        <Tile
          label="Release downloads"
          value={formatCount(i.grabs)}
          note={`Over the last ${plural(days, "day")}.`}
        />
      </Tiles>
      <ChartBox
        title="Response time per day"
        description="How long the indexer took to answer the searches that worked."
      >
        {timed ? (
          <TimeChart
            days={i.days}
            series={RESPONSE}
            kind="line"
            format={formatMs}
            label={`Average and 95th percentile response time per day, ${formatMs(i.latency.avg_ms)} on average`}
          />
        ) : (
          <EmptyState title="No searches reached this indexer in this period" />
        )}
      </ChartBox>
      <ChartBox
        title="Answers per day"
        description="Searches the *arr made through predatarr: sent on to the indexer, or answered from the cache."
      >
        {answers > 0 ? (
          <TimeChart
            days={i.days}
            series={ANSWERS}
            kind="stack"
            label={`Answers per day, ${formatCount(answers)} in total`}
          />
        ) : (
          <EmptyState title="No answers in this period" />
        )}
      </ChartBox>
      {failed && (
        <ChartBox
          title="Failures per day"
          description="Upstream searches that failed. Each failure backs the indexer off for a while."
        >
          <TimeChart
            days={i.days}
            series={FAILED}
            kind="stack"
            label={`Failed searches per day, ${formatCount(i.searches_failed)} in total`}
          />
        </ChartBox>
      )}
      <Card aria-label="Calls by kind">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>By kind of call</h2>
          {kinds.length === 0 ? (
            <p className={cx(ui.muted, ui.flush)}>No upstream calls in this period.</p>
          ) : (
            <div className={ui.tableWrap}>
              <table className={ui.table}>
                <caption className="visually-hidden">Upstream calls by kind</caption>
                <thead>
                  <tr>
                    <th scope="col">Kind</th>
                    <th scope="col">Worked</th>
                    <th scope="col">Failed</th>
                    <th scope="col">Average</th>
                    <th scope="col">Median</th>
                    <th scope="col">95th pct.</th>
                    <th scope="col">Slowest</th>
                  </tr>
                </thead>
                <tbody>
                  {kinds.map((k) => (
                    <tr key={k.kind}>
                      <th scope="row">{CALL_KIND_TEXT[k.kind] ?? k.kind}</th>
                      <td>{formatCount(k.ok)}</td>
                      <td>{formatCount(k.failed)}</td>
                      <td>{formatMs(k.latency.avg_ms)}</td>
                      <td>{formatMs(k.latency.p50_ms)}</td>
                      <td>{formatMs(k.latency.p95_ms)}</td>
                      <td>{formatMs(k.latency.max_ms)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </Card>
      <Card aria-label="Failures by reason">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Why calls failed</h2>
          {i.errors.length === 0 ? (
            <p className={cx(ui.muted, ui.flush)}>No failed calls in this period.</p>
          ) : (
            <ul className={cx(ui.list, ui.divided)}>
              {i.errors.map((e) => (
                <li key={e.code} className={ui.row}>
                  <span className={ui.rowMain}>
                    <span className={ui.rowTitle}>{FAILURE_TEXT[e.code] ?? e.code}</span>
                  </span>
                  <span>{plural(e.count, "call")}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </Card>
      <p className={cx(ui.hint, ui.flush)}>
        Days are UTC; the latest is {dayLabel(i.days.at(-1)?.date ?? "", true)}. Percentiles are
        estimated from response-time ranges.
      </p>
    </>
  );
}

export function StatsPage() {
  const [params, setParams] = useSearchParams();
  const f = parseStats(params);
  const stats = useIndexerStats(f.days);
  const set = (next: Partial<typeof f>) =>
    setParams(writeStats({ ...f, ...next }, params), { replace: true });
  const list = stats.data?.indexers ?? [];
  const chosen = f.indexer === null ? undefined : list.find((i) => i.id === f.indexer);
  const dimmed = stats.isFetching && stats.isPlaceholderData;

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Indexer statistics"
        description="How each indexer answered predatarr: response times, failures and what the cache saved."
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <RangePicker ranges={STATS_RANGES} value={f.days} onChange={(days) => set({ days })} />
        <label className={ui.inline}>
          <span>Indexer</span>
          <Select
            value={f.indexer ?? ""}
            onChange={(e) => set({ indexer: e.target.value ? Number(e.target.value) : null })}
          >
            <option value="">All indexers</option>
            {list.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        </label>
      </div>
      {stats.isPending && (
        <Skeletons className={s.stack}>
          <Skeleton height="5rem" />
          <Skeleton height="16rem" />
        </Skeletons>
      )}
      {stats.isError && <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />}
      {stats.data && (
        <div className={cx(s.stack, dimmed && s.dimmed)}>
          {list.length === 0 ? (
            <EmptyState title="No indexers yet" action={<Link to="/indexers">Add an indexer</Link>}>
              Statistics start with the first search predatarr passes on.
            </EmptyState>
          ) : f.indexer !== null && !chosen ? (
            <EmptyState title="This indexer no longer exists">
              <Link to={{ search: writeStats({ ...f, indexer: null }, params).toString() }}>
                Show every indexer
              </Link>
            </EmptyState>
          ) : chosen ? (
            <Detail i={chosen} days={f.days} />
          ) : (
            <Comparison list={list} days={f.days} />
          )}
        </div>
      )}
    </>
  );
}
