import { RelatedPages } from "../../components/RelatedPages";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { InstanceSelect } from "../../components/InstanceSelect";
import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, useInstances, type HistoryDay, type Instance } from "../../api/queries";
import {
  Button,
  Card,
  cx,
  EmptyState,
  ErrorState,
  PageHeader,
  Skeleton,
  Skeletons,
  ui,
  Tile,
  Tiles,
  Table,
} from "../../components/ui";
import { ChartCard } from "./cards";
import { ComplianceSection } from "./Compliance";
import { ForecastSection } from "./Forecast";
import s from "./History.module.css";
import { OutcomesSection } from "./Outcomes";
import { formatCount, plural, NO_VALUE } from "../../lib/format";
import { dayLabel } from "../../lib/chart";
import {
  DEFAULT_HOURS,
  HOUR_RANGES,
  parseHistory,
  RANGES,
  summarize,
  formatRate,
  writeHistory,
  type Summary,
} from "./model";
import { RangePicker, Segmented } from "../../components/RangePicker";
import { TimeChart, type Series } from "../../components/TimeChart";

/** Statuses, so never told apart by colour alone (SPEC §9.3): solid, dashed, dotted. */
const RESOLUTIONS = [
  { value: "daily", label: "Daily" },
  { value: "hourly", label: "Hourly" },
] as const;

const FINDINGS: Series<HistoryDay>[] = [
  {
    key: "violation",
    label: "Below target",
    tone: "s1",
    value: (d) => d.findings?.violation ?? null,
  },
  {
    key: "missing",
    label: "No file",
    tone: "s2",
    dash: "6 6",
    value: (d) => d.findings?.missing ?? null,
  },
  {
    key: "unknown",
    label: "Can't tell",
    tone: "s3",
    dash: "0 5",
    value: (d) => d.findings?.unknown ?? null,
  },
];
const SEARCHES: Series<HistoryDay>[] = [
  { key: "searches", label: "Searches", tone: "s1", value: (d) => d.searches },
];
const RESULTS: Series<HistoryDay>[] = [
  { key: "checked", label: "Items checked", tone: "context", value: (d) => d.checked },
  { key: "fixed", label: "Fixed", tone: "s1", value: (d) => d.fixed },
];
const QUEUE: Series<HistoryDay>[] = [
  { key: "imports", label: "Imports", tone: "s1", value: (d) => d.imports },
  { key: "removals", label: "Removals", tone: "s2", value: (d) => d.removals },
];

/** The change since the first day with counts, which may be well after the range start. */
function change({ attentionNow: now, attentionThen: then, attentionSince: since }: Summary) {
  if (now === null || then === null || since === null) return "Recorded from the first sync on.";
  const diff = now - then;
  if (diff === 0) return `Unchanged since ${dayLabel(since)}.`;
  return `${diff > 0 ? "Up" : "Down"} ${formatCount(Math.abs(diff))} since ${dayLabel(since)}.`;
}

function SummaryTiles({ sum }: { sum: Summary }) {
  return (
    <Tiles label="Summary">
      <Tile
        label="Needs fixing"
        value={sum.attentionNow === null ? NO_VALUE : formatCount(sum.attentionNow)}
        note={change(sum)}
      />
      <Tile
        label="Searches"
        value={formatCount(sum.searches)}
        note={
          sum.failedHunts > 0 ? `${plural(sum.failedHunts, "hunt")} failed.` : "No failed hunts."
        }
      />
      <Tile
        label="Fixed after a hunt"
        value={sum.fixRate === null ? NO_VALUE : formatRate(sum.fixRate)}
        note={`${formatCount(sum.fixed)} of ${formatCount(sum.checked)} items checked.`}
      />
      <Tile
        label="Download queue"
        value={formatCount(sum.imports + sum.removals)}
        note={`${plural(sum.imports, "import")}, ${plural(sum.removals, "removal")}.`}
      />
    </Tiles>
  );
}

/**
 * Why the queue chart is empty when queue automation is off for every instance in view, and
 * where to switch it on: per instance, as on the Downloads page.
 */
function QueueOff({ insts }: { insts: readonly Instance[] }) {
  const only = insts.length === 1 ? insts[0] : undefined;
  return only && Number.isSafeInteger(only.id) ? (
    <>
      The download manager is off. Turn it on in the{" "}
      <Link to={`/instances/${only.id}?tab=settings`}>settings of {only.name}</Link>, under Download
      manager.
    </>
  ) : (
    <>
      The download manager is off. Turn it on per instance under{" "}
      <Link to="/instances">Instances</Link> → Settings → Download manager.
    </>
  );
}

