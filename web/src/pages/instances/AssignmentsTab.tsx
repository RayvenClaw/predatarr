import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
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
  trackSaveBarHeight,
  ui,
} from "../../components/ui";
import { useLeaveGuard } from "../../lib/hooks";
import s from "./Instances.module.css";

type Assignments = Schemas["Assignments"];
type Tag = Schemas["TagOut"];
type SeriesType = Schemas["SeriesType"];

const EXCLUDE = "exclude";
const SAME = "same";
const SERIES_TYPES: { type: SeriesType; label: string }[] = [
  { type: "standard", label: "Standard" },
  { type: "daily", label: "Daily" },
  { type: "anime", label: "Anime" },
];
/** What makes a tag rule unique: the tag and the series type it is limited to. */
const ruleKey = (o: { tag_id: number; series_type?: SeriesType | null }) =>
  `${o.tag_id}:${o.series_type ?? ""}`;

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
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}) {
  return (
    <Select
      {...rest}
      value={value == null ? EXCLUDE : String(value)}
      onChange={(e) => onChange(e.target.value === EXCLUDE ? null : Number(e.target.value))}
    >
      <option value={EXCLUDE}>Skip (do not evaluate)</option>
      {targets.map((t) => (
        <option key={t.id} value={t.id}>
          {t.name}
        </option>
      ))}
    </Select>
  );
}

/** The form's content as text. A type's default that is changed moves to the end of its list; where it sits is not a change. */
function canon(a: Assignments): string {
  const defaults = [...(a.type_defaults ?? [])].sort((x, y) =>
    x.series_type < y.series_type ? -1 : x.series_type > y.series_type ? 1 : 0,
  );
  return JSON.stringify({ ...a, type_defaults: defaults });
}

