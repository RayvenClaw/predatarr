import { cx } from "./ui";
import s from "./RangePicker.module.css";

/** A segmented choice between a few options, the pressed one raised. */
export function Segmented<T extends string | number>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: readonly { value: T; label: string }[];
  value: T;
  onChange: (v: T) => void;
}) {
  return (
    <div className={s.range} role="group" aria-label={label}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          className={cx(s.rangeButton, o.value === value && s.rangeOn)}
          aria-pressed={o.value === value}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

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
    <Segmented
      label="Range"
      options={ranges.map((r) => ({
        value: r,
        label: unit === "days" && r === 365 ? "1 year" : `${r} ${unit}`,
      }))}
      value={value}
      onChange={onChange}
    />
  );
}
