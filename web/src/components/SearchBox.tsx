import { useEffect, useEffectEvent, useState } from "react";
import { useDebounced } from "../lib/hooks";
import { cx, ui } from "./ui";

/**
 * A page's search field. Typing is debounced before `onChange` sees it; `/` focuses it
 * (see `data-page-search`).
 */
export function SearchBox({
  id,
  label,
  placeholder,
  value,
  onChange,
  className,
}: {
  id: string;
  /** Extra class for the wrapper, e.g. to lift the toolbar width cap. */
  className?: string;
  label: string;
  placeholder: string;
  value: string;
  onChange: (q: string) => void;
}) {
  const [text, setText] = useState(value);
  const [synced, setSynced] = useState(value);
  const debounced = useDebounced(text, 300);
  // Follow the URL (back/forward, chip removal) without clobbering text typed since the
  // last debounced update. A page may trim what it stores: a space typed before the next word
  // stays in the box.
  if (value !== synced) {
    setSynced(value);
    if (value !== debounced && value !== debounced.trim()) setText(value);
  }
  const settle = useEffectEvent((q: string) => {
    if (q !== synced) onChange(q);
  });
  // Only a settled new value is pushed to the URL.
  useEffect(() => settle(debounced), [debounced]);
  return (
    <div className={cx(ui.search, className)}>
      <label htmlFor={id} className="visually-hidden">
        {label}
      </label>
      <input
        id={id}
        data-page-search
        className={ui.input}
        type="search"
        // A phone's keyboard offers "Search" where it would say "Go" or "Return".
        enterKeyHint="search"
        placeholder={placeholder}
        maxLength={200}
        value={text}
        onChange={(e) => setText(e.target.value)}
      />
    </div>
  );
}
