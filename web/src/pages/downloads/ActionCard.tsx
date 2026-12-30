import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, type Instance, type QueueAction } from "../../api/queries";
import { Button, Chip, Confirm, cx, ErrorText, RelTime, ui, type Tone } from "../../components/ui";
import { liveConnected } from "../../lib/events";
import {
  formatBytes,
  formatDuration,
  label,
  QUEUE_NOTE_LABEL,
  QUEUE_REASON_LABEL,
  QUEUE_STATE_LABEL,
} from "../../lib/format";
import s from "./Downloads.module.css";
import { QUEUE_IMPROVE_LABEL, QUEUE_RESULT_LABEL, readEvidence, type FileEvidence } from "./model";

/** States that say who ran an action; the server counts automatic ones the same way. */
const ACTED = ["executing", "done", "failed"];

const STATE_TONE: Record<string, Tone> = {
  proposed: "warn",
  approved: "info",
  executing: "info",
  done: "ok",
  failed: "danger",
  dismissed: "neutral",
  expired: "neutral",
};

const RESOLUTION = /(?:^|[^a-z0-9])(2160|1080|720|576|480)p(?![a-z0-9])/i;

/** The *arr's quality, and the resolution the file name claims when the two differ: the *arr
 * measures the video once the file is there, so an SD video named "720p" shows as 480p. */
export function qualityText(quality: string, name: string) {
  const claimed = RESOLUTION.exec(name)?.[1];
  const read = quality ? RESOLUTION.exec(quality)?.[1] : undefined;
  if (!quality || !claimed || !read || claimed === read) return quality;
  return `${quality} (from the video; the name says ${claimed}p)`;
}

function fileLine(f: FileEvidence) {
  const parts = [
    qualityText(f.quality, f.name),
    f.languages.join(" + ") || "no language label",
    formatBytes(f.size),
  ];
  if (f.customFormatScore) parts.push(`custom format score ${f.customFormatScore}`);
  return parts.filter(Boolean).join(" · ");
}

/** The *arr's lines worth showing: older proposals also stored blank lines and the release and
 * file names the lines were filed under, which the card shows already. */
function arrLines(messages: string[], title: string, files: FileEvidence[]) {
  const known = new Set([title, ...files.map((f) => f.name)].map((t) => t.trim()));
  const out: string[] = [];
  for (const m of messages.map((x) => x.trim())) {
    if (m && !known.has(m) && !out.includes(m)) out.push(m);
  }
  return out;
}

/** The server raises one code for a failed import and any unreadable answer: only an import
 * can mean the former. */
function resultText(a: QueueAction) {
  return a.error === "instance_invalid_response" && a.action !== "import"
    ? "The instance sent a response predatarr does not understand"
    : label(QUEUE_RESULT_LABEL, a.error);
}

function whyNot(f: FileEvidence) {
  const code = f.skip ?? f.verdict?.blocks[0] ?? null;
  return code ? label(QUEUE_NOTE_LABEL, code) : "";
}

