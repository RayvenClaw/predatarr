import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import type { Language } from "../api/queries";
import { cx } from "./ui";
import s from "./LanguagePicker.module.css";

export const ORIGINAL_CODE = "$original";
const ORIGINAL: Language = { code: ORIGINAL_CODE, name: "Original language" };

/** Without the popover API (older browsers, jsdom) the list hangs below the control in the page. */
const canPopOver = () => typeof HTMLElement.prototype.showPopover === "function";

/** The part of the page on screen: a phone's keyboard, open while one types here, hides the rest. */
function onScreen() {
  const v = window.visualViewport;
  return v
    ? { top: v.offsetTop, bottom: v.offsetTop + v.height }
    : { top: 0, bottom: window.innerHeight };
}

/** Pins the open popover list to the control: below it, or above it when `up`. */
function place(list: HTMLElement, control: HTMLElement, up: boolean) {
  const r = control.getBoundingClientRect();
  const view = onScreen();
  const room = up ? r.top - view.top : view.bottom - r.bottom;
  list.style.left = `${r.left}px`;
  list.style.width = `${r.width}px`;
  list.style.top = up ? "" : `${r.bottom + 4}px`;
  list.style.bottom = up ? `${window.innerHeight - r.top + 4}px` : "";
  // The stylesheet caps it at 16rem and this at the room left on screen.
  list.style.setProperty("--room", `${Math.max(room - 12, 0)}px`);
}

