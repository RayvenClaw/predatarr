import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import { TimeZoneInput } from "../../components/TimeZoneInput";
import {
  Alert,
  Button,
  buttonClass,
  Card,
  Checkbox,
  Chip,
  Confirm,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  RelTime,
  ui,
  Table,
  cx,
} from "../../components/ui";
import { useClock } from "../../lib/clock";
import { formatBytes, formatDateTime } from "../../lib/format";
import { useServerDraft } from "../../lib/hooks";
import { wholeText } from "../indexers/queries";
import { offsetText, parseOffset } from "../instances/settingsSpec";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

type Out = Schemas["SnapshotSchedule"];
type Schedule = Schemas["Schedule"];

export const SNAPSHOT_SCHEDULE = ["backup", "schedule"];
/** How often the card asks again while a snapshot is written. */
const POLL_MS = 2000;
const OVERDUE_MS = 30_000;
const CRON_MAX = 100;

/** Schedules that fill the field; any other cron expression works too. */
export const PRESETS: { cron: string; label: string }[] = [
  { cron: "17 3 * * *", label: "Every night at 03:17" },
  { cron: "30 4 * * 0", label: "Sundays at 04:30" },
  { cron: "0 */6 * * *", label: "Every 6 hours" },
  { cron: "0 4 1 * *", label: "Monthly, on the 1st at 04:00" },
];

type Draft = {
  enabled: boolean;
  cron: string;
  zone: string;
  offset: string;
  keepCount: string;
  keepDays: string;
};

function toDraft(x: Schedule): Draft {
  return {
    enabled: x.enabled,
    cron: x.cron,
    zone: x.time_zone,
    offset: offsetText(x.utc_offset),
    keepCount: x.keep_count == null ? "" : String(x.keep_count),
    keepDays: x.keep_days == null ? "" : String(x.keep_days),
  };
}

function whole(text: string, min: number, max: number): boolean {
  const n = Number(text);
  return Number.isInteger(n) && n >= min && n <= max;
}

/** What is wrong with each field, as the server would say it; empty when the draft is fine. */
export function draftErrors(d: Draft): Partial<Record<keyof Draft, string>> {
  const errors: Partial<Record<keyof Draft, string>> = {};
  const cron = d.cron.trim();
  if (cron === "" || cron.length > CRON_MAX) errors.cron = "Enter a cron expression or pick one.";
  const offset = parseOffset(d.offset);
  if (Number.isNaN(offset) || offset < -720 || offset > 840) {
    errors.offset = "Enter an offset like +02:00.";
  }
  if (d.keepCount.trim() !== "" && !whole(d.keepCount, 1, 1000)) {
    errors.keepCount = `${wholeText(1, 1000)} Or leave it empty.`;
  }
  if (d.keepDays.trim() !== "" && !whole(d.keepDays, 1, 3650)) {
    errors.keepDays = `${wholeText(1, 3650)} Or leave it empty.`;
  }
  if (d.keepCount.trim() === "" && d.keepDays.trim() === "") {
    errors.keepCount = "Keep a number of snapshots, an age, or both.";
  }
  return errors;
}

function toSchedule(d: Draft): Schedule {
  const n = (t: string) => (t.trim() === "" ? null : Number(t));
  return {
    enabled: d.enabled,
    cron: d.cron.trim(),
    time_zone: d.zone,
    utc_offset: parseOffset(d.offset),
    keep_count: n(d.keepCount),
    keep_days: n(d.keepDays),
  };
}

