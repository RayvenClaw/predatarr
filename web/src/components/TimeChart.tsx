import { useEffect, useId, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { compact, dayLabel, labelIndexes, ticks } from "../lib/chart";
import { formatCount, NO_VALUE } from "../lib/format";
import s from "./TimeChart.module.css";
import { cx } from "./ui";

/** One entry per UTC day (`YYYY-MM-DD`), oldest first. */
export interface ChartDay {
  date: string;
}

/** Series colors, fixed per entity (never by rank): the validated categorical slots. */
export type Tone = "s1" | "s2" | "s3" | "s4" | "s5" | "context";

export interface Series<D extends ChartDay = ChartDay> {
  key: string;
  label: string;
  tone: Tone;
  /**
   * A line's SVG stroke-dasharray (solid without), drawn in its legend and tooltip keys too, so
   * the lines of one chart differ by more than colour. Lines have round caps, which add the
   * stroke width to each dash: "6 6" draws 8 px dashes, "0 5" dots.
   */
  dash?: string;
  /** null leaves a gap in a line. */
  value: (d: D) => number | null;
}

export type Kind =
  /** One 2 px line per series. */
  | "line"
  /** Columns stacked from the baseline, a 2 px gap between segments. */
  | "stack"
  /** The second series drawn inside the first (a part of it), both from the baseline. */
  | "overlay";

const HEIGHT = 220;
const M = { l: 40, r: 12, t: 12, b: 26 };
const MAX_BAR = 24;
const GAP = 2;
const FALLBACK_WIDTH = 640;

function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(FALLBACK_WIDTH);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => {
      const w = Math.floor(el.getBoundingClientRect().width);
      if (w > 0) setWidth(w);
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, width] as const;
}

/** Index of the last non-null entry, or -1. */
function lastIndex(list: readonly (number | null | undefined)[]) {
  for (let i = list.length - 1; i >= 0; i--) if (list[i] != null) return i;
  return -1;
}

/** A line series' key: a short stretch of its line, dashes included. */
function LineKey({ tone, dash }: { tone: Tone; dash?: string }) {
  return (
    <svg className={cx(s.keyLineSvg, s[tone])} width={18} height={2} aria-hidden>
      <line x1={1} x2={17} y1={1} y2={1} strokeDasharray={dash} />
    </svg>
  );
}

/** A column with a 4 px rounded top and a square baseline end. */
function columnPath(x: number, y: number, w: number, h: number, round: boolean) {
  const r = round ? Math.min(4, w / 2, h) : 0;
  return (
    `M${x},${y + h}V${y + r}` +
    (r ? `Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}` : `H${x + w}`) +
    `V${y + h}Z`
  );
}

interface Props<D extends ChartDay> {
  days: readonly D[];
  series: readonly Series<D>[];
  kind: Kind;
  /** What the chart shows, for screen readers. */
  label: string;
  dimmed?: boolean;
  /** How a value reads in the tooltip (the axis stays compact numbers). */
  format?: (v: number) => string;
  /** What one bucket spans, for the keyboard help. */
  unit?: "day" | "hour";
  /** A line chart's value axis, instead of 0 up to the largest value (a share near 100 %). */
  range?: { min: number; max: number };
  /** Days something happened on, drawn as a dashed vertical line and named in the tooltip. */
  marks?: readonly { date: string; label: string }[];
}

/** The keyboard help: an arrow moves one bucket, Page Up and Page Down seven. */
const KEY_HELP = {
  day: "Arrow keys move by a day, Page Up and Page Down by a week",
  hour: "Arrow keys move by an hour, Page Up and Page Down by 7 hours",
};

