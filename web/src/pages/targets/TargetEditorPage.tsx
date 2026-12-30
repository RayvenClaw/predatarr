import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Link, useLocation, useNavigate, useNavigationType, useParams } from "react-router";
import { api, ApiError, unwrap } from "../../api/client";
import { keys, useLanguages, type Target } from "../../api/queries";
import {
  Button,
  Card,
  Checkbox,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  Select,
  trackSaveBarHeight,
  ui,
  buttonClass,
  cx,
  useLateText,
  type Crumb,
} from "../../components/ui";
import { AlternativeEditor } from "./AlternativeEditor";
import {
  effectiveUpgradeUntil,
  emptyAlt,
  fromDef,
  ENGLISH_HOUSEHOLD,
  hasProblems,
  MAX_ALTERNATIVES,
  RESOLUTIONS,
  toDef,
  validate,
  type AltModel,
  type TargetDef,
  type TargetModel,
  type UndeterminedAudio,
  type SubtitleFix,
  type Tri,
  type UndeterminedSubtitles,
} from "./model";
import { useLeaveGuard } from "../../lib/hooks";
import { PreviewPanel } from "./PreviewPanel";
import { UsedBy } from "./UsedBy";
import s from "./Targets.module.css";

const CRUMBS: Crumb[] = [{ label: "Targets", to: "/targets" }];

function Missing() {
  return (
    <>
      <PageHeader crumbs={CRUMBS} title="Target not found" />
      <Card>
        <EmptyState
          title="No target has this address"
          action={
            <Link className={buttonClass()} to="/targets">
              All targets
            </Link>
          }
        >
          It may have been deleted.
        </EmptyState>
      </Card>
    </>
  );
}

