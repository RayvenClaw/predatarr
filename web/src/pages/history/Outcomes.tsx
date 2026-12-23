import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, type Outcomes } from "../../api/queries";
import {
  cx,
  EmptyState,
  ErrorState,
  Skeleton,
  Skeletons,
  Tile,
  Tiles,
  ui,
  Table,
} from "../../components/ui";
import {
  formatCount as n,
  formatDate,
  formatDuration,
  KIND_LABEL,
  NO_VALUE,
  plural,
} from "../../lib/format";
import { useClock } from "../../lib/clock";
import { ChartCard } from "./cards";
import s from "./History.module.css";
import { daysOf, formatRate, type HistoryFilters } from "./model";

function OutcomeTiles({ o }: { o: Outcomes }) {
  const sum = o.summary;
  const ttf = o.time_to_fix;
  const credited = [
    sum.fixed_by_hunt && `${n(sum.fixed_by_hunt)} by hunts`,
    sum.fixed_by_queue && `${n(sum.fixed_by_queue)} by the download queue`,
    sum.fixed_by_subtitle && `${n(sum.fixed_by_subtitle)} by subtitle downloads`,
    sum.fixed_elsewhere && `${n(sum.fixed_elsewhere)} elsewhere`,
  ].filter(Boolean);
  return (
    <Tiles label="Outcome figures">
      <Tile
        label="Findings fixed"
        value={n(sum.fixed)}
        note={credited.length ? `${credited.join(", ")}.` : `${n(sum.opened)} new findings.`}
      />
      <Tile
        label="Median time to fix"
        value={ttf.median_secs == null ? NO_VALUE : formatDuration(ttf.median_secs)}
        note={
          ttf.p90_secs == null
            ? "No fixes in this period."
            : `9 in 10 took ${formatDuration(ttf.p90_secs)} or less.`
        }
      />
      <Tile
        label="Searches per hunt fix"
        value={sum.searches_per_hunt_fix == null ? NO_VALUE : sum.searches_per_hunt_fix.toFixed(1)}
        note={`${plural(sum.searches, "search", "searches")}, ${n(sum.fixed_by_hunt)} fixed by a hunt.`}
      />
      <Tile
        label="Still open"
        value={n(sum.open_now)}
        note="Findings still below target or without a file."
      />
    </Tiles>
  );
}

function ByKind({ o }: { o: Outcomes }) {
  if (o.time_to_fix.by_kind.length === 0) {
    return <EmptyState title="No fixes in this period" />;
  }
  return (
    <div className={ui.tableWrap}>
      <Table>
        <caption className="visually-hidden">Median time to fix by problem</caption>
        <thead>
          <tr>
            <th scope="col">Problem</th>
            <th scope="col" className={ui.num}>
              Fixes
            </th>
            <th scope="col" className={ui.num}>
              Median time
            </th>
          </tr>
        </thead>
        <tbody>
          {o.time_to_fix.by_kind.map((k) => (
            <tr key={k.kind}>
              <th scope="row">{KIND_LABEL[k.kind] ?? k.kind}</th>
              <td className={ui.num}>{n(k.count)}</td>
              <td className={ui.num}>{formatDuration(k.median_secs)}</td>
            </tr>
          ))}
        </tbody>
      </Table>
    </div>
  );
}

function Targets({ o }: { o: Outcomes }) {
  if (o.targets.length === 0) {
    return <EmptyState title="No findings in this period" />;
  }
  return (
    <div className={ui.tableWrap}>
      <Table>
        <caption className="visually-hidden">Searches spent per target</caption>
        <thead>
          <tr>
            <th scope="col">Target</th>
            <th scope="col" className={ui.num}>
              Open
            </th>
            <th scope="col" className={ui.num}>
              Fixed
            </th>
            <th scope="col" className={ui.num}>
              Searches
            </th>
            <th scope="col" className={ui.num}>
              On open findings
            </th>
            <th scope="col" className={ui.num}>
              Given up
            </th>
            <th
              scope="col"
              className={ui.num}
              title="Imported again and again without a fix, so no longer searched"
            >
              Loops
            </th>
          </tr>
        </thead>
        <tbody>
          {o.targets.map((t) => (
            <tr key={t.target_id ?? "none"}>
              <th scope="row">
                {t.target_id != null && t.name != null ? (
                  <Link to={`/targets/${t.target_id}`}>{t.name}</Link>
                ) : (
                  (t.name ?? "Deleted target")
                )}
              </th>
              <td className={ui.num}>{n(t.open)}</td>
              <td className={ui.num}>{n(t.fixed)}</td>
              <td className={ui.num}>{n(t.searches)}</td>
              <td className={cx(ui.num, t.unresolved_searches > 0 && s.warn)}>
                {n(t.unresolved_searches)}
              </td>
              <td className={ui.num}>{n(t.exhausted)}</td>
              <td className={cx(ui.num, t.looping > 0 && s.warn)}>{n(t.looping)}</td>
            </tr>
          ))}
        </tbody>
      </Table>
    </div>
  );
}

