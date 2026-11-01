/**
 * An indexer's health, worded and coloured the same on the indexer list, the cache page and the
 * statistics page.
 */
import { Chip, RelTime, ui } from "../../components/ui";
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

/** "Today: 12 of 100 searches · 3 downloads": what the indexer's daily limits have spent. */
export function usageText(
  ix: Pick<Indexer, "queries_today" | "queries_per_day" | "grabs_today" | "grabs_per_day">,
): string {
  const of = (limit: number | null | undefined) => (limit ? ` of ${formatCount(limit)}` : "");
  return (
    `Today: ${formatCount(ix.queries_today)}${of(ix.queries_per_day)} searches · ` +
    `${formatCount(ix.grabs_today)}${of(ix.grabs_per_day)} downloads`
  );
}
