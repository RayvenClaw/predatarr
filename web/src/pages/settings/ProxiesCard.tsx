import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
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
const SCHEMES: Scheme[] = ["socks5h", "socks5", "https", "http"];
const DEFAULT_PORT: Record<Scheme, string> = {
  socks5h: "1080",
  socks5: "1080",
  https: "443",
  http: "3128",
};

interface Draft {
  name: string;
  scheme: Scheme;
  host: string;
  port: string;
  username: string;
  password: string;
}

const EMPTY: Draft = {
  name: "",
  scheme: "socks5h",
  host: "",
  port: DEFAULT_PORT.socks5h,
  username: "",
  password: "",
};

function draftOf(p: Proxy): Draft {
  return {
    name: p.name,
    scheme: p.scheme,
    host: p.host,
    port: String(p.port),
    username: p.username ?? "",
    password: "",
  };
}

const portOf = (text: string) => {
  const n = Number(text);
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? n : undefined;
};

function errorsOf(d: Draft) {
  return {
    name: !d.name.trim() || d.name.trim().length > NAME_MAX ? "Use 1–64 characters." : undefined,
    host: !d.host.trim() ? "Enter the proxy's host." : undefined,
    port: portOf(d.port) === undefined ? "Use a port from 1 to 65535." : undefined,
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

function ProxyModal({ editing, onClose }: { editing: Proxy | undefined; onClose: () => void }) {
  const qc = useQueryClient();
  const initial = editing ? draftOf(editing) : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const e = errorsOf(draft);
  const invalid = Object.values(e).some(Boolean);
  const fields = () => ({
    scheme: draft.scheme,
    host: draft.host.trim(),
    port: portOf(draft.port) ?? 0,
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
      const body = { name: draft.name.trim(), ...fields() };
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
    if (!e.host && !e.port && !e.username && !e.password) test.mutate();
  }

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={editing ? `Edit “${editing.name}”` : "Add a proxy"}
      description="Indexers and Usenet traffic can go through it. Its login is stored encrypted."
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
              data-autofocus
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
              ? "A plain http proxy gets its login, and the requests of an http indexer, in the clear. Use it only on a network you trust."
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
                set({ scheme, port });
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
        <div className={s.pair}>
          <Field label="Host" error={show("host")}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="off"
                spellCheck={false}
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
        <div className={s.pair}>
          <Field label="User (optional)" error={show("username")}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="off"
                spellCheck={false}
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
              <input
                {...p}
                className={ui.input}
                type="password"
                name="proxy_password"
                autoComplete="new-password"
                spellCheck={false}
                placeholder={editing?.has_password ? "unchanged" : ""}
                value={draft.password}
                onChange={(ev) => set({ password: ev.target.value })}
              />
            )}
          </Field>
        </div>
        <div className={s.testResult} aria-live="polite">
          {test.data && <Outcome result={test.data} />}
          <ErrorText error={test.error} />
        </div>
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

function ProxyRow({ p, onEdit }: { p: Proxy; onEdit: (p: Proxy) => void }) {
  const qc = useQueryClient();
  const test = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/proxies/test", { body: { id: p.id } })),
    onSettled: () => void qc.invalidateQueries({ queryKey: PROXIES }),
  });
  const uses = [
    ...(p.usenet ? ["Usenet"] : []),
    ...(p.indexers > 0 ? [`${p.indexers} ${p.indexers === 1 ? "indexer" : "indexers"}`] : []),
  ];
  return (
    <tr>
      <td>{p.name}</td>
      <td>
        <code>
          {p.scheme}://{p.host}:{p.port}
        </code>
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
            Save a proxy here and test it, then choose it for an indexer on the Indexers page, or
            for all Usenet traffic below.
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
                <th scope="col">Address</th>
                <th scope="col">Used by</th>
                <th scope="col">Test result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((p) => (
                <ProxyRow key={p.id} p={p} onEdit={(editing) => setDialog({ editing })} />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      <UsenetProxy />
      <p className={ui.hint}>
        Test asks <code>www.cloudflare.com</code> which address the request came from. Nothing else
        calls that site.
      </p>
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
