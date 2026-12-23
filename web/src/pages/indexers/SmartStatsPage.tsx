import type { ReactNode } from "react";
import { useInstances } from "../../api/queries";
import { InstanceSelect } from "../../components/InstanceSelect";
import { Link, useSearchParams } from "react-router";
import { RangePicker } from "../../components/RangePicker";
import { TimeChart, type Series } from "../../components/TimeChart";
import {
  Card,
  cx,
  EmptyState,
  ErrorState,
  PageHeader,
  Select,
  Skeleton,
  Skeletons,
  Tile,
  Tiles,
  ui,
  Table,
} from "../../components/ui";
import { formatCount, formatMs, formatShare, plural } from "../../lib/format";
import { ANSWER_RANGES, fromIndexer, parseAnswers, rangeLabel, writeAnswers } from "./answers";
import {
  ORIGIN_TEXT,
  useIndexerAnswers,
  useIndexers,
  type AnswerGroup,
  type AnswerHour,
  type Answers,
} from "./queries";
import s from "./Indexers.module.css";

// Stacked from the baseline in the order an answer is looked for: the cache, then the indexer.
const ANSWERS: Series<AnswerHour>[] = [
  { key: "hits", label: "From the cache", tone: "s1", value: (h) => h.hits },
  { key: "indexer", label: "From the indexer", tone: "s2", value: (h) => fromIndexer(h) },
  { key: "stale", label: "Older copy", tone: "s3", value: (h) => h.stale },
  { key: "errors", label: "Errors", tone: "context", value: (h) => h.errors },
];
// Dashed and dotted as well as coloured, so the lines are told apart without colour too.
const TIMES: Series<AnswerHour>[] = [
  {
    key: "cached",
    label: "From the cache",
    tone: "s1",
    value: (h) => h.cached_avg_ms ?? null,
  },
  {
    key: "upstream",
    label: "From the indexer",
    tone: "s2",
    dash: "6 6",
    value: (h) => h.upstream_avg_ms ?? null,
  },
  {
    key: "p95",
    label: "95th percentile, every answer",
    tone: "s3",
    dash: "0 5",
    value: (h) => h.p95_ms ?? null,
  },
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

function Figures({ a, hours }: { a: Answers; hours: number }) {
  const t = a.totals;
  const indexer = fromIndexer(t);
  return (
    <Tiles label="Answer totals">
      <Tile
        label="Answers"
        value={formatCount(t.answers)}
        note={`About ${formatCount(Math.round(t.answers / hours))} an hour.`}
      />
      <Tile
        label="Answered from the cache"
        value={formatShare(t.hits, t.answers)}
        note={`${formatCount(t.hits)} of ${formatCount(t.answers)}${
          t.coalesced > 0 ? `; ${formatCount(t.coalesced)} more shared an indexer call` : ""
        }.`}
      />
      <Tile
        label="Answer time"
        value={formatMs(t.latency.avg_ms)}
        note={`Median ${formatMs(t.latency.p50_ms)} · 95th percentile ${formatMs(t.latency.p95_ms)}`}
      />
      <Tile
        label="Cache answer time"
        value={formatMs(t.cached_latency.avg_ms)}
        note={
          indexer > 0
            ? `Waiting for the indexer took ${formatMs(t.upstream_latency.avg_ms)} on average.`
            : "No answer waited for an indexer."
        }
      />
      <Tile
        label="Errors and older copies"
        value={formatShare(t.errors + t.stale, t.answers)}
        note={`${plural(t.errors, "error")}, ${plural(t.stale, "older copy", "older copies")} while an indexer failed.`}
      />
      <Tile
        label="Releases sent"
        value={formatCount(t.releases)}
        note={`${formatCount(t.filtered)} removed by the release filter, ${plural(t.extras, "extra title search", "extra title searches")}.`}
      />
    </Tiles>
  );
}

function OriginTable({ a }: { a: Answers }) {
  return (
    <Card aria-label="Answers by origin">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Where answers came from</h2>
        <div className={ui.tableWrap}>
          <Table>
            <caption className="visually-hidden">Answers by where they came from</caption>
            <thead>
              <tr>
                <th scope="col">Origin</th>
                <th scope="col" className={ui.num}>
                  Answers
                </th>
                <th scope="col" className={ui.num}>
                  Share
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
              {a.by_origin.map((o) => (
                <tr key={o.origin}>
                  <th scope="row">{ORIGIN_TEXT[o.origin] ?? o.origin}</th>
                  <td className={ui.num}>{formatCount(o.answers)}</td>
                  <td className={ui.num}>{formatShare(o.answers, a.totals.answers)}</td>
                  <td className={ui.num}>{formatMs(o.latency.avg_ms)}</td>
                  <td className={ui.num}>{formatMs(o.latency.p50_ms)}</td>
                  <td className={ui.num}>{formatMs(o.latency.p95_ms)}</td>
                  <td className={ui.num}>{formatMs(o.latency.max_ms)}</td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      </div>
    </Card>
  );
}

function GroupTable({
  title,
  label,
  list,
  pick,
}: {
  title: string;
  label: string;
  list: readonly AnswerGroup[];
  pick: (id: number) => string;
}) {
  return (
    <Card aria-label={title}>
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>{title}</h2>
        <div className={ui.tableWrap}>
          <Table>
            <caption className="visually-hidden">{title}</caption>
            <thead>
              <tr>
                <th scope="col">{label}</th>
                <th scope="col" className={ui.num}>
                  Answers
                </th>
                <th scope="col" className={ui.num}>
                  From cache
                </th>
                <th scope="col" className={ui.num}>
                  Average
                </th>
                <th scope="col" className={ui.num}>
                  95th pct.
                </th>
                <th scope="col" className={ui.num}>
                  Errors
                </th>
                <th scope="col" className={ui.num}>
                  Releases
                </th>
                <th scope="col" className={ui.num}>
                  Filtered
                </th>
              </tr>
            </thead>
            <tbody>
              {list.map((g) => (
                <tr key={g.id}>
                  <th scope="row">
                    <Link to={{ search: pick(g.id) }}>{g.name}</Link>
                  </th>
                  <td className={ui.num}>{formatCount(g.answers)}</td>
                  <td className={ui.num}>{formatShare(g.hits, g.answers)}</td>
                  <td className={ui.num}>{formatMs(g.latency.avg_ms)}</td>
                  <td className={ui.num}>{formatMs(g.latency.p95_ms)}</td>
                  <td className={ui.num}>{formatCount(g.errors)}</td>
                  <td className={ui.num}>{formatCount(g.releases)}</td>
                  <td className={ui.num}>{formatCount(g.filtered)}</td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      </div>
    </Card>
  );
}

export function SmartStatsPage() {
  const [params, setParams] = useSearchParams();
  const indexers = useIndexers();
  const instances = useInstances();
  // An id from an old address whose indexer or instance was deleted would answer 404 for good,
  // and its select would show "All" with no way to pick it: it is left out once the lists are in.
  const known = (id: number | null, list: { id: number }[] | undefined) =>
    id === null || !list || list.some((x) => x.id === id) ? id : null;
  const parsed = parseAnswers(params);
  const f = {
    ...parsed,
    instance: known(parsed.instance, instances.data),
    indexer: known(parsed.indexer, indexers.data),
  };
  const answers = useIndexerAnswers(f);
  // A new entry, as on History, so each Back undoes one change; none for a press that changes
  // nothing.
  const set = (next: Partial<typeof f>) => {
    const sp = writeAnswers({ ...f, ...next }, params);
    if (sp.toString() !== writeAnswers(f, params).toString()) setParams(sp);
  };
  const a = answers.data;
  const dimmed = answers.isFetching && answers.isPlaceholderData;
  const pick = (key: "instance" | "indexer") => (id: number) =>
    writeAnswers({ ...f, [key]: id }, params).toString();

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Smart indexing flow", to: "/smart-indexing" }]}
        title="Answer statistics"
        description="How predatarr answered Radarr and Sonarr: from the cache or the indexer, and how long each answer took. Hours are UTC."
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <RangePicker
          ranges={ANSWER_RANGES}
          value={f.hours}
          unit="hours"
          onChange={(hours) => set({ hours })}
        />
        <label className={ui.inline}>
          <span>Instance</span>
          <InstanceSelect value={f.instance} onChange={(instance) => set({ instance })} />
        </label>
        <label className={ui.inline}>
          <span>Indexer</span>
          <Select
            value={f.indexer ?? ""}
            onChange={(e) => set({ indexer: e.target.value ? Number(e.target.value) : null })}
          >
            <option value="">All indexers</option>
            {indexers.data?.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        </label>
      </div>
      {answers.isPending && (
        <Skeletons className={s.stack}>
          <Skeleton height="5rem" />
          <Skeleton height="16rem" />
        </Skeletons>
      )}
      {answers.isError && (
        <ErrorState
          stale={!!answers.data}
          error={answers.error}
          onRetry={() => void answers.refetch()}
        />
      )}
      {a && (
        <div className={cx(s.stack, dimmed && s.dimmed)}>
          {a.totals.answers === 0 ? (
            <Card>
              <EmptyState title={`No answers in the last ${rangeLabel(f.hours)}`}>
                Answers are counted once Radarr or Sonarr search through predatarr.{" "}
                <Link to="/indexers/sync">Set up index sync</Link>
              </EmptyState>
            </Card>
          ) : (
            <>
              <Figures a={a} hours={f.hours} />
              <ChartBox
                title="Answers per hour"
                description="Every search, RSS poll and capabilities request the *arr made through predatarr, by where the answer came from."
              >
                <TimeChart
                  days={a.series}
                  unit="hour"
                  series={ANSWERS}
                  kind="stack"
                  label={`Answers per hour, ${formatCount(a.totals.answers)} in total`}
                />
              </ChartBox>
              <ChartBox
                title="Answer time per hour"
                description="How long predatarr took, from the request arriving to the answer leaving: on average from the cache and from the indexer, and the 95th percentile of every answer."
              >
                <TimeChart
                  days={a.series}
                  unit="hour"
                  series={TIMES}
                  kind="line"
                  format={formatMs}
                  label={`Answer time per hour, ${formatMs(a.totals.latency.avg_ms)} on average`}
                />
              </ChartBox>
              <OriginTable a={a} />
              {f.instance === null && a.by_instance.length > 0 && (
                <GroupTable
                  title="By instance"
                  label="Instance"
                  list={a.by_instance}
                  pick={pick("instance")}
                />
              )}
              {f.indexer === null && a.by_indexer.length > 0 && (
                <GroupTable
                  title="By indexer"
                  label="Indexer"
                  list={a.by_indexer}
                  pick={pick("indexer")}
                />
              )}
              <p className={cx(ui.hint, ui.flush)}>
                Percentiles are estimated from answer-time ranges. Refused requests (a wrong key or
                parameter) are not counted. <Link to="/indexers/stats">Indexer statistics</Link>{" "}
                show how long each indexer itself took.
              </p>
            </>
          )}
        </div>
      )}
    </>
  );
}
