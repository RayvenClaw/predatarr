import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, ErrorState, ErrorText, Select, Table, ui } from "../../components/ui";
import { formatBytes, formatDateTime, formatRelative, plural } from "../../lib/format";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

type Status = Schemas["SystemStatus"];
type Job = Schemas["JobOut"];
type Run = Schemas["Run"];

/** How a run of the server ended, in words. */
function ended(r: Run): string {
  const when = formatRelative(r.ended_at ?? r.last_seen_at);
  if (r.ending === "stopped") return `Stopped by itself, ${when}`;
  if (r.ending === "panic") return `Crashed, ${when}: ${r.detail ?? "no message"}`;
  if (r.ending === "failed") return `Gave up with an error, ${when}: ${r.detail ?? "no message"}`;
  return `Ended without a clean stop (killed, out of memory or power loss), last alive ${when}`;
}

/** What a job's last run came to, in words. */
function result(j: Job): string {
  if (j.running) return "Running now";
  if (j.last_ok == null) return "Has not run yet";
  return j.last_ok ? "Succeeded" : `Failed (${j.last_error ?? "see the log"})`;
}

/** Free space, the database check and every background job of the Status card. */
export function SystemDetails({ status }: { status: Status }) {
  const qc = useQueryClient();
  const refresh = () => void qc.invalidateQueries({ queryKey: ["system"] });
  const run = useMutation({
    mutationFn: (id: string) =>
      unwrap(api.POST("/api/v1/system/jobs/{id}/run", { params: { path: { id } } })),
    onSuccess: () => setTimeout(refresh, 1500),
  });
  const check = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/system/integrity")),
    onSuccess: () => setTimeout(refresh, 1500),
  });
  const { disk, integrity } = status;
  // runs[0] is the one going on.
  const before = status.runs[1];
  return (
    <>
      <dl className={s.facts}>
        <dt>Database schema</dt>
        <dd>Version {status.schema_version}</dd>
        {disk && (
          <>
            <dt>Free disk space</dt>
            <dd>
              {formatBytes(disk.free_bytes)} of {formatBytes(disk.total_bytes)}
              {disk.low && <strong> — low</strong>}
            </dd>
          </>
        )}
        <dt>Database check</dt>
        <dd>
          <span className={ui.actions}>
            {status.integrity_running
              ? "Running now"
              : integrity
                ? `${integrity.ok ? "No damage found" : "Damage found"}, ${formatRelative(integrity.ran_at)}`
                : "Not run yet"}
            <Button
              size="sm"
              onClick={() => check.mutate()}
              disabled={check.isPending || status.integrity_running}
            >
              Check now
            </Button>
          </span>
          {integrity && !integrity.ok && (
            <ul>
              {integrity.messages.map((m) => (
                <li key={m}>{m}</li>
              ))}
            </ul>
          )}
        </dd>
        {before && (
          <>
            <dt>The run before this one</dt>
            <dd title={formatDateTime(before.ended_at ?? before.last_seen_at)}>{ended(before)}</dd>
          </>
        )}
        <dt>Snapshots before upgrades</dt>
        <dd>
          {status.migration_snapshots.length === 0
            ? "None yet"
            : status.migration_snapshots
                .map((x) => `${x.name} (${formatBytes(x.bytes)})`)
                .join(", ")}
        </dd>
      </dl>
      <LogLevel />
      <h3 className={s.subTitle}>Background jobs</h3>
      {(run.isError || check.isError) && <ErrorText error={run.error ?? check.error} />}
      <div className={ui.tableWrap}>
        <Table aria-label="Background jobs">
          <thead>
            <tr>
              <th scope="col">Job</th>
              <th scope="col" className={s.nowrap}>
                Last run
              </th>
              <th scope="col">Result</th>
              <th scope="col" className={s.nowrap}>
                Next run
              </th>
              <th scope="col">
                <span className="visually-hidden">Run now</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {status.jobs.map((j) => (
              <tr key={j.id}>
                <td className={s.job}>
                  {j.title}
                  {j.subject && ` · ${j.subject}`}
                </td>
                <td
                  className={s.nowrap}
                  title={j.last_run_at ? formatDateTime(j.last_run_at) : undefined}
                >
                  {j.last_run_at ? formatRelative(j.last_run_at) : "—"}
                </td>
                <td>{result(j)}</td>
                <td className={s.nowrap}>
                  {j.next_run_at ? formatRelative(j.next_run_at, undefined, true) : "—"}
                </td>
                <td>
                  {j.can_run && (
                    <Button
                      size="sm"
                      onClick={() => run.mutate(j.id)}
                      disabled={run.isPending || j.running}
                      aria-label={`Run now: ${j.title}${j.subject ? ` for ${j.subject}` : ""}`}
                    >
                      Run now
                    </Button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </Table>
      </div>
      <p className={ui.hint}>
        {plural(status.jobs.length, "job", "jobs")}. Hunt cycles run on their own schedule.
      </p>
    </>
  );
}

const LEVELS = ["error", "warn", "info", "debug", "trace"];

/** What is logged, changed now and until the next restart. */
function LogLevel() {
  const qc = useQueryClient();
  const q = useQuery({
    queryKey: ["logs", "level"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/logs/level", { signal })),
  });
  const set = useMutation({
    mutationFn: (filter: string | null) =>
      unwrap(api.PUT("/api/v1/logs/level", { body: { filter } })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["logs", "level"] });
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  const d = q.data;
  if (!d) {
    // A failed read says so, rather than leaving the control out.
    return q.isError ? (
      <ErrorState
        title="Could not read the log level"
        error={q.error}
        onRetry={() => void q.refetch()}
      />
    ) : null;
  }
  return (
    <dl className={s.facts}>
      <dt>Log level</dt>
      <dd>
        <div className={ui.actions}>
          <label className={ui.inlineWrap}>
            <span className="visually-hidden">Log level</span>
            <Select
              value={LEVELS.includes(d.filter) ? d.filter : "custom"}
              disabled={set.isPending}
              onChange={(e) => set.mutate(e.target.value)}
            >
              {!LEVELS.includes(d.filter) && <option value="custom">{d.filter}</option>}
              {LEVELS.map((l) => (
                <option key={l} value={l}>
                  {l}
                </option>
              ))}
            </Select>
          </label>
          {d.changed && (
            <Button
              size="sm"
              className={ui.buttonWrap}
              onClick={() => set.mutate(null)}
              disabled={set.isPending}
            >
              Back to {d.default}
            </Button>
          )}
        </div>
        <p className={ui.hint}>Changes now, and returns to {d.default} when predatarr restarts.</p>
        <ErrorText error={set.error} />
      </dd>
    </dl>
  );
}
