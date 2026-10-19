import type { ReactNode } from "react";
import { Card, ui } from "../../components/ui";
import s from "./History.module.css";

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

export function ChartCard({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <Card className={s.card}>
      <h2 className={s.cardTitle}>{title}</h2>
      <p className={ui.hint}>{description}</p>
      {children}
    </Card>
  );
}