function Editor({ target }: { target?: Target }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const languages = useLanguages();
  const [model, setModel] = useState<TargetModel>(() =>
    fromDef(target?.definition ?? ENGLISH_HOUSEHOLD),
  );
  const [touched, setTouched] = useState(false);
  const nameInput = useRef<HTMLInputElement>(null);
  // Removing an alternative removes the focused ✕ Remove; focus goes on to what followed it,
  // the next alternative's heading or "+ Add alternative", not back to the top of the page.
  const alts = useRef<HTMLDivElement>(null);
  const addAlt = useRef<HTMLButtonElement>(null);
  const removedAlt = useRef<number | null>(null);
  // Moving an alternative keeps focus on its arrow, unless the move took it to the end where that
  // arrow is disabled: then the other one.
  const movedAlt = useRef<{ at: number; by: -1 | 1 } | null>(null);
  useEffect(() => {
    const headings = alts.current?.querySelectorAll<HTMLElement>("[data-alt-heading]");
    const moved = movedAlt.current;
    movedAlt.current = null;
    if (moved) {
      const alt = headings?.[moved.at]?.closest("section");
      const [up, down] = alt?.querySelectorAll<HTMLButtonElement>("[data-alt-move]") ?? [];
      const same = moved.by < 0 ? up : down;
      (same && !same.disabled ? same : moved.by < 0 ? down : up)?.focus();
      return;
    }
    const at = removedAlt.current;
    removedAlt.current = null;
    if (at === null) return;
    (headings?.[at] ?? addAlt.current)?.focus();
  }, [model.alternatives]);
  // Creating navigates to /targets/:id, which mounts a fresh editor: the confirmation travels in
  // the location state. Its status is inserted with the editor, so the text comes a moment later
  // to be read out, and stays until the first edit. Only on that redirect (a REPLACE): Back,
  // Forward and a reload return to the same history entry, state and all, and must neither say
  // it again nor take the focus.
  const location = useLocation();
  const navigationType = useNavigationType();
  const [arrived] = useState(() => {
    if (navigationType !== "REPLACE") return "";
    const state = location.state as { saved?: unknown } | null;
    return typeof state?.saved === "string" ? state.saved : "";
  });
  const welcome = useLateText(arrived);
  const [edited, setEdited] = useState(false);
  const [saved, setSaved] = useState("");
  // Focus went down with the form that created it; it goes on to Save, where it was.
  const saveButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const at = document.activeElement;
    if (arrived && (!at || at === document.body)) saveButton.current?.focus();
  }, [arrived]);
  const problems = validate(model);
  const invalid = hasProblems(problems);
  const def = toDef(model);
  const upgradeUntil = effectiveUpgradeUntil(model);
  const untilId = useId();
  // What was loaded or last saved, to tell unsaved edits apart.
  const [baseline, setBaseline] = useState(() =>
    JSON.stringify(toDef(fromDef(target?.definition ?? ENGLISH_HOUSEHOLD))),
  );
  const dirty = JSON.stringify(def) !== baseline;
  useLeaveGuard(dirty);

  const update = (fn: (m: TargetModel) => TargetModel) => {
    setSaved("");
    setEdited(true);
    // An edit answers a failed save; one still running keeps its busy button.
    if (save.isError) save.reset();
    setModel(fn);
  };

  const save = useMutation({
    mutationFn: () =>
      target
        ? unwrap(
            api.PUT("/api/v1/targets/{id}", { params: { path: { id: target.id } }, body: def }),
          )
        : unwrap(api.POST("/api/v1/targets", { body: def })),
    onSuccess: (out) => {
      void qc.invalidateQueries({ queryKey: keys.targets });
      void qc.invalidateQueries({ queryKey: keys.stats });
      void qc.invalidateQueries({ queryKey: keys.items });
      const message = `Saved “${out.name}”.`;
      setSaved(message);
      setBaseline(JSON.stringify(toDef(fromDef(out.definition))));
      if (!target) {
        qc.setQueryData(keys.target(out.id), out);
        void navigate(`/targets/${out.id}`, { replace: true, state: { saved: message } });
      }
    },
  });
  // A taken name is the Name field's problem: shown there, and focus goes to it once the field
  // carries the error, so a screen reader hears it.
  const nameTaken =
    save.error instanceof ApiError && save.error.code === "name_taken"
      ? save.error.message
      : undefined;
  useEffect(() => {
    if (nameTaken) nameInput.current?.focus();
  }, [nameTaken]);

  // A blocked save takes focus to the first problem, which may be screens above the button:
  // an invalid field, else an alternative's error. After the render that marks them.
  const form = useRef<HTMLFormElement>(null);
  const [blocked, setBlocked] = useState(0);
  useEffect(() => {
    if (blocked > 0)
      form.current?.querySelector<HTMLElement>('[aria-invalid="true"], [data-alt-error]')?.focus();
  }, [blocked]);

  function discard() {
    setTouched(false);
    update(() => fromDef(JSON.parse(baseline) as TargetDef));
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!invalid) save.mutate();
    else setBlocked((n) => n + 1);
  }

  return (
    <>
      <PageHeader
        crumbs={CRUMBS}
        title={target ? target.name : "New target"}
        description={
          <>
            {model.alternatives.length === 0
              ? "Files in any language meet the target; only the quality is judged."
              : "A file meets the target if any alternative passes."}
            {target && target.used_by.length > 0 && (
              <>
                {" "}
                Used by <UsedBy ids={target.used_by} />: choose another target there to delete this
                one.
              </>
            )}
          </>
        }
        actions={
          target &&
          (target.used_by.length > 0 ? (
            <Button variant="danger" disabled>
              Delete
            </Button>
          ) : (
            <Confirm
              trigger={<Button variant="danger">Delete</Button>}
              title={`Delete “${target.name}”?`}
              description="No instance uses this target, so no finding changes. This cannot be undone."
              confirmLabel="Delete target"
              onConfirm={async () => {
                await unwrap(
                  api.DELETE("/api/v1/targets/{id}", { params: { path: { id: target.id } } }),
                );
                await qc.invalidateQueries({ queryKey: keys.targets });
                // Replace: Back must not return to the deleted target's address.
                void navigate("/targets", { replace: true });
              }}
            />
          ))
        }
      />
      <div className={s.layout}>
        <form
          ref={form}
          className={s.editor}
          onSubmit={submit}
          noValidate
          aria-label="Target definition"
        >
          <Card className={s.general}>
            <Field
              label="Name"
              error={nameTaken ?? (touched || model.name ? problems.name : undefined)}
            >
              {(p) => (
                <input
                  {...p}
                  ref={nameInput}
                  className={ui.input}
                  value={model.name}
                  onChange={(e) => update((m) => ({ ...m, name: e.target.value }))}
                />
              )}
            </Field>
            <Field label="Minimum resolution">
              {(p) => (
                <Select
                  {...p}
                  value={model.minResolution ?? ""}
                  onChange={(e) =>
                    update((m) => ({
                      ...m,
                      minResolution: e.target.value ? Number(e.target.value) : null,
                    }))
                  }
                >
                  <option value="">None</option>
                  {RESOLUTIONS.map((r) => (
                    <option key={r} value={r}>
                      {r}p
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <Field
              label="Minimum custom-format score"
              hint="Below target when the *arr's score for the file is lower. Empty: no minimum."
              error={problems.cfScore}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={model.minCfScore}
                  onChange={(e) => update((m) => ({ ...m, minCfScore: e.target.value }))}
                />
              )}
            </Field>
            <Field
              label="Undetermined audio"
              hint="Tracks with no language label, when the release name does not help."
            >
              {(p) => (
                <Select
                  {...p}
                  value={model.undeterminedAudio}
                  onChange={(e) =>
                    update((m) => ({
                      ...m,
                      undeterminedAudio: e.target.value as UndeterminedAudio,
                    }))
                  }
                >
                  <option value="unknown">Report as “Can't tell”</option>
                  <option value="assume_original">Assume original language</option>
                  <option value="fail">Count as below target</option>
                </Select>
              )}
            </Field>
            <Field
              label="Unclear subtitles"
              hint="A wanted subtitle language when a track has no language label or external files are not read yet."
            >
              {(p) => (
                <Select
                  {...p}
                  value={model.undeterminedSubtitles}
                  onChange={(e) =>
                    update((m) => ({
                      ...m,
                      undeterminedSubtitles: e.target.value as UndeterminedSubtitles,
                    }))
                  }
                >
                  <option value="fail">Count as missing</option>
                  <option value="unknown">Report as “Can't tell”</option>
                </Select>
              )}
            </Field>
            <div className={s.cutoff}>
              <Checkbox
                label="Meet the profile's cutoff score"
                hint="Below target when the file's custom-format score is under the quality profile's cutoff format score."
                checked={model.meetsCutoffScore}
                onChange={(v) => update((m) => ({ ...m, meetsCutoffScore: v }))}
              />
              <Checkbox
                label="Reject CAM, telesync and screener releases"
                hint="Below target when the file is a CAM, telesync, telecine, workprint or DVD screener."
                checked={model.rejectLowSources}
                onChange={(v) => update((m) => ({ ...m, rejectLowSources: v }))}
              />
              <Checkbox
                label="Use the *arr's cutoff"
                hint="Below target when the *arr reports the quality cutoff as not met."
                checked={model.useArrCutoff}
                onChange={(v) => update((m) => ({ ...m, useArrCutoff: v }))}
              />
            </div>
          </Card>

          <Card className={s.general}>
            <h2 className={ui.eyebrow}>Hunting for this target</h2>
            <p className={ui.muted}>
              Each choice replaces the instance&apos;s setting for items judged against this target.
            </p>
            {(
              [
                ["huntMissing", "Search for missing files"],
                ["huntQuality", "Search for better quality"],
                ["huntAudio", "Search for the wanted audio"],
              ] as const
            ).map(([key, label]) => (
              <Field key={key} label={label}>
                {(p) => (
                  <Select
                    {...p}
                    value={model[key]}
                    onChange={(e) => update((m) => ({ ...m, [key]: e.target.value as Tri }))}
                  >
                    <option value="">Use the instance&apos;s setting</option>
                    <option value="on">Yes</option>
                    <option value="off">No</option>
                  </Select>
                )}
              </Field>
            ))}
            <Field
              label="Subtitle-only findings"
              hint="Report only, search (downloads the file again) or ask Bazarr for just the subtitle."
            >
              {(p) => (
                <Select
                  {...p}
                  value={model.subtitleFix}
                  onChange={(e) =>
                    update((m) => ({ ...m, subtitleFix: e.target.value as SubtitleFix | "" }))
                  }
                >
                  <option value="">Use the instance&apos;s setting</option>
                  <option value="report">Report only</option>
                  <option value="search">Search</option>
                  <option value="bazarr">Ask Bazarr</option>
                </Select>
              )}
            </Field>
          </Card>

          {languages.isError && (
            <ErrorState
              title="Could not load languages"
              error={languages.error}
              onRetry={() => void languages.refetch()}
            />
          )}
          <div className={s.alts} ref={alts}>
            {model.alternatives.map((alt, i) => (
              <div key={alt.key} className={s.altWrap}>
                {i > 0 && (
                  <p className={s.or} aria-hidden="true">
                    or
                  </p>
                )}
                <AlternativeEditor
                  index={i}
                  count={model.alternatives.length}
                  alt={alt}
                  error={problems.alts[i]}
                  languages={languages.data ?? []}
                  role={
                    upgradeUntil === null ? undefined : i < upgradeUntil ? "preferred" : "fallback"
                  }
                  onChange={(a) =>
                    update((m) => ({
                      ...m,
                      alternatives: m.alternatives.map((x) => (x.key === a.key ? a : x)),
                    }))
                  }
                  onRemove={() => {
                    removedAlt.current = i;
                    update((m) => ({
                      ...m,
                      alternatives: m.alternatives.filter((x) => x.key !== alt.key),
                    }));
                  }}
                  onMove={(by) => {
                    movedAlt.current = { at: i + by, by };
                    update((m) => {
                      const next = [...m.alternatives];
                      [next[i], next[i + by]] = [next[i + by] as AltModel, alt];
                      return { ...m, alternatives: next };
                    });
                  }}
                />
              </div>
            ))}
          </div>

          {model.alternatives.length === 0 && (
            <p className={ui.muted}>
              Any language passes. Add an alternative to ask for audio or subtitles in a language.
            </p>
          )}

          <div className={s.altFooter}>
            <div className={s.addAlt}>
              <Button
                ref={addAlt}
                disabled={model.alternatives.length >= MAX_ALTERNATIVES}
                onClick={() =>
                  update((m) => ({ ...m, alternatives: [...m.alternatives, emptyAlt()] }))
                }
              >
                <span aria-hidden="true">+</span> Add alternative
              </Button>
              <span className={ui.hint}>
                {model.alternatives.length} of {MAX_ALTERNATIVES}
              </span>
            </div>
            {model.alternatives.length > 1 && (
              // Label beside the select rather than above it: one line with "+ Add alternative".
              <div className={s.until}>
                <label htmlFor={untilId}>Keep hunting until</label>
                <Select
                  id={untilId}
                  aria-describedby={`${untilId}-hint`}
                  value={upgradeUntil ?? ""}
                  onChange={(e) =>
                    update((m) => ({
                      ...m,
                      upgradeUntil: e.target.value ? Number(e.target.value) : null,
                    }))
                  }
                >
                  <option value="">Any alternative passes</option>
                  {model.alternatives.slice(1).map((alt, i) => (
                    <option key={alt.key} value={i + 1}>
                      {i === 0 ? "Alternative 1 passes" : `One of alternatives 1–${i + 1} passes`}
                    </option>
                  ))}
                </Select>
                <span id={`${untilId}-hint`} className={cx(ui.hint, s.untilHint)}>
                  A file that passes only a later alternative is kept, but stays below target, and
                  the hunt keeps searching.
                </span>
              </div>
            )}
          </div>

          {/* The bar sticks to the bottom of the screen, so a failed save shows in it rather
              than below the form, out of view. */}
          <div
            ref={trackSaveBarHeight}
            className={s.saveBar}
            // Nothing to save and nothing to say: a phone lets the bar rest at the form's end
            // instead of covering a tenth of the screen with "No changes".
            data-idle={
              target && !dirty && !invalid && !saved && !save.error && !(arrived && !edited)
                ? ""
                : undefined
            }
          >
            <ErrorText error={nameTaken ? null : save.error} />
            <span className={ui.hint} role="status">
              {saved ||
                // Empty until the welcome arrives, or a screen reader hears "No changes" first.
                (arrived && !edited
                  ? welcome
                  : invalid
                    ? (problems.form ?? problems.name ?? "Some alternatives need attention.")
                    : dirty
                      ? "Unsaved changes"
                      : "No changes")}
            </span>
            <div className={ui.actions}>
              <Button keepFocus disabled={!dirty} onClick={discard}>
                Discard
              </Button>
              <Button
                ref={saveButton}
                type="submit"
                variant="primary"
                busy={save.isPending}
                // Nothing to save on a target as it is stored; a new one may be created as offered.
                keepFocus
                disabled={!!target && !dirty}
              >
                {target ? "Save target" : "Create target"}
              </Button>
            </div>
          </div>
        </form>

        <PreviewPanel
          def={def}
          valid={!problems.form && !problems.alts.some(Boolean)}
          targetId={target?.id}
        />
      </div>
    </>
  );
}

export function TargetEditorPage() {
  const { id } = useParams();
  const isNew = id === undefined || id === "new";
  const numeric = Number(id);
  const target = useQuery({
    queryKey: keys.target(numeric),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/targets/{id}", { params: { path: { id: numeric } }, signal })),
    enabled: !isNew && Number.isInteger(numeric) && numeric > 0,
  });

  if (isNew) return <Editor />;
  if (!Number.isInteger(numeric) || numeric <= 0) return <Missing />;
  if (target.isPending) return <Loading />;
  if (target.error instanceof ApiError && target.error.status === 404) return <Missing />;
  // A failed refresh (every target save refetches) keeps the editor and its unsaved edits; only
  // a first load that failed has nothing to show.
  if (target.isError && !target.data) {
    return (
      <>
        <PageHeader crumbs={CRUMBS} title="Target" />
        <ErrorState error={target.error} onRetry={() => void target.refetch()} />
      </>
    );
  }
  return <Editor key={target.data.id} target={target.data} />;
}
