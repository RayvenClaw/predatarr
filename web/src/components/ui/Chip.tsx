import { Fragment, type ReactNode } from "react";
import { useClock } from "../../lib/clock";
import { formatCount, formatDateTime, formatRelative } from "../../lib/format";
import { StatusIcon } from "../icons";
import { cx } from "./cx";
import s from "../ui.module.css";

export type Tone = "ok" | "warn" | "danger" | "neutral" | "info" | "outline";

/** A status chip. Always text, optionally with a glyph, so colour is never the only signal. */
export function Chip({
  tone = "neutral",
  icon,
  children,
  title,
  wrap = false,
}: {
  tone?: Tone;
  icon?: string;
  children: ReactNode;
  title?: string;
  /** A sentence, not a word or two: it may wrap inside its container instead of overflowing. */
  wrap?: boolean;
}) {
  return (
    <span className={cx(s.chip, s[`tone-${tone}`], wrap && s.chipWrap)} title={title}>
      {icon && (
        <span className={s.chipIcon} aria-hidden="true">
          <StatusIcon mark={icon} />
        </span>
      )}
      {children}
    </span>
  );
}

/**
 * A count on a filter button. Assistive tech hears it after the label as "Status, 2 selected"
 * rather than run into it ("Status2").
 */
export function Badge({ count, label = "selected" }: { count: number; label?: string }) {
  const n = formatCount(count);
  return (
    <span className={s.badge}>
      <span aria-hidden="true">{n}</span>
      <span className="visually-hidden">{`, ${n} ${label}`}</span>
    </span>
  );
}

/**
 * "3 hours ago" that also gives the exact time: as a tooltip, to screen readers after the
 * relative text (a tooltip reaches neither them nor touch), and machine-readable in dateTime.
 * Without a time it says `empty`. `upcoming` marks a time still to come, such as the next sync.
 */
export function RelTime({
  at,
  empty = "never",
  upcoming = false,
}: {
  at: number | null | undefined;
  empty?: string;
  upcoming?: boolean;
}) {
  const now = useClock() / 1000;
  if (!at) return <>{empty}</>;
  const when = new Date(at * 1000);
  // Past what a Date holds (the "forever" sentinel) there is no exact time to give.
  if (Number.isNaN(when.getTime())) return <>{formatRelative(at, now, upcoming)}</>;
  const exact = formatDateTime(at);
  return (
    <time className={s.relTime} dateTime={when.toISOString()} title={exact}>
      {formatRelative(at, now, upcoming)}
      <span className="visually-hidden"> ({exact})</span>
    </time>
  );
}

export function Lang({ code, title }: { code: string; title?: string }) {
  return (
    <span className={s.lang} title={title}>
      {code}
    </span>
  );
}

/** A release name that wraps after its dots, dashes and underscores, not inside a word. */
export function ReleaseName({ text }: { text: string }) {
  return text.split(/(?<=[._-])/).map((part, i) => (
    <Fragment key={i}>
      {i > 0 && <wbr />}
      {part}
    </Fragment>
  ));
}
