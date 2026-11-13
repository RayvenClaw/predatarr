/**
 * The day a paid indexer or Usenet account ends, typed by the user
 * (docs/specs/notifications.md §8): the form field, and the line that shows the date and, from
 * 14 days before it, how near it is.
 */
import { useClock } from "../lib/clock";
import { formatCalendarDate, plural } from "../lib/format";
import { Chip, Field, ui } from "./ui";

/** The server reminds this many days ahead; the list starts warning at the same time. */
const WARN_DAYS = 14;
const DAY = 86_400;

/** `YYYY-MM-DD` as unix seconds at midnight UTC; `null` for anything else or a day that is none. */
export function accountEndDay(date: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const t = Date.UTC(y, mo - 1, d);
  const back = new Date(t);
  const real =
    back.getUTCFullYear() === y && back.getUTCMonth() === mo - 1 && back.getUTCDate() === d;
  return real && y >= 2000 && y <= 2199 ? t / 1000 : null;
}

/** Why the typed date cannot be saved; an empty one means none. */
export function accountEndError(date: string): string | undefined {
  return date === "" || accountEndDay(date) !== null
    ? undefined
    : "A day from 2000 to 2199, or empty for none.";
}

/**
 * What to say about an end date at `now` (unix seconds): past it, near it, or just the date. The
 * account still works on the day itself.
 */
export function accountEndText(
  date: string | null | undefined,
  now: number,
): { text: string; tone: "danger" | "warn" | "plain" } | null {
  const end = date ? accountEndDay(date) : null;
  if (end === null) return null;
  const left = Math.round(end / DAY) - Math.floor(now / DAY);
  const day = formatCalendarDate(end);
  if (left < 0) return { text: `Account ended on ${day}`, tone: "danger" };
  if (left === 0) return { text: "Account ends today", tone: "warn" };
  if (left <= WARN_DAYS) {
    return { text: `Account ends in ${plural(left, "day")} (${day})`, tone: "warn" };
  }
  return { text: `Account paid until ${day}`, tone: "plain" };
}

export function AccountEndNote({ date }: { date: string | null | undefined }) {
  const now = useClock() / 1000;
  const note = accountEndText(date, now);
  if (!note) return null;
  if (note.tone === "plain") return <span className={ui.hint}>{note.text}</span>;
  return (
    <Chip tone={note.tone} icon="!">
      {note.text}
    </Chip>
  );
}

export function AccountEndField({
  value,
  onChange,
  error,
}: {
  value: string;
  onChange: (date: string) => void;
  error?: string;
}) {
  return (
    <Field
      label="Account ends on (optional)"
      hint="The last day your paid account works. predatarr reminds you 14 and 3 days before it, and when it has passed. Empty: no reminder."
      error={error}
    >
      {(p) => (
        <input
          {...p}
          className={ui.input}
          type="date"
          min="2000-01-01"
          max="2199-12-31"
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </Field>
  );
}
