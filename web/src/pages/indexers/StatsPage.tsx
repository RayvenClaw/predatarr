import { useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { api, unwrap } from "../../api/client";
import { Link, useSearchParams } from "react-router";
import { RangePicker, Segmented } from "../../components/RangePicker";
import { TimeChart, type Series } from "../../components/TimeChart";
import {
  buttonClass,
  Card,
  Chip,
  cx,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  Tile,
  Tiles,
  ui,
  Table,
} from "../../components/ui";
import { dayLabel } from "../../lib/chart";
import {
  formatCalendarDate,
  formatCount,
  formatMs,
  formatShare,
  plural,
  NO_VALUE,
} from "../../lib/format";
import {
  CALL_KIND_TEXT,
  FAILURE_TEXT,
  useIndexerStats,
  useIndexers,
  type IndexerStats,
  type StatsDay,
} from "./queries";
import { HealthChip, HealthProblem } from "./Health";
import { Overlap } from "./Overlap";
import {
  DEFAULT_STATS_HOURS,
  limitText,
  parseStats,
  rangeText,
  resultsPerAnswer,
  STATS_HOUR_RANGES,
  STATS_RANGES,
  totals,
  writeStats,
  type StatsFilters,
} from "./stats";
import s from "./Indexers.module.css";

const RESOLUTIONS = [
  { value: "daily", label: "Daily" },
  { value: "hourly", label: "Hourly" },
] as const;

/** A figure that may be missing: grouped digits, or a dash. */
const fmtOpt = (n: number | null | undefined) => (n == null ? NO_VALUE : formatCount(n));

// Dashed as well as coloured, so the two lines are told apart without colour too.
const RESPONSE: Series<StatsDay>[] = [
  { key: "avg", label: "Average", tone: "s1", value: (d) => d.avg_ms ?? null },
  {
    key: "p95",
    label: "95th percentile",
    tone: "s2",
    dash: "6 6",
    value: (d) => d.p95_ms ?? null,
  },
];
const ANSWERS: Series<StatsDay>[] = [
  { key: "queries", label: "From the indexer", tone: "s1", value: (d) => d.queries },
  { key: "cache", label: "From the cache", tone: "s2", value: (d) => d.cache_hits },
];
const FAILED: Series<StatsDay>[] = [
  { key: "failed", label: "Failed searches", tone: "s1", value: (d) => d.failed },
];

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

function LimitsHint({ days }: { days: number }) {
  return (
    <p className={cx(ui.hint, ui.flush)}>
      Limits are estimated over the last {plural(days, "day")}: each time an indexer said a limit
      was reached, from the calls predatarr made to it in the 24 hours before. ≥ means it never
      refused that many. Other apps using the same API key are not counted.
    </p>
  );
}

function Comparison({
  list,
  f,
  limitDays,
}: {
  list: IndexerStats[];
  f: StatsFilters;
  limitDays: number;
}) {
  const t = totals(list);
  const [params] = useSearchParams();
  return (
    <>
      <Tiles label="Indexer totals">
        <Tile
          label="Searches sent to indexers"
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
            <Table>
              <caption className="visually-hidden">Every indexer over {rangeText(f)}</caption>
              <thead>
                <tr>
                  <th scope="col">Indexer</th>
                  <th scope="col">State</th>
                  <th scope="col" className={ui.num}>
                    Searches
                  </th>
                  <th scope="col" className={ui.num}>
                    Worked
                  </th>
                  <th scope="col" className={ui.num}>
                    Average
                  </th>
                  <th scope="col" className={ui.num}>
                    95th pct.
                  </th>
                  <th scope="col" className={ui.num}>
                    From cache
                  </th>
                  <th scope="col" className={ui.num}>
                    Downloads
                  </th>
                  <th scope="col" className={ui.num}>
                    Results per search
                  </th>
                  <th scope="col">Search limit</th>
                  <th scope="col">Download limit</th>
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
                              { ...f, indexer: i.id },
                              new URLSearchParams(params),
                            ).toString(),
                          }}
                        >
                          {i.name}
                        </Link>
                      </th>
                      <td>
                        <HealthChip ix={i} />
                      </td>
                      <td className={ui.num}>{formatCount(searches)}</td>
                      <td className={ui.num}>{formatShare(i.searches_ok, searches)}</td>
                      <td className={ui.num}>{formatMs(i.latency.avg_ms)}</td>
                      <td className={ui.num}>{formatMs(i.latency.p95_ms)}</td>
                      <td className={ui.num}>
                        {formatShare(i.cache_hits, i.cache_hits + i.queries)}
                      </td>
                      <td className={ui.num}>{formatCount(i.grabs)}</td>
                      <td className={ui.num}>{fmtOpt(resultsPerAnswer(i))}</td>
                      <td>{limitText(i.limits.searches, "searches").short}</td>
                      <td>{limitText(i.limits.downloads, "downloads").short}</td>
                    </tr>
                  );
                })}
              </tbody>
            </Table>
          </div>
          <LimitsHint days={limitDays} />
        </div>
      </Card>
      <Overlap days={f.hours === null ? f.days : Math.ceil(f.hours / 24)} />
    </>
  );
}

