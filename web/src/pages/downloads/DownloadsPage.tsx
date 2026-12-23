import { keepPreviousData, useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { LoadMore } from "../../components/LoadMore";
import { InstanceSelect } from "../../components/InstanceSelect";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, errorMessage, unwrap } from "../../api/client";
import { keys, useInstances, type Instance, type QueueEntry } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  EmptyState,
  NoMatches,
  ErrorState,
  PageHeader,
  RequestId,
  Select,
  Skeleton,
  Skeletons,
  ui,
  buttonClass,
} from "../../components/ui";
import { SearchBox } from "../../components/SearchBox";
import { deepList, useLiveStatus } from "../../lib/events";
import {
  formatCount,
  label,
  QUEUE_ARR_BLOCK_LABEL,
  QUEUE_CLASS_LABEL,
  QUEUE_NOTE_LABEL,
} from "../../lib/format";
import { PHONE, useMediaQuery } from "../../lib/hooks";
import s from "./Downloads.module.css";
import { ActionCard, type Decision } from "./ActionCard";
import { BulkBar, BulkResult, KindPicker, useBulkDecision } from "./BulkBar";
import { QueueTable } from "./QueueTable";
import { Summary } from "./Summary";
import { EpisodeOffsets } from "./EpisodeOffsets";
import { HELP } from "../../app/help";

const PAGE = 50;
const HISTORY = "approved,executing,done,failed,dismissed,expired";
/** The most proposals one request returns (the API's limit). */
const PROPOSED_CAP = 200;
/** Without live updates (queue.updated) the page refreshes this often. */
const POLL_MS = 60_000;

function useInstanceFilter() {
  const [params, setParams] = useSearchParams();
  const n = Number(params.get("instance"));
  const instance = Number.isSafeInteger(n) && n > 0 ? n : null;
  const set = useCallback(
    (id: number | null, replace = false) =>
      setParams(
        (p) => {
          const next = new URLSearchParams(p);
          if (id === null) next.delete("instance");
          else next.set("instance", String(id));
          return next;
        },
        { replace },
      ),
    [setParams],
  );
  return [instance, set] as const;
}

/** Which queue entries the table shows: those needing attention, all, or one class. */
const SHOW = [
  "attention",
  "all",
  "import_wait",
  "stalled",
  "no_progress",
  "failed",
  "healthy",
  "left",
] as const;
type Show = (typeof SHOW)[number];
const SHOW_LABEL: Record<Show, string> = {
  attention: "Needs attention",
  all: "All downloads",
  import_wait: QUEUE_CLASS_LABEL.import_wait ?? "Waiting for import",
  stalled: QUEUE_CLASS_LABEL.stalled ?? "Stalled",
  no_progress: "No progress",
  failed: QUEUE_CLASS_LABEL.failed ?? "Failed",
  healthy: QUEUE_CLASS_LABEL.healthy ?? "Downloading",
  left: "Left alone",
};

/** How the queue table is ordered. The default shows what has waited longest first. */
const SORT = ["waiting", "progress", "left", "title"] as const;
type Sort = (typeof SORT)[number];
const SORT_LABEL: Record<Sort, string> = {
  waiting: "Waiting longest",
  progress: "Least recent progress",
  left: "Most left to download",
  title: "Title",
};

const SORTERS: Record<Sort, (a: QueueEntry, b: QueueEntry) => number> = {
  waiting: (a, b) => a.first_seen_at - b.first_seen_at,
  progress: (a, b) => a.last_progress_at - b.last_progress_at,
  left: (a, b) => (b.bytes_left ?? -1) - (a.bytes_left ?? -1),
  title: (a, b) => a.title.localeCompare(b.title),
};

function useQueueFilter() {
  const [params, setParams] = useSearchParams();
  const raw = params.get("show");
  const show: Show = SHOW.find((v) => v === raw) ?? "attention";
  const q = (params.get("q") ?? "").slice(0, 200);
  const sort: Sort = SORT.find((v) => v === params.get("sort")) ?? "waiting";
  // One call for several keys: two setParams calls in a row would not see each other's change.
  const set = (change: { show?: string; q?: string; sort?: string }, replace = false) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        for (const [key, value] of Object.entries(change)) {
          if (
            !value ||
            (key === "show" && value === "attention") ||
            (key === "sort" && value === "waiting")
          )
            next.delete(key);
          else next.set(key, value);
        }
        return next;
      },
      { replace },
    );
  return { show, q, sort, set };
}

