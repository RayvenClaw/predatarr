import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import {
  keys,
  type Forecast,
  type ForecastEstimate,
  type ForecastScenario,
  type InstanceForecast,
} from "../../api/queries";
import {
  Alert,
  Card,
  cx,
  EmptyState,
  ErrorState,
  Skeleton,
  Skeletons,
  Table,
  Tile,
  Tiles,
  ui,
} from "../../components/ui";
import { formatCount as n, formatDuration, NO_VALUE, plural } from "../../lib/format";
import { ChartCard } from "./cards";
import s from "./History.module.css";
import {
  formatDays,
  formatLever,
  formatRate,
  formatSetting,
  heldNotes,
  LIMIT_LABEL,
  sameEstimate,
} from "./model";

/** What the whole backlog comes to, or why that cannot be said. */
function backlogTile(f: InstanceForecast) {
  const e = f.estimate;
  const fixes = e.fixes_per_day ?? 0;
  if (e.trend === "growing") {
    return {
      value: <span className={s.worded}>Not shrinking</span>,
      note: `About ${n(Math.round(f.new_per_day))} new findings a usual day, ${n(Math.round(fixes + f.other_fixes_per_day))} fixed.`,
    };
  }
  if (e.trend === "unknown") {
    return { value: NO_VALUE, note: "Too few fixes in these days to tell." };
  }
  return {
    value: e.clear_days == null ? NO_VALUE : formatDays(e.clear_days),
    note: `About ${n(Math.round(fixes + f.other_fixes_per_day))} fixed a day, ${n(Math.round(f.new_per_day))} new.`,
  };
}

/** "grew by about 13 a day" / "shrank by about 80 a day". */
function pace(perDay: number) {
  const v = n(Math.round(Math.abs(perDay)));
  return perDay >= 0 ? `grew by about ${v} a day` : `shrank by about ${v} a day`;
}

/** The estimate against the measured counts, when they do not agree. */
function CheckNote({ f }: { f: InstanceForecast }) {
  const c = f.check;
  if (!c || c.predicted_per_day == null) return null;
  if (c.verdict !== "disagrees" && c.verdict !== "slower") return null;
  const expected = pace(c.predicted_per_day).replace("grew", "grows").replace("shrank", "shrinks");
  return (
    <Alert tone="warn" icon="!">
      <strong>
        {c.verdict === "disagrees" ? "The counts say otherwise" : "Slower than estimated"}
      </strong>
      <span>
        The estimate expects the backlog {expected}, but over the last {plural(c.days, "day")} it{" "}
        {pace(c.measured_per_day)} ({n(c.from_open)} → {n(c.to_open)}
        {c.jumps > 0 ? `, ${plural(c.jumps, "jump")} from rule changes left out` : ""}). Fixes may
        be lagging behind grabs, or new findings come faster than a usual day shows.
      </span>
    </Alert>
  );
}

/** Why `limited_by` holds the round, in the terms of this instance. */
function limitNote(f: InstanceForecast) {
  switch (f.estimate.limited_by) {
    case "cooldown":
      return `A round ends before items may be searched again, after ${formatDuration(f.cooldown_secs)}. Higher search limits add little.`;
    case "pace":
      return `The busiest recent day had ${plural(f.peak_per_day, "search", "searches")}, well under the limits. Something else held them: the *arr's queue, slow searches, or the cooldown.`;
    case "indexers":
      return "Each search costs at least one query on the linked indexers.";
    case "daily_upgrade_cap":
      return "It counts real upgrades, so what it allows depends on how many searches grab.";
    default:
      return `${plural(Math.round(f.estimate.searches_per_day), "search", "searches")} a day allowed, ${n(Math.round(f.recent_per_day))} a day lately.`;
  }
}

function Scenarios({ f }: { f: InstanceForecast }) {
  const gains = f.scenarios.filter((c) => !sameEstimate(c.estimate, f.estimate));
  return (
    <>
      <div className={ui.tableWrap}>
        <Table>
          <caption className="visually-hidden">
            What one changed setting would do for {f.name}
          </caption>
          <thead>
            <tr>
              <th scope="col">If you change</th>
              <th scope="col">To</th>
              <th scope="col" className={ui.num}>
                One round
              </th>
              <th scope="col" className={ui.num}>
                Whole backlog
              </th>
              <th scope="col">Then held by</th>
            </tr>
          </thead>
          <tbody>
            {f.scenarios.map((c) => (
              <ScenarioRow key={c.setting} c={c} now={f.estimate} />
            ))}
          </tbody>
        </Table>
      </div>
      <p className={ui.hint}>
        {gains.length === 0
          ? "None of these would change the estimate. "
          : "The rest of the limits stay as they are. "}
        Change them in the{" "}
        <Link to={`/instances/${f.instance_id}?tab=settings`}>settings of {f.name}</Link>.
      </p>
    </>
  );
}

/** A figure of a changed setting, or that it stays what it is. */
function Change({ to, now }: { to?: number | null; now?: number | null }) {
  if (sameEstimate({ round_days: to }, { round_days: now })) return <>No change</>;
  return <>{to == null ? NO_VALUE : formatDays(to)}</>;
}

function ScenarioRow({ c, now }: { c: ForecastScenario; now: ForecastEstimate }) {
  return (
    <tr>
      <th scope="row">{formatLever(c.setting)}</th>
      <td>
        {formatSetting(c.setting, c.from)} → {formatSetting(c.setting, c.to)}
      </td>
      <td className={ui.num}>
        <Change to={c.estimate.round_days} now={now.round_days} />
      </td>
      <td className={ui.num}>
        <Change to={c.estimate.clear_days} now={now.clear_days} />
      </td>
      <td>{LIMIT_LABEL[c.estimate.limited_by] ?? c.estimate.limited_by}</td>
    </tr>
  );
}

