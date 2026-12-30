import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { HuntStatusBlock } from "../../components/HuntStatus";
import { KindMark } from "../../components/KindMark";
import { keys, useInstances, type Instance, type InstanceStats } from "../../api/queries";
import {
  InstanceAlerts,
  InstanceButtons,
  InstanceState,
  SyncProgress,
  SyncSummary,
} from "../../components/InstanceControls";
import {
  Button,
  buttonClass,
  cx,
  Card,
  EmptyState,
  ErrorState,
  PageHeader,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import { useLiveStatus } from "../../lib/events";
import { formatCount, KIND_LABEL, KINDS, plural, STATUS_LABEL, STATUSES } from "../../lib/format";
import { ArrangeHint, useArrange } from "./Arrange";
import s from "./Dashboard.module.css";
import { DiscoveryCard, useDiscoveryShown } from "./DiscoveryCard";
import { GettingStarted, useGuideHidden, WaitingForYou } from "./GettingStarted";
import { ProblemsCard } from "./ProblemsCard";
import { SavedViewsCard } from "./SavedViews";
import { CARD_MIN_REM, instanceCard } from "./layout";
import { appName } from "../../lib/apps";

/**
 * The statuses the kind tiles count (and Blocked counts violations only): their links filter the
 * same way, or an ignored item with the kind would show up in a list the tile did not count.
 */
const ACTIONABLE = "violation,missing";

function findingsLink(instanceId: number, extra: Record<string, string>) {
  const p = new URLSearchParams({ instance: String(instanceId), ...extra });
  return `/findings?${p.toString()}`;
}

/**
 * Every item of the instance in one bar, a segment per status in the legend's colours, so the
 * share that misses its target shows at a glance. The legend below carries the numbers.
 */
function StatusBar({ statuses }: { statuses: InstanceStats["statuses"] }) {
  const total = STATUSES.reduce((n, st) => n + (statuses[st] ?? 0), 0);
  if (total === 0) return null;
  return (
    <div className={s.bar} aria-hidden="true">
      {STATUSES.map((st) =>
        statuses[st] ? (
          <span
            key={st}
            className={cx(s.segment, s[`tone-${st}`])}
            style={{ flexGrow: statuses[st] }}
          />
        ) : null,
      )}
    </div>
  );
}

function InstanceCard({
  inst,
  stats,
  countsFailed,
}: {
  inst: Instance;
  stats?: InstanceStats;
  /** /stats failed and holds nothing to show: say so instead of loading shapes that never end. */
  countsFailed: boolean;
}) {
  return (
    <Card className={s.instance} aria-labelledby={`inst-${inst.id}`}>
      {/* Each child below is one row of the grid's subgrid, so the sections of cards side by
          side line up; there are six, as `.instance` in Dashboard.module.css spans. */}
      <div className={s.top}>
        <div className={cx(ui.cardHeader, s.header)}>
          <KindMark kind={inst.kind} />
          <div className={s.title}>
            <h2 id={`inst-${inst.id}`} className={s.name}>
              <Link to={`/instances/${inst.id}`}>{inst.name}</Link>
            </h2>
            <span className={ui.hint}>
              {appName(inst.kind)}
              {inst.version && ` ${inst.version}`} · {plural(inst.items, "item")}
            </span>
          </div>
          <InstanceState inst={inst} />
        </div>
        <InstanceAlerts inst={inst} linkToEdit />
        <SyncProgress inst={inst} />
      </div>

      {stats ? (
        <>
          <div>
            <h3 className={cx(ui.eyebrow, s.groupTitle)}>By status</h3>
            <StatusBar statuses={stats.statuses} />
            <ul className={s.counts}>
              {STATUSES.map((st) => (
                <li key={st}>
                  <Link
                    className={cx(s.count, !stats.statuses[st] && s.zero)}
                    to={findingsLink(inst.id, { status: st })}
                  >
                    <span className={cx(s.dot, s[`tone-${st}`])} aria-hidden="true" />
                    <span className={s.countValue}>
                      {formatCount(stats.statuses[st] ?? 0)}
                    </span>{" "}
                    <span className={s.countLabel}>{STATUS_LABEL[st]}</span>
                  </Link>
                </li>
              ))}
            </ul>
          </div>
          <div>
            <h3 className={cx(ui.eyebrow, s.groupTitle)}>Needs fixing</h3>
            <ul className={s.counts}>
              {KINDS.map((k) => (
                <li key={k}>
                  <Link
                    className={cx(s.count, !stats.kinds[k] && s.zero)}
                    to={findingsLink(inst.id, { status: ACTIONABLE, kind: k })}
                  >
                    <span className={s.countValue}>{formatCount(stats.kinds[k] ?? 0)}</span>{" "}
                    <span className={s.countLabel}>{KIND_LABEL[k]}</span>
                  </Link>
                </li>
              ))}
              <li>
                <Link
                  className={cx(s.count, !stats.blocked && s.zero)}
                  to={findingsLink(inst.id, { status: "violation", blocked: "true" })}
                >
                  <span className={s.countValue}>{formatCount(stats.blocked)}</span>{" "}
                  <span className={s.countLabel}>Blocked</span>
                </Link>
              </li>
            </ul>
          </div>
        </>
      ) : countsFailed ? (
        <p className={cx(ui.hint, s.countsSlot)}>Counts unavailable.</p>
      ) : (
        <Skeletons className={s.countsSlot} label={`Loading the counts of ${inst.name}…`}>
          <Skeleton height="5rem" />
          <Skeleton height="5rem" />
        </Skeletons>
      )}

      <SyncSummary inst={inst} />

      <section aria-label={`Hunting on ${inst.name}`} className={s.hunting}>
        <h3 className={cx(ui.eyebrow, s.groupTitle)}>Hunting</h3>
        <HuntStatusBlock inst={inst} />
      </section>

      <div className={s.footer}>
        <InstanceButtons inst={inst} quiet />
        <Link className={cx(buttonClass("ghost", "sm"), ui.ghostEnd)} to={`/instances/${inst.id}`}>
          Details <span aria-hidden="true">→</span>
        </Link>
      </div>
    </Card>
  );
}

export function DashboardPage() {
  const instances = useInstances({ poll: true });
  // Read while rendering, so a dropped stream starts the faster poll at once.
  const live = useLiveStatus() === "open";
  const stats = useQuery({
    queryKey: keys.stats,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/stats", { signal })),
    // Not at sync speed: the counts scan every item, and a sync changes them only when it ends.
    // Live, item.updated and hunt.updated refresh them; without the stream the end of a sync
    // shows within 10 s.
    refetchInterval: live ? 60_000 : 10_000,
  });
  // /stats answers for every instance, so one it has no entry for came after it (added in
  // another tab, say, which instance.status shows without touching the counts). Fetch them once
  // more rather than leave that card loading until the next poll; once per such set, so an
  // instance removed meanwhile, which the server no longer counts, does not ask again each time
  // the list changes.
  const behind =
    stats.isSuccess && !stats.isFetching && stats.dataUpdatedAt < instances.dataUpdatedAt
      ? (instances.data ?? [])
          .filter((i) => !stats.data.some((x) => x.instance_id === i.id))
          .map((i) => i.id)
          .join(",")
      : "";
  const asked = useRef("");
  const { refetch: refetchStats } = stats;
  useEffect(() => {
    if (!behind || behind === asked.current) return;
    asked.current = behind;
    void refetchStats();
  }, [behind, refetchStats]);

  const [editing, setEditing] = useState(false);
  const discoveryShown = useDiscoveryShown();
  const byCard = new Map((instances.data ?? []).map((i) => [instanceCard(i.id), i]));
  const { cards, setGrid, item, customized, reset } = useArrange(
    [...byCard.keys(), "discovery"],
    editing,
    discoveryShown ? [] : ["discovery"],
  );
  const hasCards = !!instances.data?.length;
  const [guideHidden, hideGuide] = useGuideHidden();

  return (
    <>
      <PageHeader
        title="Dashboard"
        description="What needs you, and how each of your apps is doing."
        actions={
          hasCards &&
          (editing ? (
            <>
              {customized && (
                <Button variant="ghost" onClick={reset}>
                  Reset layout
                </Button>
              )}
              <Button variant="primary" onClick={() => setEditing(false)}>
                Done
              </Button>
            </>
          ) : (
            <Button onClick={() => setEditing(true)}>Edit layout</Button>
          ))
        }
      />
      {instances.isPending && (
        <Skeletons className={s.grid} label="Loading instances…">
          <Skeleton height="16rem" />
          <Skeleton height="16rem" />
        </Skeletons>
      )}
      {instances.isError && (
        <ErrorState
          stale={!!instances.data}
          title="Could not load the instances"
          error={instances.error}
          onRetry={() => void instances.refetch()}
        />
      )}
      {/* Above the cards, which point to it: below them it is screens away on a phone. */}
      {stats.isError && (
        <ErrorState
          stale={!!stats.data}
          title="Could not load the counts"
          error={stats.error}
          onRetry={() => void stats.refetch()}
        />
      )}
      <ProblemsCard />
      {/* What waits comes before the setup guide: a returning user comes for it. */}
      {hasCards && <WaitingForYou />}
      {hasCards && <SavedViewsCard />}
      {!guideHidden && <GettingStarted onHide={hideGuide} />}
      {instances.data?.length === 0 && guideHidden && (
        <Card>
          <EmptyState
            title="No instances yet"
            action={
              <Link className={buttonClass("primary")} to="/instances?add=1">
                Add an instance
              </Link>
            }
          >
            Connect Radarr, Sonarr or another app to start finding files that miss your targets.
          </EmptyState>
        </Card>
      )}
      {editing && hasCards && <ArrangeHint />}
      {instances.data && instances.data.length > 0 && (
        <div
          ref={setGrid}
          className={cx(s.grid, s.instances, editing && s.editing)}
          style={{ "--card-min": `${CARD_MIN_REM}rem` } as CSSProperties}
        >
          {cards.map((card) => {
            // Next to the instances by default, so a wide screen fills the free columns instead
            // of starting a row of its own below them.
            if (card.id === "discovery") {
              return discoveryShown ? item(card, "Upcoming", <DiscoveryCard />) : null;
            }
            const inst = byCard.get(card.id);
            if (!inst) return null;
            return item(
              card,
              inst.name,
              <InstanceCard
                inst={inst}
                stats={stats.data?.find((x) => x.instance_id === inst.id)}
                countsFailed={stats.isError && !stats.data}
              />,
            );
          })}
        </div>
      )}
      {instances.data?.length === 0 && <DiscoveryCard className={s.grid} />}
    </>
  );
}
