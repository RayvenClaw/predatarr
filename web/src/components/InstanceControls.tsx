import { ConnectionFailure } from "./ConnectionFailure";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useLayoutEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../api/client";
import { keys, type Instance } from "../api/queries";
import { formatCount, label, PHASE_LABEL, plural, syncErrorText } from "../lib/format";
import { Alert, Button, Chip, ErrorText, Progress, RelTime, ui } from "./ui";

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

/** "1 error", "2 warnings", "" for none. */
function countText(n: number, what: string) {
  return n === 0 ? "" : plural(n, what);
}

/** A library answer the sync held back because it had far fewer items than are stored. */
function HeldLibrary({ inst }: { inst: Instance }) {
  const held = inst.last_sync.report?.held;
  return held ? <HeldAlert inst={inst} held={held} /> : null;
}

function HeldAlert({
  inst,
  held,
}: {
  inst: Instance;
  held: { returned: number; stored: number; lost_files?: number };
}) {
  const qc = useQueryClient();
  const accept = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/accept-library", { params: { path: { id: inst.id } } }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.instances }),
  });
  const app = inst.kind === "radarr" ? "Radarr" : "Sonarr";
  return (
    <Alert tone="warn" icon="!">
      <strong>The library was not updated</strong>
      {held.lost_files ? (
        <span>
          {app} reported {plural(held.lost_files, "file")} missing at once (a disk or mount gone?);
          not applied. If the next sync returns the same, it is applied then.
        </span>
      ) : (
        <span>
          {app} returned {plural(held.returned, "item")}, was {formatCount(held.stored)}; not
          applied. If the next sync returns the same, it is applied then.
        </span>
      )}
      <div className={ui.actions}>
        <Button size="sm" busy={accept.isPending} onClick={() => accept.mutate()}>
          Apply it now
        </Button>
      </div>
      <ErrorText error={accept.error} />
    </Alert>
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
          <span>
            The stored key is tried again{" "}
            {inst.auth_retry_at ? <RelTime at={inst.auth_retry_at} upcoming /> : "soon"}; the
            instance resumes when it is accepted.
          </span>
        </Alert>
      )}
      {inst.paused_reason === "user" && (
        <Alert tone="warn" icon="‖">
          <span>Paused: no syncs, hunts or queue scans. Resume to carry on.</span>
        </Alert>
      )}
      {!inst.enabled && (
        <Alert tone="warn" icon="○">
          <span>
            Disabled: predatarr ignores this instance, its language titles and release filter
            included. Enable it on the Connection card.
          </span>
        </Alert>
      )}
      {inst.paused_reason && !["auth_failed", "user"].includes(inst.paused_reason) && (
        <Alert tone="warn" icon="‖">
          <span>Paused ({inst.paused_reason.replace(/_/g, " ")}).</span>
        </Alert>
      )}
      {inst.last_sync.ok === false && inst.paused_reason !== "auth_failed" && (
        <ConnectionFailure
          title="Last sync failed"
          text={syncErrorText(inst.last_sync.error)}
          code={inst.last_sync.error}
        />
      )}
      <HeldLibrary inst={inst} />
      {inst.health.errors + inst.health.warnings > 0 && (
        <Alert tone={inst.health.errors > 0 ? "danger" : "warn"} icon="⚠">
          <strong>
            {inst.kind === "radarr" ? "Radarr" : "Sonarr"} reports{" "}
            {countText(inst.health.errors, "error")}
            {inst.health.errors > 0 && inst.health.warnings > 0 ? ", " : ""}
            {countText(inst.health.warnings, "warning")}
          </strong>
          {inst.health.first && <span>{inst.health.first}</span>}
          {inst.health.gate && (
            <span>
              {inst.health.gate_reason === "download_client"
                ? "Automatic searches are held back until a download client works again."
                : inst.health.gate_reason === "import"
                  ? "Automatic searches are held back until it can import again."
                  : "Automatic searches are held back until it can search again."}
            </span>
          )}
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
        {total > 0 && ` · ${formatCount(done)} / ${formatCount(total)}`}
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
          <RelTime at={ls.at} />
          {ls.ok === true && " · OK"}
          {/* The cause is in InstanceAlerts above, in words rather than as a code. */}
          {ls.ok === false && " · failed"}
        </dd>
      </div>
      <div>
        <dt>Next sync</dt>
        <dd>
          {inst.paused_reason ? (
            "paused"
          ) : !inst.enabled ? (
            "disabled"
          ) : run.next_sync_at ? (
            <RelTime at={run.next_sync_at} upcoming />
          ) : (
            "not scheduled"
          )}
        </dd>
      </div>
    </dl>
  );
}

