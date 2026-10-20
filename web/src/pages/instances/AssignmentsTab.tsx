import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys, useTargets, type Instance, type Target } from "../../api/queries";
import {
  Button,
  Card,
  cx,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Select,
  ui,
} from "../../components/ui";
import { useLeaveGuard } from "../../lib/hooks";
import s from "./Instances.module.css";

type Assignments = Schemas["Assignments"];
type Tag = Schemas["TagOut"];

const EXCLUDE = "exclude";

function TargetSelect({
  value,
  targets,
  onChange,
  ...rest
}: {
  value: number | null | undefined;
  targets: Target[];
  onChange: (v: number | null) => void;
  id?: string;
  "aria-label"?: string;
}) {
  return (
    <Select
      {...rest}
      value={value == null ? EXCLUDE : String(value)}
      onChange={(e) => onChange(e.target.value === EXCLUDE ? null : Number(e.target.value))}
    >
      <option value={EXCLUDE}>Exclude (do not evaluate)</option>
      {targets.map((t) => (
        <option key={t.id} value={t.id}>
          {t.name}
        </option>
      ))}
    </Select>
  );
}

function Editor({
  inst,
  initial,
  targets,
  tags,
}: {
  inst: Instance;
  initial: Assignments;
  targets: Target[];
  tags: Tag[];
}) {
  const qc = useQueryClient();
  const [draft, setDraft] = useState<Assignments>(initial);
  // Assignments changed elsewhere replace the form, unless it has unsaved edits. Compared by
  // value: every refetch is a new object. (Remounting on new data would wipe the note below.)
  const [base, setBase] = useState(initial);
  if (JSON.stringify(initial) !== JSON.stringify(base)) {
    const untouched = JSON.stringify(draft) === JSON.stringify(base);
    setBase(initial);
    if (untouched) setDraft(initial);
  }
  const [note, setNote] = useState("");
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  useLeaveGuard(dirty);
  const usedTags = new Set(draft.overrides.map((o) => o.tag_id));
  const freeTag = tags.find((t) => !usedTags.has(t.id));
  const tagLabel = (id: number) => tags.find((t) => t.id === id)?.label ?? `tag #${id}`;

  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/assignments", {
          params: { path: { id: inst.id } },
          body: draft,
        }),
      ),
    onSuccess: (out) => {
      setDraft(out);
      qc.setQueryData(["assignments", inst.id], out);
      void qc.invalidateQueries({ queryKey: keys.targets });
      void qc.invalidateQueries({ queryKey: keys.stats });
      setNote("Assignments saved. Findings are re-evaluated.");
    },
  });

  const update = (fn: (a: Assignments) => Assignments) => {
    setNote("");
    setDraft((d) => fn(d));
  };
  const move = (i: number, by: number) =>
    update((d) => {
      const o = [...d.overrides];
      const [row] = o.splice(i, 1);
      if (row) o.splice(i + by, 0, row);
      return { ...d, overrides: o };
    });

  return (
    <div className={s.stack}>
      {targets.length === 0 && (
        <p className={ui.hint}>
          No targets exist yet. <Link to="/targets/new">Create a target</Link> first; until then
          every item is excluded.
        </p>
      )}
      <Card className={s.stack}>
        <div className={s.narrowField}>
          <Field label="Default target" hint="Applies to items that no tag rule below matches.">
            {(p) => (
              <TargetSelect
                id={p.id}
                value={draft.default_target_id}
                targets={targets}
                onChange={(v) => update((d) => ({ ...d, default_target_id: v }))}
              />
            )}
          </Field>
        </div>

        <section aria-labelledby="overrides-title" className={cx(s.stack, s.tagRules)}>
          <div>
            <h3 id="overrides-title" className={cx(ui.cardTitle, ui.flush)}>
              Tag rules
            </h3>
            <p className={ui.hint}>Checked top to bottom; the first tag an item carries wins.</p>
          </div>
          {draft.overrides.length === 0 ? (
            <p className={ui.muted}>No tag rules.</p>
          ) : (
            <ol className={s.overrides}>
              {draft.overrides.map((o, i) => (
                <li key={o.tag_id} className={s.override}>
                  <span className={s.order} aria-hidden="true">
                    {i + 1}
                  </span>
                  <Select
                    aria-label={`Tag for rule ${i + 1}`}
                    value={o.tag_id}
                    onChange={(e) => {
                      const tag = Number(e.target.value);
                      update((d) => ({
                        ...d,
                        overrides: d.overrides.map((x, j) => (j === i ? { ...x, tag_id: tag } : x)),
                      }));
                    }}
                  >
                    {tags
                      .filter((t) => t.id === o.tag_id || !usedTags.has(t.id))
                      .map((t) => (
                        <option key={t.id} value={t.id}>
                          {t.label}
                        </option>
                      ))}
                    {!tags.some((t) => t.id === o.tag_id) && (
                      <option value={o.tag_id}>{tagLabel(o.tag_id)} (missing)</option>
                    )}
                  </Select>
                  <span className={s.arrow} aria-hidden="true">
                    →
                  </span>
                  <TargetSelect
                    aria-label={`Target for tag ${tagLabel(o.tag_id)}`}
                    value={o.target_id}
                    targets={targets}
                    onChange={(v) =>
                      update((d) => ({
                        ...d,
                        overrides: d.overrides.map((x, j) =>
                          j === i ? { ...x, target_id: v } : x,
                        ),
                      }))
                    }
                  />
                  <div className={s.rowButtons}>
                    <Button
                      size="sm"
                      icon
                      variant="ghost"
                      aria-label={`Move ${tagLabel(o.tag_id)} up`}
                      disabled={i === 0}
                      onClick={() => move(i, -1)}
                    >
                      ↑
                    </Button>
                    <Button
                      size="sm"
                      icon
                      variant="ghost"
                      aria-label={`Move ${tagLabel(o.tag_id)} down`}
                      disabled={i === draft.overrides.length - 1}
                      onClick={() => move(i, 1)}
                    >
                      ↓
                    </Button>
                    <Button
                      size="sm"
                      icon
                      variant="ghost"
                      aria-label={`Remove rule for ${tagLabel(o.tag_id)}`}
                      onClick={() =>
                        update((d) => ({ ...d, overrides: d.overrides.filter((_, j) => j !== i) }))
                      }
                    >
                      ✕
                    </Button>
                  </div>
                </li>
              ))}
            </ol>
          )}
          <div>
            <Button
              size="sm"
              disabled={!freeTag}
              onClick={() => {
                if (!freeTag) return;
                update((d) => ({
                  ...d,
                  overrides: [
                    ...d.overrides,
                    { tag_id: freeTag.id, target_id: d.default_target_id ?? null },
                  ],
                }));
              }}
            >
              + Add tag rule
            </Button>
            {tags.length === 0 && (
              <p className={ui.hint}>The instance has no tags (they load with the first sync).</p>
            )}
          </div>
        </section>
      </Card>

      <div className={s.stickyBar}>
        <span className={ui.hint} role="status">
          {note || (dirty ? "Unsaved changes" : "No changes")}
        </span>
        <div className={ui.actions}>
          <Button disabled={!dirty} onClick={() => update(() => initial)}>
            Discard
          </Button>
          <Button
            variant="primary"
            busy={save.isPending}
            disabled={!dirty}
            onClick={() => save.mutate()}
          >
            Save assignments
          </Button>
        </div>
      </div>
      <ErrorText error={save.error} />
    </div>
  );
}

export function AssignmentsTab({ inst }: { inst: Instance }) {
  const assignments = useQuery({
    queryKey: ["assignments", inst.id],
    queryFn: () =>
      unwrap(api.GET("/api/v1/instances/{id}/assignments", { params: { path: { id: inst.id } } })),
  });
  const tags = useQuery({
    queryKey: ["tags", inst.id],
    queryFn: () =>
      unwrap(api.GET("/api/v1/instances/{id}/tags", { params: { path: { id: inst.id } } })),
  });
  const targets = useTargets();

  const failed = assignments.error ?? tags.error ?? targets.error;
  if (failed)
    return (
      <ErrorState
        error={failed}
        onRetry={() => {
          void assignments.refetch();
          void tags.refetch();
          void targets.refetch();
        }}
      />
    );
  if (!assignments.data || !tags.data || !targets.data) return <Loading />;
  return (
    <Editor
      key={inst.id}
      inst={inst}
      initial={assignments.data}
      targets={targets.data}
      tags={tags.data}
    />
  );
}
