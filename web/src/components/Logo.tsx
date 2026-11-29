import s from "./Logo.module.css";

/**
 * predatarr's mark: three claw strokes on a flat brand tile, with the name beside it
 * unless `nameless`. Decorative: the name is text, so the mark is hidden from screen readers.
 */
export function Logo({
  nameless = false,
  size = "md",
}: {
  nameless?: boolean;
  size?: "md" | "lg";
}) {
  return (
    <span className={s.logo} data-size={size}>
      <svg className={s.mark} viewBox="0 0 32 32" aria-hidden="true">
        <rect className={s.tile} width="32" height="32" rx="9" />
        <path
          d="M10.5 22.5 15 8.5M15.5 24 20 10M20.5 22.5 23.5 13"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.6"
          strokeLinecap="round"
        />
      </svg>
      {!nameless && <span className={s.name}>predatarr</span>}
    </span>
  );
}
