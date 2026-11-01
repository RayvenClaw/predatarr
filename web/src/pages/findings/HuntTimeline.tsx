import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { HuntRecordChip, outcomeText } from "../../components/HuntChips";
import { ErrorState, Skeleton, Skeletons, ui } from "../../components/ui";
import { COMMAND_LABEL, formatDateTime, label, plural } from "../../lib/format";
import s from "./Findings.module.css";

/** Every hunt that covered this item, newest first. */
export function HuntTimeline({ itemId }: { itemId: number }) {
  const q = useQuery({
    queryKey: [...keys.hunts, { item: itemId }],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/hunts", {
          params: { query: { item: itemId, limit: 20, items: 0 } },
          signal,
        }),
      ),
  });
  // Only a first load has nothing to show: a failed refresh keeps what is on screen.
  if (!q.data && q.isError)
    return <ErrorState stale error={q.error} onRetry={() => void q.refetch()} />;
  if (!q.data)
    return (
      <Skeletons className={s.timeline} label="Loading the hunt timeline…">
        <Skeleton height="3rem" />
        <Skeleton height="3rem" />
      </Skeletons>
    );
  if (q.data.length === 0) return <p className={ui.muted}>Never hunted.</p>;
  return (
    <ol className={s.timeline} aria-label="Hunt timeline">
      {q.data.map((h) => {
        const outcome = outcomeText(h.outcome, h.command);
        return (
          <li key={h.id} className={s.event}>
            <span className={s.eventHead}>
              <HuntRecordChip state={h.state} />
              <strong>{label(COMMAND_LABEL, h.command)}</strong>
              <span className={ui.hint}>
                {h.trigger === "manual" ? "manual" : "automatic"} ·{" "}
                {plural(h.search_units, "search", "searches")}
              </span>
            </span>
            <span className={ui.hint}>
              <time dateTime={new Date(h.created_at * 1000).toISOString()}>
                {formatDateTime(h.created_at)}
              </time>
              {h.finished_at && ` → finished ${formatDateTime(h.finished_at)}`}
              {h.item_count > 1 && ` · with ${plural(h.item_count - 1, "other item")}`}
            </span>
            {outcome && <span>{outcome}</span>}
          </li>
        );
      })}
    </ol>
  );
}
