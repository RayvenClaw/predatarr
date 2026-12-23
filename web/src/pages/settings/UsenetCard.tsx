import { SecretInput } from "../../components/SecretInput";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, ApiError, unwrap, type Schemas } from "../../api/client";
import {
  Alert,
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
  Select,
  ui,
  cx,
  Table,
} from "../../components/ui";
import { AccountEndField, AccountEndNote, accountEndError } from "../../components/AccountEnd";
import { plural } from "../../lib/format";
import { wholeText } from "../indexers/queries";
import { AUDIT } from "./queries";
import s from "./Usenet.module.css";

type Provider = Schemas["ProviderOut"];
type TestOut = Schemas["TestOut"];

export const USENET_PROVIDERS = ["usenet", "providers"] as const;
export const USENET_GUIDE = ["usenet", "guide"] as const;

const NAME_MAX = 64;
const CRED_MAX = 256;
const DEFAULT_PORT = "563";

interface Draft {
  name: string;
  host: string;
  port: string;
  username: string;
  password: string;
  connections: string;
  depth: string;
  backup: boolean;
  enabled: boolean;
  ca: string;
  removeCa: boolean;
  /** `YYYY-MM-DD`, or empty for none. */
  accountEnd: string;
}

const EMPTY: Draft = {
  name: "",
  host: "",
  port: DEFAULT_PORT,
  username: "",
  password: "",
  connections: "8",
  depth: "2",
  backup: false,
  enabled: true,
  ca: "",
  removeCa: false,
  accountEnd: "",
};

function draftOf(p: Provider): Draft {
  return {
    name: p.name,
    host: p.host,
    port: String(p.port),
    username: p.username,
    password: "",
    connections: String(p.max_connections),
    depth: String(p.pipeline_depth),
    backup: p.priority === 1,
    enabled: p.enabled,
    ca: "",
    removeCa: false,
    accountEnd: p.account_ends_on ?? "",
  };
}

const intIn = (v: string, min: number, max: number) => {
  const n = Number(v);
  return v.trim() !== "" && Number.isInteger(n) && n >= min && n <= max ? n : undefined;
};

/** The same limits the server enforces; the server's answer still has the last word. */
function errorsOf(d: Draft, editing: Provider | undefined) {
  const name = d.name.trim();
  const host = d.host.trim();
  const moved =
    !!editing &&
    (host !== editing.host ||
      d.port !== String(editing.port) ||
      d.username !== editing.username ||
      (!d.removeCa && !!d.ca.trim()));
  return {
    name: !name || name.length > NAME_MAX ? `Use 1–${NAME_MAX} characters.` : undefined,
    host:
      !host || /[\s/@]|:\/\//.test(host) || /^[^:]*:[^:]*$/.test(host)
        ? "Use a host name or an IP address, without https://, a port or a path."
        : undefined,
    port: intIn(d.port, 1, 65535) === undefined ? wholeText(1, 65535) : undefined,
    username:
      !d.username || d.username.length > CRED_MAX ? `Use 1–${CRED_MAX} characters.` : undefined,
    password:
      d.password.length > CRED_MAX
        ? `Use at most ${CRED_MAX} characters.`
        : !editing && !d.password
          ? "Enter the account password."
          : moved && !d.password
            ? "Enter the password again: the server, user name or certificate changed."
            : undefined,
    connections: intIn(d.connections, 1, 100) === undefined ? wholeText(1, 100) : undefined,
    accountEnd: accountEndError(d.accountEnd),
  };
}

