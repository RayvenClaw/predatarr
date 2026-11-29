import { Check, CircleDot, Dot, X } from "lucide-react";
import type { ReactNode } from "react";
import s from "./Stepper.module.css";

export type StepState = "done" | "now" | "next" | "failed";

export interface StepperStep {
  key: string;
  label: ReactNode;
  state: StepState;
  /** What the step is doing or found, on its own line under the label. */
  detail?: ReactNode;
  /** How long the step took, or has taken. */
  time?: ReactNode;
}

const MARK = { done: Check, now: CircleDot, next: Dot, failed: X } as const;
const STATE_TEXT: Record<StepState, string> = {
  done: "Done",
  now: "In progress",
  next: "Waiting",
  failed: "Failed",
};

/**
 * An ordered list of steps and where the work stands: done, in progress, waiting or failed. Each
 * state has an icon and a word for assistive tech (the word is hidden on screen), so colour is
 * never the only signal. The step in progress is marked `aria-current="step"`.
 */
export function Stepper({ steps, label }: { steps: StepperStep[]; label: string }) {
  return (
    <ol className={s.steps} aria-label={label}>
      {steps.map((step) => {
        const Mark = MARK[step.state];
        return (
          <li
            key={step.key}
            aria-current={step.state === "now" ? "step" : undefined}
            data-state={step.state}
          >
            <Mark size={14} strokeWidth={2.25} aria-hidden="true" />
            <span>
              <span className="visually-hidden">{STATE_TEXT[step.state]}: </span>
              {step.label}
              {step.detail && <span className={s.detail}>{step.detail}</span>}
            </span>
            {step.time != null && <span className={s.time}>{step.time}</span>}
          </li>
        );
      })}
    </ol>
  );
}
