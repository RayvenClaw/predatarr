import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { useInstances, type Instance } from "../../api/queries";
import { RangePicker } from "../../components/RangePicker";
import { TimeChart, type Series } from "../../components/TimeChart";
import {
  Card,
  Chip,
  EmptyState,
  ErrorState,
  HelpTerms,
  Loading,
  PageHeader,
  PageHelp,
  ReleaseName,
  RelTime,
  Tile,
  Tiles,
  cx,
  ui,
  Table,
} from "../../components/ui";
import { formatCount, formatShare, plural } from "../../lib/format";
import { FilterDiagnostics } from "./FilterDiagnostics";
import { FilterRules, FilterTester } from "./FilterTester";
import s from "./Indexers.module.css";
import { RULES, ruleText } from "./queries";

type Report = Schemas["FilterReport"];
type Day = Schemas["FilterDay"] & { date: string };

const RANGES = [7, 30, 90] as const;

const MODES: Record<Report["mode"], { label: string; tone: "ok" | "warn" | "outline" }> = {
  off: { label: "Off", tone: "outline" },
  log: { label: "Only recording", tone: "warn" },
  on: { label: "Removing", tone: "ok" },
};

const SERIES: Series<Day>[] = [
  {
    key: "quality",
    label: RULES.quality_not_allowed,
    tone: "s1",
    value: (d) => d.quality_not_allowed,
  },
  {
    key: "score",
    label: RULES.below_min_format_score,
    tone: "s2",
    value: (d) => d.below_min_format_score,
  },
  { key: "upgrade", label: RULES.not_an_upgrade, tone: "s3", value: (d) => d.not_an_upgrade },
  { key: "size", label: RULES.size_limit, tone: "s4", value: (d) => d.size_limit },
  { key: "words", label: RULES.release_profile, tone: "s5", value: (d) => d.release_profile },
  { key: "kept", label: "Kept", tone: "context", value: (d) => d.judged - d.removed },
];

/** Every day of the range, oldest first, with zeros where nothing was judged. */
export function fillDays(rows: Schemas["FilterDay"][], days: number, today: number): Day[] {
  const by = new Map(rows.map((r) => [r.day, r]));
  return Array.from({ length: days }, (_, i) => {
    const day = today - days + 1 + i;
    const date = new Date(day * 86_400_000).toISOString().slice(0, 10);
    const r = by.get(day);
    return {
      date,
      day,
      judged: r?.judged ?? 0,
      removed: r?.removed ?? 0,
      kept_unknown: r?.kept_unknown ?? 0,
      kept_guard: r?.kept_guard ?? 0,
      quality_not_allowed: r?.quality_not_allowed ?? 0,
      below_min_format_score: r?.below_min_format_score ?? 0,
      not_an_upgrade: r?.not_an_upgrade ?? 0,
      size_limit: r?.size_limit ?? 0,
      release_profile: r?.release_profile ?? 0,
    };
  });
}

function useReport(id: number, days: number) {
  return useQuery({
    queryKey: ["release-filter", id, days],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/release-filter", {
          params: { path: { id }, query: { days } },
          signal,
        }),
      ),
    refetchInterval: 30_000,
    // Another range keeps the cards (dimmed) until its answer is in, instead of a spinner each.
    placeholderData: keepPreviousData,
  });
}

function InstanceFilter({ inst, days }: { inst: Instance; days: number }) {
  const report = useReport(inst.id, days);
  const r = report.data;
  const filled = r ? fillDays(r.days, days, r.today) : [];
  const sum = (k: keyof Schemas["FilterDay"]) => filled.reduce((n, d) => n + d[k], 0);
  const judged = sum("judged");
  const removed = sum("removed");
  const recording = r?.mode === "log";
  const dimmed = report.isFetching && report.isPlaceholderData;
  return (
    <Card aria-label={`Release filter of ${inst.name}`} aria-busy={dimmed || undefined}>
      <div className={cx(s.stack, dimmed && s.dimmed)}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>
          <Link to={`/instances/${inst.id}`}>{inst.name}</Link>{" "}
          {r && <Chip tone={MODES[r.mode].tone}>{MODES[r.mode].label}</Chip>}
        </h2>
        {report.isPending && <Loading />}
        {report.isError && (
          <ErrorState
            stale={!!report.data}
            error={report.error}
            onRetry={() => void report.refetch()}
          />
        )}
        {r?.mode === "off" && (
          <p className={cx(ui.muted, ui.flush)}>
            Off: every release reaches the instance. Switch it on under{" "}
            <Link to={`/instances/${inst.id}`}>the instance's settings</Link>; it starts by only
            recording.
          </p>
        )}
        {r && r.mode !== "off" && (
          <>
            <Tiles label={`Releases judged for ${inst.name}`}>
              <Tile
                label="Judged"
                value={formatCount(judged)}
                note={`Over the last ${plural(days, "day")}.`}
              />
              <Tile
                label={recording ? "Would be removed" : "Removed"}
                value={formatCount(removed)}
                note={judged > 0 ? formatShare(removed, judged) : "Nothing judged yet."}
              />
              <Tile
                label="Kept, not sure"
                value={formatCount(sum("kept_unknown"))}
                note="Something about them could not be judged for certain."
              />
            </Tiles>
            {judged > 0 ? (
              <TimeChart
                days={filled}
                series={SERIES}
                kind="stack"
                label={`Releases per day for ${inst.name}: ${formatCount(removed)} of ${formatCount(judged)} ${recording ? "would be removed" : "removed"}`}
              />
            ) : (
              <EmptyState title="Nothing judged in this period">
                Releases are judged when Radarr or Sonarr search through predatarr's entries.
              </EmptyState>
            )}
            <Recent report={r} name={inst.name} />
            <Engine report={r} />
            <FilterRules id={inst.id} />
            <FilterDiagnostics id={inst.id} />
            <FilterTester id={inst.id} recording={recording} />
          </>
        )}
      </div>
    </Card>
  );
}