function Editor({
  inst,
  initial,
  targets,
  tags,
  tagsCurrent,
  tagsError,
  onRetryTags,
}: {
  inst: Instance;
  initial: Assignments;
  targets: Target[];
  tags: Tag[];
  /** Whether the tags were loaded after the instance's last sync; until then none is described. */
  tagsCurrent: boolean;
  /** Why reloading them after that sync failed, if it did. */
  tagsError: unknown;
  onRetryTags: () => void;
}) {
  const qc = useQueryClient();
  const [draft, setDraft] = useState<Assignments>(initial);
  // Assignments changed elsewhere replace the form, unless it has unsaved edits. Compared by
  // value: every refetch is a new object. (Remounting on new data would wipe the note below.)
  const [base, setBase] = useState(initial);
  if (canon(initial) !== canon(base)) {
    const untouched = canon(draft) === canon(base);
    setBase(initial);
    if (untouched) setDraft(initial);
  }
  const [note, setNote] = useState("");
  const dirty = canon(draft) !== canon(initial);
  useLeaveGuard(dirty);
  const sonarr = inst.kind === "sonarr";
  const usedRules = new Set(draft.overrides.map(ruleKey));
  const freeTag = tags.find((t) => !usedRules.has(ruleKey({ tag_id: t.id })));
  const typeDefault = (type: SeriesType) =>
    draft.type_defaults?.find((d) => d.series_type === type);
  const tagLabel = (id: number) => tags.find((t) => t.id === id)?.label ?? `tag #${id}`;

  const sent = useRef(draft);
  const save = useMutation({
    mutationFn: () => {
      sent.current = draft;
      return unwrap(
        api.PUT("/api/v1/instances/{id}/assignments", {
          params: { path: { id: inst.id } },
          body: draft,
        }),
      );
    },
    onSuccess: (out) => {
      // An edit made while the save ran stays, still unsaved.
      setDraft((now) => (now === sent.current ? out : now));
      qc.setQueryData(keys.assignments(inst.id), out);
      void qc.invalidateQueries({ queryKey: keys.targets });
      void qc.invalidateQueries({ queryKey: keys.stats });
      setNote("Assignments saved. Findings are re-evaluated.");
    },
  });

  const update = (fn: (a: Assignments) => Assignments) => {
    setNote("");
    // An edit answers a failed save; one still running keeps its busy button.
    if (save.isError) save.reset();
    setDraft((d) => fn(d));
  };
  // Where keyboard focus goes once a rule has moved or gone: the button pressed may now be
  // disabled (the rule reached an end), blurred (the browser blurs a moved node) or removed.
  const rules = useRef<HTMLElement>(null);
  const addRule = useRef<HTMLButtonElement>(null);
  const refocus = useRef<{ tag: string; dir: "up" | "down" } | { removed: number } | null>(null);
  useEffect(() => {
    const to = refocus.current;
    refocus.current = null;
    if (!to || !rules.current) return;
    const button = (sel: string) => rules.current?.querySelector<HTMLButtonElement>(sel) ?? null;
    if ("removed" in to) {
      // The next rule's ✕, else the previous one's, else adding one.
      const removes = rules.current.querySelectorAll<HTMLButtonElement>(
        '[data-rule-action="remove"]',
      );
      (removes[to.removed] ?? removes[to.removed - 1] ?? addRule.current)?.focus();
      return;
    }
    const same = button(`[data-rule="${to.tag}"][data-rule-action="${to.dir}"]`);
    const other = button(
      `[data-rule="${to.tag}"][data-rule-action="${to.dir === "up" ? "down" : "up"}"]`,
    );
    (same && !same.disabled ? same : other)?.focus();
  }, [draft]);

  const move = (i: number, by: number) => {
    const row = draft.overrides[i];
    if (row) refocus.current = { tag: ruleKey(row), dir: by < 0 ? "up" : "down" };
    update((d) => {
      const o = [...d.overrides];
      const [moved] = o.splice(i, 1);
      if (moved) o.splice(i + by, 0, moved);
      return { ...d, overrides: o };
    });
  };
  const remove = (i: number) => {
    refocus.current = { removed: i };
    update((d) => ({ ...d, overrides: d.overrides.filter((_, j) => j !== i) }));
  };

  return (
    <div className={s.stack}>
      {targets.length === 0 && (
        <p className={ui.hint}>
          No targets exist yet. <Link to="/targets/new">New target</Link> first; until then every
          item is skipped.
        </p>
      )}
      <Card className={s.stack}>
        <div className={s.narrowField}>
          <Field label="Default target" hint="Applies to items that no tag rule below matches.">
            {(p) => (
              <TargetSelect
                {...p}
                value={draft.default_target_id}
                targets={targets}
                onChange={(v) => update((d) => ({ ...d, default_target_id: v }))}
              />
            )}
          </Field>
        </div>

        {sonarr && (
          <section aria-labelledby="types-title" className={s.stack}>
            <div>
              <h2 id="types-title" className={cx(ui.cardTitle, ui.flush)}>
                Series types
              </h2>
              <p className={ui.hint}>
                Sonarr's series type picks the target when no tag rule matches. A type left at the
                default uses the default target.
              </p>
            </div>
            <div className={s.narrowField}>
              {SERIES_TYPES.map(({ type, label }) => {
                const own = typeDefault(type);
                return (
                  <Field key={type} label={label}>
                    {(p) => (
                      <Select
                        {...p}
                        value={
                          own ? (own.target_id == null ? EXCLUDE : String(own.target_id)) : SAME
                        }
                        onChange={(e) => {
                          const v = e.target.value;
                          update((d) => {
                            const rest = (d.type_defaults ?? []).filter(
                              (x) => x.series_type !== type,
                            );
                            if (v === SAME) return { ...d, type_defaults: rest };
                            const target_id = v === EXCLUDE ? null : Number(v);
                            return {
                              ...d,
                              type_defaults: [...rest, { series_type: type, target_id }],
                            };
                          });
                        }}
                      >
                        <option value={SAME}>Same as the default target</option>
                        <option value={EXCLUDE}>Skip (do not evaluate)</option>
                        {targets.map((t) => (
                          <option key={t.id} value={t.id}>
                            {t.name}
                          </option>
                        ))}
                      </Select>
                    )}
                  </Field>
                );
              })}
            </div>
          </section>
        )}

        <section ref={rules} aria-labelledby="overrides-title" className={cx(s.stack, s.tagRules)}>
          <div>
            <h2 id="overrides-title" className={cx(ui.cardTitle, ui.flush)}>
              Tag rules
            </h2>
            <p className={ui.hint}>
              Checked top to bottom; the first tag an item carries wins
              {sonarr ? ", over the series types above" : ""}.
            </p>
          </div>
          {draft.overrides.length === 0 ? (
            <p className={ui.hint}>No tag rules.</p>
          ) : (
            <ol className={s.overrides}>
              {draft.overrides.map((o, i) => (
                // By place: the rule's values are what its selects edit, so a key made of them would
                // replace the row, and the focus in it, on every change.
                <li key={i} className={s.override}>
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
                      .filter(
                        (t) =>
                          t.id === o.tag_id ||
                          !usedRules.has(ruleKey({ tag_id: t.id, series_type: o.series_type })),
                      )
                      .map((t) => (
                        <option key={t.id} value={t.id}>
                          {t.label}
                        </option>
                      ))}
                    {!tags.some((t) => t.id === o.tag_id) && (
                      <option value={o.tag_id}>{tagLabel(o.tag_id)} (missing)</option>
                    )}
                  </Select>
                  {sonarr && (
                    <Select
                      aria-label={`Series type for rule ${i + 1}`}
                      value={o.series_type ?? ""}
                      onChange={(e) => {
                        const series_type = (e.target.value || null) as SeriesType | null;
                        update((d) => ({
                          ...d,
                          overrides: d.overrides.map((x, j) =>
                            j === i ? { ...x, series_type } : x,
                          ),
                        }));
                      }}
                    >
                      <option value="">Any type</option>
                      {SERIES_TYPES.filter(
                        ({ type }) =>
                          type === o.series_type ||
                          !usedRules.has(ruleKey({ tag_id: o.tag_id, series_type: type })),
                      ).map(({ type, label }) => (
                        <option key={type} value={type}>
                          {label} only
                        </option>
                      ))}
                    </Select>
                  )}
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
                      data-rule={ruleKey(o)}
                      data-rule-action="up"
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
                      data-rule={ruleKey(o)}
                      data-rule-action="down"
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
                      data-rule-action="remove"
                      onClick={() => remove(i)}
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
              ref={addRule}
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
              <span aria-hidden="true">+</span> Add tag rule
            </Button>
            {tags.length > 0 && !freeTag && <p className={ui.hint}>Every tag has a rule.</p>}
            {tagsError ? (
              <ErrorState
                title="Could not reload the tags"
                error={tagsError}
                onRetry={onRetryTags}
              />
            ) : (
              tags.length === 0 && (
                <p className={ui.hint}>
                  {/* Only a successful sync sets the time, and it has stored the *arr's tags; the
                      tags on screen say what it stored only once they were loaded after it. */}
                  {!tagsCurrent
                    ? "Loading the tags of the last sync…"
                    : inst.last_sync.at
                      ? `${inst.name} had no tags at its last sync. Add one there, then sync again.`
                      : "The instance has no tags (they load with the first sync)."}
                </p>
              )
            )}
          </div>
        </section>
      </Card>

      {/* A failed save shows in the bar, which sticks to the bottom of the screen; below it, it
          would be out of view. */}
      <div
        ref={trackSaveBarHeight}
        className={cx(s.stickyBar, s.stickyBarWide)}
        // Nothing to save and nothing to say: a phone lets the bar rest at the form's end.
        data-idle={!dirty && !note && !save.error ? "" : undefined}
      >
        <ErrorText error={save.error} />
        <span className={ui.hint} role="status">
          {note || (dirty ? "Unsaved changes" : "No changes")}
        </span>
        <div className={ui.actions}>
          <Button keepFocus disabled={!dirty} onClick={() => update(() => initial)}>
            Discard
          </Button>
          <Button
            variant="primary"
            keepFocus
            busy={save.isPending}
            disabled={!dirty}
            onClick={() => save.mutate()}
          >
            Save assignments
          </Button>
        </div>
      </div>
    </div>
  );
}

export function AssignmentsTab({ inst }: { inst: Instance }) {
  const assignments = useQuery({
    queryKey: keys.assignments(inst.id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/assignments", {
          params: { path: { id: inst.id } },
          signal,
        }),
      ),
  });
  // The tags are the *arr's as of a sync, which stores them before it sets its time. Each load
  // keeps the last sync time the tab knew when it asked: the editor's note on no tags waits for
  // tags loaded after the latest sync, while they reload or when that failed, and tags cached from
  // before it are reloaded. The tab stays mounted, so a newer sync reloads them here; a refetch
  // rather than a key with the time, which would drop the editor while loading.
  const qc = useQueryClient();
  const syncedAt = inst.last_sync.at;
  const known = useRef(syncedAt);
  const tags = useQuery({
    queryKey: ["tags", inst.id],
    queryFn: async ({ signal }) => {
      const after = known.current;
      const list = await unwrap(
        api.GET("/api/v1/instances/{id}/tags", { params: { path: { id: inst.id } }, signal }),
      );
      return { list, after };
    },
  });
  const loaded = tags.data !== undefined;
  const loadedAfter = tags.data?.after;
  useEffect(() => {
    known.current = syncedAt;
    if (loaded && loadedAfter !== syncedAt) {
      void qc.invalidateQueries({ queryKey: ["tags", inst.id] });
    }
  }, [qc, inst.id, syncedAt, loaded, loadedAfter]);
  const tagsCurrent = loaded && loadedAfter === syncedAt;
  const targets = useTargets();

  // A failed refresh keeps the editor and its unsaved draft (the tab stays mounted to keep
  // it); only a first load that failed has nothing to show.
  const failed = [assignments, tags, targets].find((q) => q.isError && !q.data)?.error;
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
      tags={tags.data.list}
      tagsCurrent={tagsCurrent}
      // A failed reload of tags that are current changes nothing on screen.
      tagsError={!tagsCurrent && tags.isError ? tags.error : null}
      onRetryTags={() => void tags.refetch()}
    />
  );
}
