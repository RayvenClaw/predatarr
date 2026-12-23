import { useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, ApiError, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { formatCount, plural } from "../../lib/format";

const MAX_IDS = 1000;
export const REASON_MAX = 200;

export type ItemActionName = "ignore" | "unignore" | "hunt" | "reset" | "rescan";

/**
 * An ignore reason as the server takes it: one line without control characters. A tab or a
 * pasted line break becomes a space instead of a refused request.
 */
export const oneLine = (text: string) => text.replace(/[\p{Cc}\s]+/gu, " ").trim();

/**
 * Why the server left items out. Hunt skips ignored items and those whose search is still
 * running; reset skips items never hunted (no hunt state to clear) and those being searched.
 */
export function skippedText(action: ItemActionName, skipped: number): string {
  if (skipped <= 0) return "";
  const one = skipped === 1;
  const what = one ? "1 item" : `${formatCount(skipped)} items`;
  switch (action) {
    case "hunt":
      return `${what} skipped: ignored, or a search for ${one ? "it" : "them"} is still running.`;
    case "reset":
      return `${what} had nothing to reset or ${one ? "is" : "are"} being searched right now.`;
    default:
      return `${what} already had this state.`;
  }
}

/** Above this many items a manual hunt asks for confirmation. */
export const HUNT_CONFIRM_OVER = 50;

export interface IgnoreOptions {
  reason?: string;
  /** Unix seconds; undefined = forever. */
  until?: number;
}

/** Refresh what an action on items changes: the list, its counts, the drawer and the hunts. */
export function refreshItemViews(qc: QueryClient) {
  for (const key of [
    keys.items,
    keys.facets,
    keys.stats,
    ["item"],
    keys.hunts,
    keys.instances,
    ["stuck"],
  ])
    void qc.invalidateQueries({ queryKey: key });
}

/**
 * POST /items/actions in chunks of 1000 ids; resolves to the number of affected items. A chunk
 * that fails after others went through says how far it got: those stay applied.
 */
export function useItemAction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({
      action,
      ids,
      options = {},
    }: {
      action: ItemActionName;
      ids: number[];
      options?: IgnoreOptions;
    }) => {
      let affected = 0;
      for (let i = 0; i < ids.length; i += MAX_IDS) {
        const body: {
          action: ItemActionName;
          item_ids: number[];
          reason?: string;
          until?: number;
        } = { action, item_ids: ids.slice(i, i + MAX_IDS) };
        if (action === "ignore") {
          const reason = oneLine(options.reason ?? "");
          if (reason) body.reason = reason;
          if (options.until !== undefined) body.until = options.until;
        }
        try {
          const out = await unwrap(api.POST("/api/v1/items/actions", { body }));
          affected += out.affected;
        } catch (e) {
          if (i === 0 || !(e instanceof ApiError)) throw e;
          const done = `${formatCount(i)} of ${formatCount(ids.length)} items were done`;
          throw new ApiError(
            e.status,
            e.code,
            `${done} before this failed: ${e.message}`,
            e.requestId,
          );
        }
      }
      return affected;
    },
    // Also after a failure: earlier chunks may have changed items.
    onSettled: () => refreshItemViews(qc),
  });
}

/** Items one bulk release check takes (the server's limit). */
export const MAX_BULK_CHECKS = 20;

/** Check the first `MAX_BULK_CHECKS` of the items for releases, one after the other. */
export function useBulkCheck() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (ids: number[]) =>
      unwrap(
        api.POST("/api/v1/items/release-checks", {
          body: { item_ids: ids.slice(0, MAX_BULK_CHECKS) },
        }),
      ),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: keys.items });
      void qc.invalidateQueries({ queryKey: ["item"] });
    },
  });
}

/** What a bulk check did with the items it was given. */
export function bulkCheckText(
  r: { started: number; fresh: number; ineligible: number; refused: number },
  asked: number,
): string {
  const parts = [
    r.started > 0
      ? `Checking ${plural(r.started, "item")} one after the other; results appear on the rows.`
      : "Nothing was started.",
  ];
  if (r.fresh > 0) parts.push(`${plural(r.fresh, "item")} had a recent check.`);
  if (r.ineligible > 0) parts.push(`${plural(r.ineligible, "item")} had nothing to check.`);
  if (r.refused > 0)
    parts.push(
      `${plural(r.refused, "item")} left out: a check is running, or the search limits are used up.`,
    );
  if (asked > MAX_BULK_CHECKS) parts.push(`Only the first ${MAX_BULK_CHECKS} were taken.`);
  return parts.join(" ");
}

/**
 * The local midnight that ends `yyyy-mm-dd`, as Unix seconds: an ignore "until" a date covers that
 * whole day, so the earliest one (tomorrow) never lasts only the minutes left of today. A date that
 * does not exist (February 30) is none.
 */
export function endOfDay(date: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!m) return null;
  const [y, mo, day] = [Number(m[1]), Number(m[2]) - 1, Number(m[3])];
  const start = new Date(y, mo, day);
  if (start.getFullYear() !== y || start.getMonth() !== mo || start.getDate() !== day) return null;
  return Math.floor(new Date(y, mo, day + 1).getTime() / 1000);
}

export function tomorrow(): string {
  const d = new Date();
  d.setDate(d.getDate() + 1);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
