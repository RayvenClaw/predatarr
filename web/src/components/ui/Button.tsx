import { type ButtonHTMLAttributes, type Ref } from "react";
import { cx } from "./cx";
import s from "../ui.module.css";

type Variant = "primary" | "secondary" | "danger" | "ghost";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: "sm" | "md";
  icon?: boolean;
  busy?: boolean;
  /**
   * Disabled only for ARIA and clicks: a button that disables itself while focused, as Save does
   * when saved, would drop the keyboard's place.
   */
  keepFocus?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

export function buttonClass(variant: Variant = "secondary", size: "sm" | "md" = "md") {
  return cx(
    s.button,
    variant === "primary" && s.primary,
    variant === "danger" && s.danger,
    variant === "ghost" && s.ghost,
    size === "sm" && s.sm,
  );
}

/**
 * A button. While `busy` it shows a spinner and ignores clicks (and so does not submit its form),
 * but stays focusable, even if the caller also passes `disabled` for the same pending action: a
 * disabled button would drop keyboard focus to <body> mid-action.
 */
export function Button({
  variant = "secondary",
  size = "md",
  icon = false,
  busy = false,
  className,
  children,
  disabled,
  keepFocus,
  type = "button",
  onClick,
  ...rest
}: ButtonProps) {
  const inert = busy || (keepFocus && disabled);
  return (
    <button
      type={type}
      className={cx(buttonClass(variant, size), icon && s.iconButton, className)}
      disabled={disabled && !busy && !keepFocus}
      aria-disabled={inert || undefined}
      aria-busy={busy || undefined}
      {...rest}
      onClick={inert ? (e) => e.preventDefault() : onClick}
    >
      {busy && <span className={s.spinner} aria-hidden="true" />}
      {children}
    </button>
  );
}