/** Sync now + Hunt now + Pause/Resume with the latest action's result below them. */
export function InstanceButtons({ inst, quiet = false }: { inst: Instance; quiet?: boolean }) {
  const qc = useQueryClient();
  // One result for all three buttons, the latest to arrive: an older action's error must not
  // sit under a later success. Starting an action clears it, so a repeated success is a fresh
  // change the live region announces again.
  const [note, setNote] = useState("");
  const [error, setError] = useState<unknown>(null);
  // The Dashboard's "Needs attention" names paused instances and failed syncs: it follows too.
  const refresh = () =>
    Promise.all([
      qc.invalidateQueries({ queryKey: keys.instances }),
      qc.invalidateQueries({ queryKey: keys.problems }),
    ]);
  const show = (text: string, err: unknown = null) => {
    setNote(text);
    setError(err);
  };
  // A refusal often means the card is out of date (paused elsewhere), so it catches up too.
  const failed = (err: unknown) => {
    show("", err);
    void refresh();
  };

  const sync = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/instances/{id}/sync", { params: { path: { id: inst.id } } })),
    onMutate: () => show(""),
    onSuccess: () => {
      show(`Sync of ${inst.name} started.`);
      void refresh();
    },
    onError: failed,
  });
  const hunt = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/instances/{id}/hunt", { params: { path: { id: inst.id } } })),
    onMutate: () => show(""),
    onSuccess: () => {
      show(`Hunt on ${inst.name} started.`);
      void refresh();
    },
    onError: failed,
  });
  const pause = useMutation({
    mutationFn: (paused: boolean) =>
      unwrap(
        paused
          ? api.POST("/api/v1/instances/{id}/resume", {
              params: { path: { id: inst.id } },
            })
          : api.POST("/api/v1/instances/{id}/pause", {
              params: { path: { id: inst.id } },
            }),
      ),
    onMutate: () => show(""),
    onSuccess: (_, wasPaused) => {
      show(wasPaused ? `${inst.name} resumed.` : `${inst.name} paused.`);
      void refresh();
    },
    onError: failed,
  });
  const paused = !!inst.paused_reason;
  const off = paused || !inst.enabled;
  const noHunting = !inst.settings.hunting_enabled;
  const group = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  // A refetch that shows the instance paused (a refused Hunt now catches up so) disables the
  // button just pressed, and the browser would drop its focus to <body>. Hand it to
  // Pause/Resume, which is never disabled and, when paused, the way on. A layout effect, so it
  // runs before the browser moves focus away.
  useLayoutEffect(() => {
    const el = document.activeElement;
    if (off && el instanceof HTMLButtonElement && el.disabled && group.current?.contains(el))
      toggle.current?.focus();
  }, [off]);

  return (
    <div className={ui.field}>
      <div className={ui.actions} ref={group}>
        <Button
          size="sm"
          // A page of several instances has no one main action: `quiet` leaves the accent to it.
          variant={quiet ? "secondary" : "primary"}
          // Busy, not disabled, while any sync runs: the server says so moments after the click,
          // and a button disabled then would drop the keyboard focus that pressed it.
          busy={sync.isPending || inst.run.syncing}
          disabled={off}
          onClick={() => sync.mutate()}
        >
          {/* The busy spinner takes the icon's place rather than sitting beside it. */}
          {!(sync.isPending || inst.run.syncing) && <span aria-hidden="true">↻ </span>}
          Sync now
        </Button>
        <Button
          size="sm"
          busy={hunt.isPending}
          disabled={off || noHunting}
          onClick={() => hunt.mutate()}
        >
          {!hunt.isPending && <span aria-hidden="true">⌖ </span>}
          Hunt now
        </Button>
        <Button size="sm" ref={toggle} busy={pause.isPending} onClick={() => pause.mutate(paused)}>
          {paused ? "Resume" : "Pause"}
        </Button>
      </div>
      {noHunting && !off && (
        <span className={ui.hint}>Hunting is off in this instance's Settings.</span>
      )}
      <ErrorText error={error} />
      {/* Always rendered, so the live region exists before its first message; hidden while
          empty so it adds no gap under the buttons. */}
      <span className={note ? ui.hint : "visually-hidden"} role="status">
        {note}
      </span>
    </div>
  );
}