/** "120" or "120 of 500", with a word once the day reached the limit set in predatarr. */
function againstLimit(used: number, limit: number | null | undefined) {
  if (limit == null) return formatCount(used);
  return (
    <>
      {formatCount(used)} of {formatCount(limit)}
      {used >= limit && (
        <>
          {" "}
          <Chip tone="warn">Limit reached</Chip>
        </>
      )}
    </>
  );
}

/** Columns of grab checks (spec §5.8) and grabs served by another indexer (§5.9), shown only
 *  for a range where one of them happened. */
const GRAB_COLUMNS = [
  {
    key: "grab_checks",
    label: "Checked",
    text: "Checked: Usenet releases checked for completeness",
  },
  { key: "grab_incomplete", label: "Incomplete", text: "Incomplete: refused as incomplete" },
  { key: "grab_unchecked", label: "Unchecked", text: "Unchecked: let through without an answer" },
  {
    key: "grab_elsewhere",
    label: "From another indexer",
    text: "From another indexer: over the download limit, served by another linked indexer",
  },
] as const;

/** How a limit that does not count per calendar day counts, for the note under the table. */
const OTHER_UNIT: Record<string, string> = {
  hour: "per hour",
  rolling: "per rolling 24 hours",
};

/**
 * Each UTC day of the range against the indexer's own daily limits, newest first. A limit
 * set per hour or per rolling 24 hours is not compared with a calendar day.
 */