export function TimeChart<D extends ChartDay>({
  days,
  series,
  kind,
  label,
  dimmed = false,
  format = formatCount,
  unit = "day",
  range,
  marks = [],
}: Props<D>) {
  const [wrap, width] = useWidth();
  const [active, setActive] = useState<number | null>(null);
  const [byKeyboard, setByKeyboard] = useState(false);
  const descId = useId();
  const n = days.length;
  const plotW = Math.max(1, width - M.l - M.r);
  const plotH = HEIGHT - M.t - M.b;
  const band = plotW / Math.max(1, n);
  const bar = Math.min(MAX_BAR, Math.max(2, band * 0.7));
  const xAt = (i: number) => M.l + band * (i + 0.5);

  const values = days.map((d) => series.map((sr) => sr.value(d)));
  const top = Math.max(
    0,
    ...values.map((row) =>
      kind === "stack"
        ? row.reduce<number>((a, v) => a + (v ?? 0), 0)
        : Math.max(...row.map((v) => v ?? 0)),
    ),
  );
  const axis = range
    ? Array.from({ length: 5 }, (_, i) => range.min + ((range.max - range.min) * i) / 4)
    : ticks(top);
  const max = axis.at(-1) ?? 1;
  const min = range?.min ?? 0;
  const yAt = (v: number) => M.t + plotH - ((v - min) / (max - min || 1)) * plotH;
  const markAt = (date: string) => days.findIndex((d) => d.date === date);
  const labelled = labelIndexes(n, Math.floor(plotW / 72));

  function pick(e: PointerEvent<SVGSVGElement>) {
    const box = e.currentTarget.getBoundingClientRect();
    const x = ((e.clientX - box.left) / box.width) * width;
    setByKeyboard(false);
    setActive(Math.min(n - 1, Math.max(0, Math.floor((x - M.l) / band))));
  }

  function onKeyDown(e: KeyboardEvent) {
    const move = (to: number) => {
      e.preventDefault();
      setByKeyboard(true);
      setActive(Math.min(n - 1, Math.max(0, to)));
    };
    const at = active ?? n;
    if (e.key === "ArrowLeft") move(at - 1);
    else if (e.key === "ArrowRight") move(active === null ? n - 1 : at + 1);
    // A week at a time, so a day mid-year is a few presses away rather than a hundred.
    else if (e.key === "PageUp") move(at - 7);
    else if (e.key === "PageDown") move(active === null ? n - 1 : at + 7);
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(n - 1);
    else if (e.key === "Escape") setActive(null);
  }

  const tip = active === null ? undefined : days[active];
  const tipRow = active === null ? [] : (values[active] ?? []);
  const tipX = active === null ? 0 : xAt(active);
  const flip = active !== null && active > n / 2;
  const reading =
    tip === undefined
      ? ""
      : `${dayLabel(tip.date, true)}: ${series
          .map((sr, i) => `${sr.label} ${tipRow[i] == null ? "no data" : format(tipRow[i])}`)
          .join(", ")}`;

  return (
    <div className={cx(s.chart, dimmed && s.dimmed)} ref={wrap}>
      {series.length > 1 && (
        <ul className={s.legend} aria-label="Legend">
          {series.map((sr) => (
            <li key={sr.key}>
              {kind === "line" ? (
                <LineKey tone={sr.tone} dash={sr.dash} />
              ) : (
                <span className={cx(s.keyBox, s[sr.tone])} aria-hidden />
              )}
              {sr.label}
            </li>
          ))}
        </ul>
      )}
      <div
        className={s.plot}
        tabIndex={0}
        role="group"
        aria-roledescription="chart"
        aria-label={`${label}. ${KEY_HELP[unit]}; the table view lists every value.`}
        aria-describedby={descId}
        onKeyDown={onKeyDown}
        onBlur={() => setActive(null)}
      >
        <svg
          viewBox={`0 0 ${width} ${HEIGHT}`}
          width={width}
          height={HEIGHT}
          aria-hidden
          onPointerMove={pick}
          onPointerLeave={() => setActive(null)}
        >
          {axis.map((v) => (
            <g key={v}>
              <line
                className={v === 0 ? s.baseline : s.grid}
                x1={M.l}
                x2={width - M.r}
                y1={yAt(v)}
                y2={yAt(v)}
              />
              <text
                className={s.tick}
                x={M.l - 6}
                y={yAt(v)}
                textAnchor="end"
                dominantBaseline="middle"
              >
                {compact(v)}
              </text>
            </g>
          ))}
          {labelled.map((i) => (
            <text
              key={i}
              className={s.tick}
              x={xAt(i)}
              y={HEIGHT - 8}
              textAnchor={xAt(i) > width - 24 ? "end" : "middle"}
            >
              {dayLabel(days[i]?.date ?? "")}
            </text>
          ))}

          {marks.map((m, k) => {
            const i = markAt(m.date);
            return i < 0 ? null : (
              <line key={k} className={s.mark} x1={xAt(i)} x2={xAt(i)} y1={M.t} y2={M.t + plotH} />
            );
          })}

          {active !== null && kind !== "line" && (
            <rect
              className={s.hoverBand}
              x={M.l + band * active}
              y={M.t}
              width={band}
              height={plotH}
              rx={4}
            />
          )}
          {active !== null && kind === "line" && (
            <line
              className={s.crosshair}
              x1={xAt(active)}
              x2={xAt(active)}
              y1={M.t}
              y2={M.t + plotH}
            />
          )}

          {kind === "line" &&
            series.map((sr, si) => {
              const segments: string[] = [];
              const last = lastIndex(values.map((r) => r[si]));
              const dots = new Set([last, active ?? -1]);
              let open = false;
              values.forEach((row, i) => {
                const v = row[si];
                if (v == null) {
                  open = false;
                  return;
                }
                segments.push(`${open ? "L" : "M"}${xAt(i)},${yAt(v)}`);
                // Between two gaps it is a move with no line: nothing would be drawn.
                if (!open && values[i + 1]?.[si] == null) dots.add(i);
                open = true;
              });
              return (
                <g key={sr.key}>
                  <path
                    className={cx(s.line, s[sr.tone])}
                    d={segments.join("")}
                    strokeDasharray={sr.dash}
                  />
                  {[...dots].map((i) => {
                    const v = values[i]?.[si];
                    if (v == null) return null;
                    return (
                      <circle
                        key={i}
                        className={cx(s.dot, s[sr.tone])}
                        cx={xAt(i)}
                        cy={yAt(v)}
                        r={4}
                      />
                    );
                  })}
                </g>
              );
            })}

          {kind !== "line" &&
            values.map((row, i) => {
              const date = days[i]?.date;
              const x = xAt(i) - bar / 2;
              let acc = 0;
              const lastSegment = lastIndex(row.map((v) => ((v ?? 0) > 0 ? v : null)));
              return (
                <g key={date}>
                  {row.map((v, si) => {
                    const value = v ?? 0;
                    if (value <= 0) return null;
                    const sr = series[si];
                    if (!sr) return null;
                    if (kind === "overlay") {
                      const h = Math.max(1, (value / max) * plotH);
                      return (
                        <path
                          key={sr.key}
                          className={cx(s.fill, s[sr.tone])}
                          d={columnPath(x, M.t + plotH - h, bar, h, true)}
                        />
                      );
                    }
                    const from = acc;
                    acc += value;
                    const h = Math.max(
                      1,
                      ((acc - from) / max) * plotH - (si > 0 && from > 0 ? GAP : 0),
                    );
                    return (
                      <path
                        key={sr.key}
                        className={cx(s.fill, s[sr.tone])}
                        d={columnPath(x, yAt(acc), bar, h, si === lastSegment)}
                      />
                    );
                  })}
                </g>
              );
            })}
        </svg>
        {tip && (
          <div
            className={s.tooltip}
            style={flip ? { right: width - tipX + 12, top: M.t } : { left: tipX + 12, top: M.t }}
          >
            <div className={s.tipDate}>{dayLabel(tip.date, true)}</div>
            {series.map((sr, i) => (
              <div className={s.tipRow} key={sr.key}>
                {kind === "line" ? (
                  <LineKey tone={sr.tone} dash={sr.dash} />
                ) : (
                  <span className={cx(s.keyLine, s[sr.tone])} aria-hidden />
                )}
                <strong>{tipRow[i] == null ? NO_VALUE : format(tipRow[i])}</strong>
                <span>{sr.label}</span>
              </div>
            ))}
            {marks
              .filter((m) => m.date === tip.date)
              .map((m, k) => (
                <div className={s.tipMark} key={k}>
                  {m.label}
                </div>
              ))}
          </div>
        )}
        <span id={descId} className="visually-hidden" aria-live="polite">
          {byKeyboard ? reading : ""}
        </span>
      </div>
    </div>
  );
}