function Recent({ report, name }: { report: Report; name: string }) {
  if (report.recent.length === 0) return null;
  return (
    <details>
      <summary>
        {report.mode === "log" ? "Would have removed" : "Removed"} lately (
        {formatCount(report.recent.length)})
      </summary>
      <div className={ui.tableWrap}>
        <Table aria-label={`Recently removed releases of ${name}`}>
          <thead>
            <tr>
              <th scope="col">Release</th>
              <th scope="col">Why</th>
              <th scope="col">When</th>
            </tr>
          </thead>
          <tbody>
            {report.recent.map((x, i) => (
              <tr key={`${x.at}-${i}`}>
                <td className={s.release}>
                  <ReleaseName text={x.title} />
                </td>
                <td>
                  {ruleText(x.rule)}
                  {x.would && report.mode === "on" && (
                    <span className={ui.hint}> Only recorded: judged by the item it names.</span>
                  )}
                </td>
                <td>
                  <RelTime at={x.at} />
                </td>
              </tr>
            ))}
          </tbody>
        </Table>
      </div>
    </details>
  );
}

function Engine({ report }: { report: Report }) {
  const e = report.engine;
  if (!e) {
    return (
      <p className={cx(ui.hint, ui.flush)}>
        The filter is being rebuilt after a change. This takes a moment.
      </p>
    );
  }
  const unknown = e.unsupported.reduce((n, u) => n + u.count, 0);
  return (
    <div className={s.stack}>
      <p className={cx(ui.hint, ui.flush)}>
        Judged with {plural(e.profiles_in_use, "quality profile")} in use (of {e.profiles}) and{" "}
        {plural(e.formats, "custom format")}.{" "}
        {report.upgrades
          ? "Releases that are no upgrade of the item's file are removed too."
          : "Upgrades are not judged."}
      </p>
      {e.profiles_in_use === 0 && (
        <p className={cx(ui.hint, ui.flush)}>
          No quality profile is known yet: nothing is removed until the next library sync.
        </p>
      )}
      {unknown > 0 && (
        <p className={cx(ui.hint, ui.flush)}>
          Never judged ({plural(unknown, "condition")}, these count as “not sure”):{" "}
          {e.unsupported
            .map((u) => `${u.implementation.replace(/Specification$/, "")} ×${u.count}`)
            .join(", ")}
          .
        </p>
      )}
      {e.broken.length > 0 && (
        <p className={cx(ui.hint, ui.flush)}>
          Patterns predatarr cannot run, in: {e.broken.join(", ")}.
        </p>
      )}
      {e.runaway_patterns > 0 && (
        <p className={cx(ui.hint, ui.flush)}>
          {plural(e.runaway_patterns, "pattern")} took too long and{" "}
          {e.runaway_patterns === 1 ? "is" : "are"} skipped until the next sync.
        </p>
      )}
    </div>
  );
}

export function ReleaseFilterPage() {
  const instances = useInstances();
  const [days, setDays] = useState<number>(30);
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Smart indexing flow", to: "/smart-indexing" }]}
        title="Release filter"
        description="Releases each instance would reject anyway are removed before they reach it. Only releases predatarr is sure about are removed."
      />
      <PageHelp>
        <HelpTerms
          terms={[
            [
              "Nothing to order",
              "The filter has no rule list to arrange. Each check answers yes, no or unknown, and only a definite no removes a release.",
            ],
            [
              "Sure or unsure",
              "A release is removed only when predatarr is sure the instance would reject it. One profile that surely wants it keeps it, whatever the others cannot decide.",
            ],
            [
              "Log mode",
              "The instance only records. The counts show what would have been removed, and nothing is.",
            ],
            [
              "Try a title",
              "Under each instance, paste a release name to see which profile allowed or refused it, and why.",
            ],
          ]}
        />
      </PageHelp>
      {/* The range only picks what the charts of a running filter show. */}
      {instances.data?.some((i) => i.settings.filter_mode !== "off") && (
        <div className={ui.toolbar} role="toolbar" aria-label="Filters">
          <RangePicker ranges={RANGES} value={days} onChange={setDays} />
        </div>
      )}
      {instances.isPending && <Loading />}
      {instances.isError && (
        <ErrorState
          stale={!!instances.data}
          error={instances.error}
          onRetry={() => void instances.refetch()}
        />
      )}
      {instances.data?.length === 0 && (
        <Card>
          <EmptyState title="No instances yet">Add a Radarr or Sonarr instance first.</EmptyState>
        </Card>
      )}
      <div className={s.stack}>
        {instances.data?.map((i) => (
          <InstanceFilter key={i.id} inst={i} days={days} />
        ))}
      </div>
    </>
  );
}
