/**
 * One manual search from start to stop (docs/specs/indexer-proxy.md §8.7): `POST /search` starts it,
 * its status is polled while it runs, and the page of releases for the current view is read from the
 * server (and read again while the search runs, so rows appear as the indexers' pages arrive).
 * The server drops a search after a while or when it restarts: a 404 runs the saved request once
 * more, quietly, instead of showing an error.
 */
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { api, ApiError, unwrap } from "../../api/client";
import { releaseQuery, type SearchIn, type SearchResults, type View } from "./searchModel";

export const POLL_MS = 700;

const isGone = (e: unknown) => e instanceof ApiError && e.status === 404;

export function useSearch({
  initialId,
  initialRequest,
  view,
  ready,
  fit,
  onFresh,
}: {
  initialId: string | null;
  initialRequest: SearchIn | null;
  view: View;
  /** What `fit` needs has loaded (or failed to): until then a forgotten search waits. */
  ready: boolean;
  /** A saved request as it can run now, or null when nothing of it is left to ask. */
  fit: (body: SearchIn) => SearchIn | null;
  /** A search the user started (not a silent re-run) is under way: reset what belonged to the last. */
  onFresh: () => void;
}) {
  const qc = useQueryClient();
  const [id, setId] = useState<string | null>(initialId);
  const [request, setRequest] = useState<SearchIn | null>(initialRequest);
  const current = useRef<string | null>(initialId);
  const rerunsLeft = useRef(1);

  const start = useMutation({
    mutationFn: ({ body }: { body: SearchIn; fresh: boolean }) =>
      unwrap(api.POST("/api/v1/search", { body })),
    onSuccess: (started, { body, fresh }) => {
      const previous = current.current;
      // Free the server's copy of the search that this one replaces.
      if (previous && previous !== started.id) {
        void api.DELETE("/api/v1/search/{id}", { params: { path: { id: previous } } });
      }
      current.current = started.id;
      setRequest(body);
      setId(started.id);
      if (fresh) onFresh();
    },
    // A quiet run that failed leaves nothing to wait for; the request stays for the next visit.
    onError: (_, { fresh }) => {
      if (fresh) return;
      current.current = null;
      setId(null);
    },
  });
  const { mutate: startMutate } = start;

  const status = useQuery({
    queryKey: ["manual-search", id, "status"],
    enabled: id !== null,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/search/{id}", { params: { path: { id: id as string } }, signal })),
    refetchInterval: (q) => (q.state.data && q.state.data.state !== "running" ? false : POLL_MS),
  });
  const running = id !== null && (status.data === undefined || status.data.state === "running");

  const params = releaseQuery(view);
  const results = useQuery({
    queryKey: ["manual-search", id, "releases", params],
    enabled: id !== null,
    queryFn: async ({ signal }): Promise<SearchResults> =>
      unwrap(
        api.POST("/api/v1/search/{id}/releases", {
          params: { path: { id: id as string } },
          body: params,
          signal,
        }),
      ),
    // The rows of the last view stay until the new ones come, but never those of another search.
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === id ? keepPreviousData(previous) : undefined,
  });

  // The status poll says when rows came: reading them on every tick would filter and sort all of
  // them again while a slow indexer keeps the search running with nothing new.
  const lastSeen = useRef<{ id: string | null; state?: string; total?: number }>({ id: null });
  const total = status.data?.total;
  const state = status.data?.state;
  useEffect(() => {
    const seen = lastSeen.current;
    const grew = seen.total !== undefined && seen.total !== total;
    const finished = state === "done" && seen.state !== "done";
    if (seen.id === id && (grew || finished))
      void qc.invalidateQueries({ queryKey: ["manual-search", id, "releases"] });
    lastSeen.current = { id, state, total };
  }, [total, state, id, qc]);

  useEffect(() => {
    if (status.isSuccess) rerunsLeft.current = 1;
  }, [status.isSuccess, status.dataUpdatedAt]);

  // The server forgot the search: run the saved request again, once, without a word.
  const gone = id !== null && (isGone(status.error) || isGone(results.error));
  const refit = useEffectEvent((body: SearchIn) => fit(body));
  useEffect(() => {
    if (!gone || !ready) return;
    const body = request && refit(request);
    if (body && rerunsLeft.current > 0) {
      rerunsLeft.current -= 1;
      startMutate({ body, fresh: false });
    } else {
      current.current = null;
      setId(null);
    }
  }, [gone, id, request, ready, startMutate]);

  // Stop ends the collecting and keeps what came: the table stays, the status says "cancelled".
  const stop = useMutation({
    mutationFn: () =>
      id === null
        ? Promise.resolve(undefined)
        : unwrap(api.POST("/api/v1/search/{id}/stop", { params: { path: { id } } })),
    onSuccess: (stopped) => {
      if (id === null || !stopped) return;
      qc.setQueryData(["manual-search", id, "status"], stopped);
      void qc.invalidateQueries({ queryKey: ["manual-search", id, "releases"] });
    },
  });

  return {
    id,
    /** The last search that was started successfully. */
    request,
    status: status.data,
    results: results.data,
    /** No answer for the releases yet (the first read of this search). */
    loading: id !== null && results.data === undefined && !results.isError,
    /** The rows shown belong to an earlier view while the new one is read. */
    refreshing: results.isFetching && results.isPlaceholderData,
    error: isGone(results.error) ? null : results.error,
    running,
    start: (body: SearchIn, fresh = true) => startMutate({ body, fresh }),
    starting: start.isPending,
    startError: start.error,
    stop: () => stop.mutate(),
    stopping: stop.isPending,
    stopError: stop.error,
  };
}