/**
 * The *arr knows predatarr's indexers as one entry per protocol. The server names the real one from
 * its own record of the download; what still carries the entry's name has no such record.
 */
const indexerName = (name: string) =>
  /^(Usenet|Torrent) indexers \(predatarr\)$/.test(name)
    ? `Not known (${name.split(" ")[0]?.toLowerCase()}, before it was recorded)`
    : name;

function Indexers({ o }: { o: Outcomes }) {
  if (o.indexers.length === 0) {
    return (
      <EmptyState title="No grabs in this period">
        Grabs are recorded when the *arr reports a release for an item predatarr searched.
      </EmptyState>
    );
  }
  return (
    <div className={ui.tableWrap}>
      <Table>
        <caption className="visually-hidden">Grabs and their results per indexer</caption>
        <thead>
          <tr>
            <th scope="col">Indexer</th>
            <th scope="col" className={ui.num}>
              Grabs
            </th>
            <th scope="col" className={ui.num}>
              Fixed
            </th>
            <th scope="col" className={ui.num}>
              Still below target
            </th>
            <th
              scope="col"
              className={ui.num}
              title="Imported, but the file could not be judged yet"
            >
              Not judged yet
            </th>
            <th scope="col" className={ui.num}>
              Failed
            </th>
            <th scope="col" className={ui.num}>
              Stalled
            </th>
            <th scope="col" className={ui.num}>
              Pending
            </th>
            <th scope="col" className={ui.num}>
              Fix rate
            </th>
          </tr>
        </thead>
        <tbody>
          {o.indexers.map((i) => (
            <tr key={i.indexer}>
              <th scope="row">{indexerName(i.indexer)}</th>
              <td className={ui.num}>{n(i.grabs)}</td>
              <td className={ui.num}>{n(i.fixed)}</td>
              <td className={ui.num}>{n(i.no_fix)}</td>
              <td className={ui.num}>{n(i.unverified)}</td>
              <td className={ui.num}>{n(i.failed)}</td>
              <td className={ui.num}>{n(i.stalled)}</td>
              <td className={ui.num}>{n(i.pending)}</td>
              <td className={ui.num}>{i.fix_rate == null ? NO_VALUE : formatRate(i.fix_rate)}</td>
            </tr>
          ))}
        </tbody>
      </Table>
    </div>
  );
}

/** What hunts achieved: time to fix, cost per fix, targets and indexers. */
export function OutcomesSection({
  range,
  instance,
}: {
  range: Pick<HistoryFilters, "days" | "hours">;
  instance: number | null;
}) {
  // The clock re-renders only this section; the key changes once an hour at most.
  const days = daysOf(range, useClock());
  const q = useQuery({
    queryKey: [...keys.outcomes, { days, instance }],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stats/outcomes", {
          params: { query: { days, ...(instance !== null ? { instance } : {}) } },
          signal,
        }),
      ),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });
  // Its own range may still load after the history above has its new one.
  const dimmed = q.isFetching && q.isPlaceholderData;
  return (
    <section
      className={cx(s.stack, dimmed && s.dimmed)}
      aria-labelledby="outcomes-title"
      aria-busy={dimmed || undefined}
    >
      <div className={s.head}>
        <h2 id="outcomes-title">Outcomes</h2>
        <p className={ui.hint}>
          What the hunts achieved. Time to fix runs from when predatarr first saw a finding to the
          first check that found it fine
          {q.data?.recorded_since ? `; recording began ${formatDate(q.data.recorded_since)}` : ""}.
        </p>
      </div>
      {q.isPending && (
        <Skeletons label="Loading outcomes…">
          <Skeleton height="5rem" />
        </Skeletons>
      )}
      {q.isError && (
        <ErrorState
          stale={!!q.data}
          title="Could not load the outcomes"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data && (
        <>
          <OutcomeTiles o={q.data} />
          <ChartCard
            level={3}
            title="Time to fix"
            description="Median per problem. An item with several problems counts under each."
          >
            <ByKind o={q.data} />
          </ChartCard>
          <ChartCard
            level={3}
            title="Targets"
            description="Searches spent on findings of each target, worst first. “On open findings” is what was spent without a fix so far."
          >
            <Targets o={q.data} />
          </ChartCard>
          <ChartCard
            level={3}
            title="Indexers"
            description="Where grabbed releases came from and whether they fixed the item. A search goes to every indexer, so only grabs can be told apart."
          >
            <Indexers o={q.data} />
          </ChartCard>
        </>
      )}
    </section>
  );
}
