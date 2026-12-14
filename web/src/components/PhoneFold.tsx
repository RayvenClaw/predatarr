import { useId, useState, type ReactNode } from "react";
import { useMediaQuery } from "../lib/hooks";
import { Button } from "./ui";
import s from "./PhoneFold.module.css";

/** Under this width the shell shows its phone layout (Shell.module.css, ui.module.css). */
const PHONE = "(max-width: 767px)";

/**
 * A row of filters that a phone folds behind one button, so a list starts on the first screen
 * instead of below six selects. `active` is how many are set: the button says so, since a folded
 * filter that still narrows the list must not be forgotten. A wider screen shows them as they are.
 */
export function PhoneFold({
  label = "Filters",
  active,
  children,
}: {
  label?: string;
  active: number;
  children: ReactNode;
}) {
  const phone = useMediaQuery(PHONE);
  const [open, setOpen] = useState(false);
  const id = useId();
  if (!phone) return <>{children}</>;
  return (
    <>
      <Button
        size="sm"
        className={s.toggle}
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen((o) => !o)}
      >
        {label}
        {active > 0 ? ` (${active} set)` : ""}
      </Button>
      {open && (
        <div id={id} className={s.body}>
          {children}
        </div>
      )}
    </>
  );
}
