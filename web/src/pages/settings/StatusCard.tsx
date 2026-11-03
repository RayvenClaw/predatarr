import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { Card, ErrorState, Loading, ui } from "../../components/ui";
import { formatBytes, formatDuration } from "../../lib/format";
import s from "./Settings.module.css";

/** predatarr itself: which version runs, since when, and how large its database has grown. */
export function StatusCard() {
  const status = useQuery({
    queryKey: ["system", "status"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/status", { signal })),
    refetchInterval: 60_000,
  });
  const d = status.data;
  return (
    <Card aria-labelledby="status-title">
      <h2 id="status-title" className={ui.cardTitle}>
        Status
      </h2>
      {status.isPending && <Loading />}
      {status.isError && (
        <ErrorState
          stale={!!d}
          title="Could not load the status"
          error={status.error}
          onRetry={() => void status.refetch()}
        />
      )}
      {d && (
        <dl className={s.facts}>
          <dt>Version</dt>
          <dd>{d.version}</dd>
          <dt>Running for</dt>
          <dd>{formatDuration(d.uptime_seconds)}</dd>
          <dt>Database size</dt>
          <dd>{formatBytes(d.db_size_bytes)}</dd>
        </dl>
      )}
    </Card>
  );
}
