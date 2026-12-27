import { SecretInput } from "../../components/SecretInput";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  addressOf,
  PROXIES,
  ProxyPicker,
  SCHEME_LABEL,
  useProxies,
  type Proxy,
} from "../../components/ProxyPicker";
import {
  Button,
  Card,
  Chip,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  Table,
  ui,
} from "../../components/ui";
import { indexerKeys } from "../indexers/queries";
import { AUDIT } from "./queries";
import { STREAM_SETTINGS } from "./UsenetCard";
import s from "./Usenet.module.css";

type Scheme = Proxy["scheme"];
type TestResult = Schemas["ProxyTestResult"];

const NAME_MAX = 64;
const CRED_MAX = 255;
const CONFIG_MAX = 64 * 1024;
const SCHEMES: Scheme[] = ["socks5h", "socks5", "https", "http", "wireguard", "openvpn"];
const DEFAULT_PORT: Record<Scheme, string> = {
  socks5h: "1080",
  socks5: "1080",
  https: "443",
  http: "3128",
  wireguard: "",
  openvpn: "",
};

const isVpn = (scheme: Scheme) => scheme === "wireguard" || scheme === "openvpn";

interface Draft {
  name: string;
  scheme: Scheme;
  host: string;
  port: string;
  username: string;
  password: string;
  config: string;
  /** The VPN that takes over while this one does not answer or has no internet. */
  backup: number | null;
}

const EMPTY: Draft = {
  name: "",
  scheme: "socks5h",
  host: "",
  port: DEFAULT_PORT.socks5h,
  username: "",
  password: "",
  config: "",
  backup: null,
};

function draftOf(p: Proxy): Draft {
  return {
    name: p.name,
    scheme: p.scheme,
    host: p.host,
    port: String(p.port),
    username: p.username ?? "",
    password: "",
    config: "",
    backup: p.backup_id ?? null,
  };
}

const portOf = (text: string) => {
  const n = Number(text);
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? n : undefined;
};

function errorsOf(d: Draft, stored: boolean) {
  const vpn = isVpn(d.scheme);
  return {
    name: !d.name.trim() || d.name.trim().length > NAME_MAX ? "Use 1–64 characters." : undefined,
    host: !vpn && !d.host.trim() ? "Enter the proxy's host." : undefined,
    port: !vpn && portOf(d.port) === undefined ? "Use a port from 1 to 65535." : undefined,
    config: !vpn
      ? undefined
      : d.config.length > CONFIG_MAX
        ? "A config is at most 64 KiB."
        : !d.config.trim() && !stored
          ? "Paste the config, or choose its file."
          : undefined,
    username: d.username.length > CRED_MAX ? "Use at most 255 characters." : undefined,
    password:
      d.password.length > CRED_MAX
        ? "Use at most 255 characters."
        : d.password && !d.username.trim()
          ? "A password needs a user."
          : undefined,
  };
}

/** The address that came out, or what went wrong. */
function Outcome({ result }: { result: TestResult }) {
  if (!result.ok) return <Chip tone="danger">{result.message}</Chip>;
  return (
    <span>
      <Chip tone="ok">Works</Chip>
      {result.exit_ip && (
        <>
          {" "}
          Requests leave from <code>{result.exit_ip}</code>
        </>
      )}
      {result.latency_ms != null && ` in ${result.latency_ms} ms`}
    </span>
  );
}

