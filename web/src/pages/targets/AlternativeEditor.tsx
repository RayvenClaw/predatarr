import { X } from "lucide-react";
import { useId, type ReactNode } from "react";
import type { Language } from "../../api/queries";
import { LanguagePicker } from "../../components/LanguagePicker";
import { Button, Checkbox, Chip, Field, Select, ui } from "../../components/ui";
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
          ["any_of", "Any of", "The file needs at least one of these languages."],
          ["all_of", "All of", "The file needs every one of these languages."],
        ] as const
      ).map(([m, text, title]) => (
        <label key={m} className={s.modeOption} htmlFor={`${id}-${m}`} title={title}>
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

/**
 * One rule as one row: its Require box and (while required) how the languages combine, then the
 * languages, with whatever else the rule takes below them.
 */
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
      <div className={s.ruleHead}>
        <Checkbox
          label={<strong>Require {title.toLowerCase()}</strong>}
          checked={rule.enabled}
          onChange={(enabled) => onChange({ ...rule, enabled })}
          describedBy={describedBy}
        />
        {rule.enabled && (
          <ModeSwitch
            name={title}
            value={rule.mode}
            onChange={(mode) => onChange({ ...rule, mode })}
          />
        )}
      </div>
      {rule.enabled ? (
        <div className={s.ruleBody}>
          <LanguagePicker
            label={`${title} languages`}
            hideLabel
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
      ) : (
        <p className={s.ruleOff}>Not checked</p>
      )}
    </div>
  );
}

export function AlternativeEditor({
  index,
  count,
  alt,
  error,
  languages,
  role,
  onChange,
  onRemove,
  onMove,
}: {
  index: number;
  /** How many alternatives the target has: the last cannot move down, the only one not go. */
  count: number;
  alt: AltModel;
  error?: AltProblem;
  languages: Language[];
  /** Whether the hunt stops at this alternative or keeps searching past it; none: any passes. */
  role?: "preferred" | "fallback";
  onChange: (a: AltModel) => void;
  onRemove: () => void;
  onMove: (by: -1 | 1) => void;
}) {
  const headingId = useId();
  const errorId = `${headingId}-error`;
  const n = index + 1;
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
        <h2 id={headingId} tabIndex={-1} data-alt-heading className={s.altTitle}>
          Alternative {n}
        </h2>
        {role === "preferred" && <Chip tone="ok">Goal</Chip>}
        {role === "fallback" && <Chip tone="warn">Fallback</Chip>}
        <span className={s.altActions}>
          {count > 1 && (
            <>
              <Button
                size="sm"
                variant="ghost"
                disabled={index === 0}
                aria-label={`Move alternative ${n} up`}
                title="Move up"
                data-alt-move="up"
                onClick={() => onMove(-1)}
              >
                ↑
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={index === count - 1}
                aria-label={`Move alternative ${n} down`}
                title="Move down"
                data-alt-move="down"
                onClick={() => onMove(1)}
              >
                ↓
              </Button>
            </>
          )}
          <Button
            size="sm"
            variant="ghost"
            className={ui.ghostEnd}
            disabled={count <= 1}
            aria-label={`Remove alternative ${n}`}
            onClick={onRemove}
          >
            <X size={14} aria-hidden="true" /> Remove
          </Button>
        </span>
      </div>
      {role === "preferred" && (
        <p className={ui.hint}>A file that passes this alternative ends the hunt.</p>
      )}
      {role === "fallback" && (
        <p className={ui.hint}>
          A file that passes only this alternative is kept, and the hunt keeps searching.
        </p>
      )}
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
                <option value="any">Any source</option>
                <option value="embedded">Embedded only</option>
                <option value="external">External only</option>
              </Select>
            )}
          </Field>
          <Field
            label="Forced subtitles"
            hint="Forced tracks cover only the foreign-language parts of a movie."
          >
            {(p) => (
              <Select
                {...p}
                value={subs.forced}
                onChange={(e) =>
                  onChange({ ...alt, subtitles: { ...subs, forced: e.target.value as Forced } })
                }
              >
                <option value="exclude">Not counted</option>
                <option value="include">Counted too</option>
                <option value="only">Only forced</option>
              </Select>
            )}
          </Field>
          <Field label="SDH subtitles" hint="SDH tracks also describe sounds, for deaf viewers.">
            {(p) => (
              <Select
                {...p}
                value={subs.sdh}
                onChange={(e) =>
                  onChange({ ...alt, subtitles: { ...subs, sdh: e.target.value as Sdh } })
                }
              >
                <option value="include">Counted</option>
                <option value="exclude">Not counted</option>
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