function ScheduleForm({ current }: { current: Schedule }) {
  const qc = useQueryClient();
  const [draft, setDraft] = useServerDraft(current, toDraft);
  const [touched, setTouched] = useState(false);
  const errors = draftErrors(draft);
  const save = useMutation({
    mutationFn: () => unwrap(api.PUT("/api/v1/backup/schedule", { body: toSchedule(draft) })),
    onSuccess: (out) => {
      qc.setQueryData(SNAPSHOT_SCHEDULE, out);
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  const edit = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch });
    save.reset();
  };
  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (Object.keys(errors).length === 0) save.mutate();
  }
  return (
    <form className={s.schedule} onSubmit={submit} noValidate aria-label="Snapshot schedule">
      <Checkbox
        label="Write snapshots on a schedule"
        checked={draft.enabled}
        onChange={(enabled) => edit({ enabled })}
      />
      <div className={s.scheduleFields}>
        <Field
          label="When (cron)"
          hint="minute hour day month weekday, in your time zone; @daily and @weekly work too. At most once an hour."
          error={touched ? errors.cron : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={`${ui.input} ${s.mono}`}
              maxLength={CRON_MAX}
              spellCheck={false}
              autoCapitalize="none"
              autoComplete="off"
              value={draft.cron}
              onChange={(e) => edit({ cron: e.target.value })}
            />
          )}
        </Field>
        <Field
          label="Time zone"
          hint="Type a city or region. The schedule follows its daylight saving time."
        >
          {(p) => (
            <TimeZoneInput
              {...p}
              value={draft.zone}
              // The offset goes out of sight: a half-typed one must not hold the save back.
              onChange={(zone) => edit({ zone, offset: offsetText(current.utc_offset) })}
            />
          )}
        </Field>
        {draft.zone === "" && (
          <Field
            label="Fixed UTC offset"
            hint="UTC±HH:MM, the same all year."
            error={touched ? errors.offset : undefined}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                value={draft.offset}
                onChange={(e) => edit({ offset: e.target.value })}
              />
            )}
          </Field>
        )}
        <Field
          label="Keep at most (snapshots)"
          hint="Empty: no limit by count."
          error={touched ? errors.keepCount : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="number"
              inputMode="numeric"
              min={1}
              max={1000}
              placeholder="No limit"
              value={draft.keepCount}
              onChange={(e) => edit({ keepCount: e.target.value })}
            />
          )}
        </Field>
        <Field
          label="Delete after (days)"
          hint="Empty: no limit by age. The newest snapshot always stays."
          error={touched ? errors.keepDays : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="number"
              inputMode="numeric"
              min={1}
              max={3650}
              placeholder="No limit"
              value={draft.keepDays}
              onChange={(e) => edit({ keepDays: e.target.value })}
            />
          )}
        </Field>
      </div>
      <div className={ui.actions} role="group" aria-label="Common schedules">
        {PRESETS.map((p) => (
          <Button
            key={p.cron}
            size="sm"
            className={draft.cron.trim() === p.cron ? ui.activeFilter : undefined}
            aria-pressed={draft.cron.trim() === p.cron}
            onClick={() => edit({ cron: p.cron })}
          >
            {p.label}
          </Button>
        ))}
      </div>
      <ErrorText error={save.error} />
      <div className={ui.actions}>
        <Button type="submit" variant="primary" busy={save.isPending}>
          Save schedule
        </Button>
        <span role="status">
          {save.isSuccess && (
            <Chip tone="ok" icon="✓">
              Saved
            </Chip>
          )}
        </span>
      </div>
    </form>
  );
}

const FAILURES: Record<string, string> = {
  disk_full: "The last snapshot failed: the disk is full.",
};

function Status({ data }: { data: Out }) {
  const now = useClock();
  const failed = data.last_error
    ? (FAILURES[data.last_error] ?? "The last snapshot failed. The log says why.")
    : null;
  return (
    <>
      <dl className={s.report}>
        <div>
          <dt>Next snapshot</dt>
          <dd>
            {data.next_run_at == null ? (
              "Off"
            ) : data.next_run_at * 1000 <= now ? (
              "Due now"
            ) : (
              <>
                {formatDateTime(data.next_run_at)} (<RelTime at={data.next_run_at} upcoming />)
              </>
            )}
          </dd>
        </div>
        <div>
          <dt>Last snapshot</dt>
          <dd>
            {data.last_ok_at == null ? (
              "None yet"
            ) : (
              <>
                <RelTime at={data.last_ok_at} />
                {data.last_bytes != null && `, ${formatBytes(data.last_bytes)}`}
              </>
            )}
          </dd>
        </div>
        <div>
          <dt>Folder</dt>
          <dd className={s.mono}>{data.dir}</dd>
        </div>
      </dl>
      {failed && !data.running && (
        <Alert tone="danger" icon="⚠" role="alert">
          {failed}
        </Alert>
      )}
    </>
  );
}