/** A VPN's whole config, pasted or read from its file. It stays in the browser until saved. */
function VpnConfig({
  scheme,
  stored,
  value,
  error,
  onChange,
}: {
  scheme: Scheme;
  stored: boolean;
  value: string;
  error: string | undefined;
  onChange: (config: string) => void;
}) {
  const [unread, setUnread] = useState<string | null>(null);
  const wireguard = scheme === "wireguard";
  return (
    <>
      <Field
        label={wireguard ? "WireGuard config" : "OpenVPN config"}
        hint={
          stored
            ? "A config is stored, and never shown again. Paste a new one to replace it."
            : wireguard
              ? "The whole .conf your provider gave you, with its keys. One [Peer]. Scripts in it never run."
              : "The whole .ovpn, with certificates and keys inline. Scripts in it never run, and files it names are not opened. tun only; needs an AES-GCM or ChaCha20 data cipher."
        }
        error={error}
      >
        {(p) => (
          <textarea
            {...p}
            className={`${ui.input} ${s.pem}`}
            spellCheck={false}
            autoCapitalize="none"
            autoComplete="off"
            value={value}
            onChange={(ev) => onChange(ev.target.value)}
          />
        )}
      </Field>
      <Field label="Or choose its file" error={unread ?? undefined}>
        {(p) => (
          <input
            {...p}
            type="file"
            accept={wireguard ? ".conf,text/plain" : ".ovpn,.conf,text/plain"}
            onChange={(ev) => {
              const file = ev.target.files?.[0];
              // Emptied at once: a browser fires no change for the file the picker already holds.
              ev.target.value = "";
              setUnread(null);
              if (!file) return;
              // Checked before it is read: a file of any size would otherwise fill the form.
              if (file.size > CONFIG_MAX) return setUnread("A config is at most 64 KiB.");
              file.text().then(onChange, () => setUnread("That file could not be read."));
            }}
          />
        )}
      </Field>
    </>
  );
}

/** Which saved VPN stands in for this one. */
function BackupVpn({
  self,
  value,
  onChange,
}: {
  self: number | undefined;
  value: number | null;
  onChange: (backup: number | null) => void;
}) {
  const others = (useProxies().data ?? []).filter((p) => isVpn(p.scheme) && p.id !== self);
  return (
    <Field
      label="Backup VPN"
      hint={
        others.length === 0
          ? "To have a second VPN take over when this one stops answering, save that one first."
          : "Takes over while this VPN does not answer or has no internet, and hands back once it does. With both down, nothing goes out. After a failed connection, predatarr tries 1.1.1.1 and 9.9.9.9 through the VPN to see whether it has internet."
      }
    >
      {(p) => (
        <select
          {...p}
          className={ui.select}
          disabled={others.length === 0}
          value={value ?? ""}
          onChange={(ev) => onChange(ev.target.value ? Number(ev.target.value) : null)}
        >
          <option value="">None</option>
          {others.map((o) => (
            <option key={o.id} value={o.id}>
              {o.name}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

function ProxyModal({ editing, onClose }: { editing: Proxy | undefined; onClose: () => void }) {
  const qc = useQueryClient();
  const initial = editing ? draftOf(editing) : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const vpn = isVpn(draft.scheme);
  // The config stays on the server: an edit that changes nothing else sends none.
  const e = errorsOf(draft, editing?.scheme === draft.scheme);
  const invalid = Object.values(e).some(Boolean);
  const fields = () => ({
    scheme: draft.scheme,
    ...(vpn
      ? { ...(draft.config.trim() ? { config: draft.config } : {}) }
      : { host: draft.host.trim(), port: portOf(draft.port) ?? 0 }),
    username: draft.username.trim() || undefined,
    ...(draft.password ? { password: draft.password } : {}),
  });
  const test = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/proxies/test", {
          body: { ...fields(), ...(editing ? { id: editing.id } : {}) },
        }),
      ),
  });
  const save = useMutation({
    mutationFn: () => {
      const body = {
        name: draft.name.trim(),
        ...fields(),
        ...(vpn ? { backup_id: draft.backup } : {}),
      };
      return editing
        ? unwrap(api.PUT("/api/v1/proxies/{id}", { params: { path: { id: editing.id } }, body }))
        : unwrap(api.POST("/api/v1/proxies", { body }));
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: PROXIES });
      void qc.invalidateQueries({ queryKey: AUDIT });
      onClose();
    },
  });
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    test.reset();
    save.reset();
  };
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const show = <K extends keyof typeof e>(k: K) => (touched ? e[k] : undefined);
  const formId = "proxy-form";

  function submit(ev: FormEvent) {
    ev.preventDefault();
    setTouched(true);
    if (!invalid) save.mutate();
  }

  function runTest() {
    setTouched(true);
    if (!e.host && !e.port && !e.config && !e.username && !e.password) test.mutate();
  }

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={editing ? `Edit “${editing.name}”` : "Add a proxy"}
      description="Indexers and Usenet traffic can go through it. Its login and any VPN config are stored encrypted."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button busy={test.isPending} onClick={runTest}>
            Test
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {editing ? "Save" : "Add proxy"}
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
              placeholder="VPN gateway"
              value={draft.name}
              onChange={(ev) => set({ name: ev.target.value })}
            />
          )}
        </Field>
        <Field
          label="Type"
          hint={
            draft.scheme === "http"
              ? "A plain HTTP proxy gets its login, and the requests of an HTTP indexer, in the clear. Use it only on a network you trust."
              : vpn
                ? "predatarr runs this VPN itself, for what you send through it. The rest of the host stays off it, and no extra container permissions are needed."
                : undefined
          }
        >
          {(p) => (
            <select
              {...p}
              className={ui.select}
              value={draft.scheme}
              onChange={(ev) => {
                const scheme = ev.target.value as Scheme;
                const port =
                  draft.port === DEFAULT_PORT[draft.scheme] ? DEFAULT_PORT[scheme] : draft.port;
                set({
                  scheme,
                  port,
                  ...(scheme === "wireguard" ? { username: "", password: "" } : {}),
                });
              }}
            >
              {SCHEMES.map((scheme) => (
                <option key={scheme} value={scheme}>
                  {SCHEME_LABEL[scheme]}
                </option>
              ))}
            </select>
          )}
        </Field>
        {vpn && (
          <VpnConfig
            scheme={draft.scheme}
            stored={editing?.scheme === draft.scheme}
            value={draft.config}
            error={show("config")}
            onChange={(config) => set({ config })}
          />
        )}
        {!vpn && (
          <div className={s.pair}>
            <Field label="Host" error={show("host")}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  placeholder="proxy.example.com"
                  value={draft.host}
                  onChange={(ev) => set({ host: ev.target.value })}
                />
              )}
            </Field>
            <Field label="Port" error={show("port")}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={draft.port}
                  onChange={(ev) => set({ port: ev.target.value })}
                />
              )}
            </Field>
          </div>
        )}
        {draft.scheme !== "wireguard" && (
          <div className={s.pair}>
            <Field label="User (optional)" error={show("username")}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  value={draft.username}
                  onChange={(ev) => set({ username: ev.target.value })}
                />
              )}
            </Field>
            <Field
              label="Password"
              hint={
                editing?.has_password
                  ? "A password is stored, and kept for the same user and host. Leave this empty to keep it."
                  : undefined
              }
              error={show("password")}
            >
              {(p) => (
                <SecretInput
                  {...p}
                  name="proxy_password"
                  placeholder={editing?.has_password ? "unchanged" : ""}
                  value={draft.password}
                  onChange={(ev) => set({ password: ev.target.value })}
                />
              )}
            </Field>
          </div>
        )}
        {vpn && (
          <BackupVpn
            self={editing?.id}
            value={draft.backup}
            onChange={(backup) => set({ backup })}
          />
        )}
        <div className={s.testResult} aria-live="polite">
          {test.data && <Outcome result={test.data} />}
          <ErrorText error={test.error} />
        </div>
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

