import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { useInstances, type Hunt } from "../../api/queries";
import { CheckMenu } from "../../components/CheckMenu";
import { HuntRecordChip, outcomeText } from "../../components/HuntChips";
import {
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  PageHeader,
  Select,
  Skeleton,
  ui,
} from "../../components/ui";
import {
  COMMAND_LABEL,
  formatDateTime,
  formatRelative,
  HUNT_RECORD_LABEL,
  HUNT_RECORD_STATES,
  label,
} from "../../lib/format";
import s from "./Activity.module.css";

export const PAGE = 50;

export interface ActivityFilters {
  instance: number | null;
  state: string[];
}

export function parseActivity(sp: URLSearchParams): ActivityFilters {
  const inst = Number(sp.get("instance"));
  const raw = (sp.get("state") ?? "").split(",").map((x) => x.trim());
  return {
    instance: Number.isSafeInteger(inst) && inst > 0 ? inst : null,
    state: HUNT_RECORD_STATES.filter((st) => raw.includes(st)),
  };
}

export function writeActivity(f: ActivityFilters, base: URLSearchParams): URLSearchParams {
  const sp = new URLSearchParams(base);
  sp.delete("instance");
  sp.delete("state");
  if (f.instance !== null) sp.set("instance", String(f.instance));
  if (f.state.length) sp.set("state", f.state.join(","));
  return sp;
}

function itemLabel(i: Hunt["items"][number]) {
  if (i.season == null) return i.title;
  const se = `S${String(i.season).padStart(2, "0")}${i.episode != null ? `E${String(i.episode).padStart(2, "0")}` : ""}`;
  return `${i.title} ${se}`;
}

function HuntRow({ h }: { h: Hunt }) {
  const outcome = outcomeText(h.outcome);
  return (
    <li className={s.row}>
      <div className={s.head}>
        <HuntRecordChip state={h.state} />
        <strong>
          {label(COMMAND_LABEL, h.command)}
          {h.season != null && ` · season ${h.season}`}
        </strong>
        <Chip tone="outline">{h.trigger === "manual" ? "Manual" : "Automatic"}</Chip>
        <Link className={ui.hint} to={`/instances/${h.instance_id}`}>
          {h.instance_name}
        </Link>
        <span className={s.when} title={formatDateTime(h.created_at)}>
          {formatRelative(h.created_at)}
        </span>
      </div>
      <ul className={s.items} aria-label="Items">
        {h.items.map((i) => (
          <li key={i.id}>
            <Link to={`/findings?item=${i.id}`}>{itemLabel(i)}</Link>
          </li>
        ))}
        {h.item_count > h.items.length && (
          <li className={ui.hint}>+{h.item_count - h.items.length} more</li>
        )}
      </ul>
      <dl className={s.facts}>
        <div>
          <dt>Search units</dt>
          <dd>{h.search_units}</dd>
        </div>
        <div>
          <dt>Created</dt>
          <dd>{formatDateTime(h.created_at)}</dd>
        </div>
        <div>
          <dt>Sent</dt>
          <dd>{formatDateTime(h.dispatched_at)}</dd>
        </div>
        <div>
          <dt>Finished</dt>
          <dd>{formatDateTime(h.finished_at)}</dd>
        </div>
        {outcome && (
          <div className={s.outcome}>
            <dt>Outcome</dt>
            <dd>{outcome}</dd>
          </div>
        )}
      </dl>
    </li>
  );
}

export function ActivityPage() {
  const [params, setParams] = useSearchParams();
  const filters = useMemo(() => parseActivity(params), [params]);
  const instances = useInstances();
  const query = useMemo(
    () => ({
      ...(filters.instance !== null ? { instance: filters.instance } : {}),
      ...(filters.state.length ? { state: filters.state.join(",") } : {}),
    }),
    [filters],
  );
  const update = (f: ActivityFilters) => setParams((p) => writeActivity(f, p));

  const hunts = useInfiniteQuery({
    queryKey: ["hunts", "activity", query],
    queryFn: ({ pageParam }) =>
      unwrap(
        api.GET("/api/v1/hunts", {
          params: { query: { ...query, limit: PAGE, ...(pageParam ? { before: pageParam } : {}) } },
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => (last.length === PAGE ? last[last.length - 1]?.id : undefined),
    placeholderData: keepPreviousData,
  });
  const rows = hunts.data?.pages.flat() ?? [];

  return (
    <>
      <PageHeader
        title="Activity"
        description="Every search and rescan predatarr sent, newest first."
      />
      <div className={s.toolbar} role="toolbar" aria-label="Filters">
        <label className={ui.inline}>
          <span>Instance</span>
          <Select
            value={filters.instance ?? ""}
            onChange={(e) =>
              update({ ...filters, instance: e.target.value ? Number(e.target.value) : null })
            }
          >
            <option value="">All instances</option>
            {instances.data?.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        </label>
        <CheckMenu
          label="State"
          options={HUNT_RECORD_STATES}
          labels={HUNT_RECORD_LABEL}
          value={filters.state}
          onChange={(state) => update({ ...filters, state })}
        />
        {(filters.instance !== null || filters.state.length > 0) && (
          <Button size="sm" variant="ghost" onClick={() => update({ instance: null, state: [] })}>
            Clear filters
          </Button>
        )}
      </div>

      {hunts.isPending && (
        <div className={s.list} aria-busy="true">
          <Skeleton height="6rem" />
          <Skeleton height="6rem" />
        </div>
      )}
      {hunts.isError && <ErrorState error={hunts.error} onRetry={() => void hunts.refetch()} />}
      {hunts.data && rows.length === 0 && (
        <Card>
          {filters.instance !== null || filters.state.length > 0 ? (
            <EmptyState title="No hunts match these filters">
              Clear the filters to see every hunt.
            </EmptyState>
          ) : (
            <EmptyState title="No hunts yet">
              Hunts appear here once a cycle searches or you hunt items from Findings.
            </EmptyState>
          )}
        </Card>
      )}
      {rows.length > 0 && (
        <ol className={s.list} aria-label="Hunts">
          {rows.map((h) => (
            <HuntRow key={h.id} h={h} />
          ))}
        </ol>
      )}
      {hunts.hasNextPage && (
        <div className={s.more}>
          <Button busy={hunts.isFetchingNextPage} onClick={() => void hunts.fetchNextPage()}>
            Load more
          </Button>
        </div>
      )}
    </>
  );
}
