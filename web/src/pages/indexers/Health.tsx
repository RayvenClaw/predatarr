/**
 * An indexer's health, worded and coloured the same on the indexer list, the cache page and the
 * statistics page.
 */
import { Button, Chip, RelTime, ui } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { useClock } from "../../lib/clock";
import { INDEXER_ERROR, indexerStatus, retryAt, type Indexer } from "./queries";

export function HealthChip({ ix }: { ix: Pick<Indexer, "enabled" | "state"> }) {
  const st = indexerStatus(ix);
  return (
    <Chip tone={st.tone} icon={st.icon}>
      {st.text}
    </Chip>
  );
}

/**
 * Why calls to the indexer fail and when it is asked again; nothing while it works. `retry` is
 * off where the backoff is not known (the statistics), so no retry time is guessed.
 */
export function HealthProblem({
  ix,
  retry: showRetry = true,
}: {
  ix: Pick<Indexer, "last_error" | "state" | "backoff_until">;
  retry?: boolean;
}) {
  // Once the backoff has passed, "Retrying …" gives way on the clock, not with the next poll.
  const now = useClock() / 1000;
  if (!ix.last_error) return null;
  const retry = showRetry ? retryAt(ix, now) : null;
  return (
    <span className={ui.fieldError}>
      {INDEXER_ERROR[ix.last_error] ?? ix.last_error}
      {retry ? (
        <>
          {" "}
          Retrying <RelTime at={retry} upcoming />.
        </>
      ) : (
        showRetry && ix.state === "degraded" && " Retries with the next request."
      )}
    </span>
  );
}

const LIMITED: Record<string, string> = {
  limit_reached: "Out of searches for today: only cached answers until midnight UTC.",
  learned_limit_reached:
    "Out of searches for today by the limit learned from its rate limiting: only cached answers until midnight UTC.",
  window_limit_reached: "Out of searches: only cached answers until its limit has room again.",
};

/**
 * A healthy indexer can still be out of searches (`limited`); and the daily limit predatarr learned
 * from its rate limiting, which `onForget` drops.
 */
export function LimitNote({
  ix,
  onForget,
  forgetting,
}: {
  ix: Pick<Indexer, "name" | "limited" | "learned_queries_per_day">;
  onForget?: () => void;
  forgetting?: boolean;
}) {
  const text = ix.limited ? LIMITED[ix.limited] : undefined;
  if (!text && ix.learned_queries_per_day == null) return null;
  return (
    <span className={ui.hint}>
      {text}
      {text && ix.learned_queries_per_day != null && " "}
      {ix.learned_queries_per_day != null && (
        <>
          Learned limit: {formatCount(ix.learned_queries_per_day)} searches a day (it rate limited
          below the one set).{" "}
          {onForget && (
            <Button
              variant="ghost"
              size="sm"
              onClick={onForget}
              busy={forgetting}
              aria-label={`Forget the learned limit of ${ix.name}`}
            >
              Forget
            </Button>
          )}
        </>
      )}
    </span>
  );
}

/** Where a limit's count is taken: the calendar day, the last 24 hours or the current hour. */
const WINDOW: Record<string, string> = {
  day: "today",
  rolling: "in the last 24 hours",
  hour: "this hour",
};

/**
 * "Today: 12 of 100 searches · 3 downloads": what the indexer's limits have spent. With a rolling or
 * hourly limit each count says over what window it is taken.
 */
export function usageText(
  ix: Pick<
    Indexer,
    | "queries_today"
    | "queries_per_day"
    | "queries_unit"
    | "queries_used"
    | "grabs_today"
    | "grabs_per_day"
    | "grabs_unit"
    | "grabs_used"
  >,
): string {
  // "12 of 100" holds together (no-break spaces): a narrow line left the 100 alone below.
  const of = (limit: number | null | undefined) =>
    limit ? `\u00a0of\u00a0${formatCount(limit)}` : "";
  const searches = ix.queries_unit === "day" ? ix.queries_today : ix.queries_used;
  const downloads = ix.grabs_unit === "day" ? ix.grabs_today : ix.grabs_used;
  if (ix.queries_unit === "day" && ix.grabs_unit === "day") {
    return `Today: ${formatCount(searches)}${of(ix.queries_per_day)} searches · ${formatCount(downloads)}${of(ix.grabs_per_day)} downloads`;
  }
  return (
    `Searches ${WINDOW[ix.queries_unit] ?? "today"}: ${formatCount(searches)}${of(ix.queries_per_day)} · ` +
    `downloads ${WINDOW[ix.grabs_unit] ?? "today"}: ${formatCount(downloads)}${of(ix.grabs_per_day)}`
  );
}