function ProviderModal({
  editing,
  onClose,
}: {
  editing: Provider | undefined;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const initial = editing ? draftOf(editing) : EMPTY;
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const [serverError, setServerError] = useState<{ field: "name" | "password"; text: string }>();
  const e = errorsOf(draft, editing);
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    setServerError(undefined);
    save.reset();
  };

  const save = useMutation({
    mutationFn: async () => {
      const body = {
        name: draft.name.trim(),
        host: draft.host.trim(),
        port: Number(draft.port),
        username: draft.username,
        max_connections: Number(draft.connections),
        pipeline_depth: Number(draft.depth),
        priority: draft.backup ? 1 : 0,
        enabled: draft.enabled,
      };
      if (!editing) {
        return unwrap(
          api.POST("/api/v1/usenet/providers", {
            body: {
              ...body,
              password: draft.password,
              ca_pem: draft.ca.trim() || null,
              account_ends_on: draft.accountEnd || null,
            },
          }),
        );
      }
      // Only what changed: an untouched password stays as stored.
      const patch: Schemas["ProviderPatch"] = {};
      const before = draftOf(editing);
      if (body.name !== before.name) patch.name = body.name;
      if (body.host !== before.host) patch.host = body.host;
      if (body.port !== editing.port) patch.port = body.port;
      if (body.username !== before.username) patch.username = body.username;
      if (body.max_connections !== editing.max_connections)
        patch.max_connections = body.max_connections;
      if (body.pipeline_depth !== editing.pipeline_depth)
        patch.pipeline_depth = body.pipeline_depth;
      if (body.priority !== editing.priority) patch.priority = body.priority;
      if (body.enabled !== editing.enabled) patch.enabled = body.enabled;
      if (draft.password) patch.password = draft.password;
      if (draft.accountEnd !== before.accountEnd) patch.account_ends_on = draft.accountEnd || null;
      if (draft.removeCa) patch.ca_pem = null;
      else if (draft.ca.trim()) patch.ca_pem = draft.ca.trim();
      return unwrap(
        api.PATCH("/api/v1/usenet/providers/{id}", {
          params: { path: { id: editing.id } },
          body: patch,
        }),
      );
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: USENET_PROVIDERS });
      void qc.invalidateQueries({ queryKey: USENET_GUIDE });
      void qc.invalidateQueries({ queryKey: AUDIT });
      onClose();
    },
    onError: (err) => {
      if (err instanceof ApiError && err.code === "name_taken")
        setServerError({ field: "name", text: err.message });
      if (err instanceof ApiError && err.code === "password_required")
        setServerError({ field: "password", text: err.message });
    },
  });

  function submit(ev: FormEvent) {
    ev.preventDefault();
    setTouched(true);
    if (Object.values(e).every((x) => !x)) save.mutate();
  }
  const formId = `usenet-form-${editing?.id ?? "new"}`;
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const show = <K extends keyof typeof e>(k: K) => (touched ? e[k] : undefined);

  return (
    <Modal
      open
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
      title={editing ? `Edit “${editing.name}”` : "Add a Usenet provider"}
      description="Streams are read over TLS only; the certificate is always checked."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {editing ? "Save" : "Add provider"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field label="Name" error={serverError?.field === "name" ? serverError.text : show("name")}>
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              maxLength={NAME_MAX * 2}
              placeholder="Main"
              value={draft.name}
              onChange={(ev) => set({ name: ev.target.value })}
            />
          )}
        </Field>
        <div className={s.pair}>
          <Field label="Server" error={show("host")}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="none"
                placeholder="news.example.com"
                value={draft.host}
                onChange={(ev) => set({ host: ev.target.value })}
              />
            )}
          </Field>
          <Field label="TLS port" error={show("port")}>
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
        <Field label="User name" error={show("username")}>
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
              ? "A password is stored. Leave this empty to keep it. Changing the server, user name or certificate needs it again."
              : "Stored encrypted. It is never shown again."
          }
          error={serverError?.field === "password" ? serverError.text : show("password")}
        >
          {(p) => (
            <SecretInput
              {...p}
              name="usenet_password"
              placeholder={editing?.has_password ? "unchanged" : ""}
              value={draft.password}
              onChange={(ev) => set({ password: ev.target.value })}
            />
          )}
        </Field>
        <div className={s.pair}>
          <Field
            label="Connections"
            hint="Your provider's limit, minus what SABnzbd or other apps use on this account."
            error={show("connections")}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={draft.connections}
                onChange={(ev) => set({ connections: ev.target.value })}
              />
            )}
          </Field>
          <Field
            label="Requests per connection"
            hint="Sent at once without waiting for an answer. Lower it if the provider drops connections."
          >
            {(p) => (
              <Select {...p} value={draft.depth} onChange={(ev) => set({ depth: ev.target.value })}>
                {[1, 2, 3, 4].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        </div>
        <Checkbox
          label="Backup provider"
          hint="Only asked for articles the primary providers lack."
          checked={draft.backup}
          onChange={(v) => set({ backup: v })}
        />
        <Checkbox label="Enabled" checked={draft.enabled} onChange={(v) => set({ enabled: v })} />
        <AccountEndField
          value={draft.accountEnd}
          onChange={(accountEnd) => set({ accountEnd })}
          error={show("accountEnd")}
        />
        <Field
          label="Extra CA certificate (optional)"
          hint={
            editing?.has_ca
              ? "A certificate is stored. Paste a new one to replace it."
              : "PEM, only for a server with a private certificate."
          }
        >
          {(p) => (
            <textarea
              {...p}
              className={`${ui.input} ${s.pem}`}
              spellCheck={false}
              autoCapitalize="none"
              value={draft.ca}
              onChange={(ev) => set({ ca: ev.target.value, removeCa: false })}
            />
          )}
        </Field>
        {editing?.has_ca && (
          <Checkbox
            label="Remove the stored certificate"
            checked={draft.removeCa}
            onChange={(v) => set({ removeCa: v, ca: v ? "" : draft.ca })}
          />
        )}
        <ErrorText
          error={
            serverError || (save.error instanceof ApiError && save.error.code === "name_taken")
              ? undefined
              : save.error
          }
        />
      </form>
    </Modal>
  );
}

function TestResult({ out }: { out: TestOut }) {
  return out.ok ? (
    <Chip tone="ok" icon="✓">
      Connected · login {out.login_ms} ms · round trip {out.round_trip_ms} ms
    </Chip>
  ) : (
    <Chip tone="danger" icon="✕">
      {out.message}
    </Chip>
  );
}

/** Why `v` is not a whole number from `lo` to `hi`; an empty field is not 0. */
function wholeError(v: string, lo: number, hi: number): string | undefined {
  const n = Number(v);
  return v.trim() !== "" && Number.isInteger(n) && n >= lo && n <= hi
    ? undefined
    : `A whole number from ${lo} to ${hi}.`;
}

/** The data the account allows per period (spec streaming.md §37). */
function QuotaDialog({ p, onClose }: { p: Provider; onClose: () => void }) {
  const qc = useQueryClient();
  const [gb, setGb] = useState(String(p.quota_gb));
  const [days, setDays] = useState(String(p.quota_days));
  const [keep, setKeep] = useState(String(p.retention_days));
  const gbError = wholeError(gb, 0, 1_000_000);
  const daysError = wholeError(days, 1, 366);
  const keepError = wholeError(keep, 0, 20_000);
  const ok = !gbError && !daysError && !keepError;
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/usenet/providers/{id}/quota", {
          params: { path: { id: p.id } },
          body: { gb: Number(gb), days: Number(days), retention_days: Number(keep) },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: AUDIT });
      void qc.invalidateQueries({ queryKey: USENET_PROVIDERS });
      onClose();
    },
  });
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={`Quota and retention of “${p.name}”`}
      description="For a block account that allows so much data per period. Near the cap the provider stops being a primary and is asked last; at the cap it is not asked until the period ends. 0 gigabytes: no quota."
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            busy={save.isPending}
            disabled={!ok}
            onClick={() => save.mutate()}
          >
            Save quota
          </Button>
        </>
      }
    >
      <Field label="Gigabytes per period" error={gbError}>
        {(f) => (
          <input
            {...f}
            className={ui.input}
            type="number"
            min={0}
            max={1_000_000}
            value={gb}
            onChange={(e) => setGb(e.target.value)}
          />
        )}
      </Field>
      <Field
        label="Days in a period"
        hint="The count starts at the first article after this is set."
        error={daysError}
      >
        {(f) => (
          <input
            {...f}
            className={ui.input}
            type="number"
            min={1}
            max={366}
            value={days}
            onChange={(e) => setDays(e.target.value)}
          />
        )}
      </Field>
      <Field
        label="Days of posts the provider keeps"
        hint="Optional, 0 if you do not know. The NZB library marks a saved NZB older than this as probably gone."
        error={keepError}
      >
        {(f) => (
          <input
            {...f}
            className={ui.input}
            type="number"
            min={0}
            max={20_000}
            value={keep}
            onChange={(e) => setKeep(e.target.value)}
          />
        )}
      </Field>
      <ErrorText error={save.error} />
    </Modal>
  );
}

