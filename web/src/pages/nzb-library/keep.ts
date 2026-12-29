/**
 * Downloading library entries to this server (docs/specs/nzb-library.md): only what is there can be
 * watched, so every place that offers a release offers this first.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { NZB_LIBRARY_KEY, type NzbEntry } from "./model";

/** The entry's copy is on this server: it can be watched. */
export const onServer = (e: Pick<NzbEntry, "offline">) => e.offline?.state === "done";

/** It is on its way, or waits for its turn. */
export const onItsWay = (e: Pick<NzbEntry, "offline">) =>
  e.offline?.state === "queued" || e.offline?.state === "downloading";

/** Queues the download, unless the entry is here or on its way. */
export async function keepOnServer(entry: Pick<NzbEntry, "id" | "offline">) {
  if (onServer(entry) || onItsWay(entry)) return;
  await unwrap(api.PUT("/api/v1/nzb-library/{id}/offline", { params: { path: { id: entry.id } } }));
}

/** Finds or saves an entry with `entryFor`, then downloads it to this server. */
export function useKeep<T>(entryFor: (from: T) => Promise<NzbEntry> | NzbEntry) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (from: T) => {
      const entry = await entryFor(from);
      await keepOnServer(entry);
      return entry;
    },
    // Also after a failure: the entry may be saved although its download was refused.
    onSettled: () => queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
  });
}
