import {
  createContext,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { Button, ui as s, type ButtonProps } from "./ui";

/** Closes the menu and puts focus back on its button. */
const CloseMenu = createContext<() => void>(() => {});

const ITEMS = '[role^="menuitem"]';

/** An item's text as first-letter search sees it: without hidden marks such as the ✓. */
const itemText = (item: HTMLElement) =>
  [...item.childNodes]
    .filter((n) => !(n instanceof Element && n.getAttribute("aria-hidden") === "true"))
    .map((n) => n.textContent)
    .join("")
    .trim()
    .toLowerCase();

/**
 * A menu button (the WAI-ARIA pattern). The menu opens below the button, or above it when there
 * is no room; it takes the arrow keys, Home, End and first letters, and closes on Escape, Tab or
 * a press elsewhere. It renders next to the button, so inside a modal dialog it stays usable.
 */
export function Menu({
  button,
  align = "start",
  children,
}: {
  /** The button's props, with its label as `children`. */
  button: ButtonProps;
  align?: "start" | "end";
  children: ReactNode;
}) {
  // How it opened: by pointer the menu takes focus, by keyboard its first or last item does.
  const [open, setOpen] = useState<false | "pointer" | "first" | "last">(false);
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  // Fixed beside the button, so no scrolling ancestor clips it; it follows on scroll and resize.
  useLayoutEffect(() => {
    const el = menu.current;
    const btn = trigger.current;
    if (!open || !el || !btn) return;
    const place = () => {
      const r = btn.getBoundingClientRect();
      const below = window.innerHeight - r.bottom;
      const up = el.offsetHeight > below - 8 && r.top > below;
      el.style.top = up ? "" : `${r.bottom + 4}px`;
      el.style.bottom = up ? `${window.innerHeight - r.top + 4}px` : "";
      el.style.maxHeight = `${Math.max((up ? r.top : below) - 12, 0)}px`;
      const left = align === "start" ? r.left : r.right - el.offsetWidth;
      el.style.left = `${Math.max(8, Math.min(left, window.innerWidth - el.offsetWidth - 8))}px`;
    };
    place();
    const items = el.querySelectorAll<HTMLElement>(ITEMS);
    if (open === "pointer") el.focus();
    else items[open === "first" ? 0 : items.length - 1]?.focus();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, align]);

  // A press anywhere else closes it, and goes on to do what it does there.
  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!menu.current?.contains(t) && !trigger.current?.contains(t)) setOpen(false);
    };
    document.addEventListener("pointerdown", onDown);
    return () => document.removeEventListener("pointerdown", onDown);
  }, [open]);

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    const items = [...(menu.current?.querySelectorAll<HTMLElement>(ITEMS) ?? [])];
    const at = items.findIndex((i) => i === document.activeElement);
    let to: HTMLElement | undefined;
    if (e.key === "ArrowDown") to = items[Math.min(at + 1, items.length - 1)];
    else if (e.key === "ArrowUp") to = items[at < 0 ? items.length - 1 : Math.max(at - 1, 0)];
    else if (e.key === "Home") to = items[0];
    else if (e.key === "End") to = items[items.length - 1];
    else if (e.key === "Tab") return close();
    else if (e.key === "Escape" || e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      return e.key === "Escape" ? close() : items[at]?.click();
    } else if (e.key.length === 1) {
      const key = e.key.toLowerCase();
      const next = [...items.slice(at + 1), ...items.slice(0, at + 1)];
      to = next.find((i) => itemText(i).startsWith(key));
    } else return;
    e.preventDefault();
    to?.focus();
  }

  return (
    <>
      <Button
        {...button}
        ref={trigger}
        id={`${id}-button`}
        aria-haspopup="menu"
        aria-expanded={open !== false}
        aria-controls={open ? id : undefined}
        // A click from Enter or Space (detail 0) opens on the first item, like ArrowDown.
        onClick={(e) => setOpen(open ? false : e.detail === 0 ? "first" : "pointer")}
        onKeyDown={(e) => {
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          setOpen(e.key === "ArrowDown" ? "first" : "last");
        }}
      />
      {open && (
        <div
          ref={menu}
          id={id}
          role="menu"
          aria-labelledby={`${id}-button`}
          tabIndex={-1}
          className={s.menu}
          onKeyDown={onKeyDown}
        >
          <CloseMenu value={close}>{children}</CloseMenu>
        </div>
      )}
    </>
  );
}

/**
 * One entry. A checkbox item toggles and leaves the menu open, so several can be picked; a radio
 * item or a plain one acts and closes it.
 */
export function MenuItem({
  type,
  checked = false,
  onSelect,
  children,
}: {
  type?: "checkbox" | "radio";
  checked?: boolean;
  onSelect: () => void;
  children: ReactNode;
}) {
  const close = useContext(CloseMenu);
  return (
    <div
      role={type ? `menuitem${type}` : "menuitem"}
      aria-checked={type ? checked : undefined}
      tabIndex={-1}
      className={s.menuItem}
      onClick={() => {
        onSelect();
        if (type !== "checkbox") close();
      }}
      // The pointer moves the highlight (focus), as the arrow keys do.
      onPointerMove={(e) => e.currentTarget.focus()}
      onPointerLeave={(e) => e.currentTarget.parentElement?.focus()}
    >
      {checked && (
        <span className={s.menuCheck} aria-hidden="true">
          ✓
        </span>
      )}
      {children}
    </div>
  );
}

export function MenuLabel({ children }: { children: ReactNode }) {
  return <div className={s.menuLabel}>{children}</div>;
}

export function MenuSeparator() {
  return <div role="separator" className={s.menuSep} />;
}
