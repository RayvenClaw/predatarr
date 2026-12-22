/** Subtitle timing and looks under the player (spec streaming.md §32). */
import { Button, Field, Select, ui } from "../../components/ui";
import {
  BACKGROUNDS,
  clampDelay,
  COLORS,
  DELAY_STEP,
  LIFTS,
  SIZES,
  type Look,
} from "./subtitleTuning";
import s from "./Watch.module.css";

const LIFT_NAMES: Record<number, string> = {
  0: "Bottom",
  2: "A little higher",
  4: "Higher",
  6: "Highest",
};

export function SubtitleTuner({
  delay,
  look,
  onDelay,
  onLook,
}: {
  delay: number;
  look: Look;
  onDelay: (seconds: number) => void;
  onLook: (look: Look) => void;
}) {
  const move = (by: number) => onDelay(clampDelay(delay + by));
  return (
    <details className={s.panel}>
      <summary>Subtitle timing and looks</summary>
      <div className={s.langs}>
        <div>
          <span className={ui.label}>Delay</span>
          <div className={s.actions} role="group" aria-label="Subtitle delay">
            <Button size="sm" aria-label="Subtitles 0.5 s earlier" onClick={() => move(-0.5)}>
              −0.5
            </Button>
            <Button
              size="sm"
              aria-label="Subtitles 0.1 s earlier"
              onClick={() => move(-DELAY_STEP)}
            >
              −0.1
            </Button>
            <output className={s.meta} aria-label="Delay now">
              {delay > 0 ? "+" : ""}
              {delay.toFixed(1)} s
            </output>
            <Button size="sm" aria-label="Subtitles 0.1 s later" onClick={() => move(DELAY_STEP)}>
              +0.1
            </Button>
            <Button size="sm" aria-label="Subtitles 0.5 s later" onClick={() => move(0.5)}>
              +0.5
            </Button>
            <Button size="sm" disabled={delay === 0} onClick={() => onDelay(0)}>
              Reset
            </Button>
          </div>
          <p className={s.meta}>Positive shows them later. Kept for this release.</p>
        </div>
        <Field label="Size">
          {(p) => (
            <Select
              {...p}
              value={String(look.size)}
              onChange={(e) => onLook({ ...look, size: Number(e.target.value) })}
            >
              {SIZES.map((n) => (
                <option key={n} value={n}>
                  {n}%
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field label="Colour">
          {(p) => (
            <Select
              {...p}
              value={look.color}
              onChange={(e) => onLook({ ...look, color: e.target.value })}
            >
              {Object.keys(COLORS).map((c) => (
                <option key={c} value={c}>
                  {c[0]?.toUpperCase() + c.slice(1)}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field label="Background">
          {(p) => (
            <Select
              {...p}
              value={look.background}
              onChange={(e) => onLook({ ...look, background: e.target.value })}
            >
              {Object.keys(BACKGROUNDS).map((c) => (
                <option key={c} value={c}>
                  {c[0]?.toUpperCase() + c.slice(1)}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field label="Position">
          {(p) => (
            <Select
              {...p}
              value={String(look.lift)}
              onChange={(e) => onLook({ ...look, lift: Number(e.target.value) })}
            >
              {LIFTS.map((n) => (
                <option key={n} value={n}>
                  {LIFT_NAMES[n]}
                </option>
              ))}
            </Select>
          )}
        </Field>
      </div>
    </details>
  );
}
