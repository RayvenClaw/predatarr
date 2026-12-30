import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import { keys, useTitleLanguages, type Instance } from "../../api/queries";
import { SectionNav } from "../../components/SectionNav";
import { LanguagePicker } from "../../components/LanguagePicker";
import { TimeZoneInput } from "../../components/TimeZoneInput";
import {
  Button,
  Checkbox,
  Chip,
  cx,
  ErrorText,
  Field,
  Modal,
  Select,
  trackSaveBarHeight,
  ui,
  type FieldControlProps,
} from "../../components/ui";
import { formatDuration, plural } from "../../lib/format";
import { useLeaveGuard } from "../../lib/hooks";
import {
  bestUnit,
  clockText,
  DAY_NAMES,
  offsetText,
  parseClock,
  parseOffset,
  rangeError,
  ADVANCED_KEYS,
  onlyFits,
  SETTING_GROUPS,
  type Only,
  SETTING_SECTIONS,
  UNITS,
  unitSeconds,
  type Settings,
  type SettingKey,
  type Spec,
  type Unit,
} from "./settingsSpec";
import s from "./Instances.module.css";
import { appName } from "../../lib/apps";

type Draft = Record<SettingKey, unknown>;

/**
 * The sections that write into the *arr. Switching one off leaves what it wrote, so the person
 * says what happens to it. The delay goes first: its bypass score comes from the formats.
 */
const ARR_WRITERS = [
  { key: "delay_mode", what: "predatarr's delay profile", path: "delay" },
  {
    key: "formats_mode",
    what: "predatarr's language formats and profile changes",
    path: "formats",
  },
] as const;
type ArrWriter = (typeof ARR_WRITERS)[number];

/** Whether anything of this section is in the *arr. A failed read counts: better to ask. */
async function hasWritten(instance: number, writer: ArrWriter): Promise<boolean> {
  const params = { params: { path: { id: instance } } };
  try {
    const plan =
      writer.path === "delay"
        ? await unwrap(api.GET("/api/v1/instances/{id}/delay", params))
        : await unwrap(api.GET("/api/v1/instances/{id}/formats", params));
    return plan.managed;
  } catch {
    return true;
  }
}

/** Whether each of them came out of the *arr. */
async function removedAll(instance: number, writers: ArrWriter[]) {
  try {
    for (const w of writers) await removeWritten(instance, w);
    return true;
  } catch {
    return false;
  }
}

function removeWritten(instance: number, writer: ArrWriter) {
  const params = { params: { path: { id: instance } } };
  return writer.path === "delay"
    ? unwrap(api.POST("/api/v1/instances/{id}/delay/remove", params))
    : unwrap(api.POST("/api/v1/instances/{id}/formats/remove", params));
}

/** Whether two setting values are equal: lists by their items, not by identity. */
function same(a: unknown, b: unknown): boolean {
  return Array.isArray(a) && Array.isArray(b)
    ? a.length === b.length && a.every((v, i) => v === b[i])
    : a === b;
}

/** A searchable pick of every language the server can keep titles in. */
function TitleLanguagesControl({
  spec,
  value,
  error,
  onChange,
}: {
  spec: Spec;
  value: unknown;
  error: string | null;
  onChange: (v: unknown) => void;
}) {
  const languages = useTitleLanguages();
  const errId = useId();
  const codes = Array.isArray(value) ? value.filter((c): c is string => typeof c === "string") : [];
  const all = languages.data ?? [];
  return (
    <div className={s.wideField}>
      <LanguagePicker
        label={spec.label}
        hint={spec.hint}
        languages={all}
        max={Math.max(all.length, codes.length, 1)}
        value={codes}
        invalid={!!error}
        describedBy={error ? errId : undefined}
        onChange={onChange}
      />
      {error && (
        <span id={errId} className={ui.fieldError}>
          {error}
        </span>
      )}
      {languages.isError && (
        <span className={ui.fieldError}>
          Could not load the languages; reload the page to try again.
        </span>
      )}
    </div>
  );
}

