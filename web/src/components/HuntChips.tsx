import {
  formatDateTime,
  HUNT_NOTE_LABEL,
  HUNT_RECORD_LABEL,
  HUNT_STATE_LABEL,
  label,
  plural,
  SYNC_ERROR_LABEL,
} from "../lib/format";
import { Chip, type Tone } from "./ui";

const ITEM_STYLE: Record<string, [Tone, string]> = {
  idle: ["outline", "·"],
  queued: ["info", "⋯"],
  dispatched: ["info", "→"],
  searched: ["info", "⌕"],
  grabbed: ["info", "↓"],
  imported: ["info", "⇣"],
  resolved: ["ok", "✓"],
  cooldown: ["neutral", "◷"],
  stalled: ["warn", "!"],
  exhausted: ["danger", "✕"],
  looping: ["warn", "↻"],
};

/** An item's hunt state; cooldown says until when. */
export function HuntStateChip({
  state,
  cooldownUntil,
  attempts,
}: {
  state: string;
  cooldownUntil?: number | null;
  attempts?: number;
}) {
  const [tone, icon] = ITEM_STYLE[state] ?? ["neutral", "•"];
  const until =
    state === "cooldown" && cooldownUntil ? ` until ${formatDateTime(cooldownUntil)}` : "";
  return (
    <Chip tone={tone} icon={icon} title={attempts ? plural(attempts, "attempt") : undefined}>
      {label(HUNT_STATE_LABEL, state)}
      {until}
    </Chip>
  );
}

const RECORD_STYLE: Record<string, [Tone, string]> = {
  dispatching: ["info", "↻"],
  dispatched: ["info", "→"],
  completed: ["ok", "✓"],
  failed: ["danger", "✕"],
  aborted: ["neutral", "–"],
  dispatch_failed: ["danger", "✕"],
  dispatch_unknown: ["warn", "?"],
};

/** The state of one hunt record (an *arr command). */
export function HuntRecordChip({ state }: { state: string }) {
  const [tone, icon] = RECORD_STYLE[state] ?? ["neutral", "•"];
  return (
    <Chip tone={tone} icon={icon}>
      {label(HUNT_RECORD_LABEL, state)}
    </Chip>
  );
}

/** One line of text for a hunt's outcome object, e.g. "3 items · 1 still violating". */
export function outcomeText(outcome: unknown): string {
  if (typeof outcome !== "object" || outcome === null) return "";
  const o = outcome as Record<string, unknown>;
  const parts: string[] = [];
  if (typeof o.items === "number")
    parts.push(`${o.items} ${o.items === 1 ? "item" : "items"} checked`);
  if (typeof o.still_violating === "number")
    parts.push(o.still_violating === 0 ? "all fixed" : `${o.still_violating} still below target`);
  if (typeof o.error === "string") {
    const text = SYNC_ERROR_LABEL[o.error] ?? HUNT_NOTE_LABEL[o.error];
    parts.push(text ? text.replace(/\.$/, "") : `error: ${o.error}`);
  }
  for (const [k, v] of Object.entries(o)) {
    if (["items", "still_violating", "error"].includes(k)) continue;
    if (typeof v === "string" || typeof v === "number" || typeof v === "boolean")
      parts.push(`${k.replace(/_/g, " ")}: ${String(v)}`);
  }
  return parts.join(" · ");
}
