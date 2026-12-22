/**
 * predatarr's buttons in the skin's control bar (docs/specs/streaming.md §12.3): moments, adding subtitles,
 * casting and the picture shader sit between its captions and settings buttons, drawn like them,
 * each opening a menu over the film drawn like the skin's own menus. The chapter that plays (§39)
 * sits after the seek bar. Should a skin release move its settings button, the buttons sit
 * together above the bar's right end instead, so they never go out of reach.
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { useDismiss } from "./useDismiss";
import s from "./Watch.module.css";

/** The skin's settings button; our buttons go just before it. */
const GEAR = ".video-controls-settings-button";
/** The skin's seek bar with the times at its ends; the chapter that plays goes just after it. */
const SEEK = ".video-time-slider-group";
/** Our buttons before the settings button in the order they show, left to right. */
export const BAR_SLOTS = ["moments", "subtitles", "cast", "shader"] as const;
export type BarSlot = (typeof BAR_SLOTS)[number] | "chapters";
/** Places inside the skin's seek bar: on the bar itself, and at the top of the words over the pointer. */
const SEEK_SLOTS = {
  pins: ".media-time-slider",
  pinNote: ".media-time-slider-preview-content",
} as const;
type Slot = BarSlot | keyof typeof SEEK_SLOTS;
/** A player narrower than this shows a menu across its width. */
const NARROW_PX = 480;
/** Less room than this above the control bar opens a menu as a sheet. */
const SHEET_BELOW_PX = 280;

/** A menu is at most this wide (the style sheet's 24rem), and is not squeezed below the second. */
const MENU_MAX_PX = 384;
const MENU_MIN_PX = 256;

const Slots = createContext<Partial<Record<Slot, HTMLElement>> | null>(null);

/** The element that holds `slot` in the skin's controls, once they are there. */
export const useBarSlot = (slot: Slot) => useContext(Slots)?.[slot];

/**
 * One host with a slot per button, kept just before the skin's settings button for as long as the
 * player lives: the skin may re-render its bar, which would drop a node that is not its own. With no
 * settings button the host goes into `standIn` instead. `inBar` says which.
 */
function useBarHost(
  anchor: RefObject<HTMLElement | null>,
  standIn: RefObject<HTMLElement | null>,
): { slots: Partial<Record<Slot, HTMLElement>>; inBar: boolean } {
  const [state, setState] = useState<{
    slots: Partial<Record<Slot, HTMLElement>>;
    inBar: boolean;
  }>({ slots: {}, inBar: false });
  useLayoutEffect(() => {
    const root = anchor.current?.parentElement;
    if (!root) return;
    const host = document.createElement("span");
    host.className = s.barHost ?? "";
    const slots: Partial<Record<Slot, HTMLElement>> = {};
    for (const name of BAR_SLOTS) {
      const slot = document.createElement("span");
      slot.className = s.barHost ?? "";
      slot.dataset.slot = name;
      host.append(slot);
      slots[name] = slot;
    }
    // The chapter's place: after the seek bar, or first among our buttons when the skin has none.
    const lead = document.createElement("span");
    lead.className = s.barHost ?? "";
    lead.dataset.slot = "chapters";
    slots.chapters = lead;
    const riders = Object.entries(SEEK_SLOTS).map(([name, home]) => {
      const el = document.createElement("span");
      el.className = s.barHost ?? "";
      slots[name as keyof typeof SEEK_SLOTS] = el;
      return { el, home };
    });
    const strayed = () =>
      riders.filter(({ el, home }) => el.parentElement !== root.querySelector(home));
    const lost = () => {
      if (strayed().length > 0) return true;
      const seek = root.querySelector(SEEK);
      return seek ? lead.previousElementSibling !== seek : lead.parentElement !== host;
    };
    let inBar: boolean | null = null;
    const place = () => {
      const gear = root.querySelector(GEAR);
      const bar = gear?.parentElement;
      if (gear && bar) {
        if (host.parentElement !== bar || host.nextElementSibling !== gear)
          bar.insertBefore(host, gear);
      } else if (standIn.current && host.parentElement !== standIn.current) {
        standIn.current.append(host);
      }
      for (const { el, home } of strayed()) {
        const to = root.querySelector(home);
        if (to) to.prepend(el);
        else el.remove();
      }
      if (lost()) {
        const seek = root.querySelector(SEEK);
        if (seek) seek.after(lead);
        else host.prepend(lead);
      }
      const now = !!gear;
      if (now !== inBar) {
        inBar = now;
        setState({ slots, inBar: now });
      }
    };
    place();
    const watch = new MutationObserver(() => {
      const gear = root.querySelector(GEAR);
      if (!host.isConnected || (gear ? host.nextElementSibling !== gear : inBar) || lost()) place();
    });
    watch.observe(root, { childList: true, subtree: true });
    return () => {
      watch.disconnect();
      host.remove();
      lead.remove();
      for (const { el } of riders) el.remove();
    };
  }, [anchor, standIn]);
  return state;
}