function DurationInput({
  seconds,
  onChange,
  controlProps,
}: {
  seconds: number;
  onChange: (seconds: number) => void;
  controlProps: FieldControlProps;
}) {
  const [unit, setUnit] = useState<Unit>(bestUnit(seconds));
  const [text, setText] = useState(String(seconds / unitSeconds(bestUnit(seconds))));
  const emit = (t: string, u: Unit) => {
    const n = t.trim() === "" ? NaN : Number(t);
    onChange(Number.isFinite(n) ? Math.round(n * unitSeconds(u)) : NaN);
  };
  return (
    <div className={s.duration}>
      <input
        {...controlProps}
        className={ui.input}
        type="number"
        inputMode="decimal"
        min={0}
        step="any"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          emit(e.target.value, unit);
        }}
      />
      <Select
        aria-label="Unit"
        value={unit}
        onChange={(e) => {
          const u = e.target.value as Unit;
          setUnit(u);
          emit(text, u);
        }}
      >
        {UNITS.map(([u]) => (
          <option key={u} value={u}>
            {u}
          </option>
        ))}
      </Select>
    </div>
  );
}

/** HH:MM, kept as typed until it parses. */
function ClockInput({
  minutes,
  onChange,
  disabled,
  ...controlProps
}: {
  minutes: number;
  onChange: (minutes: number) => void;
  disabled: boolean;
} & FieldControlProps) {
  const [text, setText] = useState(clockText(minutes));
  return (
    <input
      {...controlProps}
      className={ui.input}
      type="time"
      disabled={disabled}
      value={text}
      onChange={(e) => {
        setText(e.target.value);
        onChange(parseClock(e.target.value));
      }}
    />
  );
}

/** UTC offset as text, kept as typed until it parses. */
function OffsetInput({
  minutes,
  onChange,
  ...controlProps
}: {
  minutes: number;
  onChange: (minutes: number) => void;
  disabled: boolean;
} & FieldControlProps) {
  const [text, setText] = useState(offsetText(minutes));
  return (
    <input
      {...controlProps}
      className={ui.input}
      type="text"
      autoComplete="off"
      value={text}
      onChange={(e) => {
        setText(e.target.value);
        onChange(parseOffset(e.target.value));
      }}
    />
  );
}

