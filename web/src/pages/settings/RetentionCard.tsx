import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, Card, Chip, ErrorState, ErrorText, Field, Loading, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import { useServerDraft } from "../../lib/hooks";
import { wholeText } from "../indexers/queries";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

type Retention = Schemas["Retention"];
type Key = keyof Retention;

const RETENTION = ["retention"];

/** Each setting, in the order shown, with the days the server accepts. */
const FIELDS: { key: Key; label: string; hint: string; min: number; max: number }[] = [
  {
    key: "request_log_days",
    label: "Indexer request log",
    hint: "At most 100,000 requests, whatever their age.",
    min: 1,
    max: 365,
  },
  {
    key: "arr_request_days",
    label: "Release details of requests",
    hint: "At most 3,000 requests, whatever their age.",
    min: 1,
    max: 90,
  },
  {
    key: "indexer_stats_days",
    label: "Indexer statistics",
    hint: "Daily searches, calls and downloads.",
    min: 30,
    max: 3650,
  },
  {
    key: "filter_stats_days",
    label: "Release filter statistics",
    hint: "Daily counts.",
    min: 30,
    max: 3650,
  },
  {
    key: "history_days",
    label: "Finding history",
    hint: "Daily counts on the History page.",
    min: 30,
    max: 3650,
  },
  {
    key: "outcome_days",
    label: "Outcomes and grabs",
    hint: "Fixed findings and finished grabs; open ones are kept.",
    min: 30,
    max: 3650,
  },
  {
    key: "hunt_days",
    label: "Hunts",
    hint: "Finished hunts; running ones are kept.",
    min: 30,
    max: 3650,
  },
  {
    key: "queue_action_days",
    label: "Download actions",
    hint: "Finished imports and removals; open ones are kept.",
    min: 7,
    max: 3650,
  },
  {
    key: "audit_days",
    label: "Audit log",
    hint: "What was changed, and by whom.",
    min: 30,
    max: 3650,
  },
  {
    key: "log_days",
    label: "Stored warnings and errors",
    hint: "Kept across restarts; at most 20,000 entries.",
    min: 1,
    max: 365,
  },
];

type Draft = Record<Key, string>;

function toDraft(r: Retention): Draft {
  return Object.fromEntries(
    FIELDS.map((f) => [f.key, r[f.key] == null ? "" : String(r[f.key])]),
  ) as Draft;
}

function fieldError(value: string, min: number, max: number): string | undefined {
  if (value.trim() === "") return undefined;
  const n = Number(value);
  return Number.isInteger(n) && n >= min && n <= max
    ? undefined
    : `${wholeText(min, max)} Or leave it empty to keep them forever.`;
}

function RetentionForm({ current }: { current: Retention }) {
  const qc = useQueryClient();
  const [draft, setDraft] = useServerDraft(current, toDraft);
  const [touched, setTouched] = useState(false);
  const errors = Object.fromEntries(
    FIELDS.map((f) => [f.key, fieldError(draft[f.key], f.min, f.max)]),
  ) as Record<Key, string | undefined>;
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/retention", {
          body: Object.fromEntries(
            FIELDS.map((f) => [f.key, draft[f.key].trim() === "" ? null : Number(draft[f.key])]),
          ) as Retention,
        }),
      ),
    onSuccess: (out) => {
      qc.setQueryData(RETENTION, out.settings);
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (FIELDS.every((f) => !errors[f.key])) save.mutate();
  }
  return (
    <form className={s.retention} onSubmit={submit} noValidate aria-label="Data retention">
      <div className={s.retentionFields}>
        {FIELDS.map((f) => (
          <Field
            key={f.key}
            label={`${f.label} (days)`}
            hint={f.hint}
            error={touched ? errors[f.key] : undefined}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                inputMode="numeric"
                min={f.min}
                max={f.max}
                placeholder="Forever"
                value={draft[f.key]}
                onChange={(e) => {
                  setDraft({ ...draft, [f.key]: e.target.value });
                  save.reset();
                }}
              />
            )}
          </Field>
        ))}
      </div>
      <ErrorText error={save.error} />
      <div className={ui.actions}>
        <Button type="submit" variant="primary" busy={save.isPending}>
          Save retention
        </Button>
        <span role="status">
          {save.data && (
            <Chip tone="ok" icon="✓">
              {save.data.removed
                ? `Saved · deleted ${plural(save.data.removed, "old record")}`
                : "Saved"}
            </Chip>
          )}
        </span>
      </div>
    </form>
  );
}

export function RetentionCard() {
  const q = useQuery({
    queryKey: RETENTION,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/retention", { signal })),
  });
  return (
    <Card aria-labelledby="retention-title">
      <h2 id="retention-title" className={ui.cardTitle}>
        Data retention
      </h2>
      <p className={ui.hint}>
        Records older than this are deleted, every few minutes and at once when you save. Leave a
        field empty to keep that kind forever.
      </p>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState stale={!!q.data} error={q.error} onRetry={() => void q.refetch()} />
      )}
      {q.data && <RetentionForm current={q.data} />}
    </Card>
  );
}
