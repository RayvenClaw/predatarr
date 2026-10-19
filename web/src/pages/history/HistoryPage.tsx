import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, useInstances, type HistoryDay } from "../../api/queries";
import {
  Button,
  Card,
  cx,
  EmptyState,
  ErrorState,
  PageHeader,
  Select,
  Skeleton,
  ui,
} from "../../components/ui";
import s from "./History.module.css";
import { dayLabel, parseHistory, RANGES, summarize, writeHistory, type Summary } from "./model";
import { TimeChart, type Series } from "./TimeChart";

const FINDINGS: Series[] = [
  {
    key: "violation",
    label: "Violations",
    tone: "s1",
    value: (d) => d.findings?.violation ?? null,
  },
  { key: "missing", label: "Missing", tone: "s2", value: (d) => d.findings?.missing ?? null },
  { key: "unknown", label: "Unknown", tone: "s3", value: (d) => d.findings?.unknown ?? null },
];
const SEARCHES: Series[] = [
  { key: "searches", label: "Searches", tone: "s1", value: (d) => d.searches },
];
const RESULTS: Series[] = [
  { key: "checked", label: "Items checked", tone: "context", value: (d) => d.checked },
  { key: "fixed", label: "No longer violating", tone: "s1", value: (d) => d.fixed },
];
const QUEUE: Series[] = [
  { key: "imports", label: "Imports", tone: "s1", value: (d) => d.imports },
  { key: "removals", label: "Removals", tone: "s2", value: (d) => d.removals },
];

const pct = (v: number) => `${Math.round(v * 100)}%`;

function Tile({ label, value, note }: { label: string; value: ReactNode; note?: ReactNode }) {
  return (
    <li className={s.tile}>
      <span className={s.tileLabel}>{label}</span>
      <span className={s.tileValue}>{value}</span>
      {note && <span className={s.tileNote}>{note}</span>}
    </li>
  );
}

function change(now: number | null, then: number | null, span: number) {
  if (now === null || then === null) return "Recorded from the first sync on.";
  const diff = now - then;
  if (diff === 0) return `Unchanged over ${span} days.`;
  return `${diff > 0 ? "Up" : "Down"} ${Math.abs(diff).toLocaleString()} over ${span} days.`;
}

function Tiles({ sum, span }: { sum: Summary; span: number }) {
  return (
    <ul className={s.tiles} aria-label="Summary">
      <Tile
        label="Needing attention"
        value={sum.attentionNow === null ? "—" : sum.attentionNow.toLocaleString()}
        note={change(sum.attentionNow, sum.attentionThen, span)}
      />
      <Tile
        label="Searches"
        value={sum.searches.toLocaleString()}
        note={sum.failedHunts > 0 ? `${sum.failedHunts} hunts failed.` : "No failed hunts."}
      />
      <Tile
        label="Fixed after a hunt"
        value={sum.fixRate === null ? "—" : pct(sum.fixRate)}
        note={`${sum.fixed.toLocaleString()} of ${sum.checked.toLocaleString()} items checked.`}
      />
      <Tile
        label="Download queue"
        value={(sum.imports + sum.removals).toLocaleString()}
        note={`${sum.imports.toLocaleString()} imports, ${sum.removals.toLocaleString()} removals.`}
      />
    </ul>
  );
}

function ChartCard({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <Card className={s.card}>
      <h2 className={s.cardTitle}>{title}</h2>
      <p className={ui.hint}>{description}</p>
      {children}
    </Card>
  );
}

const COLUMNS: { head: string; value: (d: HistoryDay) => number | null }[] = [
  { head: "Violations", value: (d) => d.findings?.violation ?? null },
  { head: "Missing", value: (d) => d.findings?.missing ?? null },
  { head: "Unknown", value: (d) => d.findings?.unknown ?? null },
  { head: "OK", value: (d) => d.findings?.ok ?? null },
  { head: "Hunts", value: (d) => d.hunts },
  { head: "Failed", value: (d) => d.failed_hunts },
  { head: "Searches", value: (d) => d.searches },
  { head: "Checked", value: (d) => d.checked },
  { head: "Fixed", value: (d) => d.fixed },
  { head: "Imports", value: (d) => d.imports },
  { head: "Removals", value: (d) => d.removals },
];

