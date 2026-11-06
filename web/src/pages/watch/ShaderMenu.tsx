/**
 * The picture shader control (docs/specs/streaming.md §41): a button in the skin's control bar, next
 * to its settings button, and a menu of the shipped presets in sections, drawn like the skin's own
 * menus. Should a skin release move its control bar, the button sits above the bar's right end
 * instead, so the shaders never go out of reach.
 */
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { GROUPS, OFF, PRESETS, type Choice } from "./shaders/catalogue";
import { useDismiss } from "./useDismiss";
import s from "./Watch.module.css";

/** The skin's settings button; the shader button goes just before it. */
const GEAR = ".video-controls-settings-button";
/** How long the name of a newly picked shader shows over the film. */
const FLASH_MS = 1500;
/** A player narrower than this shows the menu across its width. */
const NARROW_PX = 480;
/** Less room than this above the control bar opens the menu as a sheet. */
const SHEET_BELOW_PX = 280;

/** Two four-pointed stars, outlined while off and filled while a shader runs. */
function SparkIcon({ on }: { on: boolean }) {
  return (
    <svg
      className={s.shaderIcon}
      viewBox="0 0 24 24"
      fill={on ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M10 3.5l1.8 5.7 5.7 1.8-5.7 1.8L10 18.5l-1.8-5.7L2.5 11l5.7-1.8z" />
      <path d="M18.5 2.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z" />
      <path d="M18 15l.6 1.9 1.9.6-1.9.6L18 20l-.6-1.9-1.9-.6 1.9-.6z" />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg
      className={s.shaderCheck}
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

/**
 * A slot for the button in the skin's control bar, kept there for as long as the player lives: the
 * skin may re-render its bar, which would drop a node that is not its own.
 */
function useBarSlot(anchor: RefObject<HTMLElement | null>) {
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const root = anchor.current?.parentElement;
    if (!root) return;
    const host = document.createElement("span");
    host.className = s.shaderHost ?? "";
    const place = () => {
      const gear = root.querySelector(GEAR);
      const bar = gear?.parentElement;
      if (!gear || !bar) {
        host.remove();
        setSlot(null);
        return;
      }
      if (host.parentElement !== bar || host.nextElementSibling !== gear)
        bar.insertBefore(host, gear);
      setSlot(host);
    };
    place();
    const watch = new MutationObserver(() => {
      const gear = root.querySelector(GEAR);
      if (!host.isConnected || host.nextElementSibling !== gear) place();
    });
    watch.observe(root, { childList: true, subtree: true });
    return () => {
      watch.disconnect();
      host.remove();
    };
  }, [anchor]);
  return slot;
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
  return {
    style: { right: Math.max(gap, r.right - b.right), bottom, maxHeight: room },
    sheet: false,
  };
}

export function ShaderMenu({
  shader,
  onShader,
  visible,
  onOpenChange,
}: {
  shader: Choice;
  onShader: (choice: Choice) => void;
  /** The skin's controls are up: the stand-in button above the bar shows with them. */
  visible: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ style: CSSProperties; sheet: boolean }>({
    style: {},
    sheet: false,
  });
  const [flash, setFlash] = useState<string | null>(null);
  const id = useId();
  const anchor = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const slot = useBarSlot(anchor);
  const current = PRESETS.find((p) => p.id === shader);

  const toggle = useCallback(
    (next: boolean) => {
      // Placed before it shows, so that focus going into it never scrolls the page.
      const root = anchor.current?.parentElement;
      if (next && root && trigger.current) setPlace(placeMenu(trigger.current, root));
      setOpen(next);
      onOpenChange(next);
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
  }, [open, slot]);
  // Open: focus goes to the shader in use.
  useEffect(() => {
    if (!open) return;
    const checked = menu.current?.querySelector<HTMLElement>('[aria-checked="true"]');
    (checked ?? menu.current?.querySelector<HTMLElement>('[role="menuitemradio"]'))?.focus({
      preventScroll: true,
    });
  }, [open]);
  useEffect(() => {
    if (!flash) return;
    const t = setTimeout(() => setFlash(null), FLASH_MS);
    return () => clearTimeout(t);
  }, [flash]);

  const choose = (next: Choice) => {
    toggle(false);
    trigger.current?.focus({ preventScroll: true });
    if (next === shader) return;
    onShader(next);
    setFlash(next === OFF ? "Shader off" : (PRESETS.find((p) => p.id === next)?.name ?? null));
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const items = [
      ...(menu.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? []),
    ];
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

  const item = (choice: Choice, name: string, hint?: string) => (
    <button
      key={choice}
      type="button"
      role="menuitemradio"
      aria-checked={choice === shader}
      // The hint is read after the name, not as part of it.
      aria-label={hint ? name : undefined}
      aria-description={hint}
      className={s.shaderItem}
      onClick={() => choose(choice)}
    >
      <span className={s.shaderItemName}>{name}</span>
      {hint && (
        <span className={s.shaderItemHint} aria-hidden="true">
          {hint}
        </span>
      )}
      <CheckIcon />
    </button>
  );

  const label = current ? `Picture shader: ${current.name}` : "Picture shader: off";
  const button = (
    <span className={s.shaderSlot}>
      <button
        ref={trigger}
        type="button"
        className={s.shaderBtn}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        aria-label="Picture shader"
        aria-description={current ? current.name : "Off"}
        data-on={current !== undefined}
        onClick={() => toggle(!open)}
      >
        <SparkIcon on={current !== undefined} />
      </button>
      {!open && (
        <span className={s.shaderTip} aria-hidden="true">
          {label}
        </span>
      )}
    </span>
  );

  return (
    <>
      <div ref={anchor} hidden />
      {slot ? (
        createPortal(button, slot)
      ) : (
        <div className={s.shaderStandIn} data-visible={visible || open}>
          {button}
        </div>
      )}
      {open && (
        <div
          ref={menu}
          id={id}
          role="menu"
          aria-label="Picture shader"
          className={s.shaderMenu}
          data-sheet={place.sheet}
          style={place.style}
          onKeyDown={onKeyDown}
        >
          <div className={s.shaderHead} aria-hidden="true">
            Picture shader
            <span className={s.shaderHeadNote}>Runs on this device</span>
          </div>
          {item(OFF, "Off")}
          {GROUPS.map((g) => (
            <div key={g.id} role="group" aria-label={g.name} className={s.shaderGroup}>
              <div className={s.shaderGroupName} aria-hidden="true">
                {g.name}
              </div>
              {PRESETS.filter((p) => p.group === g.id).map((p) => item(p.id, p.name, p.hint))}
            </div>
          ))}
        </div>
      )}
      {flash && (
        <p role="status" className={s.shaderFlash}>
          {flash}
        </p>
      )}
    </>
  );
}
