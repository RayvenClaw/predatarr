import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { ui as s } from "./ui";

export interface TabItem<T extends string> {
  value: T;
  label: ReactNode;
  panel: ReactNode;
  /** Keep the panel in the page while another tab shows, e.g. so it keeps unsaved edits. */
  keepMounted?: boolean;
}

/**
 * A tab list and its panels (the WAI-ARIA tabs pattern): one tab stop, and the arrow keys,
 * Home and End move to a tab and show it.
 */
export function Tabs<T extends string>({
  label,
  tabs,
  value,
  onChange,
  panelClassName,
}: {
  label: string;
  tabs: TabItem<T>[];
  value: T;
  onChange: (value: T) => void;
  panelClassName?: string;
}) {
  const id = useId();
  const list = useRef<HTMLDivElement>(null);

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    const at = tabs.findIndex((t) => t.value === value);
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const i = (to + tabs.length) % tabs.length;
    const next = tabs[i];
    if (!next) return;
    onChange(next.value);
    list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[i]?.focus();
  }

  return (
    <>
      <div className={s.tabs} role="tablist" aria-label={label} ref={list} onKeyDown={onKeyDown}>
        {tabs.map((t) => (
          <button
            key={t.value}
            type="button"
            role="tab"
            id={`${id}-tab-${t.value}`}
            aria-selected={t.value === value}
            aria-controls={`${id}-panel-${t.value}`}
            tabIndex={t.value === value ? 0 : -1}
            className={s.tab}
            onClick={() => onChange(t.value)}
          >
            {t.label}
          </button>
        ))}
      </div>
      {tabs.map(
        (t) =>
          (t.value === value || t.keepMounted) && (
            <div
              key={t.value}
              role="tabpanel"
              id={`${id}-panel-${t.value}`}
              aria-labelledby={`${id}-tab-${t.value}`}
              hidden={t.value !== value}
              tabIndex={0}
              className={panelClassName}
            >
              {t.panel}
            </div>
          ),
      )}
    </>
  );
}