function Snapshots({ data }: { data: Out }) {
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: SNAPSHOT_SCHEDULE });
  const take = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/backup/snapshots")),
    onSuccess: (out) => {
      qc.setQueryData(SNAPSHOT_SCHEDULE, out);
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  async function remove(name: string) {
    try {
      await unwrap(api.DELETE("/api/v1/backup/snapshots/{name}", { params: { path: { name } } }));
      void qc.invalidateQueries({ queryKey: AUDIT });
    } finally {
      await refresh();
    }
  }
  return (
    <>
      <div className={cx(ui.actions, s.below)}>
        <Button busy={take.isPending || data.running} onClick={() => take.mutate()}>
          Take a snapshot now
        </Button>
        <span role="status">
          {data.running && (
            <Chip tone="info" icon="●">
              Writing a snapshot…
            </Chip>
          )}
        </span>
      </div>
      <ErrorText error={take.error} />
      {data.snapshots.length === 0 ? (
        <p className={cx(ui.hint, s.below)}>No snapshot has been written yet.</p>
      ) : (
        <div className={cx(ui.tableWrap, s.below)}>
          <Table aria-label="Snapshots">
            <thead>
              <tr>
                <th scope="col">Written</th>
                <th scope="col">Size</th>
                <th scope="col">File</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {data.snapshots.map((x) => (
                <tr key={x.name}>
                  <td className={s.nowrap}>{formatDateTime(x.created_at)}</td>
                  <td className={s.nowrap}>{formatBytes(x.bytes)}</td>
                  <td className={s.mono}>{x.name}</td>
                  <td>
                    <div className={cx(ui.actions, s.rowEnd)}>
                      {/* A plain link: the browser streams the file to disk, however big. */}
                      <a
                        className={buttonClass("secondary", "sm")}
                        href={`${baseUrl()}/api/v1/backup/snapshots/${encodeURIComponent(x.name)}`}
                        download={x.name}
                        aria-label={`Download ${x.name}`}
                      >
                        Download
                      </a>
                      <Confirm
                        trigger={
                          <Button size="sm" variant="danger" aria-label={`Delete ${x.name}`}>
                            Delete
                          </Button>
                        }
                        title="Delete this snapshot?"
                        description={`The snapshot written ${formatDateTime(x.created_at)} is deleted from the disk.`}
                        confirmLabel="Delete snapshot"
                        onConfirm={() => remove(x.name)}
                      />
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
    </>
  );
}

/** No event tells of a scheduled snapshot: look when one is due, and until it has come. */
export function nextRead(
  d: { running: boolean; next_run_at?: number | null } | undefined,
  now: number,
): number | false {
  if (d?.running) return POLL_MS;
  if (d?.next_run_at == null) return false;
  // A longer delay than a timer can hold would fire at once.
  return Math.min(Math.max(d.next_run_at * 1000 - now, OVERDUE_MS), 3_600_000);
}

export function SnapshotScheduleCard() {
  const q = useQuery({
    queryKey: SNAPSHOT_SCHEDULE,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/backup/schedule", { signal })),
    refetchInterval: (query) => nextRead(query.state.data, Date.now()),
  });
  return (
    <Card aria-labelledby="snapshots-title">
      <h2 id="snapshots-title" className={ui.cardTitle}>
        Scheduled snapshots
      </h2>
      <p className={ui.hint}>
        Database snapshots written to the data volume on a schedule, like the download above. After
        each one, the snapshots past what you keep are deleted. The newest holds everything; older
        ones leave out the NZBs kept from manual searches, to save space. They sit on the same disk
        as the database: mount another volume at the folder below to survive losing that disk.
      </p>
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} onRetry={() => void q.refetch()} />}
      {q.data && (
        <>
          <ScheduleForm current={q.data.settings} />
          <Status data={q.data} />
          <Snapshots data={q.data} />
        </>
      )}
    </Card>
  );
}
