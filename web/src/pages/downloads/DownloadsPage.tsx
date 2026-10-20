import {
  keepPreviousData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useMemo } from "react";
import { Link, useSearchParams } from "react-router";
import { api, NO_BODY, unwrap } from "../../api/client";
import {
  keys,
  useInstances,
  type Instance,
  type QueueAction,
  type QueueEntry,
} from "../../api/queries";
import {
  Button,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  PageHeader,
  Select,
  Skeleton,
  ui,
  type Tone,
} from "../../components/ui";
import {
  formatBytes,
  formatDateTime,
  formatDuration,
  formatRelative,
  label,
  QUEUE_CLASS_LABEL,
  QUEUE_IMPROVE_LABEL,
  QUEUE_NOTE_LABEL,
  QUEUE_REASON_LABEL,
  QUEUE_RESULT_LABEL,
  QUEUE_STATE_LABEL,
} from "../../lib/format";
import s from "./Downloads.module.css";
import { readEvidence, type FileEvidence } from "./model";

const PAGE = 50;
const HISTORY = "approved,executing,done,failed,dismissed,expired";

const STATE_TONE: Record<string, Tone> = {
  proposed: "warn",
  approved: "info",
  executing: "info",
  done: "ok",
  failed: "danger",
  dismissed: "neutral",
  expired: "neutral",
};

const CLASS_TONE: Record<string, Tone> = {
  healthy: "neutral",
  failed: "danger",
  stalled: "warn",
  import_wait: "info",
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
  return (
    <li className={s.row}>
      <div className={s.head}>
        <Chip tone={STATE_TONE[a.state] ?? "neutral"}>{label(QUEUE_STATE_LABEL, a.state)}</Chip>
        <strong>{label(QUEUE_REASON_LABEL, a.reason)}</strong>
        <Chip tone="outline">{a.trigger === "manual" ? "Approved by you" : "Automatic"}</Chip>
        <span className={ui.hint}>{a.instance_name}</span>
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
          {a.reason === "unimportable" && <Files files={ev.files} />}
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
            trigger={<Button variant="primary">Approve</Button>}
            title={a.action === "import" ? "Import this download?" : "Remove this download?"}
            description={approvalText(a, inst)}
            confirmLabel={a.action === "import" ? "Import" : "Remove"}
            onConfirm={() => decide.mutateAsync("approve")}
          />
          <Button busy={decide.isPending} onClick={() => decide.mutate("dismiss")}>
            Dismiss
          </Button>
        </div>
      )}
      {decide.isError && <ErrorText error={decide.error} />}
    </li>
  );
}

function EntryRow({ e }: { e: QueueEntry }) {
  return (
    <li className={s.row}>
      <div className={s.head}>
        <Chip tone={CLASS_TONE[e.class] ?? "neutral"}>{label(QUEUE_CLASS_LABEL, e.class)}</Chip>
        <strong className={s.title}>{e.title}</strong>
        <span className={ui.hint}>{e.instance_name}</span>
        <span className={s.when} title={formatDateTime(e.first_seen_at)}>
          seen {formatRelative(e.first_seen_at)}
        </span>
      </div>
      {e.note && <span className={s.muted}>{label(QUEUE_NOTE_LABEL, e.note)}</span>}
    </li>
  );
}

export function DownloadsPage() {
  const qc = useQueryClient();
  const [instance, setInstance] = useInstanceFilter();
  const instances = useInstances();
  // Paused instances answer 409; they are left out rather than failing the click.
  const scannable = (instances.data ?? []).filter(
    (i) =>
      i.settings.queue_mode !== "off" &&
      !i.paused_reason &&
      (instance === null || i.id === instance),
  );
  const scan = useMutation({
    mutationFn: () =>
      Promise.all(
        scannable.map((i) =>
          unwrap(
            api.POST("/api/v1/instances/{id}/queue/scan", {
              params: { path: { id: i.id } },
              ...NO_BODY,
            }),
          ),
        ),
      ),
    onSettled: () => void qc.invalidateQueries({ queryKey: keys.queue }),
  });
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
          params: { query: { ...scope, state: "proposed", limit: 200 } },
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
  const waiting = (entries.data ?? [])
    .filter((e) => e.class !== "healthy")
    .sort((a, b) => a.first_seen_at - b.first_seen_at);
  const healthy = (entries.data ?? []).length - waiting.length;
  const anyOn = (instances.data ?? []).some((i) => i.settings.queue_mode !== "off");
  // Healthy downloads need nothing from the user, so they do not count as something to show.
  const nothing =
    proposed.data?.length === 0 && past.length === 0 && !!entries.data && waiting.length === 0;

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
      {scan.isError && <ErrorText error={scan.error} />}
      {scan.isSuccess && (
        <span className={ui.hint} role="status">
          Scan started. Results appear here in a moment.
        </span>
      )}

      {instances.data && !anyOn && (
        <Card>
          <EmptyState title="Queue automation is off">
            Turn it on per instance under <Link to="/instances">Instances</Link> → Settings →
            Download queue. Start with “Propose”: nothing happens until you approve it here.
          </EmptyState>
        </Card>
      )}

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
        </section>
      )}

      {waiting.length > 0 && (
        <section className={s.section} aria-labelledby="dl-queue">
          <h2 id="dl-queue">In the queue</h2>
          <ol className={s.list} aria-label="Queue entries">
            {waiting.slice(0, 100).map((e) => (
              <EntryRow key={`${e.instance_id}-${e.queue_id}`} e={e} />
            ))}
          </ol>
          {healthy > 0 && <span className={ui.hint}>{healthy} more downloading normally.</span>}
        </section>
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
