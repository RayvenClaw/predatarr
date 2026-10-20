import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { keys } from "../../api/queries";

const MAX_IDS = 1000;
export const REASON_MAX = 200;

export type ItemActionName = "ignore" | "unignore" | "hunt" | "reset" | "rescan";

/** Why the server left items out: hunt and reset skip items whose search is still running. */
export function skippedText(action: ItemActionName, skipped: number): string {
  if (skipped <= 0) return "";
  const what = skipped === 1 ? "1 item" : `${skipped.toLocaleString()} items`;
  return action === "hunt" || action === "reset"
    ? `${what} skipped: a search for ${skipped === 1 ? "it" : "them"} is still running.`
    : `${what} already had this state.`;
}

/** Above this many items a manual hunt asks for confirmation. */
export const HUNT_CONFIRM_OVER = 50;

export interface IgnoreOptions {
  reason?: string;
  /** Unix seconds; undefined = forever. */
  until?: number;
}

/** POST /items/actions in chunks of 1000 ids; resolves to the number of affected items. */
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
          const reason = options.reason?.trim();
          if (reason) body.reason = reason;
          if (options.until !== undefined) body.until = options.until;
        }
        const out = await unwrap(api.POST("/api/v1/items/actions", { body }));
        affected += out.affected;
      }
      return affected;
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.items });
      void qc.invalidateQueries({ queryKey: keys.facets });
      void qc.invalidateQueries({ queryKey: keys.stats });
      void qc.invalidateQueries({ queryKey: ["item"] });
      void qc.invalidateQueries({ queryKey: keys.hunts });
      void qc.invalidateQueries({ queryKey: keys.instances });
    },
  });
}

/** Local midnight at the start of `yyyy-mm-dd`, as Unix seconds. */
export function dateToUnix(date: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return Number.isNaN(d.getTime()) ? null : Math.floor(d.getTime() / 1000);
}

export function tomorrow(): string {
  const d = new Date();
  d.setDate(d.getDate() + 1);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