/** A download you chose to leave alone is not something that needs attention. */
const shows = (show: Show, e: QueueEntry) =>
  show === "all" ||
  (show === "attention"
    ? (e.class !== "healthy" || e.no_progress) && !e.left
    : show === "left"
      ? e.left
      : show === "no_progress"
        ? e.no_progress
        : e.class === show);

/** Everything a search can match on one entry, lower-cased once. */
const haystack = (e: QueueEntry) =>
  [
    e.title,
    e.instance_name,
    e.status,
    label(QUEUE_CLASS_LABEL, e.class),
    e.arr_block ? label(QUEUE_ARR_BLOCK_LABEL, e.arr_block) : "",
    e.arr_message ?? "",
    e.note ? label(QUEUE_NOTE_LABEL, e.note) : "",
  ]
    .join("\n")
    .toLowerCase();

const queueOn = (i: Instance) => i.settings.queue_mode !== "off";

/** The download manager is off for every instance in view: say where to switch it on. */
function QueueOff({ insts, chosen }: { insts: Instance[]; chosen: boolean }) {
  const only = insts.length === 1 ? insts[0] : undefined;
  return (
    <Card>
      <EmptyState
        title={
          chosen && only
            ? `The download manager is off for ${only.name}`
            : "The download manager is off"
        }
      >
        {only ? (
          <>
            Turn it on in the{" "}
            <Link to={`/instances/${only.id}?tab=settings`}>settings of {only.name}</Link>, under
            Download manager.
          </>
        ) : (
          <>
            Turn it on per instance under <Link to="/instances">Instances</Link> → Settings →
            Download manager.
          </>
        )}{" "}
        Start with “Propose”: nothing happens until you approve it here.
      </EmptyState>
    </Card>
  );
}

type ScanOutcome = { inst: Instance; ok: true } | { inst: Instance; ok: false; error: unknown };

const nameList = new Intl.ListFormat("en", { type: "conjunction" });
const listNames = (insts: Instance[]) => nameList.format(insts.map((i) => i.name));

