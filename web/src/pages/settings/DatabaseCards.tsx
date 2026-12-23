import { useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { Link } from "react-router";
import {
  Button,
  Card,
  Chip,
  cx,
  ErrorState,
  Loading,
  Progress,
  Table,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount, formatShare, plural } from "../../lib/format";
import s from "./Settings.module.css";

type Storage = Schemas["Storage"];
type Part = Schemas["Part"];

const STORAGE = ["system", "storage"];

/** One report for both cards. It reads every page of the database, so it loads with the page and on request, not on a timer. */
function useStorage() {
  return useQuery({
    queryKey: STORAGE,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/storage", { signal })),
    staleTime: 30_000,
  });
}

/** The size a part's limit counts, and the limit, as one pair of numbers and its words. */
function usage(p: Part): { value: number; max: number; text: string } | null {
  if (p.limit_bytes != null) {
    const value = p.counted_bytes ?? p.bytes;
    return {
      value,
      max: p.limit_bytes,
      text: `${formatBytes(value)} of ${formatBytes(p.limit_bytes)}`,
    };
  }
  if (p.limit_rows != null && p.rows != null) {
    return {
      value: p.rows,
      max: p.limit_rows,
      text: `${formatCount(p.rows)} of ${formatCount(p.limit_rows)}`,
    };
  }
  return null;
}

/** How full the volume and the database are, and what happens when the volume is full. */
export function StorageCard() {
  const q = useStorage();
  const d = q.data;
  return (
    <Card aria-labelledby="storage-title">
      <h2 id="storage-title" className={ui.cardTitle}>
        Storage
      </h2>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          stale={!!d}
          title="Could not measure the storage"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {d && <StorageFacts d={d} onRefresh={() => void q.refetch()} refreshing={q.isFetching} />}
    </Card>
  );
}

function StorageFacts({
  d,
  onRefresh,
  refreshing,
}: {
  d: Storage;
  onRefresh: () => void;
  refreshing: boolean;
}) {
  const { disk } = d;
  return (
    <>
      <dl className={s.facts}>
        <dt>predatarr keeps</dt>
        <dd>{formatBytes(d.total_bytes)}</dd>
        <dt>Database file</dt>
        <dd>
          {formatBytes(d.database_bytes)}
          {d.reusable_bytes > 0 && (
            <>
              , of which {formatBytes(d.reusable_bytes)} is free inside it and used again before the
              file grows
            </>
          )}
        </dd>
        {disk && (
          <>
            <dt>Data volume</dt>
            <dd>
              {formatBytes(disk.free_bytes)} free of {formatBytes(disk.total_bytes)}
              {disk.low && (
                <>
                  {" "}
                  <Chip tone="danger">Low</Chip>
                </>
              )}
            </dd>
          </>
        )}
      </dl>
      {disk && (
        <div className={s.below}>
          <Progress
            label="Data volume in use"
            value={disk.total_bytes - disk.free_bytes}
            max={disk.total_bytes}
          />
        </div>
      )}
      <h3 className={s.subTitle}>When the volume is full</h3>
      <p className={ui.hint}>{d.when_disk_full}</p>
      <div className={cx(ui.actions, s.below)}>
        <Button size="sm" onClick={onRefresh} busy={refreshing}>
          Measure again
        </Button>
      </div>
    </>
  );
}

/** Where the limit of a part is changed: a card on this page, or the page that owns it. */
const SET_IN: Record<string, { to: string; text: string }> = {
  indexer_cache: { to: "/indexers/cache", text: "Indexers → Cache" },
  request_log: { to: "#settings-retention", text: "Data retention" },
  statistics: { to: "#settings-retention", text: "Data retention" },
  hunts: { to: "#settings-retention", text: "Data retention" },
  logs: { to: "#settings-retention", text: "Data retention" },
  audit: { to: "#settings-retention", text: "Data retention" },
  scheduled_copies: { to: "#settings-snapshots", text: "Scheduled snapshots" },
};

/** Every kind of data, biggest first, with its limit and what happens when that is reached. */
export function PartsCard() {
  const q = useStorage();
  const d = q.data;
  // Sorted here: the server's order is by topic, the question is which part is large.
  const parts = d ? [...d.parts].sort((a, b) => b.bytes - a.bytes) : [];
  return (
    <Card aria-labelledby="parts-title">
      <h2 id="parts-title" className={ui.cardTitle}>
        What uses the space
      </h2>
      <p className={ui.hint}>
        Everything predatarr stores, biggest first. Some of it sits inside the database file, some
        in files beside it. Where a limit can be changed, the row says where, and the cards below
        hold the retention days and the snapshot schedule.
      </p>
      {q.isPending && <Loading />}
      {q.isError && !d && (
        <ErrorState
          title="Could not measure the storage"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {d && (
        <div className={ui.tableWrap}>
          <Table aria-label="What uses the space">
            <thead>
              <tr>
                <th scope="col">Data</th>
                <th scope="col" className={s.nowrap}>
                  Size
                </th>
                <th scope="col">Limit</th>
                <th scope="col">When it is full</th>
              </tr>
            </thead>
            <tbody>
              {parts.map((p) => (
                <PartRow key={p.id} p={p} total={d.total_bytes} />
              ))}
            </tbody>
          </Table>
        </div>
      )}
    </Card>
  );
}

function PartRow({ p, total }: { p: Part; total: number }) {
  const u = usage(p);
  const setIn = SET_IN[p.id];
  return (
    <tr>
      <th scope="row" className={s.partName}>
        <span>{p.label}</span>
        <small className={s.partWhat}>{p.what}</small>
        <Chip tone="neutral">{p.place === "database" ? "In the database" : "Files"}</Chip>
      </th>
      <td className={s.nowrap}>
        {formatBytes(p.bytes)}
        <small className={s.partWhat}>
          {formatShare(p.bytes, total)}
          {p.rows != null && ` · ${plural(p.rows, "row")}`}
        </small>
      </td>
      <td>
        <div className={s.partLimit}>
          {u && (
            <>
              <small className={s.partWhat}>{u.text}</small>
              <Progress label={`${p.label} against its limit`} value={u.value} max={u.max} />
            </>
          )}
          <span>{p.limit}</span>
          {setIn && (
            <small className={s.partWhat}>
              Change it in <Link to={setIn.to}>{setIn.text}</Link>
            </small>
          )}
        </div>
      </td>
      <td>{p.when_full}</td>
    </tr>
  );
}
