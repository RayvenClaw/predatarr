/**
 * Jellyfin, Emby and Plex servers told to look at a title again after an import replaced its file
 * (docs/specs/media-servers.md). The address and key go to the server and are never shown again;
 * the list shows only the host it is reached at.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  RelTime,
  Table,
  ui,
} from "../../components/ui";
import { AUDIT } from "./queries";
import s from "./Usenet.module.css";

type Server = Schemas["MediaServerOut"];
type ServerKind = Server["kind"];

const SERVERS = ["media-servers"] as const;
const NAME_MAX = 64;
const SECRET_MAX = 512;

const KIND_LABEL: Record<ServerKind, string> = { jellyfin: "Jellyfin", emby: "Emby", plex: "Plex" };

/** Words for the failure codes the server stores. */
const WHY: Record<string, string> = {
  timeout: "did not answer in time",
  unreachable: "could not be reached",
  auth_failed: "refused the key",
  redirected: "answered with a redirect",
  rejected: "refused the request",
  busy: "is busy",
  server_error: "failed to answer",
  protocol: "gave an answer that makes no sense",
  unreadable: "settings cannot be read: enter them again",
};

interface Draft {
  name: string;
  kind: ServerKind;
  enabled: boolean;
  allowHttp: boolean;
  url: string;
  token: string;
}

const EMPTY: Draft = {
  name: "",
  kind: "jellyfin",
  enabled: true,
  allowHttp: false,
  url: "",
  token: "",
};

/** Whether an address or key was typed: on an edit, none typed keeps the stored pair. */
const typed = (d: Draft) => !!(d.url.trim() || d.token.trim());

function errorsOf(d: Draft, stored: boolean) {
  const keep = stored && !typed(d);
  const url = (() => {
    if (keep) return undefined;
    try {
      const u = new URL(d.url.trim());
      if (u.protocol === "http:" && !d.allowHttp) return "Use HTTPS, or allow plain HTTP below.";
      if (u.protocol !== "https:" && u.protocol !== "http:") return "Use an https:// address.";
      if (u.search || u.hash) return "Leave out the ?query and #fragment.";
      return undefined;
    } catch {
      return "Enter the full address, starting with https://.";
    }
  })();
  return {
    name: !d.name.trim() || d.name.trim().length > NAME_MAX ? "Use 1–64 characters." : undefined,
    url,
    token:
      keep || (d.token.trim() && d.token.trim().length <= SECRET_MAX && !/\s/.test(d.token.trim()))
        ? undefined
        : "Enter the key or token, up to 512 characters, without spaces.",
  };
}