const COLUMNS: { head: string; value: (d: HistoryDay) => number | null }[] = [
  { head: "Below target", value: (d) => d.findings?.violation ?? null },
  { head: "No file", value: (d) => d.findings?.missing ?? null },
  { head: "Can't tell", value: (d) => d.findings?.unknown ?? null },
  { head: "Meets target", value: (d) => d.findings?.ok ?? null },
  { head: "Hunts", value: (d) => d.hunts },
  { head: "Failed", value: (d) => d.failed_hunts },
  { head: "Searches", value: (d) => d.searches },
  { head: "Checked", value: (d) => d.checked },
  { head: "Fixed", value: (d) => d.fixed },
  { head: "Imports", value: (d) => d.imports },
  { head: "Removals", value: (d) => d.removals },
];

function DataTable({ days, unit }: { days: readonly HistoryDay[]; unit: "day" | "hour" }) {
  return (
    <Card className={s.card}>
      <div className={ui.tableWrap}>
        <Table>
          <caption className="visually-hidden">
            Every value in the charts, one row per {unit} (UTC)
          </caption>
          <thead>
            <tr>
              <th scope="col">{unit === "hour" ? "Hour" : "Day"}</th>
              {COLUMNS.map((c) => (
                <th key={c.head} scope="col" className={ui.num}>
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
                  return (
                    <td key={c.head} className={ui.num}>
                      {v === null ? NO_VALUE : formatCount(v)}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </Table>
      </div>
    </Card>
  );
}

export function HistoryPage() {
  const [params, setParams] = useSearchParams();
  const f = parseHistory(params);
  const table = f.view === "table";
  const instances = useInstances();
  const history = useQuery({
    // Not the view: switching between charts and table shows the same answer.
    queryKey: [...keys.history, { days: f.days, hours: f.hours, instance: f.instance }],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stats/history", {
          params: {
            query: {
              ...(f.hours !== null ? { hours: f.hours } : { days: f.days }),
              ...(f.instance !== null ? { instance: f.instance } : {}),
            },
          },
          signal,
        }),
      ),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });
  // A new entry, as the other pages' filters make, so each Back undoes one range, instance or
  // view change. None for a press that changes nothing, such as the range already chosen: the
  // router would push the same URL again and Back would seem to do nothing. Compared as written,
  // so a hand-typed parameter order is no change either.
  const set = (next: Partial<typeof f>) => {
    const sp = writeHistory({ ...f, ...next }, params);
    if (sp.toString() !== writeHistory(f, params).toString()) setParams(sp);
  };

  // An instance that no longer exists (a bookmark, a shared link) gets a 404 from both endpoints,
  // while the select, which has no option for it, already reads "All instances" and so cannot
  // be chosen. Only a list fetched since the page opened tells: a cached one, which mount does
  // not refetch within its staleTime, may predate a new instance, so it is fetched again first.
  const [opened] = useState(Date.now);
  const unlisted =
    f.instance !== null &&
    instances.isSuccess &&
    !instances.isFetching &&
    !instances.data.some((i) => i.id === f.instance);
  const unknown = unlisted && instances.dataUpdatedAt >= opened;
  const recheck = unlisted && instances.dataUpdatedAt < opened;
  const { refetch: refetchInstances } = instances;
  useEffect(() => {
    if (recheck) void refetchInstances();
  }, [recheck, refetchInstances]);
  useEffect(() => {
    if (unknown)
      setParams((sp) => writeHistory({ ...parseHistory(sp), instance: null }, sp), {
        replace: true,
      });
  }, [unknown, setParams]);

  const unit = history.data?.granularity === "hour" ? "hour" : "day";
  const days = history.data?.days ?? [];
  const sum = summarize(days);
  const dimmed = history.isFetching && history.isPlaceholderData;
  const hasFindings = days.some((d) => d.findings);
  const anyQueue = sum.imports + sum.removals > 0;
  const inScope = (instances.data ?? []).filter((i) => f.instance === null || i.id === f.instance);
  const queueOff = inScope.length > 0 && inScope.every((i) => i.settings.queue_mode === "off");

  return (
    <>
      <PageHeader
        title="History"
        description="How findings, hunts and downloads changed over time. Days and hours are UTC."
      />
      <RelatedPages current="/history" />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <Segmented
          label="Resolution"
          options={RESOLUTIONS}
          value={f.hours === null ? "daily" : "hourly"}
          onChange={(v) => set({ hours: v === "daily" ? null : (f.hours ?? DEFAULT_HOURS) })}
        />
        {f.hours === null ? (
          <RangePicker ranges={RANGES} value={f.days} onChange={(days) => set({ days })} />
        ) : (
          <RangePicker
            ranges={HOUR_RANGES}
            value={f.hours}
            unit="hours"
            onChange={(hours) => set({ hours })}
          />
        )}
        <label className={ui.inline}>
          <span>Instance</span>
          <InstanceSelect value={f.instance} onChange={(instance) => set({ instance })} />
        </label>
        <div className={ui.toolbarEnd}>
          {/* The label names what a press does, so no aria-pressed: "Show charts, pressed" would
              contradict itself. The view is in the URL, kept on reload and in a shared link, and
              pushed like the filters, so Back undoes the switch alone. Replaced, it would be
              missing from every earlier entry, and Back would undo it with the last filter. */}
          <Button onClick={() => set({ view: table ? "chart" : "table" })}>
            {table ? "Show charts" : "Show as table"}
          </Button>
        </div>
      </div>

      {history.isPending && (
        <Skeletons className={s.stack} label="Loading history…">
          <Skeleton height="5rem" />
          <Skeleton height="16rem" />
        </Skeletons>
      )}
      {history.isError && (
        <ErrorState
          stale={!!history.data}
          title="Could not load the history"
          error={history.error}
          onRetry={() => void history.refetch()}
        />
      )}
      {history.data && (
        <div className={cx(s.stack, dimmed && s.dimmed)} aria-busy={dimmed || undefined}>
          <SummaryTiles sum={sum} />
          {table ? (
            <DataTable days={days} unit={unit} />
          ) : (
            <>
              <ChartCard
                title="Findings"
                description={`Items per status at the end of each ${unit}. Recorded after every sync and hunt cycle, so the trend starts when predatarr first ran.`}
              >
                {hasFindings ? (
                  <TimeChart
                    days={days}
                    unit={unit}
                    series={FINDINGS}
                    kind="line"
                    label={`Items below target, with no file or that predatarr can't tell per ${unit}, now ${formatCount(sum.attentionNow ?? 0)} needing a fix`}
                  />
                ) : (
                  <EmptyState title="No counts yet">
                    predatarr records them after its first sync of an instance.
                  </EmptyState>
                )}
              </ChartCard>
              <ChartCard
                title={`Searches per ${unit}`}
                description={`Searches asked of the *arr, by the ${unit} the hunt started. The hourly and daily limits apply to this number.`}
              >
                {sum.searches > 0 ? (
                  <TimeChart
                    days={days}
                    unit={unit}
                    series={SEARCHES}
                    kind="stack"
                    label={`Searches per ${unit}, ${formatCount(sum.searches)} in total`}
                  />
                ) : (
                  <EmptyState title="No searches in this period" />
                )}
              </ChartCard>
              <ChartCard
                title="Hunt results"
                description="Of the items a hunt covered, how many were no longer below target when it finished."
              >
                {sum.checked > 0 ? (
                  <TimeChart
                    days={days}
                    unit={unit}
                    series={RESULTS}
                    kind="overlay"
                    label={`Items checked and fixed per ${unit}, ${formatCount(sum.fixed)} of ${formatCount(sum.checked)} fixed`}
                  />
                ) : (
                  <EmptyState title="No finished hunts in this period" />
                )}
              </ChartCard>
              <ChartCard
                title="Download queue"
                description={`Imports and removals completed by queue automation, by the ${unit} they finished.`}
              >
                {anyQueue ? (
                  <TimeChart
                    days={days}
                    unit={unit}
                    series={QUEUE}
                    kind="stack"
                    label={`Queue imports and removals per ${unit}, ${formatCount(sum.imports + sum.removals)} in total`}
                  />
                ) : (
                  <EmptyState title="No queue actions in this period">
                    {queueOff && <QueueOff insts={inScope} />}
                  </EmptyState>
                )}
              </ChartCard>
            </>
          )}
        </div>
      )}
      {f.hours === null && <ComplianceSection days={f.days} instance={f.instance} />}
      {/* Outside the history block: its own request starts at once, and shows even when the
          history fails. */}
      <ForecastSection instance={f.instance} />
      <OutcomesSection range={f} instance={f.instance} />
    </>
  );
}