function Files({ files, pending }: { files: FileEvidence[]; pending?: boolean }) {
  if (!files.length) return null;
  return (
    <ul className={s.files} aria-label="Files in the download">
      {files.map((f, i) => (
        <li key={`${f.name}-${i}`} className={cx(s.file, f.selected && s.selected)}>
          <span>
            <strong>{f.name}</strong>
            {f.items.length > 0 && <span className={ui.muted}> → {f.items.join(", ")}</span>}
          </span>
          <span className={ui.muted}>{fileLine(f)}</span>
          {f.selected && f.skip === "episode_mismatch" ? (
            <span>
              {f.numbering
                ? `The name says ${f.numbering.name}; Sonarr downloaded it for ${f.numbering.item} and puts it there.`
                : "The name gives another episode number than the one Sonarr downloaded it for."}
              {f.numbering?.known
                ? " You confirmed this numbering for the series."
                : " Sonarr waits for someone to confirm it."}
              {f.verdict?.decision === "unverifiable" &&
                " Whether it has the wanted languages is not known yet."}
            </span>
          ) : f.selected && f.verdict?.decision !== "better" && f.verdict?.arrUpgrade ? (
            <span>
              The *arr&apos;s own upgrade: it matched the release by id only, so it waits for a
              manual import. Nothing the target wants is lost.
            </span>
          ) : f.selected && f.verdict ? (
            <span>
              Better: {f.verdict.improves.map((k) => label(QUEUE_IMPROVE_LABEL, k)).join(", ")}
              {f.verdict.inferred && " (language taken from the release name)"}
            </span>
          ) : (
            <span className={ui.muted}>
              {pending ? "Would not be an upgrade" : "Not imported"}:{" "}
              {whyNot(f) || "no reason recorded"}
            </span>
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

/** What approving does, read from the instance's settings as the server applies them. */
export function approvalText(a: QueueAction, inst: Instance | undefined) {
  if (a.action === "import") {
    return `${a.instance_name} imports the selected files. As with any upgrade it replaces the file the item has now, following its own recycle bin setting. predatarr checks once more right before it asks.`;
  }
  const st = inst?.settings;
  const pending = a.reason === "pending_not_upgrade";
  // These two blocklist whatever `queue_blocklist` says (src/queue/engine.rs, `remove`).
  const blocklist =
    pending ||
    (a.reason === "not_upgrade" && st?.queue_not_upgrade_trust_arr === true) ||
    st?.queue_blocklist !== false;
  const parts = [
    pending
      ? "The download is stopped and removed from the queue."
      : "The download is removed from the queue.",
  ];
  if (st?.queue_remove_from_client !== false) {
    parts.push("It is also removed from the download client, with its data.");
  }
  if (blocklist) parts.push("The release is blocklisted so it is not downloaded again.");
  parts.push("Library files are not touched.");
  if (pending) parts.push("predatarr checks once more right before it asks.");
  return parts.join(" ");
}

/** What came of the last decision on a proposal. */
export interface Decision {
  id: number;
  title: string;
  what: "approve" | "dismiss";
  /** Set once the reload after a failure has taken the proposal off the list. */
  error?: unknown;
}

export function ActionCard({
  a,
  inst,
  onDecided,
  selected,
  onSelect,
}: {
  a: QueueAction;
  inst: Instance | undefined;
  onDecided?: (d: Decision) => void;
  /** With `onSelect`, an open proposal can be ticked for a bulk decision. */
  selected?: boolean;
  onSelect?: (checked: boolean) => void;
}) {
  const qc = useQueryClient();
  const ev = readEvidence(a.detail);
  const messages = arrLines(ev.messages, a.title, ev.files);
  const decide = useMutation({
    mutationFn: (what: "approve" | "dismiss") =>
      unwrap(
        what === "approve"
          ? api.POST("/api/v1/queue/actions/{id}/approve", {
              params: {
                path: { id: a.id },
                ...(numbers.length > 0 && remember ? { query: { remember: true } } : {}),
              },
            })
          : api.POST("/api/v1/queue/actions/{id}/dismiss", {
              params: { path: { id: a.id } },
            }),
      ),
    onSuccess: async (_, what) => {
      onDecided?.({ id: a.id, title: a.title, what });
      const proposals = { queryKey: [...keys.queue, "proposed"] };
      // A reload of the proposals already on its way may have been answered before this
      // decision: landing after it, it would bring the card back, Approve and all. It is
      // dropped, and asked again once the server has the decision.
      const overtaken = qc.isFetching(proposals) > 0;
      await qc.cancelQueries(proposals);
      // The decided proposal leaves every list of proposals at once. The
      // server's queue.updated reloads the rest; without live updates, reload those here.
      qc.setQueriesData<QueueAction[]>(proposals, (list) => list?.filter((x) => x.id !== a.id));
      if (overtaken) void qc.invalidateQueries(proposals);
      if (!liveConnected()) {
        void qc.invalidateQueries({ queryKey: [...keys.queue, "history"] });
        void qc.invalidateQueries({ queryKey: [...keys.queue, "pending"] });
      }
    },
    // Mostly a 409: the proposal went stale (expired, or decided in another tab), and the
    // reload takes its card away, with the dialog showing the error: the page says it then.
    // A failure the card outlives (a 500, a lost connection) shows on the card alone, so a
    // later, unrelated end of the proposal cannot raise it out of nowhere.
    onError: (error, what) => {
      const proposals = { queryKey: [...keys.queue, "proposed"] };
      void Promise.all([
        qc.invalidateQueries(proposals),
        qc.invalidateQueries({ queryKey: [...keys.queue, "history"] }),
      ]).then(() => {
        const listed = qc
          .getQueriesData<QueueAction[]>({ ...proposals, type: "active" })
          .some(([, list]) => list?.some((x) => x.id === a.id));
        if (!listed) onDecided?.({ id: a.id, title: a.title, what, error });
      });
    },
  });
  const open = a.state === "proposed";
  // Only a number that could be read for sure can be remembered.
  const numbers =
    a.reason === "episode_mismatch"
      ? ev.files.filter((f) => f.selected && f.numbering).map((f) => f.numbering)
      : [];
  const [remember, setRemember] = useState(true);
  const undo = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/queue/actions/{id}/undismiss", { params: { path: { id: a.id } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: keys.queue }),
  });
  // A decision in flight, or made, leaves nothing else to decide: a second one would only
  // earn a 409 "Only a proposed action can be …".
  const decided = decide.isPending || decide.isSuccess;
  const busy = (what: "approve" | "dismiss") => decide.isPending && decide.variables === what;
  return (
    <li className={s.row}>
      <div className={s.head}>
        {open && onSelect && (
          <input
            type="checkbox"
            className={s.check}
            aria-label={`Select ${a.title}`}
            checked={selected ?? false}
            disabled={decided}
            onChange={(e) => onSelect(e.target.checked)}
          />
        )}
        <Chip tone={STATE_TONE[a.state] ?? "neutral"}>{label(QUEUE_STATE_LABEL, a.state)}</Chip>
        <strong>{label(QUEUE_REASON_LABEL, a.reason)}</strong>
        {/* An action starts as "auto" until someone approves it: that says nothing until it ran. */}
        {(a.trigger === "manual" || ACTED.includes(a.state)) && (
          <Chip tone="outline">{a.trigger === "manual" ? "Approved by you" : "Automatic"}</Chip>
        )}
        <InstanceName id={a.instance_id} name={a.instance_name} />
        <span className={s.when}>
          <RelTime at={a.updated_at} />
        </span>
      </div>
      <div className={s.title}>{a.title}</div>
      {a.item_ids.length > 0 && (
        <div className={s.items}>
          {a.item_ids.map((id) => (
            <Link key={id} to={`/findings?item=${id}`}>
              Open item {id}
            </Link>
          ))}
        </div>
      )}
      {a.action === "import" ? (
        <Files files={ev.files} />
      ) : (
        <>
          {messages.length > 0 && (
            <ul className={s.messages} aria-label="What the *arr says">
              {messages.map((m, i) => (
                <li key={i}>{m}</li>
              ))}
            </ul>
          )}
          {(a.reason === "unimportable" ||
            a.reason === "not_upgrade" ||
            a.reason === "pending_not_upgrade") && (
            <Files files={ev.files} pending={a.reason === "pending_not_upgrade"} />
          )}
          {ev.waitedSecs != null && ev.waitedSecs > 0 && (
            <span className={ui.muted}>
              {a.reason === "stalled" || a.reason === "no_progress"
                ? "No progress for"
                : "Waiting for"}{" "}
              {formatDuration(ev.waitedSecs)}
            </span>
          )}
        </>
      )}
      {a.error &&
        (a.retry_at ? (
          <span className={ui.muted}>
            {resultText(a)}. Next try <RelTime at={a.retry_at} upcoming />
          </span>
        ) : (
          <span className={ui.muted}>Result: {resultText(a)}</span>
        ))}
      {open && (
        <div className={s.buttons}>
          <Confirm
            trigger={
              <Button variant="primary" busy={busy("approve")} disabled={decided}>
                Approve
              </Button>
            }
            title={a.action === "import" ? "Import this download?" : "Remove this download?"}
            description={
              numbers.length > 0 ? (
                <>
                  {approvalText(a, inst)}
                  <label className={s.remember}>
                    <input
                      type="checkbox"
                      checked={remember}
                      onChange={(e) => setRemember(e.target.checked)}
                    />
                    <span>
                      Remember this numbering for the series, so its next episodes with the same
                      difference need no confirmation
                    </span>
                  </label>
                </>
              ) : (
                approvalText(a, inst)
              )
            }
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
            description="The download stays as it is, and predatarr will not propose this download again unless you choose Undo dismissal under Past actions."
            confirmLabel="Dismiss"
            onConfirm={() => decide.mutateAsync("dismiss")}
          />
        </div>
      )}
      {decide.isError && <ErrorText error={decide.error} />}
      {a.state === "dismissed" && (
        <div className={s.buttons}>
          <Button busy={undo.isPending} onClick={() => undo.mutate()}>
            Undo dismissal
          </Button>
          <span className={ui.muted}>predatarr may propose this download again.</span>
        </div>
      )}
      {undo.isError && <ErrorText error={undo.error} />}
    </li>
  );
}