function ProviderRow({ p, onEdit }: { p: Provider; onEdit: (p: Provider) => void }) {
  const qc = useQueryClient();
  const [quota, setQuota] = useState(false);
  const test = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/usenet/providers/{id}/test", { params: { path: { id: p.id } } })),
  });
  return (
    <tr>
      <td>
        {p.name}
        <code className={s.rowAddress}>
          {p.host}:{p.port}
        </code>
        <AccountEndNote date={p.account_ends_on} />
      </td>
      <td className={s.num}>{p.max_connections}</td>
      <td>
        <Chip tone={p.priority === 0 ? "neutral" : "info"}>
          {p.priority === 0 ? "Primary" : "Backup"}
        </Chip>{" "}
        {!p.enabled && <Chip tone="warn">Off</Chip>}
      </td>
      <td>
        <div className={s.testResult} aria-live="polite">
          {test.data && <TestResult out={test.data} />}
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
          <Button size="sm" onClick={() => setQuota(true)}>
            Quota
          </Button>
          {quota && <QuotaDialog p={p} onClose={() => setQuota(false)} />}
          <Confirm
            trigger={
              <Button size="sm" variant="danger">
                Delete
              </Button>
            }
            title={`Delete “${p.name}”?`}
            description="Streams stop using this provider. The account itself is not touched."
            confirmLabel="Delete provider"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/usenet/providers/{id}", { params: { path: { id: p.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                await qc.invalidateQueries({ queryKey: USENET_PROVIDERS });
                await qc.invalidateQueries({ queryKey: USENET_GUIDE });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

/** How many connections a number of streams needs, and the shared-account warning. */
function Guide() {
  const [speed, setSpeed] = useState("");
  const n = Number(speed);
  const mbps = speed.trim() !== "" && Number.isFinite(n) && n >= 0.1 && n <= 50 ? n : undefined;
  const speedError =
    speed.trim() !== "" && mbps === undefined ? "Use a speed from 0.1 to 50 MB/s." : undefined;
  const q = useQuery({
    queryKey: [...USENET_GUIDE, mbps ?? null],
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/usenet/guide", { params: { query: { mbps } }, signal })),
    // The numbers stay on screen while a new speed is calculated, so typing is not interrupted.
    placeholderData: keepPreviousData,
  });
  const g = q.data;
  return (
    <section className={s.guide} aria-labelledby="usenet-guide-title">
      <div className={s.guideHead}>
        <h3 id="usenet-guide-title" className={cx(ui.cardTitle, s.subHead)}>
          How many connections do you need?
        </h3>
        <p className={ui.hint}>
          A stream reads ahead faster than it plays, so each one needs several connections at once:
          1.5 × its bit rate ÷ the speed of one connection (Mbit/s ÷ 8 = MB/s), plus 2 spare.
        </p>
      </div>
      <div className={s.speed}>
        <Field
          label="Speed of one connection (MB/s)"
          hint={`Calculated with ${g?.mbps_per_connection ?? 0.75} MB/s; enter what your provider gives you.`}
          error={speedError}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="decimal"
              placeholder="0.75"
              value={speed}
              onChange={(ev) => setSpeed(ev.target.value)}
            />
          )}
        </Field>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState stale={!!q.data} error={q.error} onRetry={() => void q.refetch()} />
      )}
      {g && (
        <>
          <p>
            Enabled primary providers give you{" "}
            <strong>{plural(g.total_connections, "connection")}</strong>
            {g.backup_connections > 0 &&
              ` (and ${g.backup_connections} more on backups, used only for missing articles)`}
            .
          </p>
          <div className={ui.tableWrap}>
            <Table aria-label="Connections per stream">
              <thead>
                <tr>
                  <th scope="col">Quality</th>
                  <th scope="col">Bit rate</th>
                  <th scope="col">Connections per stream</th>
                  <th scope="col">Streams at once</th>
                </tr>
              </thead>
              <tbody>
                {g.tiers.map((t) => (
                  <tr key={t.name}>
                    <td>{t.name}</td>
                    <td>
                      {t.mbit_min}–{t.mbit_max} Mbit/s
                    </td>
                    <td>
                      {t.connections_min}–{t.connections_max}
                    </td>
                    <td className={s.num}>{t.streams}</td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
          <Alert tone="warn" icon="!">
            {g.warning}
          </Alert>
        </>
      )}
    </section>
  );
}

export const STREAM_SETTINGS = ["usenet", "settings"] as const;

/**
 * Whether XviD/DivX video is converted to H.264 on the server (docs/specs/streaming.md §17.4), and
 * whether Usenet releases are checked before Sonarr or Radarr get them (indexer-proxy spec §5.8).
 */
function ConvertSetting() {
  const qc = useQueryClient();
  const q = useQuery({
    queryKey: STREAM_SETTINGS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/usenet/settings", { signal })),
  });
  const save = useMutation({
    mutationFn: (body: { convert_video?: boolean; grab_check?: boolean; cast_http?: boolean }) =>
      unwrap(api.PATCH("/api/v1/usenet/settings", { body })),
    onSuccess: (data) => {
      qc.setQueryData(STREAM_SETTINGS, data);
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  if (q.isError && !q.data)
    return (
      <ErrorState
        title="Could not load the conversion setting"
        error={q.error}
        onRetry={() => void q.refetch()}
      />
    );
  if (!q.data) return null;
  return (
    <div className={s.section}>
      <Checkbox
        label="Convert XviD and DivX video to H.264"
        hint="Browsers cannot play these old files, so the server converts them while you watch. It uses about one CPU core per stream. Off: such releases are refused."
        checked={q.data.convert_video}
        // Answers could arrive out of order, leaving the box on the older choice.
        onChange={(v) => {
          if (!save.isPending) save.mutate({ convert_video: v });
        }}
      />
      <Checkbox
        label="Check Usenet releases before Sonarr and Radarr get them"
        hint="Asks your providers about a few articles of each file. A release that is clearly incomplete is reported as gone, so they take the next one instead of a download that fails. Adds a few seconds to each grab."
        checked={q.data.grab_check}
        onChange={(v) => {
          if (!save.isPending) save.mutate({ grab_check: v });
        }}
      />
      <Checkbox
        label="Allow casting over plain HTTP"
        hint="A Chromecast or Apple TV cannot trust predatarr's own certificate, so its cast link would be refused. With this on, the link also works over http: the film then crosses your network unencrypted, and only the link's own address answers in clear. Leave it off behind a reverse proxy with a public certificate."
        checked={q.data.cast_http}
        onChange={(v) => {
          if (!save.isPending) save.mutate({ cast_http: v });
        }}
      />
      {/* It saves at once; this says it did (there is no Save button to watch). */}
      <p className={ui.hint} role="status">
        {save.isPending ? "Saving…" : save.isSuccess ? "Saved." : ""}
      </p>
      <ErrorText error={save.error} />
    </div>
  );
}
/** The stream limits and bandwidth caps, with the ranges the server holds them to (spec streaming.md §36). */
const LIMITS = [
  {
    key: "stream_per_user",
    label: "Streams per user",
    min: 1,
    max: 10,
    hint: "How many a person may run at once.",
  },
  {
    key: "stream_total",
    label: "Streams in all",
    min: 1,
    max: 32,
    hint: "All people together. Each stream holds provider connections.",
  },
  {
    key: "stream_idle_s",
    label: "Seconds idle before a stream ends",
    min: 30,
    max: 3600,
    hint: "A stream nobody asks about is stopped after this long.",
  },
  {
    key: "stream_detach_s",
    label: "Seconds a closed page keeps its stream",
    min: 5,
    max: 300,
    hint: "A reload or a closed tab can come back to the stream within this time.",
  },
  {
    key: "download_limit_mbps",
    label: "Download cap, Mbit/s",
    min: 0,
    max: 100_000,
    hint: "Limits what predatarr downloads from your providers for streams and checks. 0: no cap.",
  },
  {
    key: "serve_limit_mbps",
    label: "Sending cap, Mbit/s",
    min: 0,
    max: 100_000,
    hint: "Limits what is sent to players and downloads. 0: no cap.",
  },
  {
    key: "library_check_days",
    label: "Check saved NZBs every … days",
    min: 0,
    max: 365,
    hint: "Asks your providers about a few articles of one saved NZB every few minutes, the longest unchecked first, and tells you when one has gone. 0: only when you press Check.",
  },
] as const;

type LimitKey = (typeof LIMITS)[number]["key"];

function LimitsSetting() {
  const qc = useQueryClient();
  const q = useQuery({
    queryKey: STREAM_SETTINGS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/usenet/settings", { signal })),
  });
  const [draft, setDraft] = useState<Partial<Record<LimitKey, string>>>({});
  const save = useMutation({
    mutationFn: (body: Partial<Record<LimitKey, number>>) =>
      unwrap(api.PATCH("/api/v1/usenet/settings", { body })),
    onSuccess: (data, sent) => {
      qc.setQueryData(STREAM_SETTINGS, data);
      // Only what went out is saved: a field typed into while the save ran keeps its new value.
      setDraft((d) =>
        Object.fromEntries(Object.entries(d).filter(([k, v]) => Number(v) !== sent[k as LimitKey])),
      );
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  if (!q.data) return null;
  const data = q.data;
  const valueOf = (k: LimitKey) => draft[k] ?? String(data[k]);
  const parsed = LIMITS.map((l) => {
    const n = Number(valueOf(l.key));
    const error = wholeError(valueOf(l.key), l.min, l.max);
    return { l, n, error };
  });
  // The server holds one person to at most the streams of everyone together.
  const perUser = parsed.find((p) => p.l.key === "stream_per_user");
  const total = parsed.find((p) => p.l.key === "stream_total");
  if (perUser && total && !perUser.error && !total.error && perUser.n > total.n)
    perUser.error = "Cannot be more than the streams in all.";
  const changed = Object.keys(draft).length > 0;
  const valid = parsed.every((p) => !p.error);
  return (
    <form
      aria-label="Stream limits"
      className={s.section}
      onSubmit={(e) => {
        e.preventDefault();
        if (!changed || !valid || save.isPending) return;
        save.mutate(
          Object.fromEntries(
            parsed.filter((p) => draft[p.l.key] !== undefined).map((p) => [p.l.key, p.n]),
          ),
        );
      }}
    >
      <h3 className={cx(ui.cardTitle, ui.flush, s.subHead)}>Stream limits and caps</h3>
      <div className={s.limitFields}>
        {parsed.map(({ l, error }) => (
          <Field key={l.key} label={l.label} hint={l.hint} error={error}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                inputMode="numeric"
                min={l.min}
                max={l.max}
                value={valueOf(l.key)}
                onChange={(e) => setDraft({ ...draft, [l.key]: e.target.value })}
              />
            )}
          </Field>
        ))}
      </div>
      <div className={ui.actions}>
        <Button type="submit" variant="primary" busy={save.isPending} disabled={!changed || !valid}>
          Save limits
        </Button>
      </div>
      <ErrorText error={save.error} />
    </form>
  );
}

/** Settings card: the Usenet servers predatarr streams from. */
export function UsenetCard() {
  const [dialog, setDialog] = useState<{ editing: Provider | undefined } | null>(null);
  const q = useQuery({
    queryKey: USENET_PROVIDERS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/usenet/providers", { signal })),
  });
  return (
    <Card aria-labelledby="usenet-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="usenet-title" className={ui.cardTitle}>
            Usenet providers
          </h2>
          <p className={ui.hint}>
            The servers a release is streamed from. Passwords are stored encrypted and never shown
            again.
          </p>
        </div>
        <Button onClick={() => setDialog({ editing: undefined })}>
          <span aria-hidden="true">+</span> Add provider
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the providers"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && (
        <EmptyState title="No Usenet provider yet">
          Add the server of your Usenet account to stream releases from the search page.
        </EmptyState>
      )}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Usenet providers">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Connections</th>
                <th scope="col">Role</th>
                <th scope="col">Test result</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((p) => (
                // By update too: a test result says nothing about the provider as it is after an edit.
                <ProviderRow
                  key={`${p.id}-${p.updated_at}`}
                  p={p}
                  onEdit={(editing) => setDialog({ editing })}
                />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      <ConvertSetting />
      <LimitsSetting />
      <Guide />
      {dialog && (
        <ProviderModal
          key={dialog.editing?.id ?? "new"}
          editing={dialog.editing}
          onClose={() => setDialog(null)}
        />
      )}
    </Card>
  );
}
