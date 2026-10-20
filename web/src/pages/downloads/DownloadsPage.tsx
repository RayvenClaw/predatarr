import {
  keepPreviousData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useCallback, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, errorMessage, NO_BODY, unwrap } from "../../api/client";
import {
  keys,
  useInstances,
  type Instance,
  type QueueAction,
  type QueueEntry,
} from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  PageHeader,
  RequestId,
  Select,
  Skeleton,
  ui,
  type Tone,
} from "../../components/ui";
import { SearchBox } from "../../components/SearchBox";
import {
  formatBytes,
  formatCount,
  formatDateTime,
  formatDuration,
  formatRelative,
  label,
  QUEUE_ARR_BLOCK_LABEL,
  QUEUE_CLASS_LABEL,
  QUEUE_IMPROVE_LABEL,
  QUEUE_NOTE_LABEL,
  QUEUE_REASON_LABEL,
  QUEUE_RESULT_LABEL,
  QUEUE_STATE_LABEL,
} from "../../lib/format";
import { useMediaQuery } from "../../lib/hooks";
import s from "./Downloads.module.css";
import { readEvidence, type FileEvidence } from "./model";
import { QueueTable } from "./QueueTable";

const PAGE = 50;
const HISTORY = "approved,executing,done,failed,dismissed,expired";
/** The most proposals one request returns (the API's limit). */
const PROPOSED_CAP = 200;

const STATE_TONE: Record<string, Tone> = {
  proposed: "warn",
  approved: "info",
  executing: "info",
  done: "ok",
  failed: "danger",
  dismissed: "neutral",
  expired: "neutral",
};

function useInstanceFilter() {
  const [params, setParams] = useSearchParams();
  const n = Number(params.get("instance"));
  const instance = Number.isSafeInteger(n) && n > 0 ? n : null;
  const set = (id: number | null) =>
    setParams((p) => {
      const next = new URLSearchParams(p);
      if (id === null) next.delete("instance");
      else next.set("instance", String(id));
      return next;
    });
  return [instance, set] as const;
}

function fileLine(f: FileEvidence) {
  const parts = [f.quality, f.languages.join(" + ") || "no language label", formatBytes(f.size)];
  if (f.customFormatScore) parts.push(`score ${f.customFormatScore}`);
  return parts.filter(Boolean).join(" · ");
}

function whyNot(f: FileEvidence) {
  const code = f.skip ?? f.verdict?.blocks[0] ?? null;
  return code ? label(QUEUE_NOTE_LABEL, code) : "";
}

function Files({ files }: { files: FileEvidence[] }) {
  if (!files.length) return null;
  return (
    <ul className={s.files} aria-label="Files in the download">
      {files.map((f, i) => (
        <li key={`${f.name}-${i}`} className={`${s.file} ${f.selected ? s.selected : ""}`}>
          <span>
            <strong>{f.name}</strong>
            {f.items.length > 0 && <span className={s.muted}> → {f.items.join(", ")}</span>}
          </span>
          <span className={s.muted}>{fileLine(f)}</span>
          {f.selected && f.verdict ? (
            <span>
              Better: {f.verdict.improves.map((k) => label(QUEUE_IMPROVE_LABEL, k)).join(", ")}
              {f.verdict.inferred && " (language taken from the release name)"}
            </span>
          ) : (
            <span className={s.muted}>Not imported: {whyNot(f) || "no reason recorded"}</span>
          )}
        </li>
      ))}
    </ul>
  );
}

/** The instance a row belongs to, linked to its page. A deleted instance has no name. */
function InstanceName({ id, name }: { id: number; name: string }) {
  if (!name) return null;
  return (
    <span className={ui.hint}>
      <Link to={`/instances/${id}`}>{name}</Link>
    </span>
  );
}

function approvalText(a: QueueAction, inst: Instance | undefined) {
  if (a.action === "import") {
    return `${a.instance_name} imports the selected files. As with any upgrade it replaces the file the item has now, following its own recycle bin setting. predatarr checks once more right before it asks.`;
  }
  const st = inst?.settings;
  const parts = ["The download is removed from the queue."];
  if (st?.queue_remove_from_client !== false) {
    parts.push("It is also removed from the download client, with its data.");
  }
  if (st?.queue_blocklist !== false) parts.push("The release is blocklisted.");
  parts.push("Library files are not touched.");
  return parts.join(" ");
}

