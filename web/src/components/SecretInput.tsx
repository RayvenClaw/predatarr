import { Eye, EyeOff } from "lucide-react";
import { useState, type InputHTMLAttributes, type Ref } from "react";
import { cx, ui } from "./ui";
import s from "./SecretInput.module.css";

/**
 * A masked text field for API keys and passwords, with a button that shows what was typed. It is
 * a plain input for everything else: the props, the ref and the Field wiring are the input's own.
 * Browsers' password managers keep working because the field is `type="password"` until revealed.
 */
export function SecretInput({
  className,
  ref,
  ...rest
}: Omit<InputHTMLAttributes<HTMLInputElement>, "type"> & { ref?: Ref<HTMLInputElement> }) {
  const [shown, setShown] = useState(false);
  const Icon = shown ? EyeOff : Eye;
  return (
    <span className={s.wrap}>
      <input
        {...rest}
        ref={ref}
        className={cx(ui.input, s.input, className)}
        type={shown ? "text" : "password"}
        autoComplete={rest.autoComplete ?? "new-password"}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
      />
      <button
        type="button"
        className={s.toggle}
        aria-label={shown ? "Hide the typed value" : "Show the typed value"}
        aria-pressed={shown}
        onClick={() => setShown((v) => !v)}
        disabled={rest.disabled}
      >
        <Icon size={16} aria-hidden="true" />
      </button>
    </span>
  );
}
