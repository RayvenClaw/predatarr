import type { ReactNode } from "react";
import { Card, cx, ui } from "../../components/ui";
import s from "./History.module.css";

export function ChartCard({
  title,
  description,
  level = 2,
  children,
}: {
  title: string;
  description: string;
  /** The heading level: 3 under a section that has its own h2. */
  level?: 2 | 3;
  children: ReactNode;
}) {
  const Heading = level === 3 ? "h3" : "h2";
  return (
    <Card className={s.card}>
      <Heading className={cx(ui.cardTitle, ui.flush)}>{title}</Heading>
      <p className={ui.hint}>{description}</p>
      {children}
    </Card>
  );
}
