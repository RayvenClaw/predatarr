import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import {
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  RelTime,
  ui,
} from "../../components/ui";
import { arrErrorText, formatCount } from "../../lib/format";
import s from "./Instances.module.css";
import { appOf } from "../../lib/apps";

const URL_MAX = 512;

const STATE_TEXT: Record<string, { tone: "ok" | "warn" | "danger" | "neutral"; text: string }> = {
  off: { tone: "neutral", text: "Off" },
  pending: { tone: "neutral", text: "Being set up" },
  synced: { tone: "ok", text: "In the *arr" },
  missing: { tone: "warn", text: "Not in the *arr" },
  error: { tone: "danger", text: "Failed" },
};

const BLOCKED_TEXT: Record<string, string> = {
  address_required: "Set the address the *arr reaches predatarr at first.",
  name_taken:
    "The *arr already has a connection named “Webhook (predatarr)” that predatarr did not make. Rename it there.",
};

const ACTION_TEXT: Record<string, string> = {
  create: "Switching on creates “Webhook (predatarr)” in the *arr.",
  update: "predatarr would repair the entry in the *arr",
  delete: "predatarr would remove “Webhook (predatarr)” from the *arr.",
};

/** The *arr's event names (`eventType`), in the words of its own settings. */
const EVENT_TEXT: Record<string, string> = {
  Test: "Test",
  Grab: "Grab",
  Download: "Import",
  ImportComplete: "Import complete",
  Rename: "Rename",
  MovieAdded: "Movie added",
  MovieDelete: "Movie deleted",
  MovieFileDelete: "Movie file deleted",
  SeriesAdd: "Series added",
  SeriesDelete: "Series deleted",
  EpisodeFileDelete: "Episode file deleted",
  ArtistAdd: "Artist added",
  ArtistDelete: "Artist deleted",
  AlbumDelete: "Album deleted",
  AuthorAdded: "Author added",
  AuthorDelete: "Author deleted",
  BookDelete: "Book deleted",
  BookFileDelete: "Book file deleted",
  DownloadFailure: "Download failed",
  ImportFailure: "Import failed",
  Retag: "Tags written",
  ManualInteractionRequired: "Manual interaction required",
  Health: "Health issue",
  HealthIssue: "Health issue",
  HealthRestored: "Health restored",
  ApplicationUpdate: "Application update",
};

/** What an update repairs; the entry's fields as the *arr names them, in words. */
function changeText(field: string) {
  if (field === "url") return "address";
  if (field === "password") return "secret";
  if (field === "name" || field === "method") return field;
  return "events";
}

/**
 * The *arr's `Webhook (predatarr)` connection (docs/specs/arr-webhook.md): on, the *arr tells
 * predatarr when something happened, so imports and new items show up in seconds.
 */
/**
 * While the background sync sets the webhook up, look again: often for the first minute, then
 * rarely, as a setup that takes longer waits on an *arr that does not answer.
 */
export function webhookPollMs(state: string | undefined, answers: number): number | false {
  if (state !== "pending") return false;
  return answers < 40 ? 1_500 : 15_000;
}

