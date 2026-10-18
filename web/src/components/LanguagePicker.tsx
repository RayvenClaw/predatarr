import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { Language } from "../api/queries";
import { cx } from "./ui";
import s from "./LanguagePicker.module.css";

export const ORIGINAL_CODE = "$original";
const ORIGINAL: Language = { code: ORIGINAL_CODE, name: "Original language" };
const MAX_SHOWN = 60;

/**
 * Searchable language picker following the ARIA combobox pattern: a text input with
 * role=combobox that controls a listbox. Arrow keys move, Enter picks, Escape closes,
 * Backspace on an empty input removes the last pick.
 */
export function LanguagePicker({
  label,
  languages,
  value,
  onChange,
  max = 16,
  allowOriginal = false,
  hint,
  invalid = false,
}: {
  label: string;
  languages: Language[];
  value: string[];
  onChange: (codes: string[]) => void;
  /** 1 makes it a single-value picker: a new pick replaces the old one. */
  max?: number;
  allowOriginal?: boolean;
  hint?: string;
  invalid?: boolean;
}) {
  const id = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);

  const all = useMemo(
    () => (allowOriginal ? [ORIGINAL, ...languages] : languages),
    [allowOriginal, languages],
  );
  const nameOf = (code: string) => all.find((l) => l.code === code)?.name ?? code;

  const options = useMemo(() => {
    const q = query.trim().toLowerCase();
    const pool = max === 1 ? all : all.filter((l) => !value.includes(l.code));
    const hits = q
      ? pool.filter((l) => l.code.toLowerCase().startsWith(q) || l.name.toLowerCase().includes(q))
      : pool;
    // Exact code matches first ("de" → German before Dutch's "nld").
    return [...hits]
      .sort((a, b) => Number(b.code.toLowerCase() === q) - Number(a.code.toLowerCase() === q))
      .slice(0, MAX_SHOWN);
  }, [all, max, query, value]);

  const full = max > 1 && value.length >= max;
  const listId = `${id}-list`;
  const optionId = (i: number) => `${id}-opt-${i}`;
  const activeIndex = Math.min(active, Math.max(0, options.length - 1));

  useEffect(() => {
    if (open) document.getElementById(optionId(activeIndex))?.scrollIntoView({ block: "nearest" });
    // optionId derives from the stable useId value.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, activeIndex]);

  function pick(code: string) {
    onChange(max === 1 ? [code] : [...value, code]);
    setQuery("");
    setActive(0);
    if (max === 1 || value.length + 1 >= max) setOpen(false);
  }

  function remove(code: string) {
    onChange(value.filter((c) => c !== code));
    inputRef.current?.focus();
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    switch (e.key) {
      case "ArrowDown":
        e.preventDefault();
        if (!open) setOpen(true);
        else setActive((a) => Math.min(a + 1, options.length - 1));
        break;
      case "ArrowUp":
        e.preventDefault();
        setActive((a) => Math.max(a - 1, 0));
        break;
      case "Home":
        if (open) {
          e.preventDefault();
          setActive(0);
        }
        break;
      case "End":
        if (open) {
          e.preventDefault();
          setActive(options.length - 1);
        }
        break;
      case "Enter": {
        const opt = options[activeIndex];
        if (open && opt) {
          e.preventDefault();
          pick(opt.code);
        }
        break;
      }
      case "Escape":
        if (open) {
          e.preventDefault();
          e.stopPropagation();
          setOpen(false);
        } else if (query) {
          setQuery("");
        }
        break;
      case "Backspace":
        if (!query && value.length > 0) {
          const last = value[value.length - 1];
          if (last) onChange(value.slice(0, -1));
        }
        break;
      default:
    }
  }

  return (
    <div className={s.picker}>
      <label className={s.label} htmlFor={`${id}-input`} id={`${id}-label`}>
        {label}
      </label>
      <div className={cx(s.control, invalid && s.invalid)}>
        {value.length > 0 && (
          <ul className={s.chips} aria-label={`Selected for ${label}`}>
            {value.map((code) => (
              <li key={code} className={s.chip}>
                <span>
                  {nameOf(code)}
                  {code !== ORIGINAL_CODE && <span className={s.code}> {code}</span>}
                </span>
                <button
                  type="button"
                  className={s.remove}
                  aria-label={`Remove ${nameOf(code)}`}
                  onClick={() => remove(code)}
                >
                  ✕
                </button>
              </li>
            ))}
          </ul>
        )}
        <input
          ref={inputRef}
          id={`${id}-input`}
          className={s.input}
          role="combobox"
          aria-expanded={open}
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={open && options.length > 0 ? optionId(activeIndex) : undefined}
          aria-describedby={hint ? `${id}-hint` : undefined}
          aria-invalid={invalid || undefined}
          autoComplete="off"
          spellCheck={false}
          disabled={full}
          placeholder={full ? `Maximum of ${max} reached` : "Type to search…"}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActive(0);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          onClick={() => setOpen(true)}
          onBlur={() => setOpen(false)}
          onKeyDown={onKeyDown}
        />
      </div>
      {hint && (
        <span id={`${id}-hint`} className={s.hint}>
          {hint}
        </span>
      )}
      <ul
        id={listId}
        role="listbox"
        aria-labelledby={`${id}-label`}
        className={s.list}
        hidden={!open}
      >
        {open &&
          options.map((l, i) => (
            <li
              key={l.code}
              id={optionId(i)}
              role="option"
              aria-selected={i === activeIndex}
              className={cx(s.option, i === activeIndex && s.active)}
              // Keep focus in the input so blur does not close the list before the pick.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => pick(l.code)}
              onMouseMove={() => setActive(i)}
            >
              <span>{l.name}</span>
              {l.code !== ORIGINAL_CODE && <span className={s.code}>{l.code}</span>}
            </li>
          ))}
        {open && options.length === 0 && (
          <li className={s.empty} role="presentation">
            No matching language
          </li>
        )}
      </ul>
    </div>
  );
}