function InstanceCard({ f }: { f: InstanceForecast }) {
  const e = f.estimate;
  const held = heldNotes(f.held);
  const title = <h3 className={cx(ui.cardTitle, ui.flush)}>{f.name}</h3>;
  const notCounted = held.length > 0 && (
    <p className={ui.hint}>
      Not counted, because the hunt would not search them: {held.join(", ")}.
    </p>
  );
  if (e.trend === "clear" || e.trend === "off") {
    return (
      <Card className={s.card}>
        {title}
        <p>
          {e.trend === "clear"
            ? "Nothing waits for a search."
            : `Hunting is off, so ${plural(f.waiting, "finding")} ${f.waiting === 1 ? "waits" : "wait"} without an end in sight.`}
        </p>
        {notCounted}
      </Card>
    );
  }
  const tile = backlogTile(f);
  const comesBack = e.round_days != null && e.round_days * 86_400 > f.cooldown_secs;
  return (
    <Card className={s.card}>
      {title}
      <Tiles flat label={`Forecast for ${f.name}`}>
        <Tile label="Whole backlog" value={tile.value} note={tile.note} />
        <Tile
          label="One round"
          value={e.round_days == null ? NO_VALUE : formatDays(e.round_days)}
          note={`Every waiting finding searched once, ${n(Math.round(e.items_per_day))} a day.`}
        />
        <Tile
          label="Waiting"
          value={n(f.waiting)}
          note={`${n(f.cooling)} in cooldown, ${n(f.never_searched)} never searched.`}
        />
        <Tile
          label="Held by"
          value={<span className={s.limit}>{LIMIT_LABEL[e.limited_by] ?? e.limited_by}</span>}
          note={limitNote(f)}
        />
      </Tiles>
      <CheckNote f={f} />
      {comesBack && (
        <p className={ui.hint}>
          The first items come back after {formatDuration(f.cooldown_secs)}, before the round ends,
          and the biggest gains go first, so the last findings may wait longer than this.
        </p>
      )}
      {notCounted}
      <Scenarios f={f} />
    </Card>
  );
}

function Budget({ data }: { data: Forecast }) {
  if (data.targets.length === 0) {
    return <EmptyState title="No searches in these days" />;
  }
  return (
    <div className={ui.tableWrap}>
      <Table>
        <caption className="visually-hidden">Share of the searches per target</caption>
        <thead>
          <tr>
            <th scope="col">Target</th>
            <th scope="col" className={ui.num}>
              Searches
            </th>
            <th scope="col" className={ui.num}>
              Share
            </th>
            <th scope="col" className={ui.num}>
              Fixed by hunts
            </th>
            <th scope="col" className={ui.num}>
              Searches per fix
            </th>
            <th scope="col" className={ui.num}>
              Still open
            </th>
          </tr>
        </thead>
        <tbody>
          {data.targets.map((t) => (
            <tr key={t.target_id ?? "none"}>
              <th scope="row">
                {t.target_id != null && t.name != null ? (
                  <Link to={`/targets/${t.target_id}`}>{t.name}</Link>
                ) : (
                  (t.name ?? "Deleted target")
                )}
              </th>
              <td className={ui.num}>{n(Math.round(t.searches))}</td>
              <td className={ui.num}>{formatRate(t.share)}</td>
              <td className={cx(ui.num, t.fixed === 0 && s.warn)}>{n(t.fixed)}</td>
              <td className={ui.num}>
                {t.fixed === 0 ? NO_VALUE : (t.searches / t.fixed).toFixed(1)}
              </td>
              <td className={ui.num}>{n(t.open)}</td>
            </tr>
          ))}
        </tbody>
      </Table>
    </div>
  );
}

/** How long the backlog takes, what holds it and what a change would do (SPEC §7.12). */
export function ForecastSection({ instance }: { instance: number | null }) {
  const q = useQuery({
    queryKey: [...keys.forecast, { instance }],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stats/forecast", {
          params: { query: instance !== null ? { instance } : {} },
          signal,
        }),
      ),
    // It reads whole weeks: nothing here moves between two polls of the charts.
    refetchInterval: 300_000,
  });
  const days = q.data?.window_days ?? 30;
  return (
    <section className={s.stack} aria-labelledby="forecast-title">
      <div className={s.head}>
        <h2 id="forecast-title">Backlog forecast</h2>
        <p className={ui.hint}>
          How long the waiting findings take at the current limits, going by the last {days} days
          whatever range is picked above. An estimate: past results stand in for future ones, and
          findings with no release at all look like slow ones.
        </p>
      </div>
      {q.isPending && (
        <Skeletons label="Loading the forecast…">
          <Skeleton height="5rem" />
        </Skeletons>
      )}
      {q.isError && (
        <ErrorState
          stale={!!q.data}
          title="Could not load the forecast"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data && (
        <>
          {q.data.instances.map((f) => (
            <InstanceCard key={f.instance_id} f={f} />
          ))}
          <ChartCard
            level={3}
            title="Search budget by target"
            description={`Who spent the searches of the last ${days} days. A hunt's searches are split evenly over its items, and an item counts under the target it has now.`}
          >
            <Budget data={q.data} />
          </ChartCard>
        </>
      )}
    </section>
  );
}
