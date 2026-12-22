/**
 * Download clients a saved NZB or a search result can be sent to (docs/specs/nzb-library.md, "Sending a
 * release on"): SABnzbd and NZBGet. The API key or password goes to the server and is never shown
 * again; changing the address asks for it once more, so a stored key never goes to a new place.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { PROXIES, ProxyPicker } from "../../components/ProxyPicker";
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
import { SEND_TARGETS } from "../nzb-library/sendTargets";
import { AUDIT } from "./queries";
import s from "./Usenet.module.css";

type Client = Schemas["DownloadClientOut"];
type ClientKind = Schemas["DownloadClientKind"];

export const DOWNLOAD_CLIENTS = ["download-clients"] as const;

const NAME_MAX = 64;
const SECRET_MAX = 256;
const KIND_LABEL: Record<ClientKind, string> = { sabnzbd: "SABnzbd", nzbget: "NZBGet" };
const CATEGORY = /^[A-Za-z0-9 _.()-]{1,64}$/;

interface Draft {
  name: string;
  kind: ClientKind;
  url: string;
  allowHttp: boolean;
  username: string;
  secret: string;
  category: string;
  proxyId: number | null;
  enabled: boolean;
}

const EMPTY: Draft = {
  name: "",
  kind: "sabnzbd",
  url: "",
  allowHttp: false,
  username: "",
  secret: "",
  category: "",
  proxyId: null,
  enabled: true,
};

const draftOf = (c: Client): Draft => ({
  name: c.name,
  kind: c.kind as ClientKind,
  url: c.base_url,
  allowHttp: c.allow_http,
  username: c.username ?? "",
  secret: "",
  category: c.category ?? "",
  proxyId: c.proxy_id ?? null,
  enabled: c.enabled,
});

function errorsOf(d: Draft, editing: Client | undefined) {
  const url = (() => {
    try {
      const u = new URL(d.url.trim());
      if (u.protocol === "http:" && !d.allowHttp) return "Use https, or allow plain http below.";
      if (u.protocol !== "https:" && u.protocol !== "http:") return "Use an https:// address.";
      return undefined;
    } catch {
      return "Enter the full address, starting with https://.";
    }
  })();
  // A stored key stays only while the address, login and proxy stay.
  const moved =
    !!editing &&
    (d.url.trim().replace(/\/+$/, "") !== editing.base_url.replace(/\/+$/, "") ||
      d.username.trim() !== (editing.username ?? "") ||
      d.proxyId !== (editing.proxy_id ?? null) ||
      (d.allowHttp && !editing.allow_http));
  const missingKey = (!editing || moved) && !d.secret && d.kind === "sabnzbd";
  return {
    name: !d.name.trim() || d.name.trim().length > NAME_MAX ? "Use 1–64 characters." : undefined,
    url,
    secret:
      d.secret.length > SECRET_MAX
        ? "Use at most 256 characters."
        : missingKey
          ? "Enter the API key (SABnzbd, Config, General)."
          : undefined,
    category:
      d.category.trim() && !CATEGORY.test(d.category.trim())
        ? "Use letters, digits, spaces and _ - . ( )."
        : undefined,
    moved,
  };
}

function ClientModal({ editing, onClose }: { editing: Client | undefined; onClose: () => void }) {
  const qc = useQueryClient();
  const initial = editing ? draftOf(editing) : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const e = errorsOf(draft, editing);
  const invalid = !!(e.name || e.url || e.secret || e.category);
  const save = useMutation({
    mutationFn: () => {
      const body = {
        name: draft.name.trim(),
        kind: draft.kind,
        base_url: draft.url.trim(),
        allow_http: draft.allowHttp,
        username: draft.kind === "nzbget" && draft.username.trim() ? draft.username.trim() : null,
        category: draft.category.trim() || null,
        enabled: draft.enabled,
        proxy_id: draft.proxyId,
        // Empty on an edit keeps the stored one; a new NZBGet may have no password at all.
        ...(draft.secret || !editing || e.moved ? { secret: draft.secret } : {}),
      };
      return editing
        ? unwrap(
            api.PUT("/api/v1/download-clients/{id}", {
              params: { path: { id: editing.id } },
              body,
            }),
          )
        : unwrap(api.POST("/api/v1/download-clients", { body }));
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: DOWNLOAD_CLIENTS });
      void qc.invalidateQueries({ queryKey: SEND_TARGETS });
      void qc.invalidateQueries({ queryKey: AUDIT });
      void qc.invalidateQueries({ queryKey: PROXIES });
      onClose();
    },
  });
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    save.reset();
  };
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const formId = "download-client-form";
  const sab = draft.kind === "sabnzbd";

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
      title={editing ? `Edit “${editing.name}”` : "Add a download client"}
      description="Sends the NZB to the client's own HTTP API. predatarr checks its certificate and never follows a redirect."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {editing ? "Save" : "Add client"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field label="Name" error={touched ? e.name : undefined}>
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              maxLength={NAME_MAX * 2}
              placeholder="SABnzbd"
              value={draft.name}
              onChange={(ev) => set({ name: ev.target.value })}
            />
          )}
        </Field>
        <Field label="Kind" hint={editing ? "A client keeps its kind." : undefined}>
          {(p) => (
            <select
              {...p}
              className={ui.select}
              disabled={!!editing}
              value={draft.kind}
              onChange={(ev) => set({ kind: ev.target.value as ClientKind })}
            >
              {(Object.keys(KIND_LABEL) as ClientKind[]).map((k) => (
                <option key={k} value={k}>
                  {KIND_LABEL[k]}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field
          label="Address"
          hint={sab ? "As in the browser, without /api." : "As in the browser, without /jsonrpc."}
          error={touched ? e.url : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              spellCheck={false}
              autoCapitalize="none"
              autoComplete="off"
              placeholder={sab ? "https://sab.lan:8090/sabnzbd" : "https://nzbget.lan:6789"}
              value={draft.url}
              onChange={(ev) => set({ url: ev.target.value })}
            />
          )}
        </Field>
        <Checkbox
          label="Allow plain http"
          hint="Only for a client on your own network: the key travels unencrypted."
          checked={draft.allowHttp}
          onChange={(allowHttp) => set({ allowHttp })}
        />
        {!sab && (
          <Field label="User name" hint="NZBGet's ControlUsername.">
            {(p) => (
              <input
                {...p}
                className={ui.input}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                placeholder="nzbget"
                value={draft.username}
                onChange={(ev) => set({ username: ev.target.value })}
              />
            )}
          </Field>
        )}
        <Field
          label={sab ? "API key" : "Password"}
          hint={
            editing
              ? e.moved
                ? "Enter it again: the address, login or proxy changed."
                : "Never shown again. Leave empty to keep the stored one."
              : sab
                ? "SABnzbd, Config, General, API Key."
                : "NZBGet's ControlPassword; leave empty if it has none."
          }
          error={touched ? e.secret : undefined}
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
              value={draft.secret}
              onChange={(ev) => set({ secret: ev.target.value })}
            />
          )}
        </Field>
        <Field
          label="Category (optional)"
          hint="The client's own category for what predatarr sends."
          error={touched ? e.category : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              spellCheck={false}
              autoCapitalize="none"
              autoComplete="off"
              value={draft.category}
              onChange={(ev) => set({ category: ev.target.value })}
            />
          )}
        </Field>
        <ProxyPicker
          legend="Send through"
          hint="If the proxy is down, nothing is sent: it never goes direct."
          value={draft.proxyId}
          onChange={(proxyId) => set({ proxyId })}
        />
        <Checkbox label="On" checked={draft.enabled} onChange={(enabled) => set({ enabled })} />
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

function ClientRow({ c, onEdit }: { c: Client; onEdit: (c: Client) => void }) {
  const qc = useQueryClient();
  const test = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/download-clients/{id}/test", { params: { path: { id: c.id } } })),
    onSettled: () => void qc.invalidateQueries({ queryKey: DOWNLOAD_CLIENTS }),
  });
  const last =
    c.last_error && (c.last_error_at ?? 0) >= (c.last_sent_at ?? 0) ? (
      <Chip tone="danger" wrap>
        Failed: {c.last_error}
      </Chip>
    ) : c.last_sent_at ? (
      <span>
        <Chip tone="ok">Sent</Chip> <RelTime at={c.last_sent_at} />
      </span>
    ) : (
      <span className={ui.hint}>Nothing sent yet</span>
    );
  return (
    <tr>
      <td>
        {c.name}
        {!c.enabled && (
          <>
            {" "}
            <Chip>Off</Chip>
          </>
        )}
        <code className={s.rowAddress}>{c.base_url}</code>
      </td>
      <td>{KIND_LABEL[c.kind as ClientKind] ?? c.kind}</td>
      <td>{c.category ?? <span className={ui.hint}>Default</span>}</td>
      <td>
        <div className={s.testResult} aria-live="polite">
          {test.data ? (
            test.data.ok ? (
              <span>
                <Chip tone="ok">Works</Chip> {test.data.message}
              </span>
            ) : (
              <Chip tone="danger" wrap>
                {test.data.message}
              </Chip>
            )
          ) : (
            last
          )}
          <ErrorText error={test.error} />
        </div>
      </td>
      <td>
        <div className={s.rowActions}>
          <Button size="sm" busy={test.isPending} onClick={() => test.mutate()}>
            Test
          </Button>
          <Button size="sm" onClick={() => onEdit(c)}>
            Edit
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="danger">
                Delete
              </Button>
            }
            title={`Delete “${c.name}”?`}
            description="Its key is deleted with it."
            confirmLabel="Delete client"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/download-clients/{id}", { params: { path: { id: c.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                void qc.invalidateQueries({ queryKey: SEND_TARGETS });
                void qc.invalidateQueries({ queryKey: PROXIES });
                await qc.invalidateQueries({ queryKey: DOWNLOAD_CLIENTS });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

export function DownloadClientsCard() {
  const q = useQuery({
    queryKey: DOWNLOAD_CLIENTS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/download-clients", { signal })),
  });
  const [dialog, setDialog] = useState<{ editing?: Client } | null>(null);
  return (
    <Card aria-labelledby="download-clients-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="download-clients-title" className={ui.cardTitle}>
            Download clients
          </h2>
          <p className={ui.hint}>
            SABnzbd or NZBGet, to send a saved NZB or a search result to. Until you add one there is
            no Send button anywhere. To send to Sonarr or Radarr instead, switch it on in the
            instance's settings.
          </p>
        </div>
        <Button onClick={() => setDialog({})}>
          <span aria-hidden="true">+</span> Add client
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the download clients"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && (
        <EmptyState title="No download client yet">
          The NZB library already keeps NZBs sealed in the database; a client is only for handing
          one on.
        </EmptyState>
      )}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Download clients">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Kind</th>
                <th scope="col">Category</th>
                <th scope="col">Last result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((c) => (
                <ClientRow
                  key={`${c.id}-${c.updated_at}`}
                  c={c}
                  onEdit={(editing) => setDialog({ editing })}
                />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {dialog && (
        <ClientModal
          key={dialog.editing?.id ?? "new"}
          editing={dialog.editing}
          onClose={() => setDialog(null)}
        />
      )}
    </Card>
  );
}
