import { type HTMLAttributes, type ReactNode } from "react";
import { cx } from "./cx";
import s from "../ui.module.css";

export function Card({
  children,
  className,
  ...rest
}: { children: ReactNode; className?: string } & HTMLAttributes<HTMLElement>) {
  return (
    <section className={cx(s.card, className)} {...rest}>
      {children}
    </section>
  );
}