/**
 * Gives the buttons below it their places in the bar, and draws the stand-in row above the bar for
 * when the skin has no settings button. `visible`: the skin's controls are up.
 */
export function BarProvider({ visible, children }: { visible: boolean; children: ReactNode }) {
  const anchor = useRef<HTMLDivElement>(null);
  const standIn = useRef<HTMLDivElement>(null);
  const { slots, inBar } = useBarHost(anchor, standIn);
  return (
    <Slots.Provider value={slots}>
      <div ref={anchor} hidden />
      <div ref={standIn} className={s.barStandIn} data-visible={visible} hidden={inBar} />
      {children}
    </Slots.Provider>
  );
}

/**
 * Where the open menu goes: above the button, inside the player. A player with little room above its
 * bar (a phone held upright) gets it as a sheet in the middle of the screen instead, as the other
 * menus over the film do there.
 */
function placeMenu(
  button: HTMLElement,
  root: HTMLElement,
): { style: CSSProperties; sheet: boolean } {
  const b = button.getBoundingClientRect();
  const r = root.getBoundingClientRect();
  const gap = 8;
  const room = b.top - r.top - 2 * gap;
  if (room < SHEET_BELOW_PX) return { style: {}, sheet: true };
  const bottom = r.bottom - b.top + gap;
  if (r.width < NARROW_PX)
    return { style: { left: gap, right: gap, bottom, maxHeight: room }, sheet: false };
  // The menu ends where its button ends and grows to the left. A button too near the player's left
  // edge for that (the chapter after a short seek bar) gets it from that edge instead.
  const reach = b.right - r.left - gap;
  if (reach < MENU_MIN_PX) return { style: { left: gap, bottom, maxHeight: room }, sheet: false };
  return {
    style: {
      right: Math.max(gap, r.right - b.right),
      bottom,
      maxHeight: room,
      maxWidth: Math.min(MENU_MAX_PX, reach),
    },
    sheet: false,
  };
}

const ITEMS = '[role^="menuitem"]:not(:disabled)';

/**
 * A bar button's menu: open state, placement, dismissal, focus and arrow keys. Render `anchor`
 * (hidden) where the menu goes, give `trigger` to the button and `menu` to the menu.
 */
