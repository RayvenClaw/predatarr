import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, ErrorText, Table, ui } from "../../components/ui";
import { formatBytes, formatDateTime, formatRelative, plural } from "../../lib/format";
import s from "./Settings.module.css";

type Status = Schemas["SystemStatus"];
type Job = Schemas["JobOut"];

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
          {status.integrity_running
            ? "Running now"
            : integrity
              ? `${integrity.ok ? "No damage found" : "Damage found"}, ${formatRelative(integrity.ran_at)}`
              : "Not run yet"}{" "}
          <Button
            onClick={() => check.mutate()}
            disabled={check.isPending || status.integrity_running}
          >
            Check now
          </Button>
          {integrity && !integrity.ok && (
            <ul>
              {integrity.messages.map((m) => (
                <li key={m}>{m}</li>
              ))}
            </ul>
          )}
        </dd>
        <dt>Snapshots before upgrades</dt>
        <dd>
          {status.migration_snapshots.length === 0
            ? "None yet"
            : status.migration_snapshots
                .map((x) => `${x.name} (${formatBytes(x.bytes)})`)
                .join(", ")}
        </dd>
      </dl>
      <h3 className={s.subTitle}>Background jobs</h3>
      {(run.isError || check.isError) && <ErrorText error={run.error ?? check.error} />}
      <div className={ui.tableWrap}>
        <Table aria-label="Background jobs">
          <thead>
            <tr>
              <th>Job</th>
              <th>Last run</th>
              <th>Result</th>
              <th>Next run</th>
              <th>
                <span className="visually-hidden">Run now</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {status.jobs.map((j) => (
              <tr key={j.id}>
                <td>
                  {j.title}
                  {j.subject && ` · ${j.subject}`}
                </td>
                <td title={j.last_run_at ? formatDateTime(j.last_run_at) : undefined}>
                  {j.last_run_at ? formatRelative(j.last_run_at) : "—"}
                </td>
                <td>{result(j)}</td>
                <td>{j.next_run_at ? formatRelative(j.next_run_at, undefined, true) : "—"}</td>
                <td>
                  {j.can_run && (
                    <Button
                      onClick={() => run.mutate(j.id)}
                      disabled={run.isPending || j.running}
                      aria-label={`Run ${j.title}${j.subject ? ` for ${j.subject}` : ""} now`}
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
