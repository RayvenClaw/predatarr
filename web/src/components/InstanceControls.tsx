import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, NO_BODY, unwrap } from "../api/client";
import { keys, type Instance } from "../api/queries";
import { formatRelative, label, PHASE_LABEL, syncErrorText } from "../lib/format";
import { Alert, Button, Chip, ErrorText, Progress, ui } from "./ui";

/** A one-word state with icon + text. */
export function InstanceState({ inst }: { inst: Instance }) {
  if (inst.paused_reason === "auth_failed")
    return (
      <Chip tone="danger" icon="✕">
        API key rejected
      </Chip>
    );
  if (inst.paused_reason)
    return (
      <Chip tone="warn" icon="‖">
        Paused
      </Chip>
    );
  if (!inst.enabled)
    return (
      <Chip tone="neutral" icon="○">
        Disabled
      </Chip>
    );
  if (inst.run.syncing)
    return (
      <Chip tone="info" icon="↻">
        Syncing
      </Chip>
    );
  if (inst.last_sync.ok === false)
    return (
      <Chip tone="danger" icon="!">
        Sync failed
      </Chip>
    );
  return (
    <Chip tone="ok" icon="✓">
      Active
    </Chip>
  );
}

export function InstanceAlerts({ inst, linkToEdit }: { inst: Instance; linkToEdit?: boolean }) {
  return (
    <>
      {inst.paused_reason === "auth_failed" && (
        <Alert tone="danger" icon="✕" role="alert">
          <strong>API key rejected — update it.</strong>
          <span>
            {inst.name} refused the stored key, so syncing is paused.{" "}
            {linkToEdit ? (
              <Link to={`/instances/${inst.id}?edit=1`}>Update the API key</Link>
            ) : (
              "Edit the connection and enter the current key."
            )}
          </span>
        </Alert>
      )}
      {inst.paused_reason === "user" && (
        <Alert tone="warn" icon="‖">
          <span>Paused by a user. Resume to sync again.</span>
        </Alert>
      )}
      {inst.paused_reason && !["auth_failed", "user"].includes(inst.paused_reason) && (
        <Alert tone="warn" icon="‖">
          <span>Paused ({inst.paused_reason.replace(/_/g, " ")}).</span>
        </Alert>
      )}
      {inst.last_sync.ok === false && inst.paused_reason !== "auth_failed" && (
        <Alert tone="danger" icon="!">
          <strong>Last sync failed</strong>
          <span>{syncErrorText(inst.last_sync.error)}</span>
        </Alert>
      )}
    </>
  );
}

export function SyncProgress({ inst }: { inst: Instance }) {
  if (!inst.run.syncing) return null;
  const { done, total, phase } = inst.run;
  return (
    <div className={ui.field}>
      <span className={ui.hint}>
        {label(PHASE_LABEL, phase ?? "connecting")}
        {total > 0 && ` · ${done} / ${total}`}
      </span>
      <Progress value={done} max={total} label={`Sync progress for ${inst.name}`} />
    </div>
  );
}

export function SyncSummary({ inst }: { inst: Instance }) {
  const { last_sync: ls, run } = inst;
  return (
    <dl className={ui.meta}>
      <div>
        <dt>Last sync</dt>
        <dd>
          {ls.at ? formatRelative(ls.at) : "never"}
          {ls.ok === true && " · OK"}
          {ls.ok === false && ` · failed (${ls.error ?? "error"})`}
        </dd>
      </div>
      <div>
        <dt>Next sync</dt>
        <dd>
          {inst.paused_reason || !inst.enabled
            ? "paused"
            : run.next_sync_at
              ? formatRelative(run.next_sync_at)
              : "not scheduled"}
        </dd>
      </div>
    </dl>
  );
}

/** Sync now + Hunt now + Pause/Resume with an aria-live result line. */
export function InstanceButtons({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const [note, setNote] = useState("");
  const refresh = () => qc.invalidateQueries({ queryKey: keys.instances });

  const sync = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/sync", { params: { path: { id: inst.id } }, ...NO_BODY }),
      ),
    onSuccess: () => {
      setNote(`Sync of ${inst.name} started.`);
      void refresh();
    },
  });
  const hunt = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/hunt", { params: { path: { id: inst.id } }, ...NO_BODY }),
      ),
    onSuccess: () => {
      setNote(`Hunt on ${inst.name} started.`);
      void refresh();
    },
  });
  const pause = useMutation({
    mutationFn: (paused: boolean) =>
      unwrap(
        paused
          ? api.POST("/api/v1/instances/{id}/resume", {
              params: { path: { id: inst.id } },
              ...NO_BODY,
            })
          : api.POST("/api/v1/instances/{id}/pause", {
              params: { path: { id: inst.id } },
              ...NO_BODY,
            }),
      ),
    onSuccess: (_, wasPaused) => {
      setNote(wasPaused ? `${inst.name} resumed.` : `${inst.name} paused.`);
      void refresh();
    },
  });
  const paused = !!inst.paused_reason;

  return (
    <div className={ui.field}>
      <div className={ui.actions}>
        <Button
          size="sm"
          variant="primary"
          busy={sync.isPending}
          disabled={paused || !inst.enabled || inst.run.syncing}
          onClick={() => sync.mutate()}
        >
          ↻ Sync now
        </Button>
        <Button
          size="sm"
          busy={hunt.isPending}
          disabled={paused || !inst.enabled}
          onClick={() => hunt.mutate()}
        >
          ⌖ Hunt now
        </Button>
        <Button size="sm" busy={pause.isPending} onClick={() => pause.mutate(paused)}>
          {paused ? "Resume" : "Pause"}
        </Button>
      </div>
      <ErrorText error={sync.error ?? hunt.error ?? pause.error} />
      <span className="visually-hidden" role="status">
        {note}
      </span>
    </div>
  );
}
