import { useId, type ReactNode } from "react";
import type { Language } from "../../api/queries";
import { LanguagePicker } from "../../components/LanguagePicker";
import { Button, Checkbox, Field, Select, ui } from "../../components/ui";
import {
  MAX_LANGS,
  type AltModel,
  type AltProblem,
  type Forced,
  type Mode,
  type RuleModel,
  type Sdh,
  type SubSource,
} from "./model";
import s from "./Targets.module.css";

function ModeSwitch({
  value,
  onChange,
  name,
}: {
  value: Mode;
  onChange: (m: Mode) => void;
  name: string;
}) {
  const id = useId();
  return (
    <fieldset className={s.mode}>
      <legend className="visually-hidden">{name}: how the languages combine</legend>
      {(
        [
          ["any_of", "Any of"],
          ["all_of", "All of"],
        ] as const
      ).map(([m, text]) => (
        <label key={m} className={s.modeOption} htmlFor={`${id}-${m}`}>
          <input
            id={`${id}-${m}`}
            type="radio"
            name={`${id}-mode`}
            value={m}
            checked={value === m}
            onChange={() => onChange(m)}
          />
          {text}
        </label>
      ))}
    </fieldset>
  );
}

function RuleEditor({
  title,
  rule,
  onChange,
  languages,
  describedBy,
  children,
}: {
  title: "Audio" | "Subtitles";
  rule: RuleModel;
  onChange: (r: RuleModel) => void;
  languages: Language[];
  /** The alternative's error, while it shows and is about this rule. */
  describedBy?: string;
  children?: ReactNode;
}) {
  return (
    <div className={s.rule}>
      <Checkbox
        label={<strong>Require {title.toLowerCase()}</strong>}
        checked={rule.enabled}
        onChange={(enabled) => onChange({ ...rule, enabled })}
        describedBy={describedBy}
      />
      {rule.enabled && (
        <div className={s.ruleBody}>
          <ModeSwitch
            name={title}
            value={rule.mode}
            onChange={(mode) => onChange({ ...rule, mode })}
          />
          <LanguagePicker
            label={`${title} languages`}
            languages={languages}
            allowOriginal
            max={MAX_LANGS}
            value={rule.langs}
            invalid={rule.langs.length === 0 || rule.langs.length > MAX_LANGS}
            describedBy={describedBy}
            hint={
              rule.mode === "any_of"
                ? "Passes if the file has at least one of these."
                : "Passes only if the file has every one of these."
            }
            onChange={(langs) => onChange({ ...rule, langs })}
          />
          {children}
        </div>
      )}
    </div>
  );
}

export function AlternativeEditor({
  index,
  alt,
  error,
  languages,
  canRemove,
  onChange,
  onRemove,
}: {
  index: number;
  alt: AltModel;
  error?: AltProblem;
  languages: Language[];
  canRemove: boolean;
  onChange: (a: AltModel) => void;
  onRemove: () => void;
}) {
  const headingId = useId();
  const errorId = `${headingId}-error`;
  // The controls of the rule the error is about take it as their description; those of both
  // rules when it is about both of them, or the whole alternative's ("Require audio,
  // subtitles, or both").
  const describedBy = (side: "audio" | "subtitles") =>
    error && (error.side === side || error.side === "both") ? errorId : undefined;
  const subs = alt.subtitles;
  return (
    <section className={s.alt} aria-labelledby={headingId}>
      <div className={s.altHead}>
        {/* Focusable from script: removing the alternative before it hands focus here. */}
        <h3 id={headingId} tabIndex={-1} data-alt-heading>
          Alternative {index + 1}
        </h3>
        <Button
          size="sm"
          variant="ghost"
          disabled={!canRemove}
          aria-label={`Remove alternative ${index + 1}`}
          onClick={onRemove}
        >
          ✕ Remove
        </Button>
      </div>
      <RuleEditor
        title="Audio"
        rule={alt.audio}
        languages={languages}
        describedBy={describedBy("audio")}
        onChange={(audio) => onChange({ ...alt, audio })}
      />
      <RuleEditor
        title="Subtitles"
        rule={subs}
        languages={languages}
        describedBy={describedBy("subtitles")}
        onChange={(r) => onChange({ ...alt, subtitles: { ...subs, ...r } })}
      >
        <div className={s.subOptions}>
          <Field label="Source">
            {(p) => (
              <Select
                {...p}
                value={subs.source}
                onChange={(e) =>
                  onChange({
                    ...alt,
                    subtitles: { ...subs, source: e.target.value as SubSource },
                  })
                }
              >
                <option value="any">Embedded or external</option>
                <option value="embedded">Embedded only</option>
                <option value="external">External files only</option>
              </Select>
            )}
          </Field>
          <Field label="Forced subtitles">
            {(p) => (
              <Select
                {...p}
                value={subs.forced}
                onChange={(e) =>
                  onChange({ ...alt, subtitles: { ...subs, forced: e.target.value as Forced } })
                }
              >
                <option value="exclude">Don't count forced</option>
                <option value="include">Count forced too</option>
                <option value="only">Only forced count</option>
              </Select>
            )}
          </Field>
          <Field label="SDH subtitles">
            {(p) => (
              <Select
                {...p}
                value={subs.sdh}
                onChange={(e) =>
                  onChange({ ...alt, subtitles: { ...subs, sdh: e.target.value as Sdh } })
                }
              >
                <option value="include">Count SDH</option>
                <option value="exclude">Don't count SDH</option>
              </Select>
            )}
          </Field>
        </div>
      </RuleEditor>
      {/* Focusable from script: a blocked save may take focus here. */}
      {error && (
        <p id={errorId} className={ui.fieldError} tabIndex={-1} data-alt-error>
          {error.text}
        </p>
      )}
    </section>
  );
}