function UsageTable({ id, days }: { id: number; days: number }) {
  const ix = useIndexers().data?.find((x) => x.id === id);
  const usage = useQuery({
    queryKey: ["indexer-usage", id, days],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/indexers/{id}/usage", {
          params: { path: { id }, query: { days } },
          signal,
        }),
      ),
  });
  if (usage.isPending) return <Loading />;
  if (usage.isError) {
    return (
      <ErrorState
        title="Could not load the days"
        error={usage.error}
        onRetry={() => void usage.refetch()}
      />
    );
  }
  const u = usage.data;
  const rows = [...u.days].reverse();
  const grabCols = GRAB_COLUMNS.filter((c) => rows.some((d) => d[c.key] > 0));
  const perDay = (unit: string | undefined) => ix !== undefined && unit === "day";
  const queryLimit = perDay(ix?.queries_unit) ? u.queries_per_day : null;
  const grabLimit = perDay(ix?.grabs_unit) ? u.grabs_per_day : null;
  const notes = [
    u.queries_per_day != null && ix && OTHER_UNIT[ix.queries_unit]
      ? `The query limit counts ${OTHER_UNIT[ix.queries_unit]}`
      : "",
    u.grabs_per_day != null && ix && OTHER_UNIT[ix.grabs_unit]
      ? `The download limit counts ${OTHER_UNIT[ix.grabs_unit]}`
      : "",
  ].filter(Boolean);
  if (rows.length === 0) return <EmptyState title="Nothing used this indexer in this period" />;
  return (
    <div className={ui.tableWrap}>
      <Table aria-label="Use per day">
        <thead>
          <tr>
            <th scope="col">Day</th>
            <th scope="col">Queries</th>
            <th scope="col">Downloads</th>
            <th scope="col" className={ui.num}>
              From the cache
            </th>
            <th scope="col" className={ui.num}>
              Older copies
            </th>
            <th scope="col" className={ui.num}>
              Failed
            </th>
            {grabCols.map((c) => (
              <th key={c.key} scope="col" className={ui.num}>
                {c.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((d) => (
            <tr key={d.day_start}>
              <td>{formatCalendarDate(d.day_start)}</td>
              <td>{againstLimit(d.queries, queryLimit)}</td>
              <td>{againstLimit(d.grabs, grabLimit)}</td>
              <td className={ui.num}>{formatCount(d.cache_hits)}</td>
              <td className={ui.num}>{formatCount(d.stale_served)}</td>
              <td className={ui.num}>{formatCount(d.errors)}</td>
              {grabCols.map((c) => (
                <td key={c.key} className={ui.num}>
                  {formatCount(d[c.key])}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </Table>
      {grabCols.length > 0 && <p className={ui.hint}>{grabCols.map((c) => c.text).join(". ")}.</p>}
      {notes.length > 0 && (
        <p className={ui.hint}>
          {notes.join("; ")}, so the days are not compared with {notes.length > 1 ? "them" : "it"}.
        </p>
      )}
    </div>
  );
}

/**
 * The days one by one, against the daily limits set in predatarr. Loaded when opened: the
 * charts above tell the same story at a glance.
 */
function DailyUse({ id, days }: { id: number; days: number }) {
  const [open, setOpen] = useState(false);
  return (
    <Card aria-label="Use per day">
      <details onToggle={(e) => setOpen(e.currentTarget.open)}>
        <summary className={ui.cardTitle}>Day by day</summary>
        <p className={ui.hint}>
          Queries that reached the indexer and release downloads per UTC day, against the limits set
          for it here; answers from the cache count toward neither.
        </p>
        {open && <UsageTable id={id} days={days} />}
      </details>
    </Card>
  );
}

function Detail({ i, f, limitDays }: { i: IndexerStats; f: StatsFilters; limitDays: number }) {
  const unit = f.hours !== null ? "hour" : "day";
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
        <div className={ui.actions}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>{i.name}</h2>
          <HealthChip ix={i} />
          <span className={ui.muted}>
            {i.last_ok_at ? (
              <>
                Last answer <RelTime at={i.last_ok_at} />
              </>
            ) : (
              "No answer yet"
            )}
          </span>
          {/* The statistics do not know the backoff, so no retry time is given. */}
          {i.state !== "ok" && <HealthProblem ix={i} retry={false} />}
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
          note={`${formatCount(i.searches_ok)} of ${formatCount(searches)} searches sent to the indexer.`}
        />
        <Tile
          label="Answered from the cache"
          value={formatShare(i.cache_hits, answers)}
          note={`${formatCount(i.cache_hits)} of ${formatCount(answers)} answers${
            i.stale_served > 0
              ? `, ${plural(i.stale_served, "older copy", "older copies")} while it failed`
              : ""
          }.`}
        />
        <Tile
          label="Results per search"
          value={fmtOpt(perAnswer)}
          note={
            i.answers > 0
              ? `${formatShare(i.empty_answers, i.answers)} of answers were empty.`
              : "No answers yet."
          }
        />
        <Tile
          label="Release downloads"
          value={formatCount(i.grabs)}
          note={`Over ${rangeText(f)}.`}
        />
      </Tiles>
      <Card aria-label="Estimated limits">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Limits per 24 hours</h2>
          <Tiles label="Estimated limits">
            {(
              [
                ["Search limit", i.limits.searches, "searches"],
                ["Download limit", i.limits.downloads, "downloads"],
              ] as const
            ).map(([label, l, what]) => {
              const t = limitText(l, what);
              return (
                <Tile
                  key={what}
                  label={label}
                  value={t.value}
                  note={
                    <>
                      {t.note}
                      {l.last_hit_at != null && (
                        <>
                          {" "}
                          Last <RelTime at={l.last_hit_at} />.
                        </>
                      )}
                    </>
                  }
                />
              );
            })}
          </Tiles>
          <LimitsHint days={limitDays} />
        </div>
      </Card>
      {f.hours === null && <DailyUse id={i.id} days={f.days} />}
      <ChartBox
        title={`Response time per ${unit}`}
        description="How long the indexer took to answer the searches that worked."
      >
        {timed ? (
          <TimeChart
            days={i.days}
            unit={unit}
            series={RESPONSE}
            kind="line"
            format={formatMs}
            label={`Average and 95th percentile response time per ${unit}, ${formatMs(i.latency.avg_ms)} on average`}
          />
        ) : (
          <EmptyState title="No searches reached this indexer in this period" />
        )}
      </ChartBox>
      <ChartBox
        title={`Answers per ${unit}`}
        description="Searches the *arr made through predatarr: sent on to the indexer, or answered from the cache."
      >
        {answers > 0 ? (
          <TimeChart
            days={i.days}
            unit={unit}
            series={ANSWERS}
            kind="stack"
            label={`Answers per ${unit}, ${formatCount(answers)} in total`}
          />
        ) : (
          <EmptyState title="No answers in this period" />
        )}
      </ChartBox>
      {failed && (
        <ChartBox
          title={`Failures per ${unit}`}
          description="Searches sent to the indexer that failed. Each failure backs the indexer off for a while."
        >
          <TimeChart
            days={i.days}
            unit={unit}
            series={FAILED}
            kind="stack"
            label={`Failed searches per ${unit}, ${formatCount(i.searches_failed)} in total`}
          />
        </ChartBox>
      )}
      <Card aria-label="Calls by kind">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>By kind of call</h2>
          {kinds.length === 0 ? (
            <EmptyState title="No calls to this indexer in this period" />
          ) : (
            <div className={ui.tableWrap}>
              <Table>
                <caption className="visually-hidden">Calls to the indexer by kind</caption>
                <thead>
                  <tr>
                    <th scope="col">Kind</th>
                    <th scope="col" className={ui.num}>
                      Worked
                    </th>
                    <th scope="col" className={ui.num}>
                      Failed
                    </th>
                    <th scope="col" className={ui.num}>
                      Average
                    </th>
                    <th scope="col" className={ui.num}>
                      Median
                    </th>
                    <th scope="col" className={ui.num}>
                      95th pct.
                    </th>
                    <th scope="col" className={ui.num}>
                      Slowest
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {kinds.map((k) => (
                    <tr key={k.kind}>
                      <th scope="row">{CALL_KIND_TEXT[k.kind] ?? k.kind}</th>
                      <td className={ui.num}>{formatCount(k.ok)}</td>
                      <td className={ui.num}>{formatCount(k.failed)}</td>
                      <td className={ui.num}>{formatMs(k.latency.avg_ms)}</td>
                      <td className={ui.num}>{formatMs(k.latency.p50_ms)}</td>
                      <td className={ui.num}>{formatMs(k.latency.p95_ms)}</td>
                      <td className={ui.num}>{formatMs(k.latency.max_ms)}</td>
                    </tr>
                  ))}
                </tbody>
              </Table>
            </div>
          )}
        </div>
      </Card>
      <Card aria-label="Failures by reason">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Why calls failed</h2>
          {i.errors.length === 0 ? (
            <EmptyState title="No failed calls in this period" />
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
        {unit === "hour" ? "Hours" : "Days"} are UTC; the latest is{" "}
        {dayLabel(i.days.at(-1)?.date ?? "", true)}. Percentiles are estimated from response-time
        ranges.
      </p>
    </>
  );
}

export function StatsPage() {
  const [params, setParams] = useSearchParams();
  const f = parseStats(params);
  const stats = useIndexerStats(f.hours !== null ? { hours: f.hours } : { days: f.days });
  // A new entry, as on History, so each Back undoes one change; none for a press that changes
  // nothing.
  const set = (next: Partial<typeof f>) => {
    const sp = writeStats({ ...f, ...next }, params);
    if (sp.toString() !== writeStats(f, params).toString()) setParams(sp);
  };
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
        <Segmented
          label="Resolution"
          options={RESOLUTIONS}
          value={f.hours === null ? "daily" : "hourly"}
          onChange={(v) => set({ hours: v === "daily" ? null : (f.hours ?? DEFAULT_STATS_HOURS) })}
        />
        {f.hours === null ? (
          <RangePicker ranges={STATS_RANGES} value={f.days} onChange={(days) => set({ days })} />
        ) : (
          <RangePicker
            ranges={STATS_HOUR_RANGES}
            value={f.hours}
            unit="hours"
            onChange={(hours) => set({ hours })}
          />
        )}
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
      {stats.isError && (
        <ErrorState stale={!!stats.data} error={stats.error} onRetry={() => void stats.refetch()} />
      )}
      {stats.data && (
        <div className={cx(s.stack, dimmed && s.dimmed)}>
          {list.length === 0 ? (
            <Card>
              <EmptyState
                title="No indexers yet"
                action={
                  <Link className={buttonClass("primary")} to="/indexers">
                    <span aria-hidden="true">+</span> Add indexer
                  </Link>
                }
              >
                Statistics start with the first search predatarr passes on.
              </EmptyState>
            </Card>
          ) : f.indexer !== null && !chosen ? (
            <Card>
              <EmptyState title="This indexer no longer exists">
                <Link to={{ search: writeStats({ ...f, indexer: null }, params).toString() }}>
                  Show every indexer
                </Link>
              </EmptyState>
            </Card>
          ) : chosen ? (
            <Detail i={chosen} f={f} limitDays={stats.data.limit_days} />
          ) : (
            <Comparison list={list} f={f} limitDays={stats.data.limit_days} />
          )}
        </div>
      )}
    </>
  );
}