/**
 * Searchable language picker following the ARIA combobox pattern: a text input with
 * role=combobox that controls a listbox. Typing makes the first match active and the arrow keys
 * move; Enter picks the active option, of which there is none until then. Escape closes the list
 * and then clears the text, Backspace on an empty input removes the last pick, and text left
 * unpicked is dropped when focus leaves.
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
  describedBy,
  hideLabel = false,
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
  /** Ids of text elsewhere that also describes it, heard after its hint: an error, say. */
  describedBy?: string;
  /** Label and hint for screen readers only, where a row heading beside it already names it. */
  hideLabel?: boolean;
}) {
  const id = useId();
  const described = [hint ? `${id}-hint` : null, describedBy].filter(Boolean).join(" ");
  const inputRef = useRef<HTMLInputElement>(null);
  const controlRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  // Which way the open popover list hangs from the control; null while it is not one.
  const up = useRef<boolean | null>(null);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  // The option Enter picks; -1 for none, until the user types or moves with the keys.
  const [active, setActive] = useState(-1);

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
    return [...hits].sort(
      (a, b) => Number(b.code.toLowerCase() === q) - Number(a.code.toLowerCase() === q),
    );
  }, [all, max, query, value]);

  const full = max > 1 && value.length >= max;
  const listId = `${id}-list`;
  const optionId = (i: number) => `${id}-opt-${i}`;
  const activeIndex = Math.min(active, options.length - 1);
  const activeOption = open ? options[activeIndex] : undefined;

  // Shown as a popover the list sits in the top layer, so a dialog's scroll box and transform
  // neither clip nor shift it. It hangs above the control when it does not fit below and there
  // is more room above, decides again when the screen changes size (a phone's keyboard opening),
  // and follows the control on scroll.
  useLayoutEffect(() => {
    const list = listRef.current;
    const control = controlRef.current;
    if (!open || !list || !control || !list.hasAttribute("popover")) return;
    list.showPopover();
    const settle = () => {
      list.style.width = `${control.offsetWidth}px`;
      list.style.removeProperty("--room");
      const r = control.getBoundingClientRect();
      const view = onScreen();
      const below = view.bottom - r.bottom;
      up.current = list.offsetHeight > below - 8 && r.top - view.top > below;
      place(list, control, up.current);
    };
    // Nothing clips the list, so once the edge it hangs from is scrolled out of a dialog, off
    // screen or under a sticky header, it would float over other fields: it closes instead.
    // Called after place(), so the list itself is never what lies there.
    const inSight = () => {
      const r = control.getBoundingClientRect();
      const hit = document.elementFromPoint(
        r.left + r.width / 2,
        up.current ? r.top + 2 : r.bottom - 2,
      );
      return hit !== null && control.contains(hit);
    };
    const follow = () => {
      place(list, control, up.current === true);
      if (!inSight()) setOpen(false);
    };
    const resize = () => {
      settle();
      if (!inSight()) setOpen(false);
    };
    settle();
    // Opened for a field out of sight (ArrowDown or Enter after a scroll closed its list): the
    // field comes back first, so a pick never goes to one the user cannot see. Centred, clear
    // of a sticky header or save bar, where the scroll this causes would close the list again.
    if (!inSight()) {
      control.scrollIntoView({ block: "center" });
      settle();
    }
    const vv = window.visualViewport;
    window.addEventListener("resize", resize);
    vv?.addEventListener("resize", resize);
    window.addEventListener("scroll", follow, true);
    vv?.addEventListener("scroll", follow);
    return () => {
      window.removeEventListener("resize", resize);
      vv?.removeEventListener("resize", resize);
      window.removeEventListener("scroll", follow, true);
      vv?.removeEventListener("scroll", follow);
      up.current = null;
      if (list.isConnected) list.hidePopover();
    };
  }, [open]);

  // A pick adds a chip, which can wrap the control onto another line.
  useLayoutEffect(() => {
    if (up.current !== null && listRef.current && controlRef.current)
      place(listRef.current, controlRef.current, up.current);
  });

  // Scrolls the list alone: scrollIntoView would scroll a dialog or the page around it too.
  useEffect(() => {
    const list = listRef.current;
    const opt = open ? document.getElementById(optionId(activeIndex)) : null;
    if (!list || !opt) return;
    const bottom = opt.offsetTop + opt.offsetHeight;
    if (opt.offsetTop < list.scrollTop) list.scrollTop = opt.offsetTop;
    else if (bottom > list.scrollTop + list.clientHeight)
      list.scrollTop = bottom - list.clientHeight;
    // optionId derives from the stable useId value.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, activeIndex]);

  // Tabbed to or pressed, the list opens with nothing active: Enter then picks nothing, where it
  // would add the first language to a user who meant to confirm. Text typed earlier keeps its
  // active match (the window was away, or Escape closed the list).
  function show() {
    if (open) return;
    if (!query.trim()) setActive(-1);
    setOpen(true);
  }

  function pick(code: string) {
    onChange(max === 1 ? [code] : [...value, code]);
    setQuery("");
    setActive(-1);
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
        if (!open) {
          setOpen(true);
          setActive((a) => Math.max(a, 0));
        } else setActive((a) => Math.min(a + 1, options.length - 1));
        break;
      case "ArrowUp":
        // From no active option it goes to the last one, as ArrowDown goes to the first.
        e.preventDefault();
        if (!open) {
          setOpen(true);
          setActive((a) => (a < 0 ? options.length - 1 : a));
        } else setActive((a) => (a < 0 ? options.length - 1 : Math.max(a - 1, 0)));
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
        // With the list open Enter only picks, even with nothing active to pick: it never
        // submits. Nor with text left unpicked (a scroll or Escape closed the list): it opens it
        // again.
        if (!open) {
          if (query.trim()) {
            e.preventDefault();
            setOpen(true);
          }
          break;
        }
        e.preventDefault();
        if (activeOption) pick(activeOption.code);
        break;
      }
      case "Escape":
        // One step per press: close the list, then clear the text, then let a dialog close.
        if (open || query) {
          e.preventDefault();
          e.stopPropagation();
          if (open) setOpen(false);
          else setQuery("");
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
      <label
        className={hideLabel ? "visually-hidden" : s.label}
        htmlFor={`${id}-input`}
        id={`${id}-label`}
      >
        {label}
      </label>
      <div ref={controlRef} className={cx(s.control, invalid && s.invalid)}>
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
          aria-activedescendant={activeOption ? optionId(activeIndex) : undefined}
          aria-describedby={described || undefined}
          aria-invalid={invalid || undefined}
          autoComplete="off"
          spellCheck={false}
          disabled={full}
          placeholder={full ? `Maximum of ${max} reached` : "Type to search…"}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            // The first match, which Enter then picks; none once the text is cleared again.
            setActive(e.target.value.trim() ? 0 : -1);
            setOpen(true);
          }}
          onFocus={show}
          onClick={show}
          // Text left unpicked would read as a pick beside the chips. A blur that leaves focus
          // here is the window losing it (another app, devtools): the text waits for the return.
          onBlur={(e) => {
            setOpen(false);
            if (document.activeElement !== e.currentTarget) setQuery("");
          }}
          onKeyDown={onKeyDown}
        />
      </div>
      {hint && (
        <span id={`${id}-hint`} className={hideLabel ? "visually-hidden" : s.hint}>
          {hint}
        </span>
      )}
      <ul
        ref={listRef}
        id={listId}
        role="listbox"
        aria-labelledby={`${id}-label`}
        className={s.list}
        hidden={!open}
        popover={canPopOver() ? "manual" : undefined}
        // Out of the tab order (a scroll box would take a Tab stop), and a press on it, its
        // scrollbar included, keeps focus in the input so blur does not close it first.
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
      >
        {open &&
          options.map((l, i) => (
            <li
              key={l.code}
              id={optionId(i)}
              role="option"
              aria-selected={i === activeIndex}
              className={cx(s.option, i === activeIndex && s.active)}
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