export function WebhookCard({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const params = { params: { path: { id: inst.id } } };
  const key = ["webhook", inst.id];
  const hook = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/instances/{id}/webhook", { ...params, signal })),
    refetchInterval: (q) => webhookPollMs(q.state.data?.entry.state, q.state.dataUpdateCount),
  });
  const preview = useQuery({
    queryKey: ["webhook-preview", inst.id, hook.data?.level, hook.data?.address],
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/instances/{id}/webhook/preview", { ...params, signal })),
    enabled: hook.isSuccess,
    retry: false,
  });
  const [address, setAddress] = useState<string | null>(null);
  const [touched, setTouched] = useState(false);
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: ["webhook-preview", inst.id] });
    void qc.invalidateQueries({ queryKey: keys.indexerSync(inst.id) });
  };
  const save = useMutation({
    mutationFn: (body: { level: "off" | "on"; address?: string }) =>
      unwrap(api.PUT("/api/v1/instances/{id}/webhook", { ...params, body })),
    onSuccess: (data) => {
      qc.setQueryData(key, data);
      setAddress(null);
      refresh();
    },
  });
  const sync = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/instances/{id}/webhook/sync", params)),
    onSettled: refresh,
  });

  const data = hook.data;
  const draft = (address ?? data?.address ?? "").trim();
  let addressError: string | undefined;
  // The server keeps an address it gets none for, as index sync shares it: blank saves nothing.
  if (!draft && data?.address) addressError = "Enter the address.";
  else if (draft && !/^https?:\/\/[^\s/?#@]+/i.test(draft))
    addressError = "Enter a URL starting with http:// or https://, without a username.";
  else if (draft.length > URL_MAX) addressError = `At most ${URL_MAX} characters.`;
  const changed = address !== null && draft !== (data?.address ?? "");

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!data || addressError) return;
    save.mutate({ level: data.level, ...(draft ? { address: draft } : {}) });
  }
  function toggle(on: boolean) {
    if (save.isPending) return;
    if (!data) return;
    setTouched(true);
    if (on && !draft) return;
    if (addressError) return;
    save.mutate({ level: on ? "on" : "off", ...(draft ? { address: draft } : {}) });
  }

  const state = data ? (STATE_TEXT[data.entry.state] ?? STATE_TEXT.missing) : null;
  const p = preview.data;
  const plan = p?.blocked
    ? BLOCKED_TEXT[p.blocked]
    : p && p.action !== "none" && (data?.level === "on" || p.action === "create")
      ? `${ACTION_TEXT[p.action] ?? ""}${p.action === "update" ? ` (${[...new Set(p.changes.map(changeText))].join(", ")}).` : ""}`
      : null;

  return (
    <Card aria-label="Webhook">
      <h2 className={ui.cardTitle}>Webhook</h2>
      <div className={s.stack}>
        <p className={ui.hint}>
          The {appOf(inst.kind).name} connection “Webhook (predatarr)” tells predatarr about grabs,
          imports and new {appOf(inst.kind).titles} as they happen, instead of at the next check.
          predatarr still reads every change from the *arr itself.
        </p>
        {hook.isPending && <Loading />}
        {data && (
          <form className={s.stack} onSubmit={submit} noValidate>
            <Field
              label="Address the *arr reaches predatarr at"
              hint="Also used by index sync. For example http://predatarr:9797."
              error={touched ? addressError : undefined}
            >
              {(f) => (
                <input
                  {...f}
                  className={ui.input}
                  type="url"
                  inputMode="url"
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  maxLength={URL_MAX + 1}
                  value={address ?? data.address ?? ""}
                  onChange={(e) => setAddress(e.target.value)}
                />
              )}
            </Field>
            <Checkbox
              label="Webhook on"
              hint={!draft ? "Needs the address above." : undefined}
              checked={data.level === "on"}
              disabled={!draft && data.level === "off"}
              onChange={toggle}
            />
            {changed && draft && (
              <div className={ui.actions}>
                <Button type="submit" variant="primary" busy={save.isPending}>
                  Save address
                </Button>
              </div>
            )}
          </form>
        )}
        {data && state && (
          <dl className={s.facts}>
            <dt>Status</dt>
            <dd>
              <Chip tone={state.tone}>{state.text}</Chip>
            </dd>
            {data.entry.last_error && (
              <>
                <dt>Last error</dt>
                <dd className={ui.errorText}>{arrErrorText(data.entry.last_error)}</dd>
              </>
            )}
            <dt>Last event</dt>
            <dd>
              {data.last_event_at ? (
                <>
                  {EVENT_TEXT[data.last_event_type ?? ""] ?? data.last_event_type} ·{" "}
                  <RelTime at={data.last_event_at} />
                </>
              ) : (
                "never"
              )}
            </dd>
            <dt>Last test</dt>
            <dd>
              <RelTime at={data.last_test_at} />
            </dd>
            <dt>Calls received</dt>
            <dd>
              {formatCount(data.events_received)}
              {data.events_ignored > 0 && ` (${formatCount(data.events_ignored)} not needed)`}
            </dd>
          </dl>
        )}
        {plan && <p className={ui.hint}>{plan}</p>}
        {data?.level === "on" && (
          <div className={ui.actions}>
            <Button busy={sync.isPending} onClick={() => sync.mutate()}>
              Update the *arr now
            </Button>
            <Confirm
              trigger={<Button>Rotate secret</Button>}
              title="Rotate the webhook secret?"
              description="predatarr makes a new secret and puts it into the *arr's connection. The old one stops working once the *arr has the new one."
              confirmLabel="Rotate secret"
              confirmVariant="primary"
              onConfirm={async () => {
                const r = await unwrap(api.POST("/api/v1/instances/{id}/webhook/rotate", params));
                refresh();
                if (!r.ok) throw new Error(r.error ?? "The *arr refused the new secret.");
              }}
            />
          </div>
        )}
        <div role="status">
          {sync.data && !sync.data.ok && (
            <p className={ui.errorText}>{sync.data.error ?? "The *arr refused the webhook."}</p>
          )}
        </div>
        {hook.isError && (
          <ErrorState
            stale={!!data}
            title="Could not load the webhook"
            error={hook.error}
            onRetry={() => void hook.refetch()}
          />
        )}
        <ErrorText error={save.error} />
        <ErrorText error={sync.error} />
      </div>
    </Card>
  );
}