export function DownloadsPage() {
  const [instance, setInstance] = useInstanceFilter();
  const filter = useQueueFilter();
  // Cards wherever the table's columns do not fit beside the sidebar, on a phone or not.
  const narrow = useMediaQuery(`(max-width: 1279px), ${PHONE}`);
  const instances = useInstances();
  // An instance that no longer exists (Back, a bookmark) answers empty lists under "The
  // download manager is off", while the select cannot show it. As on History, only a list fetched since
  // the page opened tells: a cached one may predate a new instance.
  const [opened] = useState(Date.now);
  const unlisted =
    instance !== null &&
    instances.isSuccess &&
    !instances.isFetching &&
    !instances.data.some((i) => i.id === instance);
  const unknown = unlisted && instances.dataUpdatedAt >= opened;
  const recheck = unlisted && instances.dataUpdatedAt < opened;
  const { refetch: refetchInstances } = instances;
  useEffect(() => {
    if (recheck) void refetchInstances();
  }, [recheck, refetchInstances]);
  useEffect(() => {
    // In place of the address it corrects: a new entry would send Back straight here again.
    if (unknown) setInstance(null, true);
  }, [unknown, setInstance]);
  // The instance filter narrows everything on the page, whether automation is on included.
  const inScope = (instances.data ?? []).filter((i) => instance === null || i.id === instance);
  const queueInsts = inScope.filter(queueOn);
  const anyOn = queueInsts.length > 0;
  // Paused and disabled instances answer 409; they are left out rather than failing the click.
  const scannable = queueInsts.filter((i) => i.enabled && !i.paused_reason);
  // One instance refusing must not hide that the others started, so each scan settles alone.
  // The server answers before it scans; the queue.updated it sends once the scan is done (or
  // the polling without live updates) brings the results, so nothing is refetched here.
  const scan = useMutation({
    mutationFn: ({ insts }: { insts: Instance[]; scope: number | null }) =>
      Promise.all(
        insts.map((inst) =>
          unwrap(
            api.POST("/api/v1/instances/{id}/queue/scan", {
              params: { path: { id: inst.id } },
            }),
          ).then(
            (): ScanOutcome => ({ inst, ok: true }),
            (error: unknown): ScanOutcome => ({ inst, ok: false, error }),
          ),
        ),
      ),
  });
  // A scan's notices belong to the instance filter it ran under; another filter starts without
  // them, also one reached with Back.
  const scanned = scan.variables?.scope === instance ? (scan.data ?? []) : [];
  const scanStarted = scanned.filter((r) => r.ok).map((r) => r.inst);
  const scanFailed = scanned.flatMap((r) => (r.ok ? [] : [r]));
  const chooseInstance = (id: number | null) => {
    scan.reset();
    bulk.reset();
    setPicked(new Set());
    setDecision(null);
    setInstance(id);
  };
  const [decision, setDecision] = useState<Decision | null>(null);
  const proposalsHeading = useRef<HTMLHeadingElement>(null);
  /** The decided proposal whose card is about to leave, taking focus with it. */
  const refocus = useRef<number | null>(null);
  const onDecided = (d: Decision) => {
    setDecision(d);
    if (!d.error) refocus.current = d.id;
  };
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const bulk = useBulkDecision((done) =>
    setPicked((p) => new Set([...p].filter((id) => !done.includes(id)))),
  );
  const byId = useMemo(
    () => new Map((instances.data ?? []).map((i) => [i.id, i] as const)),
    [instances.data],
  );
  const scope = instance !== null ? { instance } : {};
  // Read while rendering, so a dropped stream starts the polling at once.
  const poll = useLiveStatus() === "open" ? false : POLL_MS;

  const proposed = useQuery({
    queryKey: [...keys.queue, "proposed", scope],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/queue/actions", {
          params: { query: { ...scope, state: "proposed", limit: PROPOSED_CAP } },
          signal,
        }),
      ),
    placeholderData: keepPreviousData,
    refetchInterval: poll,
  });
  const entries = useQuery({
    queryKey: [...keys.queue, "entries", scope],
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/queue/entries", { params: { query: scope }, signal })),
    placeholderData: keepPreviousData,
    refetchInterval: poll,
  });
  const history = useInfiniteQuery({
    queryKey: [...keys.queue, "history", scope],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/queue/actions", {
          params: {
            query: {
              ...scope,
              state: HISTORY,
              limit: PAGE,
              ...(pageParam ? { before: pageParam.id, before_at: pageParam.at } : {}),
            },
          },
          signal,
        }),
      ),
    initialPageParam: null as { id: number; at: number } | null,
    // The last action as this page showed it: one that changes before "Load more" (a scan ran it)
    // would otherwise move to the top and the next page would repeat this one.
    getNextPageParam: (last) => {
      const end = last.length === PAGE ? last[last.length - 1] : undefined;
      return end ? { id: end.id, at: end.updated_at } : undefined;
    },
    placeholderData: keepPreviousData,
    refetchInterval: (q) => (deepList(q) ? false : poll),
  });

  // The card leaves with the button that opened its dialog: focus goes to the proposals'
  // heading, or to the page once none is left, rather than to <body>. The dialog, closed before
  // the card left or with it, takes none back: its opener is disabled or gone.
  useEffect(() => {
    const id = refocus.current;
    if (id === null || proposed.data?.some((a) => a.id === id)) return;
    refocus.current = null;
    (proposalsHeading.current ?? document.getElementById("main"))?.focus();
  }, [decision, proposed.data]);
  // Only proposals still listed count: one decided elsewhere is off the screen and out of it.
  const open = proposed.data ?? [];
  const chosen = open.filter((a) => picked.has(a.id)).map((a) => a.id);
  const toggleOne = (id: number, on: boolean) => {
    bulk.reset();
    setPicked((p) => {
      const next = new Set(p);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  };
  const decideChosen = (what: "approve" | "dismiss") => {
    setDecision(null);
    return bulk.mutateAsync({ what, ids: chosen });
  };
  const decisionText =
    decision && !decision.error
      ? decision.what === "approve"
        ? `Approved “${decision.title}”; it runs in a moment, and Past actions below show how it went.`
        : `Dismissed “${decision.title}”.`
      : "";
  // A failure shows on its card; this is for a proposal the reload after it took off the list.
  const decisionFailed = decision?.error !== undefined ? decision : null;

  const past = history.data?.pages.flat() ?? [];
  // Ordered as chosen (longest waiting by default); the search text is built once per load,
  // not per keystroke.
  const indexed = useMemo(
    () =>
      [...(entries.data ?? [])].sort(SORTERS[filter.sort]).map((e) => ({ e, text: haystack(e) })),
    [entries.data, filter.sort],
  );
  const waiting = indexed.filter(({ e }) => (e.class !== "healthy" || e.no_progress) && !e.left);
  const healthy = indexed.filter(
    ({ e }) => e.class === "healthy" && !e.no_progress && !e.left,
  ).length;
  const left = indexed.filter(({ e }) => e.left).length;
  const needle = filter.q.trim().toLowerCase();
  const matching = useMemo(
    () =>
      indexed
        .filter(({ e, text }) => shows(filter.show, e) && (!needle || text.includes(needle)))
        .map(({ e }) => e),
    [indexed, filter.show, needle],
  );
  const filtered = filter.show !== "attention" || needle !== "";
  // The table stays up while a filter is set, so the filter can be cleared again, and while a
  // download is left alone, so it can be counted again.
  const showQueue = waiting.length > 0 || left > 0 || (filtered && indexed.length > 0);
  // Healthy downloads need nothing from the user, so they do not count as something to show.
  // A list that failed or is still loading is not known to be empty.
  const nothing =
    proposed.data?.length === 0 &&
    !!history.data &&
    past.length === 0 &&
    !!entries.data &&
    waiting.length === 0;

  return (
    <>
      <PageHeader
        title="Downloads"
        help={HELP.downloads}
        actions={
          <Link className={buttonClass()} to="/downloads/claims">
            Quality claims
          </Link>
        }
        description="Finished downloads the *arr would not import, and stale ones in its queue. Imports happen only when predatarr can verify the file is better than the current one, or when you approve one."
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <label className={ui.inline}>
          <span>Instance</span>
          <InstanceSelect value={instance} onChange={chooseInstance} />
        </label>
        <Button
          busy={scan.isPending}
          disabled={scannable.length === 0}
          onClick={() => scan.mutate({ insts: scannable, scope: instance })}
        >
          Scan now
        </Button>
        {anyOn && scannable.length === 0 && (
          <span className={ui.hint}>
            Nothing to scan:{" "}
            {queueInsts.length === 1
              ? `${queueInsts[0]?.name} is`
              : "every instance with the download manager on is"}{" "}
            paused or disabled.
          </span>
        )}
        {/* In place before any scan: a status inserted with its text is often not announced. */}
        <span className={ui.hint} role="status">
          {scanStarted.length > 0 &&
            `Scan started for ${listNames(scanStarted)}. Results appear here in a moment.`}
        </span>
      </div>
      {scanFailed.map(({ inst, error }) => (
        <Alert key={inst.id} tone="danger" icon="✕" role="alert">
          <strong>
            Could not scan <Link to={`/instances/${inst.id}`}>{inst.name}</Link>
          </strong>
          <span>{errorMessage(error)}</span>
          <RequestId error={error} />
        </Alert>
      ))}

      {anyOn && entries.data && proposed.data && (
        <Summary
          proposals={proposed.data.length}
          moreProposals={proposed.data.length >= PROPOSED_CAP}
          entries={entries.data}
          updatedAt={entries.dataUpdatedAt}
          live={poll === false}
        />
      )}

      {instances.data && !anyOn && <QueueOff insts={inScope} chosen={instance !== null} />}

      {/* In place before any decision, so it is announced; empty, it takes no room. */}
      <span role="status" className={decisionText ? ui.hint : "visually-hidden"}>
        {decisionText}
      </span>
      {decisionFailed && (
        <Alert tone="danger" icon="✕" role="alert">
          <strong>
            Could not {decisionFailed.what} “{decisionFailed.title}”
          </strong>
          <span>{errorMessage(decisionFailed.error)}</span>
          <RequestId error={decisionFailed.error} />
        </Alert>
      )}

      {/* Out here: a bulk decision often empties the list, and its answer must outlive it. */}
      <BulkResult outcome={bulk.data} />

      {proposed.isPending && (
        <Skeletons label="Loading downloads…">
          <Skeleton height="6rem" />
        </Skeletons>
      )}
      {/* A failed refresh (the polls run while the server may well be away) keeps what is
          shown; only a first load that failed has nothing to show. Likewise below. */}
      {proposed.isError && !proposed.data && (
        <ErrorState
          title="Could not load the proposals"
          error={proposed.error}
          onRetry={() => void proposed.refetch()}
        />
      )}
      {proposed.data && proposed.data.length > 0 && (
        <section className={s.section} aria-labelledby="dl-proposed">
          <h2 id="dl-proposed" ref={proposalsHeading} tabIndex={-1}>
            To review
          </h2>
          {open.length > 1 && (
            <KindPicker
              actions={open}
              disabled={bulk.isPending}
              onPick={(ids) => {
                bulk.reset();
                setPicked(new Set(ids));
              }}
            />
          )}
          {chosen.length > 0 && (
            <BulkBar
              count={chosen.length}
              total={open.length}
              pending={bulk.isPending ? (bulk.variables?.what ?? null) : null}
              onDecide={decideChosen}
              onAll={() => setPicked(new Set(open.map((a) => a.id)))}
              onClear={() => {
                bulk.reset();
                setPicked(new Set());
              }}
            />
          )}
          <ol className={ui.rows} aria-label="Proposed actions">
            {open.map((a) => (
              <ActionCard
                key={a.id}
                a={a}
                inst={byId.get(a.instance_id)}
                onDecided={onDecided}
                selected={picked.has(a.id)}
                onSelect={open.length > 1 ? (on) => toggleOne(a.id, on) : undefined}
              />
            ))}
          </ol>
          {proposed.data.length >= PROPOSED_CAP && (
            <span className={ui.hint}>
              Showing the newest {PROPOSED_CAP} proposals; any older ones appear as you decide on
              these.
            </span>
          )}
        </section>
      )}

      {entries.isError && !entries.data && (
        <ErrorState
          title="Could not load the queue"
          error={entries.error}
          onRetry={() => void entries.refetch()}
        />
      )}
      {showQueue && (
        <section className={s.section} aria-labelledby="dl-queue">
          <h2 id="dl-queue">In the queue</h2>
          <div className={ui.toolbar} role="toolbar" aria-label="Queue filters">
            <SearchBox
              id="queue-search"
              label="Search downloads"
              placeholder="Search downloads…"
              value={filter.q}
              onChange={(q) => filter.set({ q }, true)}
            />
            <label className={ui.inline}>
              <span>Show</span>
              <Select value={filter.show} onChange={(e) => filter.set({ show: e.target.value })}>
                {SHOW.map((v) => (
                  <option key={v} value={v}>
                    {SHOW_LABEL[v]}
                  </option>
                ))}
              </Select>
            </label>
            <label className={ui.inline}>
              <span>Sort</span>
              <Select value={filter.sort} onChange={(e) => filter.set({ sort: e.target.value })}>
                {SORT.map((v) => (
                  <option key={v} value={v}>
                    {SORT_LABEL[v]}
                  </option>
                ))}
              </Select>
            </label>
          </div>
          <div className={s.queueMeta}>
            <span className={ui.hint} role="status">
              {matching.length === indexed.length
                ? `${formatCount(matching.length)} ${matching.length === 1 ? "download" : "downloads"}`
                : `${formatCount(matching.length)} of ${formatCount(indexed.length)} downloads match`}
            </span>
            {filter.show === "attention" && healthy + left > 0 && (
              <span className={ui.hint}>
                {[
                  healthy > 0 ? `${formatCount(healthy)} more downloading normally` : "",
                  left > 0 ? `${formatCount(left)} left alone` : "",
                ]
                  .filter(Boolean)
                  .join(", ")}
                .{" "}
                <Button size="sm" variant="ghost" onClick={() => filter.set({ show: "all" })}>
                  Show all
                </Button>
              </span>
            )}
          </div>
          <Card className={s.qCardBox}>
            {matching.length === 0 ? (
              <NoMatches onClear={() => filter.set({ q: "", show: "all" })}>
                {needle ? "Try another search." : "No download is in this state."}
              </NoMatches>
            ) : (
              <QueueTable entries={matching} narrow={narrow} />
            )}
          </Card>
        </section>
      )}
      {/* Without the queue section its "Show all" is gone too: say so, and offer the list. */}
      {!showQueue && healthy > 0 && (
        <span className={ui.hint}>
          {healthy === 1
            ? "1 download in the queue is downloading normally."
            : `${formatCount(healthy)} downloads in the queue are all downloading normally.`}{" "}
          <Button size="sm" variant="ghost" onClick={() => filter.set({ show: "all" })}>
            Show them
          </Button>
        </span>
      )}

      {/* A failed "Load more" shows by its button. */}
      {history.isError && !history.data && (
        <ErrorState
          title="Could not load past actions"
          error={history.error}
          onRetry={() => void history.refetch()}
        />
      )}

      <EpisodeOffsets instance={instance} />

      {past.length > 0 && (
        <section className={s.section} aria-labelledby="dl-past">
          <h2 id="dl-past">Past actions</h2>
          <ol className={ui.rows} aria-label="Past actions">
            {past.map((a) => (
              <ActionCard key={a.id} a={a} inst={byId.get(a.instance_id)} />
            ))}
          </ol>
          <LoadMore query={history} />
        </section>
      )}

      {anyOn && nothing && (
        <Card>
          <EmptyState title="Nothing to do">
            predatarr checks each queue every hunt cycle. Proposals and the actions it takes appear
            here.
          </EmptyState>
        </Card>
      )}
    </>
  );
}