export function useBarMenu(onOpenChange: (open: boolean) => void, onOpen?: () => void) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ style: CSSProperties; sheet: boolean }>({
    style: {},
    sheet: false,
  });
  const anchor = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const opened = useRef(onOpen);
  useEffect(() => {
    opened.current = onOpen;
  }, [onOpen]);

  const toggle = useCallback(
    (next: boolean) => {
      // Placed before it shows, so that focus going into it never scrolls the page.
      const root = anchor.current?.parentElement;
      if (next && root && trigger.current) setPlace(placeMenu(trigger.current, root));
      setOpen(next);
      onOpenChange(next);
      if (next) opened.current?.();
    },
    [onOpenChange],
  );
  useDismiss(open, menu, () => toggle(false), trigger);

  // Placed again when the player changes size (full screen, rotation).
  useEffect(() => {
    const root = anchor.current?.parentElement;
    if (!open || !root || !trigger.current || typeof ResizeObserver === "undefined") return;
    const button = trigger.current;
    const update = () => setPlace(placeMenu(button, root));
    const sizes = new ResizeObserver(update);
    sizes.observe(root);
    return () => sizes.disconnect();
  }, [open]);
  // Open: focus goes to the item in use, or the first one; to the menu itself while its items are
  // still on their way (the cast link), so that the arrow keys reach them once they are there.
  useEffect(() => {
    if (!open) return;
    const checked = menu.current?.querySelector<HTMLElement>('[aria-checked="true"]');
    const first = menu.current?.querySelector<HTMLElement>("[data-first]");
    (checked ?? first ?? menu.current?.querySelector<HTMLElement>(ITEMS) ?? menu.current)?.focus({
      preventScroll: true,
    });
    // A long list (chapters) opens with the item in use in its middle: the focus above must not
    // scroll, as that would move the page too.
    const list = menu.current;
    if (list && checked)
      list.scrollTop = checked.offsetTop - (list.clientHeight - checked.offsetHeight) / 2;
  }, [open]);

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const items = [...(menu.current?.querySelectorAll<HTMLElement>(ITEMS) ?? [])];
    if (items.length === 0) return;
    const at = items.indexOf(document.activeElement as HTMLElement);
    const to = {
      ArrowDown: (at + 1) % items.length,
      ArrowUp: (at - 1 + items.length) % items.length,
      Home: 0,
      End: items.length - 1,
    }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    items[to]?.focus();
  };

  /** The props of the open menu's element. */
  const menuProps = {
    ref: menu,
    tabIndex: -1,
    className: s.barMenu,
    "data-sheet": place.sheet,
    style: place.style,
    onKeyDown,
  };
  return { open, toggle, anchor, trigger, menuProps };
}

/**
 * A button in the bar, drawn like the skin's, with its name over it on hover. Without a bar (a test
 * rendering one menu alone) it stays where it is rendered.
 */
export function BarButton({
  slot,
  trigger,
  label,
  description,
  tip,
  open,
  controls,
  on = false,
  text,
  popup = "menu",
  onClick,
  children,
}: {
  slot: BarSlot;
  trigger: RefObject<HTMLButtonElement | null>;
  label: string;
  description?: string;
  /** The words over the button on hover. */
  tip: string;
  open: boolean;
  controls: string;
  /** Drawn as switched on (a shader running, the film on a TV). */
  on?: boolean;
  /** Words beside the icon (the chapter that plays); the button grows to hold them. */
  text?: string;
  /** What it opens. */
  popup?: "menu" | "dialog";
  onClick: () => void;
  children: ReactNode;
}) {
  const host = useBarSlot(slot);
  const button = (
    <span className={s.barSlot}>
      <button
        ref={trigger}
        type="button"
        className={s.barBtn}
        aria-haspopup={popup}
        aria-expanded={open}
        aria-controls={open ? controls : undefined}
        aria-label={label}
        aria-description={description}
        data-on={on}
        data-wide={text !== undefined}
        onClick={onClick}
      >
        {children}
        {text !== undefined && <span className={s.barBtnText}>{text}</span>}
      </button>
      {!open && (
        <span className={s.barTip} aria-hidden="true">
          {tip}
        </span>
      )}
    </span>
  );
  return host ? createPortal(button, host) : button;
}

/** An icon of the bar's size; `on` fills it. */
export function BarIcon({ on = false, children }: { on?: boolean; children: ReactNode }) {
  return (
    <svg
      className={s.barIcon}
      viewBox="0 0 24 24"
      fill={on ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

/** The tick at the end of a menu item that is in use or switched on. */
export function BarCheck() {
  return (
    <svg
      className={s.barCheck}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M5 12.5l4.5 4.5L19 7.5" />
    </svg>
  );
}

/** The heading line of a bar menu, with a note at its end. */
export function BarHead({ title, note }: { title: string; note?: string }) {
  return (
    <div className={s.barHead} aria-hidden="true">
      {title}
      {note && <span className={s.barHeadNote}>{note}</span>}
    </div>
  );
}
