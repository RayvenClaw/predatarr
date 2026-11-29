import { cloneElement, useEffect, useId, useState, type ReactElement, type ReactNode } from "react";
import s from "./Tooltip.module.css";

/**
 * A short note on a control whose name alone is not enough, such as an icon button. It opens on
 * hover and on keyboard focus, closes on Escape, and the control is described by it
 * (`aria-describedby`) whether or not it shows, so a screen reader hears it with the name. It
 * holds text only, never something to click, and sits above the control without collision
 * handling: keep it short.
 */
export function Tooltip({
  content,
  children,
}: {
  content: ReactNode;
  children: ReactElement<{ "aria-describedby"?: string }>;
}) {
  const id = useId();
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);
  return (
    <span
      className={s.wrap}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
      onFocus={() => setOpen(true)}
      onBlur={() => setOpen(false)}
    >
      {cloneElement(children, { "aria-describedby": id })}
      <span id={id} role="tooltip" className={s.tip} hidden={!open}>
        {content}
      </span>
    </span>
  );
}
