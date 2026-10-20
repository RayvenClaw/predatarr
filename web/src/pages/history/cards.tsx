import type { ReactNode } from "react";
import { Card, ui } from "../../components/ui";
import s from "./History.module.css";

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