function ActionCard({ a, inst }: { a: QueueAction; inst: Instance | undefined }) {
  const qc = useQueryClient();
  const ev = readEvidence(a.detail);
  const decide = useMutation({
    mutationFn: (what: "approve" | "dismiss") =>
      unwrap(
        what === "approve"
          ? api.POST("/api/v1/queue/actions/{id}/approve", {
              params: { path: { id: a.id } },
              ...NO_BODY,
            })
          : api.POST("/api/v1/queue/actions/{id}/dismiss", {
              params: { path: { id: a.id } },
              ...NO_BODY,
            }),
      ),
    onSettled: () => void qc.invalidateQueries({ queryKey: keys.queue }),
  });
  const open = a.state === "proposed";
  // A decision in flight, or made but not yet refetched, leaves nothing else to decide:
  // a second one would only earn a 409 "Only a proposed action can be …".
  const decided = decide.isPending || decide.isSuccess;
  const busy = (what: "approve" | "dismiss") => decide.isPending && decide.variables === what;
  return (
    <li className={s.row}>
      <div className={s.head}>
        <Chip tone={STATE_TONE[a.state] ?? "neutral"}>{label(QUEUE_STATE_LABEL, a.state)}</Chip>
        <strong>{label(QUEUE_REASON_LABEL, a.reason)}</strong>
        <Chip tone="outline">{a.trigger === "manual" ? "Approved by you" : "Automatic"}</Chip>
        <InstanceName id={a.instance_id} name={a.instance_name} />
        <span className={s.when} title={formatDateTime(a.updated_at)}>
          {formatRelative(a.updated_at)}
        </span>
      </div>
      <div className={s.title}>{a.title}</div>
      {a.item_ids.length > 0 && (
        <div className={s.items}>
          {a.item_ids.map((id) => (
            <Link key={id} to={`/findings?item=${id}`}>
              Item {id}
            </Link>
          ))}
        </div>
      )}
      {a.action === "import" ? (
        <Files files={ev.files} />
      ) : (
        <>
          {ev.messages.length > 0 && (
            <ul className={s.messages} aria-label="What the *arr says">
              {ev.messages.map((m, i) => (
                <li key={i}>{m}</li>
              ))}
            </ul>
          )}
          {(a.reason === "unimportable" || a.reason === "not_upgrade") && (
            <Files files={ev.files} />
          )}
          {ev.waitedSecs != null && ev.waitedSecs > 0 && (
            <span className={s.muted}>
              {a.reason === "stalled" ? "No progress for" : "Waiting for"}{" "}
              {formatDuration(ev.waitedSecs)}
            </span>
          )}
        </>
      )}
      {a.error && <span className={s.muted}>Result: {label(QUEUE_RESULT_LABEL, a.error)}</span>}
      {open && (
        <div className={s.buttons}>
          <Confirm
            trigger={
              <Button variant="primary" busy={busy("approve")} disabled={decided}>
                Approve
              </Button>
            }
            title={a.action === "import" ? "Import this download?" : "Remove this download?"}
            description={approvalText(a, inst)}
            confirmLabel={a.action === "import" ? "Import" : "Remove"}
            onConfirm={() => decide.mutateAsync("approve")}
          />
          <Confirm
            trigger={
              <Button busy={busy("dismiss")} disabled={decided}>
                Dismiss
              </Button>
            }
            title="Dismiss this proposal?"
            description="The download stays as it is, and predatarr won't propose this download again. This can't be undone."
            confirmLabel="Dismiss"
            onConfirm={() => decide.mutateAsync("dismiss")}
          />
        </div>
      )}
      {decide.isError && <ErrorText error={decide.error} />}
    </li>
  );
}

/** Which queue entries the table shows: those needing attention, all, or one class. */
const SHOW = ["attention", "all", "import_wait", "stalled", "failed", "healthy"] as const;
type Show = (typeof SHOW)[number];
const SHOW_LABEL: Record<Show, string> = {
  attention: "Needs attention",
  all: "All downloads",
  import_wait: QUEUE_CLASS_LABEL.import_wait ?? "Waiting for import",
  stalled: QUEUE_CLASS_LABEL.stalled ?? "Stalled",
  failed: QUEUE_CLASS_LABEL.failed ?? "Failed",
  healthy: QUEUE_CLASS_LABEL.healthy ?? "Downloading",
};

function useQueueFilter() {
  const [params, setParams] = useSearchParams();
  const raw = params.get("show");
  const show: Show = SHOW.find((v) => v === raw) ?? "attention";
  const q = (params.get("q") ?? "").slice(0, 200);
  // One call for several keys: two setParams calls in a row would not see each other's change.
  const set = (change: { show?: string; q?: string }, replace = false) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        for (const [key, value] of Object.entries(change)) {
          if (!value || (key === "show" && value === "attention")) next.delete(key);
          else next.set(key, value);
        }
        return next;
      },
      { replace },
    );
  return { show, q, set };
}

