import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { Alert, Button, Confirm, RequestId, ui } from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import s from "./Downloads.module.css";

type What = "approve" | "dismiss";

interface Outcome {
  what: What;
  done: number;
  failed: { id: number; error: unknown }[];
}

/**
 * Decides on several proposals one after another, so the server is never hit with a burst and
 * each failure (usually a 409 for a proposal decided elsewhere) is told on its own.
 */
export function useBulkDecision(onDone: (done: number[]) => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({ what, ids }: { what: What; ids: number[] }): Promise<Outcome> => {
      const out: Outcome = { what, done: 0, failed: [] };
      const done: number[] = [];
      for (const id of ids) {
        try {
          await unwrap(
            what === "approve"
              ? api.POST("/api/v1/queue/actions/{id}/approve", { params: { path: { id } } })
              : api.POST("/api/v1/queue/actions/{id}/dismiss", { params: { path: { id } } }),
          );
          done.push(id);
        } catch (error) {
          out.failed.push({ id, error });
        }
      }
      out.done = done.length;
      onDone(done);
      return out;
    },
    onSettled: () => qc.invalidateQueries({ queryKey: keys.queue }),
  });
}

export function BulkBar({
  count,
  total,
  pending,
  onDecide,
  onAll,
  onClear,
}: {
  count: number;
  total: number;
  pending: What | null;
  onDecide: (what: What) => Promise<unknown>;
  onAll: () => void;
  onClear: () => void;
}) {
  const busy = pending !== null;
  return (
    <div className={s.bulk} role="region" aria-label="Bulk actions">
      <strong>{formatCount(count)} selected</strong>
      <Confirm
        trigger={
          <Button variant="primary" size="sm" busy={pending === "approve"} disabled={busy}>
            Approve selected
          </Button>
        }
        title={`Approve ${plural(count, "proposal")}?`}
        description="Each one is imported or removed from the queue as its card says, with the same checks as when approved one by one."
        confirmLabel="Approve"
        onConfirm={() => onDecide("approve")}
      />
      <Confirm
        trigger={
          <Button size="sm" busy={pending === "dismiss"} disabled={busy}>
            Dismiss selected
          </Button>
        }
        title={`Dismiss ${plural(count, "proposal")}?`}
        description="The downloads stay as they are, and predatarr will not propose them again unless you choose Undo dismissal under Past actions."
        confirmLabel="Dismiss"
        onConfirm={() => onDecide("dismiss")}
      />
      {count < total && (
        <Button size="sm" variant="ghost" disabled={busy} onClick={onAll}>
          Select all {formatCount(total)}
        </Button>
      )}
      <Button size="sm" variant="ghost" disabled={busy} onClick={onClear}>
        Clear selection
      </Button>
    </div>
  );
}

const VERB = { approve: "Approved", dismiss: "Dismissed" } as const;

/** What a bulk decision did, where the bar was. */
export function BulkResult({ outcome }: { outcome: Outcome | undefined }) {
  const text =
    outcome && outcome.done > 0 ? `${VERB[outcome.what]} ${plural(outcome.done, "proposal")}.` : "";
  const first = outcome?.failed[0];
  return (
    <>
      <span role="status" className={text ? ui.hint : "visually-hidden"}>
        {text}
      </span>
      {outcome && first && (
        <Alert tone="danger" icon="✕" role="alert">
          <strong>
            {plural(outcome.failed.length, "proposal")} could not be{" "}
            {outcome.what === "approve" ? "approved" : "dismissed"}
          </strong>
          <span>{errorMessage(first.error)}</span>
          <RequestId error={first.error} />
        </Alert>
      )}
    </>
  );
}

/** Short names of the kinds of proposal, for picking them all at once. */
const KIND_LABEL: Record<string, string> = {
  better_download: "Better downloads",
  arr_upgrade: "The *arr's own upgrades",
  episode_mismatch: "Episode numbers",
  episode_offset: "Confirmed numbering",
  failed: "Failed",
  stalled: "Stalled",
  no_progress: "No progress",
  unimportable: "Can't be imported",
  not_upgrade: "No upgrade",
  pending_not_upgrade: "Would be no upgrade",
};

/** Selects every open proposal of one kind, so a whole kind is approved or dismissed at once. */
export function KindPicker({
  actions,
  disabled,
  onPick,
}: {
  actions: { id: number; reason: string }[];
  disabled: boolean;
  onPick: (ids: number[]) => void;
}) {
  const kinds = new Map<string, number[]>();
  for (const a of actions) kinds.set(a.reason, [...(kinds.get(a.reason) ?? []), a.id]);
  return (
    <div className={ui.toolbar} role="group" aria-label="Select by kind">
      <span className={ui.hint}>Select:</span>
      {[...kinds].map(([reason, ids]) => (
        <Button key={reason} size="sm" disabled={disabled} onClick={() => onPick(ids)}>
          {KIND_LABEL[reason] ?? reason} ({formatCount(ids.length)})
        </Button>
      ))}
    </div>
  );
}
