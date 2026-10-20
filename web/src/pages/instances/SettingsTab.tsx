import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import { keys, type Instance } from "../../api/queries";
import {
  Button,
  Checkbox,
  ErrorText,
  Field,
  Select,
  ui,
  type FieldControlProps,
} from "../../components/ui";
import { formatDuration } from "../../lib/format";
import { useLeaveGuard } from "../../lib/hooks";
import {
  bestUnit,
  clockText,
  DAY_NAMES,
  offsetText,
  parseClock,
  parseOffset,
  rangeError,
  SETTING_GROUPS,
  UNITS,
  unitSeconds,
  type Settings,
  type SettingKey,
  type Spec,
  type Unit,
} from "./settingsSpec";
import s from "./Instances.module.css";

type Draft = Record<SettingKey, unknown>;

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
  ...controlProps
}: {
  minutes: number;
  onChange: (minutes: number) => void;
} & FieldControlProps) {
  const [text, setText] = useState(clockText(minutes));
  return (
    <input
      {...controlProps}
      className={ui.input}
      type="time"
      value={text}
      onChange={(e) => {
        setText(e.target.value);
        onChange(parseClock(e.target.value));
      }}
    />
  );
}

/** UTC offset as text, with a shortcut for this browser's zone. */
function OffsetInput({
  minutes,
  onChange,
  ...controlProps
}: {
  minutes: number;
  onChange: (minutes: number) => void;
} & FieldControlProps) {
  const [text, setText] = useState(offsetText(minutes));
  return (
    <div className={s.duration}>
      <input
        {...controlProps}
        className={ui.input}
        type="text"
        inputMode="text"
        autoComplete="off"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          onChange(parseOffset(e.target.value));
        }}
      />
      <Button
        onClick={() => {
          // getTimezoneOffset is minutes *behind* UTC.
          const here = -new Date().getTimezoneOffset();
          setText(offsetText(here));
          onChange(here);
        }}
      >
        This browser
      </Button>
    </div>
  );
}

function SettingControl({
  spec,
  value,
  error,
  onChange,
  bazarrReady,
}: {
  spec: Spec;
  value: unknown;
  error: string | null;
  onChange: (v: unknown) => void;
  bazarrReady: boolean;
}) {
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
        {() => (
          <div className={s.days} role="group" aria-label={spec.label}>
            {DAY_NAMES.map((name, bit) => (
              <label key={name} className={s.day}>
                <input
                  type="checkbox"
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
            minutes={typeof value === "number" ? value : NaN}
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
            minutes={typeof value === "number" ? value : NaN}
            onChange={onChange}
          />
        )}
      </Field>
    );
  }
  const hint =
    spec.kind === "duration" && typeof value === "number" && Number.isFinite(value)
      ? `${spec.hint} · now ${formatDuration(value)}`
      : spec.hint;
  return (
    <Field label={spec.label} hint={hint} error={error}>
      {(p) => {
        if (spec.kind === "enum") {
          return (
            <Select {...p} value={String(value)} onChange={(e) => onChange(e.target.value)}>
              {spec.options.map(([v, l]) => {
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

/** Every InstanceSettings field; PATCHes only what changed. */
export function SettingsTab({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const [formKey, setFormKey] = useState(0);
  const [draft, setDraft] = useState<Draft>(() => ({ ...inst.settings }));
  // Settings changed elsewhere (another tab, a restore) replace the form, unless
  // the person has unsaved edits. Compared by value: every refetch is a new object.
  const [base, setBase] = useState(inst.settings);
  if (JSON.stringify(inst.settings) !== JSON.stringify(base)) {
    const untouched = JSON.stringify(draft) === JSON.stringify(base);
    setBase(inst.settings);
    if (untouched) {
      setDraft({ ...inst.settings });
      setFormKey((k) => k + 1);
    }
  }
  const [saved, setSaved] = useState("");
  const specs = SETTING_GROUPS.flatMap((g) => g.specs);
  const errors: Record<string, string | null> = Object.fromEntries(
    specs.map((sp) => [sp.key, rangeError(sp, draft[sp.key])]),
  );
  if (!errors.window_end && draft.window_start === draft.window_end) {
    errors.window_end = "The window must start and end at different times.";
  }
  const invalid = Object.values(errors).some(Boolean);
  const changed = specs.filter((sp) => draft[sp.key] !== inst.settings[sp.key]);
  useLeaveGuard(changed.length > 0);

  const save = useMutation({
    mutationFn: () => {
      const patch: Partial<Settings> = Object.fromEntries(
        changed.map((sp) => [sp.key, draft[sp.key]]),
      );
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
      setDraft({ ...out.settings });
      setSaved("Settings saved.");
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setSaved("");
    if (!invalid && changed.length > 0) save.mutate();
  }

  return (
    <form onSubmit={submit} className={s.settingsForm} key={formKey} noValidate>
      {SETTING_GROUPS.map((g) => (
        <fieldset key={g.title} className={s.fieldset}>
          <legend className={s.legend}>{g.title}</legend>
          <p className={ui.hint}>{g.description}</p>
          <div className={s.settingsGrid}>
            {g.specs.map((sp) => (
              <SettingControl
                key={sp.key}
                spec={sp}
                value={draft[sp.key]}
                error={errors[sp.key] ?? null}
                bazarrReady={inst.bazarr.configured}
                onChange={(v) => {
                  setSaved("");
                  setDraft((d) => ({ ...d, [sp.key]: v }));
                }}
              />
            ))}
          </div>
        </fieldset>
      ))}
      <div className={s.stickyBar}>
        <span className={ui.hint} role="status">
          {saved ||
            (changed.length
              ? `${changed.length} unsaved ${changed.length === 1 ? "change" : "changes"}`
              : "No changes")}
        </span>
        <div className={ui.actions}>
          <Button
            disabled={changed.length === 0}
            onClick={() => {
              setDraft({ ...inst.settings });
              setFormKey((k) => k + 1);
              save.reset();
            }}
          >
            Discard
          </Button>
          <Button
            type="submit"
            variant="primary"
            busy={save.isPending}
            disabled={invalid || changed.length === 0}
          >
            Save settings
          </Button>
        </div>
      </div>
      <ErrorText error={save.error} />
    </form>
  );
}