const shows = (show: Show, e: QueueEntry) =>
  show === "all" || (show === "attention" ? e.class !== "healthy" : e.class === show);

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

/** Queue automation is off for every instance in view: say where to switch it on. */
function QueueOff({ insts, chosen }: { insts: Instance[]; chosen: boolean }) {
  const only = insts.length === 1 ? insts[0] : undefined;
  return (
    <Card>
      <EmptyState
        title={
          chosen && only ? `Queue automation is off for ${only.name}` : "Queue automation is off"
        }
      >
        {only ? (
          <>
            Turn it on in the{" "}
            <Link to={`/instances/${only.id}?tab=settings`}>settings of {only.name}</Link>, under
            Download queue.
          </>
        ) : (
          <>
            Turn it on per instance under <Link to="/instances">Instances</Link> → Settings →
            Download queue.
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
  const qc = useQueryClient();
  const [instance, setInstance] = useInstanceFilter();
  const filter = useQueueFilter();
  const narrow = useMediaQuery("(max-width: 639px)");
  const instances = useInstances();
  // The instance filter narrows everything on the page, whether automation is on included.
  const inScope = (instances.data ?? []).filter((i) => instance === null || i.id === instance);
  const anyOn = inScope.some(queueOn);
  // Paused and disabled instances answer 409; they are left out rather than failing the click.
  const scannable = inScope.filter((i) => queueOn(i) && i.enabled && !i.paused_reason);
  // One instance refusing must not hide that the others started, so each scan settles alone.
  const scan = useMutation({
    mutationFn: () =>
      Promise.all(
        scannable.map((inst) =>
          unwrap(
            api.POST("/api/v1/instances/{id}/queue/scan", {
              params: { path: { id: inst.id } },
              ...NO_BODY,
            }),
          ).then(
            (): ScanOutcome => ({ inst, ok: true }),
            (error: unknown): ScanOutcome => ({ inst, ok: false, error }),
          ),
        ),
      ),
    onSettled: () => void qc.invalidateQueries({ queryKey: keys.queue }),
  });
  const scanStarted = (scan.data ?? []).filter((r) => r.ok).map((r) => r.inst);
  const scanFailed = (scan.data ?? []).flatMap((r) => (r.ok ? [] : [r]));
  const byId = useMemo(
    () => new Map((instances.data ?? []).map((i) => [i.id, i] as const)),
    [instances.data],
  );
  const scope = instance !== null ? { instance } : {};

  const proposed = useQuery({
    queryKey: [...keys.queue, "proposed", scope],
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/queue/actions", {
          params: { query: { ...scope, state: "proposed", limit: PROPOSED_CAP } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
  const entries = useQuery({
    queryKey: [...keys.queue, "entries", scope],
    queryFn: () => unwrap(api.GET("/api/v1/queue/entries", { params: { query: scope } })),
    placeholderData: keepPreviousData,
  });
  const history = useInfiniteQuery({
    queryKey: [...keys.queue, "history", scope],
    queryFn: ({ pageParam }) =>
      unwrap(
        api.GET("/api/v1/queue/actions", {
          params: {
            query: {
              ...scope,
              state: HISTORY,
              limit: PAGE,
              ...(pageParam ? { before: pageParam } : {}),
            },
          },
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => (last.length === PAGE ? last[last.length - 1]?.id : undefined),
    placeholderData: keepPreviousData,
  });

  const past = history.data?.pages.flat() ?? [];
  // Longest waiting first; the search text is built once per load, not per keystroke.
  const indexed = useMemo(
    () =>
      [...(entries.data ?? [])]
        .sort((a, b) => a.first_seen_at - b.first_seen_at)
        .map((e) => ({ e, text: haystack(e) })),
    [entries.data],
  );
  const waiting = indexed.filter(({ e }) => e.class !== "healthy");
  const healthy = indexed.length - waiting.length;
  const needle = filter.q.trim().toLowerCase();
  const matching = useMemo(
    () =>
      indexed
        .filter(({ e, text }) => shows(filter.show, e) && (!needle || text.includes(needle)))
        .map(({ e }) => e),
    [indexed, filter.show, needle],
  );
  const [shown, setShown] = useState({ key: "", count: PAGE });
  // A new filter starts again at the first page.
  const filterKey = `${filter.show}\n${needle}\n${instance}`;
  const visible = shown.key === filterKey ? shown.count : PAGE;
  const showMore = useCallback(
    () => setShown({ key: filterKey, count: visible + PAGE }),
    [filterKey, visible],
  );
  const filtered = filter.show !== "attention" || needle !== "";
  // The table stays up while a filter is set, so the filter can be cleared again.
  const showQueue = waiting.length > 0 || (filtered && indexed.length > 0);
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
        description="Finished downloads the *arr would not import, and stale ones in its queue. Imports happen only when predatarr can verify the file is better than the current one."
      />
      <div className={s.toolbar} role="toolbar" aria-label="Filters">
        <label className={ui.inline}>
          <span>Instance</span>
          <Select
            value={instance ?? ""}
            onChange={(e) => setInstance(e.target.value ? Number(e.target.value) : null)}
          >
            <option value="">All instances</option>
            {instances.data?.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        </label>
        <Button
          busy={scan.isPending}
          disabled={scannable.length === 0}
          onClick={() => scan.mutate()}
        >
          Scan now
        </Button>
      </div>
      {scanStarted.length > 0 && (
        <span className={ui.hint} role="status">
          Scan started for {listNames(scanStarted)}. Results appear here in a moment.
        </span>
      )}
      {scanFailed.map(({ inst, error }) => (
        <Alert key={inst.id} tone="danger" icon="✕" role="alert">
          <strong>
            Could not scan <Link to={`/instances/${inst.id}`}>{inst.name}</Link>
          </strong>
          <span>{errorMessage(error)}</span>
          <RequestId error={error} />
        </Alert>
      ))}

      {instances.data && !anyOn && <QueueOff insts={inScope} chosen={instance !== null} />}

      {proposed.isPending && <Skeleton height="6rem" />}
      {proposed.isError && (
        <ErrorState error={proposed.error} onRetry={() => void proposed.refetch()} />
      )}
      {proposed.data && proposed.data.length > 0 && (
        <section className={s.section} aria-labelledby="dl-proposed">
          <h2 id="dl-proposed">Needs your decision</h2>
          <ol className={s.list} aria-label="Proposed actions">
            {proposed.data.map((a) => (
              <ActionCard key={a.id} a={a} inst={byId.get(a.instance_id)} />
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

      {entries.isError && (
        <ErrorState
          title="Could not load the queue"
          error={entries.error}
          onRetry={() => void entries.refetch()}
        />
      )}
      {showQueue && (
        <section className={s.section} aria-labelledby="dl-queue">
          <h2 id="dl-queue">In the queue</h2>
          <div className={s.toolbar} role="toolbar" aria-label="Queue filters">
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
          </div>
          <div className={s.queueMeta}>
            <span className={ui.hint} role="status">
              {matching.length === indexed.length
                ? `${formatCount(matching.length)} ${matching.length === 1 ? "download" : "downloads"}`
                : `${formatCount(matching.length)} of ${formatCount(indexed.length)} downloads match`}
              {matching.length > visible ? ` · ${formatCount(visible)} shown` : ""}
            </span>
            {filter.show === "attention" && healthy > 0 && (
              <span className={ui.hint}>
                {healthy} more downloading normally.{" "}
                <Button size="sm" variant="ghost" onClick={() => filter.set({ show: "all" })}>
                  Show all
                </Button>
              </span>
            )}
          </div>
          <Card className={s.qCardBox}>
            {matching.length === 0 ? (
              <EmptyState
                title="Nothing matches"
                action={
                  <Button onClick={() => filter.set({ q: "", show: "all" })}>
                    Show every download
                  </Button>
                }
              >
                {needle ? "Try another search." : "No download is in this state."}
              </EmptyState>
            ) : (
              <QueueTable
                entries={matching.slice(0, visible)}
                narrow={narrow}
                hasMore={matching.length > visible}
                onLoadMore={showMore}
              />
            )}
          </Card>
        </section>
      )}

      {history.isError && !history.isFetchNextPageError && (
        <ErrorState
          title="Could not load the history"
          error={history.error}
          onRetry={() => void history.refetch()}
        />
      )}

      {past.length > 0 && (
        <section className={s.section} aria-labelledby="dl-history">
          <h2 id="dl-history">History</h2>
          <ol className={s.list} aria-label="Past actions">
            {past.map((a) => (
              <ActionCard key={a.id} a={a} inst={byId.get(a.instance_id)} />
            ))}
          </ol>
          {history.hasNextPage && (
            <div className={s.more}>
              <Button
                busy={history.isFetchingNextPage}
                onClick={() => void history.fetchNextPage()}
              >
                Load more
              </Button>
            </div>
          )}
          {history.isFetchNextPageError && <ErrorText error={history.error} />}
        </section>
      )}

      {anyOn && nothing && (
        <Card>
          <EmptyState title="Nothing to do">
            {healthy > 0 &&
              `${healthy} ${healthy === 1 ? "download is" : "downloads are"} in the queue, all downloading normally. `}
            predatarr checks each queue every hunt cycle. Proposals and the actions it takes appear
            here.
          </EmptyState>
        </Card>
      )}
    </>
  );
}
