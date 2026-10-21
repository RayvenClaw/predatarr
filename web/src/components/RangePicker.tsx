import { cx } from "./ui";
import s from "./RangePicker.module.css";

/** A segmented choice of how many days back a page looks. */
export function RangePicker({
  ranges,
  value,
  onChange,
}: {
  ranges: readonly number[];
  value: number;
  onChange: (days: number) => void;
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
          {r === 365 ? "1 year" : `${r} days`}
        </button>
      ))}
    </div>
  );
}