function ProxyRow({
  p,
  backup,
  onEdit,
}: {
  p: Proxy;
  backup: string | undefined;
  onEdit: (p: Proxy) => void;
}) {
  const qc = useQueryClient();
  const test = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/proxies/test", { body: { id: p.id } })),
    onSettled: () => void qc.invalidateQueries({ queryKey: PROXIES }),
  });
  const uses = [
    ...(p.usenet ? ["Usenet"] : []),
    ...(p.indexers > 0 ? [`${p.indexers} ${p.indexers === 1 ? "indexer" : "indexers"}`] : []),
    // Deleting is refused while any of these is left, so the list names them all.
    ...(p.notify_channels > 0
      ? [`${p.notify_channels} notification ${p.notify_channels === 1 ? "channel" : "channels"}`]
      : []),
    ...(p.download_clients > 0
      ? [`${p.download_clients} download ${p.download_clients === 1 ? "client" : "clients"}`]
      : []),
    ...(p.backup_for > 0
      ? [`backup of ${p.backup_for} ${p.backup_for === 1 ? "VPN" : "VPNs"}`]
      : []),
  ];
  return (
    <tr>
      <td>
        {p.name}
        <code className={s.rowAddress}>{addressOf(p)}</code>
        {backup !== undefined && (
          <div className={ui.hint}>
            Backup: {backup}
            {p.on_backup && (
              <>
                {" "}
                <Chip tone="warn">In use now</Chip>
              </>
            )}
          </div>
        )}
      </td>
      <td>{uses.join(", ") || "Nothing yet"}</td>
      <td>
        <div className={s.testResult} aria-live="polite">
          {test.data ? (
            <Outcome result={test.data} />
          ) : p.last_test_ok === true ? (
            <span>
              <Chip tone="ok">Works</Chip>
              {p.last_exit_ip && (
                <>
                  {" "}
                  <code>{p.last_exit_ip}</code>
                </>
              )}
            </span>
          ) : p.last_test_ok === false ? (
            <Chip tone="danger">Test failed</Chip>
          ) : (
            <span className={ui.hint}>Not tested</span>
          )}
          <ErrorText error={test.error} />
        </div>
      </td>
      <td>
        <div className={s.rowActions}>
          <Button size="sm" busy={test.isPending} onClick={() => test.mutate()}>
            Test
          </Button>
          <Button size="sm" onClick={() => onEdit(p)}>
            Edit
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="danger">
                Delete
              </Button>
            }
            title={`Delete “${p.name}”?`}
            description="A proxy that something still goes through cannot be deleted: that traffic would go out directly."
            confirmLabel="Delete proxy"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/proxies/{id}", { params: { path: { id: p.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                await qc.invalidateQueries({ queryKey: PROXIES });
                await qc.invalidateQueries({ queryKey: indexerKeys.all });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

