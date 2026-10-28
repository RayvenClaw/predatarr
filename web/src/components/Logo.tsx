import { useId } from "react";
import s from "./Logo.module.css";

/**
 * predatarr's mark: three claw strokes on a tile in the brand gradient, with the name beside it
 * unless `nameless`. Decorative: the name is text, so the mark is hidden from screen readers.
 */
export function Logo({
  nameless = false,
  size = "md",
}: {
  nameless?: boolean;
  size?: "md" | "lg";
}) {
  const gradient = useId();
  return (
    <span className={s.logo} data-size={size}>
      <svg className={s.mark} viewBox="0 0 32 32" aria-hidden="true">
        <defs>
          <linearGradient id={gradient} x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" className={s.from} />
            <stop offset="1" className={s.to} />
          </linearGradient>
        </defs>
        <rect width="32" height="32" rx="9" fill={`url(#${gradient})`} />
        <path
          d="M10.5 22.5 15 8.5M15.5 24 20 10M20.5 22.5 23.5 13"
          fill="none"
          stroke="#ffffff"
          strokeWidth="2.6"
          strokeLinecap="round"
        />
      </svg>
      {!nameless && <span className={s.name}>predatarr</span>}
    </span>
  );
}
