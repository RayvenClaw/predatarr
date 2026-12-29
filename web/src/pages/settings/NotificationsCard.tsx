/**
 * Where predatarr sends word of what needs a look (docs/specs/notifications.md): ntfy, a webhook or
 * email. A channel's address, token, password and recipients go to the server and are never shown
 * again; the list shows only the server it sends to.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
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
import { AUDIT } from "./queries";
import s from "./Usenet.module.css";

type Channel = Schemas["ChannelOut"];
type Kind = Schemas["Kind"];
type ChannelKind = "ntfy" | "webhook" | "email";
type TestResult = Schemas["NotifyTestResult"];

export const CHANNELS = ["notifications"] as const;

const NAME_MAX = 64;
const SECRET_MAX = 512;
const RECIPIENTS_MAX = 10;

/** Every event, in the order the dialog lists them, with what it means. */
export const EVENTS: { kind: Kind; label: string }[] = [
  { kind: "items_exhausted", label: "Items used every search attempt" },
  { kind: "items_fixed", label: "Items now meet their target after a hunt or a Bazarr search" },
  { kind: "queue_action", label: "Queue automation proposed or took an import or removal" },
  { kind: "usenet_paused", label: "A Usenet provider was paused after repeated failures" },
  { kind: "usenet_back", label: "A paused Usenet provider answers again" },
  { kind: "backup_failed", label: "A scheduled database snapshot failed" },
  { kind: "login_locked", label: "Sign-in or two-factor codes were locked" },
  { kind: "discovery_proposed", label: "Discovery found titles to approve" },
  { kind: "queue_no_progress", label: "A download in the queue made no progress for a while" },
  { kind: "integrity_failed", label: "The database integrity check found damage" },
  { kind: "disk_low", label: "Free disk space on the data volume is low" },
  { kind: "library_rotted", label: "A saved NZB is partly or wholly gone from Usenet" },
  { kind: "instance_paused", label: "An instance refused the API key or stopped answering" },
  { kind: "instance_back", label: "An instance accepted its key again or answers again" },
  { kind: "indexer_disabled", label: "An indexer refused the credentials" },
  { kind: "arr_health_gate", label: "An *arr's health list holds automatic searches back" },
  { kind: "library_held", label: "A sync was not applied: far fewer items or many files gone" },
  { kind: "certificate_expiring", label: "The TLS certificate ends within 14 days" },
  { kind: "download_client_held", label: "A download client is paused or out of disk space" },
  {
    kind: "account_expiring",
    label: "An indexer or Usenet account nears the end date you entered",
  },
];

const KIND_LABEL: Record<ChannelKind, string> = {
  ntfy: "ntfy",
  webhook: "Webhook",
  email: "Email",
};

interface Draft {
  name: string;
  kind: ChannelKind;
  events: Kind[];
  enabled: boolean;
  allowHttp: boolean;
  proxyId: number | null;
  url: string;
  secret: string;
  host: string;
  port: string;
  /** `""` on an edit: the stored choice is never shown, so none is picked until one is. */
  security: "" | "tls" | "starttls";
  username: string;
  password: string;
  from: string;
  to: string;
}

const EMPTY: Draft = {
  name: "",
  kind: "ntfy",
  events: ["usenet_paused", "backup_failed", "login_locked"],
  enabled: true,
  allowHttp: false,
  proxyId: null,
  url: "",
  secret: "",
  host: "",
  port: "465",
  security: "tls",
  username: "",
  password: "",
  from: "",
  to: "",
};

const draftOf = (c: Channel): Draft => ({
  ...EMPTY,
  name: c.name,
  kind: c.kind as ChannelKind,
  events: c.events,
  enabled: c.enabled,
  allowHttp: c.allow_http,
  proxyId: c.proxy_id ?? null,
  port: "",
  security: "",
});

const recipients = (text: string) =>
  text
    .split(/[\s,;]+/)
    .map((a) => a.trim())
    .filter(Boolean);

