import { type ReactNode } from "react";
import { cx } from "./cx";
import s from "../ui.module.css";

export function Progress({ value, max, label }: { value: number; max: number; label: string }) {
  const pct = max > 0 ? Math.min(100, Math.round((value / max) * 100)) : 0;
  return (
    <div
      className={s.progress}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={max || undefined}
      aria-valuenow={max > 0 ? value : undefined}
    >
      {max > 0 ? (
        <div className={s.progressBar} style={{ width: `${pct}%` }} />
      ) : (
        <div className={cx(s.progressBar, s.progressIndeterminate)} />
      )}
    </div>
  );
}

/** A row of headline figures. `flat` when it sits inside a card. */
export function Tiles({
  label,
  flat = false,
  children,
}: {
  label: string;
  flat?: boolean;
  children: ReactNode;
}) {
  return (
    <ul className={cx(s.tiles, flat && s.tilesFlat)} aria-label={label}>
      {children}
    </ul>
  );
}

/** One headline figure with a line of context. */
export function Tile({
  label,
  value,
  note,
}: {
  label: string;
  value: ReactNode;
  note?: ReactNode;
}) {
  return (
    <li className={s.tile}>
      <span className={s.tileLabel}>{label}</span>
      <span className={s.tileValue}>{value}</span>
      {note && <span className={s.tileNote}>{note}</span>}
    </li>
  );
}