function SettingControl({
  spec,
  value,
  error,
  onChange,
  bazarrReady,
  disabled,
}: {
  spec: Spec;
  value: unknown;
  error: string | null;
  onChange: (v: unknown) => void;
  bazarrReady: boolean;
  /** The field does not apply to the current choices (a window while hunting at any time). */
  disabled: boolean;
}) {
  if (spec.kind === "languages") {
    return <TitleLanguagesControl spec={spec} value={value} error={error} onChange={onChange} />;
  }
  if (spec.kind === "bool") {
    return (
      <Checkbox
        label={spec.label}
        hint={spec.hint || undefined}
        checked={value === true}
        onChange={onChange}
      />
    );
  }
  if (spec.kind === "days") {
    const mask = typeof value === "number" ? value : 0;
    return (
      <Field label={spec.label} hint={spec.hint} error={error}>
        {(p) => (
          <div
            id={p.id}
            className={s.days}
            role="group"
            aria-label={spec.label}
            // The hint and "Pick at least one day." belong to the group of boxes.
            aria-describedby={p["aria-describedby"]}
          >
            {DAY_NAMES.map((name, bit) => (
              <label key={name} className={s.day}>
                <input
                  type="checkbox"
                  disabled={disabled}
                  checked={(mask & (1 << bit)) !== 0}
                  onChange={(e) =>
                    onChange(e.target.checked ? mask | (1 << bit) : mask & ~(1 << bit))
                  }
                />
                {name}
              </label>
            ))}
          </div>
        )}
      </Field>
    );
  }
  if (spec.kind === "clock") {
    return (
      <Field label={spec.label} hint={spec.hint} error={error}>
        {(p) => (
          <ClockInput
            {...p}
            disabled={disabled}
            minutes={typeof value === "number" ? value : NaN}
            onChange={onChange}
          />
        )}
      </Field>
    );
  }
  if (spec.kind === "zone") {
    return (
      <Field label={spec.label} hint={spec.hint} error={error}>
        {(p) => (
          <TimeZoneInput
            {...p}
            disabled={disabled}
            value={typeof value === "string" ? value : ""}
            onChange={onChange}
          />
        )}
      </Field>
    );
  }
  if (spec.kind === "offset") {
    return (
      <Field label={spec.label} hint={spec.hint} error={error}>
        {(p) => (
          <OffsetInput
            {...p}
            disabled={disabled}
            minutes={typeof value === "number" ? value : NaN}
            onChange={onChange}
          />
        )}
      </Field>
    );
  }
  // A section's master switch owns "off": picked here it would disable this very select.
  const isSwitch = SETTING_SECTIONS.some((sec) => sec.switch?.key === spec.key);
  const hint =
    spec.kind === "duration" && typeof value === "number" && Number.isFinite(value)
      ? `${spec.hint} · now ${(spec.min === 0 || spec.allowZero) && value === 0 ? (spec.zero ?? "never") : formatDuration(value)}`
      : spec.hint;
  return (
    <Field label={spec.label} hint={hint} error={error}>
      {(p) => {
        if (spec.kind === "enum") {
          return (
            <Select {...p} value={String(value)} onChange={(e) => onChange(e.target.value)}>
              {spec.options
                .filter(([v]) => !(isSwitch && v === "off" && value !== "off"))
                .map(([v, l]) => {
                  const needsBazarr = spec.key === "subtitle_fix" && v === "bazarr" && !bazarrReady;
                  return (
                    <option key={v} value={v} disabled={needsBazarr}>
                      {needsBazarr ? `${l} (connect Bazarr first)` : l}
                    </option>
                  );
                })}
            </Select>
          );
        }
        if (spec.kind === "duration") {
          return (
            <DurationInput
              seconds={typeof value === "number" ? value : 0}
              onChange={onChange}
              controlProps={p}
            />
          );
        }
        return (
          <input
            {...p}
            className={ui.input}
            type="number"
            inputMode={spec.kind === "float" ? "decimal" : "numeric"}
            min={spec.min}
            max={spec.max}
            step={spec.step ?? 1}
            value={typeof value === "number" && Number.isFinite(value) ? value : ""}
            onChange={(e) => onChange(e.target.value === "" ? NaN : Number(e.target.value))}
          />
        );
      }}
    </Field>
  );
}

const SHOW_ALL_KEY = "predatarr.settings.all";

function readShowAll() {
  try {
    return localStorage.getItem(SHOW_ALL_KEY) === "1";
  } catch {
    return false;
  }
}

function saveShowAll(all: boolean) {
  try {
    if (all) localStorage.setItem(SHOW_ALL_KEY, "1");
    else localStorage.removeItem(SHOW_ALL_KEY);
  } catch {
    // Blocked storage: the choice lasts until the page is left.
  }
}

