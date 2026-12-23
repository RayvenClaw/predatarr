/**
 * "Find a replacement" for a saved NZB whose articles are gone (spec nzb-library.md, Replacing an
 * entry): a manual search for the entry's film or episode, its releases to pick from, and the swap
 * of the NZB. The entry keeps its name, folder, poster, place and watched mark.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { api, unwrap } from "../../api/client";
import { Button, ErrorText, Loading, Modal, RelTime, ui } from "../../components/ui";
import { formatBytes, NO_VALUE } from "../../lib/format";
import { NZB_LIBRARY_KEY, type NzbEntry } from "./model";
import s from "./NzbLibrary.module.css";

/** Candidates "Take the best" tries before it gives up. */
export const BEST_TRIES = 3;

export function ReplaceDialog({ entry, onClose }: { entry: NzbEntry; onClose: () => void }) {
  const queryClient = useQueryClient();
  const path = { params: { path: { id: entry.id } } };
  const begin = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/nzb-library/{id}/replacement-search", path)),
  });
  // Once per dialog, also when React runs the effect twice: each search counts at the indexers.
  const started = useRef(false);
  const start = begin.mutate;
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    start();
  }, [start]);
  const search = begin.data?.id ?? null;
  const status = useQuery({
    queryKey: ["replacement-search", search],
    queryFn: () =>
      unwrap(api.GET("/api/v1/search/{id}", { params: { path: { id: search ?? "" } } })),
    enabled: search !== null,
    refetchInterval: (q) => (q.state.data?.state === "running" ? 1_000 : false),
  });
  const done = status.data !== undefined && status.data.state !== "running";
  const found = useQuery({
    queryKey: ["replacements", entry.id, search],
    queryFn: () =>
      unwrap(
        api.POST("/api/v1/nzb-library/{id}/replacements", {
          ...path,
          body: { search: search ?? "" },
        }),
      ),
    enabled: done,
  });
  const [note, setNote] = useState<string | null>(null);
  const replace = useMutation({
    mutationFn: async (rows: number[]) => {
      let last: unknown = null;
      for (const row of rows) {
        try {
          return await unwrap(
            api.POST("/api/v1/nzb-library/{id}/replace", {
              ...path,
              body: { search: search ?? "", row },
            }),
          );
        } catch (e) {
          last = e;
        }
      }
      throw last ?? new Error("Nothing to try.");
    },
    onSuccess: (next) => {
      queryClient.setQueryData<NzbEntry[]>(NZB_LIBRARY_KEY, (old) =>
        old?.map((e) => (e.id === next.id ? next : e)),
      );
      setNote("Replaced. The entry plays from the new NZB.");
    },
  });
  const list = found.data ?? [];
  const busy = replace.isPending;
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Find a replacement"
      description={entry.name}
      busy={busy}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Close
          </Button>
          {list.length > 0 && !note && (
            <Button
              variant="primary"
              busy={busy}
              onClick={() => replace.mutate(list.slice(0, BEST_TRIES).map((c) => c.row))}
            >
              Take the best
            </Button>
          )}
        </>
      }
    >
      <p className={ui.hint}>
        Your indexers are searched for this film or episode. A release you pick is checked against
        your providers first; the entry keeps its name, folder, poster, place and watched mark.
      </p>
      {begin.error && <ErrorText error={begin.error} />}
      {status.error && <ErrorText error={status.error} />}
      {found.error && <ErrorText error={found.error} />}
      {(begin.isPending || (search && !done)) && <Loading label="Searching your indexers…" />}
      {found.isSuccess && list.length === 0 && <p>No other release of it was found.</p>}
      {note ? (
        <p role="status">{note}</p>
      ) : (
        list.length > 0 && (
          <ul className={s.replacements} aria-label="Releases found">
            {list.map((c) => (
              <li key={c.row}>
                <span className={s.release}>{c.title}</span>
                <span className={s.meta}>
                  {c.indexer} · {formatBytes(c.size)} ·{" "}
                  <RelTime at={c.published} empty={NO_VALUE} />
                </span>
                <Button
                  size="sm"
                  disabled={busy}
                  onClick={() => replace.mutate([c.row])}
                  aria-label={`Use this: ${c.title}`}
                >
                  Use this
                </Button>
              </li>
            ))}
          </ul>
        )
      )}
      {replace.error && <ErrorText error={replace.error} />}
    </Modal>
  );
}
