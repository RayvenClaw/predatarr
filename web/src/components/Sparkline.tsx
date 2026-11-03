import s from "./Sparkline.module.css";

export interface SparkSeries {
  /** Which line: the colours are the chart palette's first three. */
  tone: 0 | 1 | 2;
  values: number[];
}

const WIDTH = 96;
const HEIGHT = 24;
/** Keeps a line at the top or bottom from being cut in half. */
const PAD = 2;

const points = (values: number[], max: number) =>
  values
    .map((v, i) => {
      const x = values.length > 1 ? (i / (values.length - 1)) * WIDTH : WIDTH / 2;
      const y = HEIGHT - PAD - (v / max) * (HEIGHT - 2 * PAD);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");

/**
 * A few lines over a shared scale, too small for axes: the shape of a week, beside its numbers.
 * The text next to it carries the figures, so the picture only needs a name.
 */
export function Sparkline({ label, series }: { label: string; series: SparkSeries[] }) {
  const max = Math.max(1, ...series.flatMap((l) => l.values));
  return (
    <svg
      className={s.spark}
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
      width={WIDTH}
      height={HEIGHT}
      role="img"
      aria-label={label}
    >
      {series.map((l) => (
        <polyline key={l.tone} data-tone={l.tone} points={points(l.values, max)} />
      ))}
    </svg>
  );
}