const ADDRESS = /^[^\s@<>,;"()[\]\\]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$/;

/** Whether any setting of the kind was typed: on an edit, none typed keeps the stored ones. */
function typed(d: Draft) {
  return d.kind === "email"
    ? [d.host, d.port, d.security, d.username, d.password, d.from, d.to].some((v) => v.trim())
    : [d.url, d.secret].some((v) => v.trim());
}

function errorsOf(d: Draft, stored: boolean) {
  const keep = stored && !typed(d);
  const port = Number(d.port);
  const to = recipients(d.to);
  const url = (() => {
    if (keep || d.kind === "email") return undefined;
    try {
      const u = new URL(d.url.trim());
      if (u.protocol === "http:" && !d.allowHttp) return "Use HTTPS, or allow plain HTTP below.";
      if (u.protocol !== "https:" && u.protocol !== "http:") return "Use an https:// address.";
      if (d.kind === "ntfy" && u.pathname.replace(/\//g, "") === "")
        return "Add the topic, as in https://ntfy.sh/my-topic.";
      return undefined;
    } catch {
      return "Enter the full address, starting with https://.";
    }
  })();
  const mail = !keep && d.kind === "email";
  return {
    name: !d.name.trim() || d.name.trim().length > NAME_MAX ? "Use 1–64 characters." : undefined,
    events: d.events.length === 0 ? "Choose at least one event." : undefined,
    url,
    secret: d.secret.length > SECRET_MAX ? "Use at most 512 characters." : undefined,
    host: mail && !d.host.trim() ? "Enter the mail server." : undefined,
    port:
      mail && !(Number.isInteger(port) && port >= 1 && port <= 65535)
        ? "Use a port from 1 to 65535."
        : undefined,
    security: mail && !d.security ? "Choose the encryption." : undefined,
    login:
      mail && !!d.username.trim() !== !!d.password
        ? "Give the login and its password, or neither."
        : undefined,
    from: mail && !ADDRESS.test(d.from.trim()) ? "Enter the sender address." : undefined,
    to:
      mail && (to.length === 0 || to.length > RECIPIENTS_MAX || !to.every((a) => ADDRESS.test(a)))
        ? "Give 1–10 addresses, one per line."
        : undefined,
  };
}

function configOf(d: Draft): Schemas["Config"] {
  switch (d.kind) {
    case "ntfy":
      return { kind: "ntfy", url: d.url.trim(), ...(d.secret ? { token: d.secret } : {}) };
    case "webhook":
      return { kind: "webhook", url: d.url.trim(), ...(d.secret ? { secret: d.secret } : {}) };
    case "email":
      return {
        kind: "email",
        host: d.host.trim(),
        port: Number(d.port),
        // Never "" here: errorsOf refuses a typed mail config without one.
        security: d.security || "tls",
        ...(d.username.trim() ? { username: d.username.trim(), password: d.password } : {}),
        from: d.from.trim(),
        to: recipients(d.to),
      };
  }
}

function Outcome({ result }: { result: TestResult }) {
  return result.ok ? (
    <span>
      <Chip tone="ok">Sent</Chip> {result.message}
    </span>
  ) : (
    <Chip tone="danger" wrap>
      {result.message}
    </Chip>
  );
}

function ChannelModal({ editing, onClose }: { editing: Channel | undefined; onClose: () => void }) {
  const qc = useQueryClient();
  const initial = editing ? draftOf(editing) : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const e = errorsOf(draft, !!editing);
  const invalid = Object.values(e).some(Boolean);
  const save = useMutation({
    mutationFn: () => {
      const body = {
        name: draft.name.trim(),
        events: draft.events,
        enabled: draft.enabled,
        allow_http: draft.allowHttp,
        proxy_id: draft.proxyId,
        ...(!editing || typed(draft) ? { config: configOf(draft) } : {}),
      };
      return editing
        ? unwrap(
            api.PUT("/api/v1/notifications/{id}", { params: { path: { id: editing.id } }, body }),
          )
        : unwrap(api.POST("/api/v1/notifications", { body }));
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: CHANNELS });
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
  const show = <K extends keyof typeof e>(k: K) => (touched ? e[k] : undefined);
  const formId = "notify-form";
  const eventsError = useId();
  const stored = editing
    ? "Stored settings are never shown again. Leave these empty to keep them, or fill in all of them to replace them."
    : undefined;

  function submit(ev: FormEvent) {
    ev.preventDefault();
    setTouched(true);
    if (!invalid) save.mutate();
  }

  const input = (
    key: "url" | "secret" | "host" | "port" | "username" | "password" | "from",
    label: string,
    extra: { type?: string; placeholder?: string; hint?: string; error?: string } = {},
  ) => (
    <Field label={label} hint={extra.hint} error={extra.error}>
      {(p) => (
        <input
          {...p}
          className={ui.input}
          type={extra.type ?? "text"}
          autoComplete={extra.type === "password" ? "new-password" : "off"}
          spellCheck={false}
          autoCapitalize="none"
          placeholder={extra.placeholder ?? (editing ? "unchanged" : "")}
          value={draft[key]}
          onChange={(ev) => set({ [key]: ev.target.value })}
        />
      )}
    </Field>
  );

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={editing ? `Edit “${editing.name}”` : "Add a notification channel"}
      description="Messages hold counts and instance names only: never a release, title, provider, user or address."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {editing ? "Save" : "Add channel"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field label="Name" error={show("name")}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              maxLength={NAME_MAX * 2}
              placeholder="My phone"
              value={draft.name}
              onChange={(ev) => set({ name: ev.target.value })}
            />
          )}
        </Field>
        <Field label="Kind" hint={editing ? "A channel keeps its kind." : undefined}>
          {(p) => (
            <select
              {...p}
              className={ui.select}
              disabled={!!editing}
              value={draft.kind}
              onChange={(ev) => set({ kind: ev.target.value as ChannelKind })}
            >
              {(Object.keys(KIND_LABEL) as ChannelKind[]).map((k) => (
                <option key={k} value={k}>
                  {KIND_LABEL[k]}
                </option>
              ))}
            </select>
          )}
        </Field>
        {draft.kind !== "email" ? (
          <>
            {input("url", draft.kind === "ntfy" ? "Topic address" : "Address", {
              placeholder: editing
                ? "unchanged"
                : draft.kind === "ntfy"
                  ? "https://ntfy.sh/a-long-random-topic"
                  : "https://example.com/hook",
              hint:
                stored ??
                (draft.kind === "ntfy"
                  ? "On ntfy.sh anyone who knows the topic can read it: use a long random one, or a token."
                  : "Gets a JSON POST of each message."),
              error: show("url"),
            })}
            {input(
              "secret",
              draft.kind === "ntfy" ? "Access token (optional)" : "Signing secret (optional)",
              {
                type: "password",
                hint:
                  draft.kind === "webhook"
                    ? "Signs each body: X-Predatarr-Signature is sha256= and the HMAC-SHA256 of the timestamp, a dot and the body."
                    : undefined,
                error: show("secret"),
              },
            )}
            <Checkbox
              label="Allow plain HTTP"
              hint="Only for a server on your own network: the message travels unencrypted."
              checked={draft.allowHttp}
              onChange={(allowHttp) => set({ allowHttp })}
            />
          </>
        ) : (
          <>
            {stored && <p className={ui.hint}>{stored}</p>}
            <div className={s.pair}>
              {input("host", "Mail server", {
                placeholder: editing ? "unchanged" : "smtp.example.com",
                error: show("host"),
              })}
              {input("port", "Port", {
                placeholder: editing ? "unchanged" : "465",
                error: show("port"),
              })}
            </div>
            <Field
              label="Encryption"
              hint="There is no unencrypted choice."
              error={show("security")}
            >
              {(p) => (
                <select
                  {...p}
                  className={ui.select}
                  value={draft.security}
                  onChange={(ev) => {
                    const security = ev.target.value as Draft["security"];
                    const port =
                      draft.port === (draft.security === "tls" ? "465" : "587")
                        ? security === "tls"
                          ? "465"
                          : "587"
                        : draft.port;
                    set({ security, port });
                  }}
                >
                  {editing && <option value="">Unchanged</option>}
                  <option value="tls">TLS (usually port 465)</option>
                  <option value="starttls">STARTTLS (usually port 587)</option>
                </select>
              )}
            </Field>
            <div className={s.pair}>
              {input("username", "Login (optional)", { error: show("login") })}
              {input("password", "Password", { type: "password" })}
            </div>
            {input("from", "From", {
              placeholder: editing ? "unchanged" : "predatarr@example.com",
              error: show("from"),
            })}
            <Field label="To" hint="1–10 addresses, one per line." error={show("to")}>
              {(p) => (
                <textarea
                  {...p}
                  className={ui.input}
                  rows={3}
                  spellCheck={false}
                  autoCapitalize="none"
                  placeholder={editing ? "unchanged" : "me@example.com"}
                  value={draft.to}
                  onChange={(ev) => set({ to: ev.target.value })}
                />
              )}
            </Field>
          </>
        )}
        <fieldset
          className={ui.fieldset}
          aria-describedby={show("events") ? eventsError : undefined}
        >
          <legend>Tell about</legend>
          {EVENTS.map(({ kind, label }) => (
            <Checkbox
              key={kind}
              label={label}
              checked={draft.events.includes(kind)}
              onChange={(on) =>
                set({
                  events: on ? [...draft.events, kind] : draft.events.filter((k) => k !== kind),
                })
              }
            />
          ))}
          {show("events") && (
            <p id={eventsError} className={ui.fieldError}>
              {show("events")}
            </p>
          )}
        </fieldset>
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

function ChannelRow({ c, onEdit }: { c: Channel; onEdit: (c: Channel) => void }) {
  const qc = useQueryClient();
  const test = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/notifications/{id}/test", { params: { path: { id: c.id } } })),
    onSettled: () => void qc.invalidateQueries({ queryKey: CHANNELS }),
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
        <code className={s.rowAddress}>{c.summary}</code>
      </td>
      <td>{KIND_LABEL[c.kind as ChannelKind] ?? c.kind}</td>
      <td className={s.nowrap}>
        {c.events.length} of {EVENTS.length}
      </td>
      <td>
        <div className={s.testResult} aria-live="polite">
          {test.data ? <Outcome result={test.data} /> : last}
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
            description="Its settings are deleted with it."
            confirmLabel="Delete channel"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/notifications/{id}", { params: { path: { id: c.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                void qc.invalidateQueries({ queryKey: PROXIES });
                await qc.invalidateQueries({ queryKey: CHANNELS });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

export function NotificationsCard() {
  const q = useQuery({
    queryKey: CHANNELS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/notifications", { signal })),
  });
  const [dialog, setDialog] = useState<{ editing?: Channel } | null>(null);
  return (
    <Card aria-labelledby="notifications-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="notifications-title" className={ui.cardTitle}>
            Notifications
          </h2>
          <p className={ui.hint}>
            Word of what needs a look, by ntfy, a webhook or email. A burst becomes one message with
            a count, and the same news comes at most every ten minutes.
          </p>
        </div>
        <Button onClick={() => setDialog({})}>
          <span aria-hidden="true">+</span> Add channel
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the notification channels"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && (
        <EmptyState title="No channel yet">
          Until you add one, what needs a look shows only here in the app.
        </EmptyState>
      )}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Notification channels">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Kind</th>
                <th scope="col">Events</th>
                <th scope="col">Last result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((c) => (
                <ChannelRow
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
        <ChannelModal
          key={dialog.editing?.id ?? "new"}
          editing={dialog.editing}
          onClose={() => setDialog(null)}
        />
      )}
    </Card>
  );
}
