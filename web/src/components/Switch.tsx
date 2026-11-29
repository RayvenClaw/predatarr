import { useId, type ReactNode } from "react";
import { cx } from "./ui";
import s from "./Switch.module.css";

/**
 * An on/off setting that takes effect as soon as it flips (a tick box is for a choice saved later
 * with the form). A native checkbox with `role="switch"`: Space flips it, the label is clickable,
 * and a screen reader hears "on" or "off", not "checked".
 */
export function Switch({
  label,
  hint,
  checked,
  onChange,
  disabled = false,
  className,
}: {
  label: ReactNode;
  hint?: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
}) {
  const hintId = useId();
  return (
    <label className={cx(s.row, disabled && s.disabled, className)}>
      <input
        type="checkbox"
        role="switch"
        className={s.input}
        checked={checked}
        disabled={disabled}
        aria-describedby={hint ? hintId : undefined}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span className={s.track} aria-hidden="true" />
      <span className={s.text}>
        {label}
        {hint && (
          <span id={hintId} className={s.hint}>
            {hint}
          </span>
        )}
      </span>
    </label>
  );
}
