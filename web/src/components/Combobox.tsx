import { useId, useMemo, useState, type KeyboardEvent } from "react";
import { ui, cx, type FieldControlProps } from "./ui";
import s from "./Combobox.module.css";

export interface ComboOption {
  value: string;
  label: string;
}

function keepInView(entry: HTMLElement | null) {
  entry?.scrollIntoView?.({ block: "nearest" });
}

/**
 * A text field that filters a long list as you type and picks one entry (the ARIA editable
 * combobox with a list popup). A click or an arrow key opens the whole list at the picked entry,
 * arrow keys move, Enter picks, Escape closes; leaving the field puts
 * the picked entry's name back, so what shows is always what is chosen. Wire it inside a `Field`
 * by spreading the field's props. For a short list, a `Select` is simpler.
 */
export function Combobox({
  options,
  value,
  onChange,
  placeholder,
  disabled,
  id,
  "aria-describedby": describedBy,
  "aria-invalid": invalid,
}: {
  options: ComboOption[];
  value: string | null;
  onChange: (value: string) => void;
  placeholder?: string;
  disabled?: boolean;
} & Partial<FieldControlProps>) {
  const list = useId();
  const picked = options.find((o) => o.value === value) ?? null;
  const [query, setQuery] = useState<string | null>(null); // null: show the picked name
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const needle = (query ?? "").trim().toLowerCase();
  const shown = useMemo(
    () => (needle ? options.filter((o) => o.label.toLowerCase().includes(needle)) : options),
    [options, needle],
  );
  const current = Math.min(active, Math.max(shown.length - 1, 0));

  function openAll() {
    setActive(
      Math.max(
        shown.findIndex((o) => o.value === value),
        0,
      ),
    );
    setOpen(true);
  }

  function pick(o: ComboOption) {
    onChange(o.value);
    setQuery(null);
    setOpen(false);
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) openAll();
      else setActive((current + (e.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length);
    } else if (e.key === "Enter" && open && shown[current]) {
      e.preventDefault();
      pick(shown[current]);
    } else if (e.key === "Escape" && open) {
      e.stopPropagation();
      setOpen(false);
      setQuery(null);
    }
  }

  return (
    <span className={s.wrap}>
      <input
        id={id}
        className={cx(ui.input)}
        role="combobox"
        aria-expanded={open}
        aria-controls={list}
        aria-autocomplete="list"
        aria-activedescendant={open && shown[current] ? `${list}-${current}` : undefined}
        aria-describedby={describedBy}
        aria-invalid={invalid}
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        disabled={disabled}
        placeholder={placeholder}
        value={query ?? picked?.label ?? ""}
        onChange={(e) => {
          setQuery(e.target.value);
          setOpen(true);
          setActive(0);
        }}
        onFocus={(e) => e.currentTarget.select()}
        onClick={() => {
          if (!open) openAll();
        }}
        onBlur={() => {
          setOpen(false);
          setQuery(null);
        }}
        onKeyDown={onKeyDown}
      />
      <ul id={list} role="listbox" className={s.list} hidden={!open}>
        {open && shown.length === 0 && <li className={s.none}>Nothing matches.</li>}
        {(open ? shown : []).map((o, i) => (
          <li
            key={o.value}
            // Kept in sight while the arrow keys go through a long list.
            ref={i === current ? keepInView : undefined}
            id={`${list}-${i}`}
            role="option"
            aria-selected={o.value === value}
            data-active={i === current || undefined}
            className={s.option}
            // mousedown, so the pick lands before the input's blur closes the list
            onMouseDown={(e) => {
              e.preventDefault();
              pick(o);
            }}
          >
            {o.label}
          </li>
        ))}
      </ul>
    </span>
  );
}
