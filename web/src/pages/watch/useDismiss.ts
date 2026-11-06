/**
 * Closes an open menu over the film on a press outside it and its button, or on Escape (focus then
 * goes back to its button). The button may sit apart from the menu (the shader one is in the bar).
 * An open menu keeps the player's controls up, so one that stayed open would hold them over the
 * film.
 */
import { useEffect, useRef, type RefObject } from "react";

export function useDismiss(
  open: boolean,
  wrap: RefObject<HTMLElement | null>,
  close: () => void,
  trigger?: RefObject<HTMLElement | null>,
) {
  const latest = useRef(close);
  useEffect(() => {
    latest.current = close;
  }, [close]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!wrap.current?.contains(t) && !trigger?.current?.contains(t)) latest.current();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // The skin must not act on it too.
      e.preventDefault();
      e.stopPropagation();
      latest.current();
      trigger?.current?.focus();
    };
    document.addEventListener("pointerdown", away, true);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      document.removeEventListener("keydown", key, true);
    };
  }, [open, wrap, trigger]);
}