function DataTable({ days }: { days: readonly HistoryDay[] }) {
  return (
    <Card className={s.card}>
      <div className={ui.tableWrap}>
        <table className={ui.table}>
          <caption className="visually-hidden">
            Every value in the charts, one row per day (UTC)
          </caption>
          <thead>
            <tr>
              <th scope="col">Day</th>
              {COLUMNS.map((c) => (
                <th key={c.head} scope="col">
                  {c.head}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {[...days].reverse().map((d) => (
              <tr key={d.date}>
                <th scope="row">{dayLabel(d.date, true)}</th>
                {COLUMNS.map((c) => {
                  const v = c.value(d);
                  return <td key={c.head}>{v === null ? "—" : v.toLocaleString()}</td>;
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  );
}

export function HistoryPage() {
  const [params, setParams] = useSearchParams();
  const f = parseHistory(params);
  const [table, setTable] = useState(false);
  const instances = useInstances();
  const history = useQuery({
    queryKey: [...keys.history, f],
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/stats/history", {
          params: {
            query: { days: f.days, ...(f.instance !== null ? { instance: f.instance } : {}) },
          },
        }),
      ),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });
  const set = (next: Partial<typeof f>) =>
    setParams(writeHistory({ ...f, ...next }, params), { replace: true });

  const days = history.data?.days ?? [];
  const sum = summarize(days);
  const dimmed = history.isFetching && history.isPlaceholderData;
  const hasFindings = days.some((d) => d.findings);
  const anyQueue = sum.imports + sum.removals > 0;

  return (
    <>
      <PageHeader
        title="History"
        description="How findings, hunts and downloads changed over time. Days are UTC."
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <div className={s.range} role="group" aria-label="Range">
          {RANGES.map((r) => (
            <button
              key={r}
              type="button"
              className={cx(s.rangeButton, r === f.days && s.rangeOn)}
              aria-pressed={r === f.days}
              onClick={() => set({ days: r })}
            >
              {r === 365 ? "1 year" : `${r} days`}
            </button>
          ))}
        </div>
        <label className={ui.inline}>
          <span>Instance</span>
          <Select
            value={f.instance ?? ""}
            onChange={(e) => set({ instance: e.target.value ? Number(e.target.value) : null })}
          >
            <option value="">All instances</option>
            {instances.data?.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        </label>
        <div className={ui.toolbarEnd}>
          <Button aria-pressed={table} onClick={() => setTable((t) => !t)}>
            {table ? "Show charts" : "Show as table"}
          </Button>
        </div>
      </div>

      {history.isPending && (
        <div className={s.stack} aria-busy="true">
          <Skeleton height="5rem" />
          <Skeleton height="16rem" />
        </div>
      )}
      {history.isError && (
        <ErrorState error={history.error} onRetry={() => void history.refetch()} />
      )}
      {history.data && (
        <div className={cx(s.stack, dimmed && s.dimmed)}>
          <Tiles sum={sum} span={f.days} />
          {table ? (
            <DataTable days={days} />
          ) : (
            <>
              <ChartCard
                title="Findings"
                description="Items per status at the end of each day. Recorded after every sync and hunt cycle, so the trend starts when predatarr first ran."
              >
                {hasFindings ? (
                  <TimeChart
                    days={days}
                    series={FINDINGS}
                    kind="line"
                    label={`Violations, missing and unknown items per day, now ${sum.attentionNow ?? 0} needing attention`}
                  />
                ) : (
                  <EmptyState title="No counts yet">
                    predatarr records them after its first sync of an instance.
                  </EmptyState>
                )}
              </ChartCard>
              <ChartCard
                title="Searches per day"
                description="Search units asked of the *arr, by the day the hunt started. The hourly and daily caps apply to this number."
              >
                {sum.searches > 0 ? (
                  <TimeChart
                    days={days}
                    series={SEARCHES}
                    kind="stack"
                    label={`Searches per day, ${sum.searches} in total`}
                  />
                ) : (
                  <EmptyState title="No searches in this period" />
                )}
              </ChartCard>
              <ChartCard
                title="Hunt results"
                description="Of the items a hunt covered, how many no longer violated their target when it finished."
              >
                {sum.checked > 0 ? (
                  <TimeChart
                    days={days}
                    series={RESULTS}
                    kind="overlay"
                    label={`Items checked and fixed per day, ${sum.fixed} of ${sum.checked} fixed`}
                  />
                ) : (
                  <EmptyState title="No finished hunts in this period" />
                )}
              </ChartCard>
              <ChartCard
                title="Download queue"
                description="Imports and removals completed by queue automation, by the day they finished."
              >
                {anyQueue ? (
                  <TimeChart
                    days={days}
                    series={QUEUE}
                    kind="stack"
                    label={`Queue imports and removals per day, ${sum.imports + sum.removals} in total`}
                  />
                ) : (
                  <EmptyState title="No queue actions in this period">
                    Turn on queue automation per instance under Settings → Download queue.
                  </EmptyState>
                )}
              </ChartCard>
            </>
          )}
        </div>
      )}
    </>
  );
}