/** The one proxy every Usenet connection takes (SPEC §7.11). */
function UsenetProxy() {
  const qc = useQueryClient();
  const q = useQuery({
    queryKey: STREAM_SETTINGS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/usenet/settings", { signal })),
  });
  const save = useMutation({
    mutationFn: (proxy_id: number | null) =>
      unwrap(api.PATCH("/api/v1/usenet/settings", { body: { proxy_id } })),
    onSuccess: (data) => {
      qc.setQueryData(STREAM_SETTINGS, data);
      void qc.invalidateQueries({ queryKey: PROXIES });
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  if (q.isError && !q.data)
    return (
      <ErrorState
        title="Could not load the Usenet proxy"
        error={q.error}
        onRetry={() => void q.refetch()}
      />
    );
  if (!q.data) return null;
  return (
    <>
      <ProxyPicker
        legend="Usenet traffic"
        hint="Every stream and video download reads from your providers through this proxy, and fetches its NZB through it when the indexer has no proxy of its own. If the proxy is down, they fail: they never go direct. Changing it stops running streams."
        value={q.data.proxy_id ?? null}
        disabled={save.isPending}
        onChange={(id) => save.mutate(id)}
      />
      <ErrorText error={save.error} />
    </>
  );
}

export function ProxiesCard() {
  const q = useProxies();
  const [dialog, setDialog] = useState<{ editing?: Proxy } | null>(null);
  return (
    <Card aria-labelledby="proxies-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="proxies-title" className={ui.cardTitle}>
            Proxies
          </h2>
          <p className={ui.hint}>
            Save a proxy or a WireGuard or OpenVPN connection here and test it, then choose it for
            an indexer on the Indexers page, or for all Usenet traffic below.
          </p>
        </div>
        <Button onClick={() => setDialog({})}>
          <span aria-hidden="true">+</span> Add proxy
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the proxies"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && (
        <EmptyState title="No proxy yet">
          Everything predatarr fetches goes out directly until you add one.
        </EmptyState>
      )}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Proxies">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Used by</th>
                <th scope="col">Test result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((p) => (
                // By update too: an edit wipes the test result on the server, so a row's own goes with it.
                <ProxyRow
                  key={`${p.id}-${p.updated_at}`}
                  p={p}
                  backup={q.data.find((b) => b.id === p.backup_id)?.name}
                  onEdit={(editing) => setDialog({ editing })}
                />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {/* About the Test buttons above, so it stands with the table and not under the picker. */}
      <p className={cx(ui.hint, s.tableNote)}>
        Test asks <code>www.cloudflare.com</code> which address the request came from. Nothing else
        calls that site.
      </p>
      <div className={s.section}>
        <UsenetProxy />
      </div>
      {dialog && (
        <ProxyModal
          key={dialog.editing?.id ?? "new"}
          editing={dialog.editing}
          onClose={() => setDialog(null)}
        />
      )}
    </Card>
  );
}
