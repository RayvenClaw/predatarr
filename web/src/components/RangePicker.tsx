import { cx } from "./ui";
import s from "./RangePicker.module.css";

/** A segmented choice of how many days (or hours) back a page looks. */
export function RangePicker({
  ranges,
  value,
  onChange,
  unit = "days",
}: {
  ranges: readonly number[];
  value: number;
  onChange: (n: number) => void;
  unit?: "days" | "hours";
}) {
  return (
    <div className={s.range} role="group" aria-label="Range">
      {ranges.map((r) => (
        <button
          key={r}
          type="button"
          className={cx(s.rangeButton, r === value && s.rangeOn)}
          aria-pressed={r === value}
          onClick={() => onChange(r)}
        >
          {unit === "days" && r === 365 ? "1 year" : `${r} ${unit}`}
        </button>
      ))}
    </div>
  );
}
