/**
 * The share of files that meet their target over time, per instance and per target, with a mark
 * where a rule changed or a version took over (docs/specs/compliance-trend.md).
 */
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, EmptyState, ErrorState, Skeleton, Table, ui } from "../../components/ui";
import { dayLabel } from "../../lib/chart";
import { NO_VALUE } from "../../lib/format";
import { TimeChart, type Series } from "../../components/TimeChart";
import { ChartCard } from "./cards";
import s from "./History.module.css";

type Out = Schemas["ComplianceOut"];
type Line = Schemas["ComplianceSeries"];

interface Day {
  date: string;
  all: number | null;
  other: number | null;
}

/** Files meeting their target as a share of those that have a verdict and a file: ok / (ok +
 *  below + no file). Null where nothing is known or nothing counts. */
export function share(p: Schemas["CompliancePoint"] | null | undefined): number | null {
  if (!p) return null;
  const n = p.ok + p.violation + p.missing;
  return n > 0 ? (100 * p.ok) / n : null;
}

const pct = (v: number | null | undefined) => (v == null ? NO_VALUE : `${v.toFixed(1)}%`);

/** The first and last known share of a line. */
export function ends(line: Line): { first: number | null; last: number | null } {
  const known = line.points.map(share).filter((v): v is number => v !== null);
  return { first: known[0] ?? null, last: known.at(-1) ?? null };
}

/** A value axis that shows the movement: from a round floor below the lowest share up to 100,
 *  in four equal whole steps. */
export function axisOf(values: readonly (number | null)[]): { min: number; max: number } {
  const known = values.filter((v): v is number => v !== null);
  const low = known.length ? Math.min(...known) : 0;
  for (const step of [1, 2, 5, 10, 25]) {
    const min = 100 - 4 * step;
    if (low >= min + step * 0.25 || step === 25) return { min: Math.max(0, min), max: 100 };
  }
  return { min: 0, max: 100 };
}

function Chart({ data, pick }: { data: Out; pick: Line | undefined }) {
  const days: Day[] = data.days.map((date, i) => ({
    date,
    all: share(data.total.points[i]),
    other: pick ? share(pick.points[i]) : null,
  }));
  const series: Series<Day>[] = [
    { key: "all", label: "All files", tone: "s1", value: (d) => d.all },
    ...(pick
      ? [
          {
            key: "other",
            label: pick.name,
            tone: "s2" as const,
            dash: "6 6",
            value: (d: Day) => d.other,
          },
        ]
      : []),
  ];
  const range = axisOf(days.flatMap((d) => [d.all, d.other]));
  return (
    <TimeChart
      days={days}
      series={series}
      kind="line"
      range={range}
      format={pct}
      marks={data.marks.map((m) => ({ date: m.date, label: m.label }))}
      label={`Share of files that meet their target per day, ${pct(ends(data.total).last)} now`}
    />
  );
}

function Row({
  line,
  group,
  shown,
  onShow,
}: {
  line: Line;
  group: string;
  shown: boolean;
  onShow: () => void;
}) {
  const { first, last } = ends(line);
  // Rounded before its sign is read: a change of -0.04 is none, not "-0.0".
  const change = first !== null && last !== null ? Math.round((last - first) * 10) / 10 : null;
  return (
    <tr>
      <td>{line.name}</td>
      <td>{group}</td>
      <td className={ui.num}>{pct(last)}</td>
      <td className={ui.num}>{pct(first)}</td>
      <td className={ui.num}>
        {change === null ? NO_VALUE : `${change > 0 ? "+" : ""}${change.toFixed(1)} points`}
      </td>
      <td>
        <Button size="sm" aria-pressed={shown} onClick={onShow}>
          {shown ? "Hide on chart" : "Show on chart"}
        </Button>
      </td>
    </tr>
  );
}

export function ComplianceSection({ days, instance }: { days: number; instance: number | null }) {
  const q = useQuery({
    queryKey: ["stats", "compliance", days, instance],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stats/compliance", {
          params: { query: { days, ...(instance === null ? {} : { instance }) } },
          signal,
        }),
      ),
    // As the charts beside it: another range keeps this one until it is here.
    placeholderData: keepPreviousData,
  });
  const [shown, setShown] = useState<string | null>(null);
  const data = q.data;
  const lines: [Line, string][] = data
    ? [
        ...data.instances.map((l): [Line, string] => [l, "Instance"]),
        ...data.targets.map((l): [Line, string] => [l, "Target"]),
      ]
    : [];
  const key = (l: Line, g: string) => `${g}:${l.id}`;
  const pick = lines.find(([l, g]) => key(l, g) === shown)?.[0];
  const known = data?.total.points.some((p) => share(p) !== null);
  return (
    <ChartCard
      title="Files meeting their target"
      description="The share of files with a verdict that meet their target (those below it and those with no file count against it; unclear, ignored and excluded files are left out). Dashed lines mark where a target or its assignment changed and where a new version took over. Per target, the trend starts when predatarr first recorded it."
    >
      {q.isPending && <Skeleton height="14rem" />}
      {q.isError && (
        <ErrorState
          title="Could not load the trend"
          stale={!!data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {data && !known && (
        <EmptyState title="No trend yet">
          predatarr records them after its first sync of an instance.
        </EmptyState>
      )}
      {data && known && (
        <>
          <Chart data={data} pick={pick} />
          {data.marks.length > 0 && (
            <ul className={s.marks} aria-label="Changes in this period">
              {data.marks.slice(-8).map((m) => (
                <li key={`${m.at}-${m.label}`}>
                  <span>{dayLabel(m.date, true)}</span> {m.label}
                </li>
              ))}
            </ul>
          )}
          {lines.length > 0 && (
            <div className={ui.tableWrap}>
              <Table aria-label="Shares of files meeting their target">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <th scope="col">Kind</th>
                    <th scope="col" className={ui.num}>
                      Now
                    </th>
                    <th scope="col" className={ui.num}>
                      Start of range
                    </th>
                    <th scope="col" className={ui.num}>
                      Change
                    </th>
                    <th scope="col">
                      <span className="visually-hidden">Chart</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {lines.map(([l, g]) => (
                    <Row
                      key={key(l, g)}
                      line={l}
                      group={g}
                      shown={key(l, g) === shown}
                      onShow={() => setShown(key(l, g) === shown ? null : key(l, g))}
                    />
                  ))}
                </tbody>
              </Table>
            </div>
          )}
        </>
      )}
    </ChartCard>
  );
}