function ServerModal({ editing, onClose }: { editing: Server | undefined; onClose: () => void }) {
  const qc = useQueryClient();
  const initial: Draft = editing
    ? {
        ...EMPTY,
        name: editing.name,
        kind: editing.kind,
        enabled: editing.enabled,
        allowHttp: editing.allow_http,
      }
    : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const e = errorsOf(draft, !!editing);
  const invalid = Object.values(e).some(Boolean);
  const save = useMutation({
    mutationFn: () => {
      const body = {
        name: draft.name.trim(),
        kind: draft.kind,
        enabled: draft.enabled,
        allow_http: draft.allowHttp,
        ...(!editing || typed(draft)
          ? { config: { url: draft.url.trim(), token: draft.token.trim() } }
          : {}),
      };
      return editing
        ? unwrap(
            api.PUT("/api/v1/media-servers/{id}", { params: { path: { id: editing.id } }, body }),
          )
        : unwrap(api.POST("/api/v1/media-servers", { body }));
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: SERVERS });
      void qc.invalidateQueries({ queryKey: AUDIT });
      onClose();
    },
  });
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    save.reset();
  };
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const show = <K extends keyof typeof e>(k: K) => (touched ? e[k] : undefined);
  const formId = "media-server-form";
  const stored = editing
    ? "Stored settings are never shown again. Leave address and key empty to keep them, or fill in both to replace them."
    : undefined;

  function submit(ev: FormEvent) {
    ev.preventDefault();
    setTouched(true);
    if (!invalid) save.mutate();
  }

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={editing ? `Edit “${editing.name}”` : "Add a media server"}
      description="After an import replaces a file, the server is told to look at that title again. Titles are found by their TMDB, TVDB or IMDb id, never by name."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {editing ? "Save" : "Add server"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field label="Name" error={show("name")}>
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              maxLength={NAME_MAX * 2}
              placeholder="Living room"
              value={draft.name}
              onChange={(ev) => set({ name: ev.target.value })}
            />
          )}
        </Field>
        <Field label="Kind" hint={editing ? "A server keeps its kind." : undefined}>
          {(p) => (
            <select
              {...p}
              className={ui.select}
              disabled={!!editing}
              value={draft.kind}
              onChange={(ev) => set({ kind: ev.target.value as ServerKind })}
            >
              {(Object.keys(KIND_LABEL) as ServerKind[]).map((k) => (
                <option key={k} value={k}>
                  {KIND_LABEL[k]}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field
          label="Address"
          hint={
            stored ??
            (draft.kind === "plex"
              ? "Plex scans its movie or show libraries; it has no lookup by id."
              : "The server's own address, without a path.")
          }
          error={show("url")}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="none"
              placeholder={
                editing
                  ? "unchanged"
                  : draft.kind === "plex"
                    ? "https://plex.example.com:32400"
                    : "https://jellyfin.example.com"
              }
              value={draft.url}
              onChange={(ev) => set({ url: ev.target.value })}
            />
          )}
        </Field>
        <Field
          label={draft.kind === "plex" ? "Token" : "API key"}
          hint={
            draft.kind === "plex"
              ? "A Plex token (X-Plex-Token)."
              : "Create one under Dashboard → API keys."
          }
          error={show("token")}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="new-password"
              spellCheck={false}
              autoCapitalize="none"
              placeholder={editing ? "unchanged" : ""}
              value={draft.token}
              onChange={(ev) => set({ token: ev.target.value })}
            />
          )}
        </Field>
        <Checkbox
          label="Allow plain HTTP"
          hint="Only for a server on your own network: the key travels unencrypted."
          checked={draft.allowHttp}
          onChange={(allowHttp) => set({ allowHttp })}
        />
        <Checkbox label="On" checked={draft.enabled} onChange={(enabled) => set({ enabled })} />
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

function ServerRow({ m, onEdit }: { m: Server; onEdit: (m: Server) => void }) {
  const qc = useQueryClient();
  const test = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/media-servers/{id}/test", { params: { path: { id: m.id } } })),
    onSettled: () => void qc.invalidateQueries({ queryKey: SERVERS }),
  });
  const failed = m.last_error && (m.last_error_at ?? 0) >= (m.last_ok_at ?? 0);
  const last = test.data ? (
    test.data.ok ? (
      <span>
        <Chip tone="ok">Works</Chip> {test.data.message}
      </span>
    ) : (
      <Chip tone="danger" wrap>
        {test.data.message}
      </Chip>
    )
  ) : failed ? (
    <Chip tone="danger" wrap>
      Failed: it {WHY[m.last_error ?? ""] ?? "did not answer as expected"}
    </Chip>
  ) : m.last_ok_at ? (
    <span>
      <Chip tone="ok">Told</Chip> <RelTime at={m.last_ok_at} />
    </span>
  ) : (
    <span className={ui.hint}>Not asked yet</span>
  );
  return (
    <tr>
      <td>
        {m.name}
        {!m.enabled && (
          <>
            {" "}
            <Chip>Off</Chip>
          </>
        )}
        <code className={s.rowAddress}>{m.summary}</code>
      </td>
      <td>{KIND_LABEL[m.kind]}</td>
      {/* Each count whole, on two lines if need be: the last result needs the width more. */}
      <td>
        {m.refreshed}&nbsp;told
        {m.not_found > 0 && `, ${m.not_found}\u00a0not\u00a0found`}
      </td>
      <td>
        <div className={s.testResult} aria-live="polite">
          {last}
          <ErrorText error={test.error} />
        </div>
      </td>
      <td>
        <div className={s.rowActions}>
          <Button size="sm" busy={test.isPending} onClick={() => test.mutate()}>
            Test
          </Button>
          <Button size="sm" onClick={() => onEdit(m)}>
            Edit
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="danger">
                Delete
              </Button>
            }
            title={`Delete “${m.name}”?`}
            description="Its address and key are deleted with it."
            confirmLabel="Delete server"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/media-servers/{id}", { params: { path: { id: m.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                await qc.invalidateQueries({ queryKey: SERVERS });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

export function MediaServersCard() {
  const q = useQuery({
    queryKey: SERVERS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/media-servers", { signal })),
  });
  const [dialog, setDialog] = useState<{ editing?: Server } | null>(null);
  return (
    <Card aria-labelledby="media-servers-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="media-servers-title" className={ui.cardTitle}>
            Media servers
          </h2>
          <p className={ui.hint}>
            After a hunt&apos;s import replaces a file, Jellyfin, Emby or Plex is told to look at
            the title again, so what it shows (audio, subtitles) is the new file&apos;s. Radarr and
            Sonarr&apos;s own Connect entries do the same for their imports; this covers what
            predatarr hunted.
          </p>
        </div>
        <Button onClick={() => setDialog({})}>
          <span aria-hidden="true">+</span> Add server
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the media servers"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && (
        <EmptyState title="No media server yet">
          Until you add one, a replaced file shows in your media server after its own next scan.
        </EmptyState>
      )}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Media servers">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Kind</th>
                <th scope="col">Titles</th>
                <th scope="col">Last result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((m) => (
                <ServerRow
                  key={`${m.id}-${m.updated_at}`}
                  m={m}
                  onEdit={(editing) => setDialog({ editing })}
                />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {dialog && (
        <ServerModal
          key={dialog.editing?.id ?? "new"}
          editing={dialog.editing}
          onClose={() => setDialog(null)}
        />
      )}
    </Card>
  );
}
