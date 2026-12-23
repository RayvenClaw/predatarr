import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense } from "react";
import { api, unwrap } from "../../api/client";
import { Card, ErrorState, Loading, ui } from "../../components/ui";
import { formatBytes, formatDuration } from "../../lib/format";
import s from "./Settings.module.css";

// Free space, the database check and the job table load with the card, not with the page.
const SystemDetails = lazy(() =>
  import("./SystemDetails").then((m) => ({ default: m.SystemDetails })),
);

/** predatarr itself: version, uptime, database size, and everything that runs in the background. */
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
        <>
          <dl className={s.facts}>
            <dt>Version</dt>
            <dd>{d.version}</dd>
            {d.commit && (
              <>
                <dt>Build</dt>
                <dd>{d.commit}</dd>
              </>
            )}
            <dt>License</dt>
            <dd>
              <a href="licenses.txt" target="_blank" rel="noreferrer">
                GPL-3.0, without warranty
              </a>
            </dd>
            <dt>Running for</dt>
            <dd>{formatDuration(d.uptime_seconds)}</dd>
            <dt>Database size</dt>
            <dd>{formatBytes(d.db_size_bytes)}</dd>
          </dl>
          <Suspense fallback={<Loading />}>
            <SystemDetails status={d} />
          </Suspense>
        </>
      )}
    </Card>
  );
}
