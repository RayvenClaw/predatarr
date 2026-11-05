import type { QueueEntry } from "../../api/queries";
import { Chip, RelTime, ui, type Tone } from "../../components/ui";
import { formatCount } from "../../lib/format";
import s from "./Downloads.module.css";

interface Stat {
  label: string;
  value: number;
  tone: Tone;
}

/** The queue at a glance: what needs a decision, what waits, what flows, and how fresh it is. */
export function Summary({
  proposals,
  entries,
  updatedAt,
  live,
}: {
  proposals: number;
  entries: QueueEntry[];
  /** When the queue was last loaded (ms), 0 before the first load. */
  updatedAt: number;
  /** Whether the server pushes changes; otherwise the page polls. */
  live: boolean;
}) {
  // A download you chose to leave alone is counted on its own, not as stalled or failed.
  const kept = entries.filter((e) => !e.left);
  const left = entries.length - kept.length;
  const count = (c: string) => kept.filter((e) => e.class === c).length;
  const stats: Stat[] = [
    { label: "to review", value: proposals, tone: "warn" },
    { label: "waiting for import", value: count("import_wait"), tone: "info" },
    { label: "stalled", value: count("stalled"), tone: "warn" },
    { label: "no progress", value: kept.filter((e) => e.no_progress).length, tone: "warn" },
    { label: "failed", value: count("failed"), tone: "danger" },
    {
      label: "downloading",
      value: kept.filter((e) => e.class === "healthy" && !e.no_progress).length,
      tone: "neutral",
    },
    ...(left > 0 ? [{ label: "left alone", value: left, tone: "neutral" as const }] : []),
  ];
  return (
    <div className={s.summary} role="group" aria-label="Queue summary">
      {stats.map((x) => (
        <Chip key={x.label} tone={x.value > 0 ? x.tone : "outline"}>
          <strong>{formatCount(x.value)}</strong> {x.label}
        </Chip>
      ))}
      <span className={ui.hint}>
        {live ? "Live" : "Refreshing every minute"}
        {updatedAt > 0 && (
          <>
            {" · updated "}
            <RelTime at={Math.floor(updatedAt / 1000)} />
          </>
        )}
      </span>
    </div>
  );
}