/** Every InstanceSettings field; PATCHes only what changed. */
export function SettingsTab({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const [formKey, setFormKey] = useState(0);
  const [draft, setDraft] = useState<Draft>(() => ({ ...inst.settings }));
  // Bumped per field the server replaced, so its input remounts and rereads the value.
  const [versions, setVersions] = useState<Partial<Record<SettingKey, number>>>({});
  const forThisKind = (x: { only?: Only }) => onlyFits(x.only, inst.kind);
  const sections = SETTING_SECTIONS.filter(forThisKind);
  const groups = SETTING_GROUPS.filter(
    (g) => forThisKind(g) && sections.some((sec) => sec.id === g.section),
  );
  const specs = groups.flatMap((g) => g.specs).filter(forThisKind);
  // The sections' master switches are settings too, some with a field in a group as well: one each.
  const switchKeys = sections.flatMap((sec) => (sec.switch ? [sec.switch.key] : []));
  const tracked: SettingKey[] = [...new Set([...specs.map((sp) => sp.key), ...switchKeys])];
  // Settings changed elsewhere (another tab, removing Bazarr, a restore) replace the fields the
  // person has not touched; their own edits stay. Otherwise Save would write the old values of
  // untouched fields back over the new ones. Compared by value: every refetch is a new object.
  const [base, setBase] = useState(inst.settings);
  if (JSON.stringify(inst.settings) !== JSON.stringify(base)) {
    const theirs = tracked.filter(
      (k) => !same(inst.settings[k], base[k]) && same(draft[k], base[k]),
    );
    setBase(inst.settings);
    if (theirs.length > 0) {
      setDraft((d) => ({ ...d, ...Object.fromEntries(theirs.map((k) => [k, inst.settings[k]])) }));
      setVersions((v) => ({
        ...v,
        ...Object.fromEntries(theirs.map((k) => [k, (v[k] ?? 0) + 1])),
      }));
    }
  }
  const [saved, setSaved] = useState("");
  const errors: Record<string, string | null> = Object.fromEntries(
    specs.map((sp) => [sp.key, rangeError(sp, draft[sp.key])]),
  );
  if (!errors.window_end && draft.window_start === draft.window_end) {
    errors.window_end = "The window must start and end at different times.";
  }
  const problems = Object.values(errors).filter(Boolean).length;
  const invalid = problems > 0;
  // A field that does not apply (a window while hunting at any time) is disabled, unless it is
  // in error: the start/end check runs whatever the mode, and Save would stay blocked with no way
  // to fix it. Once usable it stays so until the field applies again, or the edit that fixes it
  // would disable it under the person's hands and drop their focus.
  const idle = (sp: Spec) => "activeWhen" in sp && sp.activeWhen?.(draft) === false;
  const [keptUsable, setKeptUsable] = useState<SettingKey[]>([]);
  const usable = specs
    .filter((sp) => idle(sp) && (!!errors[sp.key] || keptUsable.includes(sp.key)))
    .map((sp) => sp.key);
  if (usable.join() !== keptUsable.join()) setKeptUsable(usable);
  const changed = tracked.filter((k) => !same(draft[k], inst.settings[k]));
  useLeaveGuard(changed.length > 0);
  const [showAll, setShowAll] = useState(readShowAll);
  // A fine-tuning field stays in view while it is edited or wrong, so nothing changes unseen.
  // Fields and switches apart: side by side a tall field leaves holes beside the short switches.
  const controls = (group: Spec[]) =>
    group.length > 0 && (
      // A lone switch takes the row: its explanation would wrap to four lines in one column.
      <div
        className={cx(
          s.settingsGrid,
          group.length === 1 && group[0]?.kind === "bool" && s.loneSwitch,
        )}
      >
        {group.map((sp) => (
          <SettingControl
            key={`${sp.key}:${versions[sp.key] ?? 0}`}
            spec={sp}
            value={draft[sp.key]}
            error={errors[sp.key] ?? null}
            bazarrReady={inst.bazarr.configured}
            disabled={idle(sp) && !usable.includes(sp.key)}
            onChange={(v) => {
              setSaved("");
              // An edit answers a failed save; one still running keeps its busy button.
              if (save.isError) save.reset();
              setDraft((d) => ({ ...d, [sp.key]: v }));
            }}
          />
        ))}
      </div>
    );
  const shown = (sp: Spec) =>
    forThisKind(sp) &&
    (showAll || !ADVANCED_KEYS.has(sp.key) || !!errors[sp.key] || changed.includes(sp.key));
  const hiddenCount = specs.filter((sp) => !shown(sp)).length;

  const sent = useRef(draft);
  const save = useMutation({
    mutationFn: () => {
      sent.current = draft;
      const patch: Partial<Settings> = Object.fromEntries(changed.map((k) => [k, draft[k]]));
      return unwrap(
        api.PATCH("/api/v1/instances/{id}", {
          params: { path: { id: inst.id } },
          // The schema types `settings` as an opaque object; the server validates each key.
          body: { settings: patch as Record<string, never> },
        }),
      );
    },
    onSuccess: (out) => {
      qc.setQueryData(keys.instances, (list: Instance[] | undefined) =>
        list?.map((i) => (i.id === out.id ? out : i)),
      );
      void qc.invalidateQueries({ queryKey: keys.instances });
      // An edit made while the save ran stays, still unsaved.
      setDraft((now) => (now === sent.current ? { ...out.settings } : now));
      setSaved("Settings saved.");
    },
  });

  // Sections this save switches off that left something in the *arr: asked about before saving.
  const [leftBehind, setLeftBehind] = useState<ArrWriter[]>([]);
  const [removeFailed, setRemoveFailed] = useState(false);
  const check = useMutation({
    mutationFn: async () => {
      const off = ARR_WRITERS.filter((w) => changed.includes(w.key) && draft[w.key] === "off");
      const written = await Promise.all(off.map((w) => hasWritten(inst.id, w)));
      return off.filter((_, i) => written[i]);
    },
    onSuccess: (writers) => {
      if (writers.length > 0) setLeftBehind(writers);
      else save.mutate();
    },
  });
  const decide = useMutation({
    mutationFn: async (remove: boolean) => {
      await save.mutateAsync();
      if (!remove) return;
      // A failed save shows in the bar; a failed removal leaves the settings saved.
      if (await removedAll(inst.id, leftBehind))
        setSaved("Settings saved, and what predatarr wrote removed.");
      else setRemoveFailed(true);
    },
    onSettled: () => {
      setLeftBehind([]);
      void qc.invalidateQueries({ queryKey: ["delay", inst.id] });
      void qc.invalidateQueries({ queryKey: ["formats", inst.id] });
      void qc.invalidateQueries({ queryKey: keys.preflight(inst.id) });
    },
  });
  const app = appName(inst.kind);

  function submit(e: FormEvent) {
    e.preventDefault();
    setSaved("");
    setRemoveFailed(false);
    if (!invalid && changed.length > 0) check.mutate();
  }

  return (
    <form onSubmit={submit} className={s.settingsForm} key={formKey} noValidate>
      <SectionNav
        label="Settings sections"
        sections={sections.map((sec) => ({
          id: `settings-${sec.id}`,
          title: sec.title,
          on: sec.switch ? sec.switch.isOn(draft[sec.switch.key]) : null,
        }))}
      />
      <div className={s.detailToggle}>
        <span className={ui.hint}>
          {showAll
            ? "Showing every setting."
            : `Showing the main settings; ${plural(hiddenCount, "fine-tuning setting")} hidden.`}
        </span>
        <Button
          size="sm"
          onClick={() => {
            setShowAll(!showAll);
            saveShowAll(!showAll);
          }}
        >
          {showAll ? "Show only the main settings" : "Show all settings"}
        </Button>
      </div>
      {sections.map((sec) => {
        const on = sec.switch ? sec.switch.isOn(draft[sec.switch.key]) : true;
        return (
          <section
            key={sec.id}
            id={`settings-${sec.id}`}
            className={s.section}
            aria-labelledby={`settings-${sec.id}-title`}
            // Scrolled to from the nav, which lies above it.
            tabIndex={-1}
          >
            <header className={s.sectionHead}>
              <div>
                <h2 id={`settings-${sec.id}-title`} className={s.sectionTitle}>
                  {sec.title}
                  {sec.switch && <Chip tone={on ? "ok" : "neutral"}>{on ? "On" : "Off"}</Chip>}
                </h2>
                <p className={ui.hint}>{sec.summary}</p>
              </div>
              {sec.switch && (
                <Checkbox
                  label={sec.switch.label}
                  checked={on}
                  onChange={(v) => {
                    const sw = sec.switch;
                    if (!sw) return;
                    setSaved("");
                    if (save.isError) save.reset();
                    // Back on from "off" restores what is saved, if that was on (they switched it
                    // off in this very edit); otherwise the safe default.
                    const saved = inst.settings[sw.key];
                    // An off section cannot be edited, so a value in error there would hold Save
                    // back with no way to fix it: such fields go back to what is saved.
                    const broken = v
                      ? []
                      : groups
                          .filter((g) => g.section === sec.id)
                          .flatMap((g) => g.specs)
                          .filter((sp) => errors[sp.key])
                          .map((sp) => sp.key);
                    // Its error is about the start as much as the end.
                    if (broken.includes("window_end")) broken.push("window_start");
                    setDraft((d) => ({
                      ...d,
                      ...Object.fromEntries(broken.map((k) => [k, inst.settings[k]])),
                      [sw.key]: v ? (saved !== sw.off ? saved : sw.on) : sw.off,
                    }));
                    setVersions((vs) => ({
                      ...vs,
                      ...Object.fromEntries(broken.map((k) => [k, (vs[k] ?? 0) + 1])),
                    }));
                  }}
                />
              )}
            </header>
            {!on && sec.offNote && (
              <p className={s.offNote} role="note">
                {sec.offNote}
              </p>
            )}
            {/* A disabled fieldset disables every control in it, so an off feature's settings
                stay visible, and can be read, but not changed. */}
            <fieldset className={s.sectionBody} disabled={!on}>
              <legend className="visually-hidden">{sec.title} settings</legend>
              {groups
                .filter((g) => g.section === sec.id)
                .map((g, gi) =>
                  g.specs.some(shown) ? (
                    <div
                      key={g.title}
                      className={s.group}
                      role="group"
                      aria-labelledby={`settings-${sec.id}-group-${gi}`}
                    >
                      {/* A section with one card of its own name already says it in its heading. */}
                      <h3
                        id={`settings-${sec.id}-group-${gi}`}
                        className={g.title === sec.title ? "visually-hidden" : s.groupTitle}
                      >
                        {g.title}
                      </h3>
                      <p className={ui.hint}>{g.description}</p>
                      {controls(g.specs.filter((sp) => shown(sp) && sp.kind !== "bool"))}
                      {controls(g.specs.filter((sp) => shown(sp) && sp.kind === "bool"))}
                    </div>
                  ) : null,
                )}
            </fieldset>
          </section>
        );
      })}
      {/* The bar sticks to the bottom of the screen, so a failed save shows in it rather than
          below the form, out of view. A disabled Save says what holds it back. */}
      <div
        ref={trackSaveBarHeight}
        className={s.stickyBar}
        // Nothing to save and nothing to say: a phone lets the bar rest at the form's end.
        data-idle={
          changed.length === 0 && !invalid && !saved && !save.error && !removeFailed
            ? ""
            : undefined
        }
      >
        <ErrorText error={save.error} />
        {removeFailed && (
          <p className={ui.errorText} role="alert">
            Settings saved, but what predatarr wrote could not be removed. Use Remove on the
            Preflight tab.
          </p>
        )}
        <span className={ui.hint} role="status">
          {(changed.length === 0 && saved) ||
            (invalid
              ? `Fix ${plural(problems, "field")} before saving`
              : changed.length
                ? `${plural(changed.length, "unsaved change")}`
                : "No changes")}
        </span>
        <div className={ui.actions}>
          <Button
            keepFocus
            disabled={changed.length === 0}
            onClick={() => {
              setDraft({ ...inst.settings });
              setFormKey((k) => k + 1);
              setKeptUsable([]);
              save.reset();
            }}
          >
            Discard
          </Button>
          <Button
            type="submit"
            variant="primary"
            keepFocus
            busy={save.isPending || check.isPending}
            disabled={invalid || changed.length === 0}
          >
            Save settings
          </Button>
        </div>
      </div>
      <Modal
        open={leftBehind.length > 0}
        onOpenChange={(open) => {
          if (!open) setLeftBehind([]);
        }}
        busy={decide.isPending}
        title={`Keep what predatarr wrote in ${app}?`}
        description="Switched off, predatarr stops changing it. Kept, it stays in use and is picked up again when you switch this on. Removed, it goes, and what it replaced comes back unless someone changed it since."
        footer={
          <>
            <Button disabled={decide.isPending} onClick={() => setLeftBehind([])}>
              Cancel
            </Button>
            <Button disabled={decide.isPending} onClick={() => decide.mutate(false)}>
              Keep it
            </Button>
            <Button
              variant="danger"
              busy={decide.isPending && decide.variables}
              onClick={() => decide.mutate(true)}
            >
              Remove it
            </Button>
          </>
        }
      >
        <ul className={ui.flush}>
          {leftBehind.map((w) => (
            <li key={w.key}>{w.what}</li>
          ))}
        </ul>
      </Modal>
    </form>
  );
}
