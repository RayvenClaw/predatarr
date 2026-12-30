import { X } from "lucide-react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { LoadMore } from "../../components/LoadMore";
import {
  lazy,
  Suspense,
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { api, ApiError, unwrap, type Result, type Schemas } from "../../api/client";
import { PW_INPUT_MAX, PW_MAX, useMe } from "../../app/auth";
import { SETTINGS_GROUPS, type SettingsGroup } from "../../app/settingsGroups";
import { findSettings, SETTINGS_ELSEWHERE, SETTINGS_SECTIONS, type SettingsHit } from "./index";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  Dialog,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  RelTime,
  Select,
  ui,
  useDiscardQuestion,
  Table,
  trackScrollCue,
} from "../../components/ui";
import { formatDateTime, NO_VALUE, plural } from "../../lib/format";
import { useDirtyGuard } from "../../lib/hooks";

import { Link, Navigate, useLocation, useParams } from "react-router";
import { BackupCard } from "./BackupCard";
import { InstallCard } from "./InstallCard";
import { RetentionCard } from "./RetentionCard";
import { SnapshotScheduleCard } from "./SnapshotScheduleCard";
import { StatusCard } from "./StatusCard";
import { UpdatesCard } from "./UpdatesCard";
import { PasskeysCard } from "./PasskeysCard";
import { TwoFactorCard } from "./TwoFactorCard";
import { auditAction, auditField, auditTarget } from "./audit";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

// The two heaviest cards, on one page of five: their code loads with that page, in one chunk, as a
// chunk each compresses worse. Prefetched like a page (scripts/prefetch-pages.ts).
const loadConnections = () => import("./connections");
const UsenetCard = lazy(() => loadConnections().then((m) => ({ default: m.UsenetCard })));
const ProxiesCard = lazy(() => loadConnections().then((m) => ({ default: m.ProxiesCard })));
const DownloadClientsCard = lazy(() =>
  loadConnections().then((m) => ({ default: m.DownloadClientsCard })),
);
const NotificationsCard = lazy(() =>
  loadConnections().then((m) => ({ default: m.NotificationsCard })),
);
const MediaServersCard = lazy(() =>
  loadConnections().then((m) => ({ default: m.MediaServersCard })),
);

const UsersCard = lazy(() => import("./UsersCard").then((m) => ({ default: m.UsersCard })));

// The Database page's two cards load with that page, in a chunk of their own.
const loadDatabase = () => import("./DatabaseCards");
const StorageCard = lazy(() => loadDatabase().then((m) => ({ default: m.StorageCard })));
const PartsCard = lazy(() => loadDatabase().then((m) => ({ default: m.PartsCard })));

const PW_MIN = 12;
const KEY_NAME_MAX = 64;
const AUDIT_PAGE = 50;

function PasswordCard({ username }: { username: string }) {
  const qc = useQueryClient();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [touched, setTouched] = useState(false);
  const [done, setDone] = useState("");
  // Characters (code points), as the server counts them, not UTF-16 units: "😀" is one.
  const nextLength = [...next].length;
  const nextError =
    nextLength < PW_MIN || nextLength > PW_MAX ? `Use ${PW_MIN}–${PW_MAX} characters.` : undefined;
  const confirmError = confirm !== next ? "The passwords do not match." : undefined;

  const change = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/auth/password", {
          body: { current_password: current, new_password: next },
        }),
      ),
    onSuccess: () => {
      setCurrent("");
      setNext("");
      setConfirm("");
      setTouched(false);
      setDone("Password changed. Every other session was signed out.");
      void qc.invalidateQueries({ queryKey: ["sessions"] });
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
    // Only a wrong current password is worth retyping; any other failure keeps it.
    onError: (e) => {
      if (e instanceof ApiError && e.code === "invalid_credentials") setCurrent("");
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    setDone("");
    if (!current || nextError || confirmError) return;
    change.mutate();
  }

  return (
    <Card aria-labelledby="pw-title">
      <h2 id="pw-title" className={ui.cardTitle}>
        Password
      </h2>
      <form className={s.form} onSubmit={submit} noValidate>
        {/* Tells a password manager which saved sign-in this change belongs to. */}
        <input
          type="text"
          name="username"
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
          value={username}
          readOnly
          hidden
        />
        <Field label="Current password" error={touched && !current ? "Enter it." : undefined}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="current-password"
              maxLength={PW_INPUT_MAX}
              value={current}
              onChange={(e) => setCurrent(e.target.value)}
            />
          )}
        </Field>
        <Field
          label="New password"
          hint={`${PW_MIN}–${PW_MAX} characters. A passphrase works well.`}
          error={touched ? nextError : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="new-password"
              maxLength={PW_INPUT_MAX}
              value={next}
              onChange={(e) => setNext(e.target.value)}
            />
          )}
        </Field>
        <Field label="Confirm new password" error={touched ? confirmError : undefined}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="new-password"
              maxLength={PW_INPUT_MAX}
              value={confirm}
              onChange={(e) => setConfirm(e.target.value)}
            />
          )}
        </Field>
        <ErrorText error={change.error} />
        <p className={ui.hint} role="status">
          {done}
        </p>
        <div>
          <Button type="submit" variant="primary" busy={change.isPending}>
            Change password
          </Button>
        </div>
      </form>
    </Card>
  );
}

/** Revoke a session or key. One already gone (expired, or revoked elsewhere) is what we wanted. */
async function revoke(call: Promise<Result<unknown>>) {
  try {
    await unwrap(call);
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
  }
}

function SessionsCard() {
  const qc = useQueryClient();
  const sessions = useQuery({
    queryKey: ["sessions"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/sessions", { signal })),
  });
  // This browser first, then the most recently seen.
  const rows = [...(sessions.data ?? [])].sort(
    (a, b) => Number(b.current) - Number(a.current) || b.last_seen_at - a.last_seen_at,
  );
  const others = rows.filter((x) => !x.current);
  // Only a signed-in user has a session here; usernames are unique.
  const me = rows.find((x) => x.current);
  const mine = me ? others.filter((x) => x.username === me.username) : [];
  const [signedOutNote, setSignedOutNote] = useState("");
  // Also after a failure: the list must not keep sessions revoked before it.
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: AUDIT });
    return qc.invalidateQueries({ queryKey: ["sessions"] });
  };
  const revokeSession = (id: number) =>
    revoke(api.DELETE("/api/v1/sessions/{id}", { params: { path: { id } } }));
  const revokeOthers = async () => {
    setSignedOutNote("");
    try {
      for (const x of others) await revokeSession(x.id);
    } finally {
      await refresh();
    }
  };
  // One request for your own: atomic, and one audit record.
  const revokeMine = async () => {
    setSignedOutNote("");
    try {
      const { revoked } = await unwrap(api.POST("/api/v1/sessions/revoke-others"));
      setSignedOutNote(`Signed out ${plural(revoked, "session")}.`);
    } finally {
      await refresh();
    }
  };
  return (
    <Card aria-labelledby="sessions-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="sessions-title" className={ui.cardTitle}>
            Sessions
          </h2>
          <p className={ui.hint}>
            Browsers signed in to predatarr. Revoke any you do not recognise.
          </p>
        </div>
        <div className={ui.actions}>
          {mine.length > 0 && (
            <Confirm
              trigger={<Button variant="danger">Sign out my other sessions ({mine.length})</Button>}
              title={`Sign out your ${plural(mine.length, "other session")}?`}
              description="Every other browser signed in as you is signed out at once. API keys are not affected."
              confirmLabel="Sign out my other sessions"
              onConfirm={revokeMine}
            />
          )}
          {others.length > mine.length && (
            <Confirm
              trigger={<Button variant="danger">Sign out everyone else ({others.length})</Button>}
              title={`Sign out ${plural(others.length, "other session")}, of every user?`}
              description="Every browser except this one is signed out at once, other users' too. API keys are not affected."
              confirmLabel="Sign out everyone else"
              onConfirm={revokeOthers}
            />
          )}
        </div>
      </div>
      <p className={ui.hint} role="status">
        {signedOutNote}
      </p>
      {sessions.isPending && <Loading />}
      {sessions.isError && (
        <ErrorState
          title="Could not load the sessions"
          stale={!!sessions.data}
          error={sessions.error}
          onRetry={() => void sessions.refetch()}
        />
      )}
      {sessions.data && (
        <div className={ui.tableWrap}>
          <Table aria-label="Sessions">
            <thead>
              <tr>
                <th scope="col">User</th>
                <th scope="col">Device</th>
                <th scope="col" className={s.date}>
                  Signed in
                </th>
                <th scope="col" className={s.nowrap}>
                  Last seen
                </th>
                <th scope="col" className={s.date}>
                  Expires
                </th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((x) => (
                <tr key={x.id}>
                  <td>{x.username}</td>
                  <td>
                    {x.device ?? NO_VALUE}
                    {x.ip ? ` · ${x.ip}` : ""}{" "}
                    {x.current && (
                      <Chip tone="info" icon="●">
                        This session
                      </Chip>
                    )}
                  </td>
                  <td>{formatDateTime(x.created_at)}</td>
                  <td>
                    <RelTime at={x.last_seen_at} />
                  </td>
                  <td>{formatDateTime(x.expires_at)}</td>
                  <td>
                    {/* Its own row has no button: Sign out, in the corner, ends this session. */}
                    {!x.current && (
                      <Confirm
                        trigger={
                          <Button size="sm" variant="danger">
                            Revoke
                          </Button>
                        }
                        title="Revoke this session?"
                        description={`The browser signed in as ${x.username} on ${formatDateTime(x.created_at)} is signed out at once.`}
                        confirmLabel="Revoke session"
                        onConfirm={async () => {
                          try {
                            await revokeSession(x.id);
                          } finally {
                            await refresh();
                          }
                        }}
                      />
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
    </Card>
  );
}

/** What the dialog adds to a key's name. */
type KeyOptions = { days: number | null; readOnly: boolean };

/** What differs between the two kinds of key the page manages. */
type KeyKind = {
  /** Singular, as in "Create an API key". */
  noun: string;
  queryKey: string[];
  /** The card's heading and its table's label. */
  plural: string;
  cardHint: string;
  dialogHint: string;
  nameHint: string;
  create: (name: string, o: KeyOptions) => Promise<Schemas["CreatedApiKey"]>;
  /** Whether the dialog asks for an expiry and read-only access (API keys; AI keys always only read). */
  options: boolean;
  list: (signal: AbortSignal) => Promise<Schemas["ApiKeyInfo"][]>;
  remove: (id: number) => Promise<Result<unknown>>;
  /** The button that opens the dialog (after a "+"), and the one that submits it. */
  createLabel: string;
  empty: string;
  revokeNote: string;
};

const API_KEYS: KeyKind = {
  noun: "API key",
  queryKey: ["api-keys"],
  plural: "API keys",
  cardHint:
    "For scripts and integrations. A key has full access unless it is read-only, and can expire.",
  dialogHint: "API keys let scripts call predatarr's API with the X-Api-Key header.",
  nameHint: "Where the key is used, e.g. “backup script”.",
  options: true,
  create: (name, o) =>
    unwrap(
      api.POST("/api/v1/api-keys", {
        body: {
          name,
          ...(o.days ? { expires_in_days: o.days } : {}),
          ...(o.readOnly ? { scope: "read" } : {}),
        },
      }),
    ),
  list: (signal) => unwrap(api.GET("/api/v1/api-keys", { signal })),
  remove: (id) => api.DELETE("/api/v1/api-keys/{id}", { params: { path: { id } } }),
  createLabel: "Create API key",
  empty: "No API keys",
  revokeNote: "Requests with this key fail from now on. This cannot be undone.",
};

const AI_KEYS: KeyKind = {
  noun: "AI key",
  queryKey: ["ai-keys"],
  plural: "AI keys",
  cardHint:
    "For an AI agent that debugs this installation. A key can only read (settings, instances, indexers, hunts, queue, logs…) and never sees a stored API key or password.",
  dialogHint:
    "The agent calls GET /api/v1/ai with “Authorization: Bearer <key>”. The key reads everything the GUI shows, changes nothing, and opens no other endpoint.",
  nameHint: "Which agent uses it, e.g. “Claude Code”.",
  options: false,
  create: (name) => unwrap(api.POST("/api/v1/ai-keys", { body: { name } })),
  list: (signal) => unwrap(api.GET("/api/v1/ai-keys", { signal })),
  remove: (id) => api.DELETE("/api/v1/ai-keys/{id}", { params: { path: { id } } }),
  createLabel: "Create AI key",
  empty: "No AI keys",
  revokeNote: "The agent loses access from now on. This cannot be undone.",
};

/** Asked before a key that was not copied goes: nothing can show it again. */
const KEY_DISCARD = "Close? This key is not shown again, and predatarr cannot recover it.";

/**
 * A Dialog rather than a Modal: while the key is being created, Escape and ✕ must do nothing,
 * yet a close the browser forces (a phone's Back) must still unmount it. A Modal reports both alike.
 */
function NewKeyDialog({ kind, onClose }: { kind: KeyKind; onClose: () => void }) {
  const qc = useQueryClient();
  const id = useId();
  const [name, setName] = useState("");
  const [touched, setTouched] = useState(false);
  const [copied, setCopied] = useState("");
  const [days, setDays] = useState("");
  const [readOnly, setReadOnly] = useState(false);
  /** The key reached the clipboard, so closing the dialog no longer loses it. */
  const [saved, setSaved] = useState(false);
  const keyRef = useRef<HTMLInputElement>(null);
  const trimmed = name.trim();
  // Characters, as the server counts them: `length` counts an emoji twice.
  const nameError =
    !trimmed || [...trimmed].length > KEY_NAME_MAX
      ? `Use 1–${KEY_NAME_MAX} characters.`
      : undefined;

  const create = useMutation({
    mutationFn: () => kind.create(trimmed, { days: days ? Number(days) : null, readOnly }),
    // The answer holds the key in plain text: the cache forgets it a second after the dialog
    // lets go. Not 0: TanStack re-checks a running mutation nobody watches every gcTime.
    gcTime: 1_000,
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: kind.queryKey });
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  const created = create.data;
  // A quick jump takes the dialog down with the page; it asks first too.
  useDirtyGuard(!!created && !saved);
  const close = () => {
    create.reset();
    onClose();
  };
  const discard = useDiscardQuestion(KEY_DISCARD, "Close");
  /** Escape, ✕ or the backdrop. Closing while the key is being created would lose it unseen. */
  const requestClose = () => {
    if (create.isPending) return;
    if (created && !saved) discard.ask(close);
    else close();
  };

  // The button or field that created it is gone; the key takes focus, and selects itself on focus.
  useEffect(() => {
    if (created) keyRef.current?.focus();
  }, [created]);

  async function copy() {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(created.key);
      setSaved(true);
      setCopied("Copied to the clipboard.");
    } catch {
      keyRef.current?.select();
      setCopied("Copy failed; the key is selected, press Ctrl+C.");
    }
  }

  return (
    <Dialog
      onClose={requestClose}
      onClosed={close}
      // The key is shown once: a click beside the dialog never discards it, and Escape or ✕ ask
      // first until it is copied.
      dismissable={!created && !create.isPending}
      className={ui.dialog}
      aria-labelledby={`${id}-title`}
      aria-describedby={created ? undefined : `${id}-desc`}
    >
      <div className={ui.dialogHeader}>
        <div>
          <h2 id={`${id}-title`}>{created ? `Your new ${kind.noun}` : `Create an ${kind.noun}`}</h2>
          {!created && (
            <p id={`${id}-desc`} className={ui.dialogDescription}>
              {kind.dialogHint}
            </p>
          )}
        </div>
        <Button
          variant="ghost"
          icon
          size="sm"
          aria-label="Close"
          disabled={create.isPending}
          onClick={requestClose}
        >
          <X size={16} aria-hidden="true" />
        </Button>
      </div>
      {created ? (
        <div className={s.form}>
          <Alert tone="warn" icon="⚠" role="alert">
            <strong>Copy this key now. It is shown only once.</strong>
            <span>
              predatarr stores only its hash; a lost key cannot be recovered, only revoked.
            </span>
          </Alert>
          <Field label={`Key “${created.name}”`}>
            {(p) => (
              <div className={s.keyRow}>
                <input
                  {...p}
                  ref={keyRef}
                  className={`${ui.input} ${s.mono}`}
                  readOnly
                  value={created.key}
                  onFocus={(e) => e.target.select()}
                />
                <Button onClick={() => void copy()}>Copy</Button>
              </div>
            )}
          </Field>
          <p className={ui.hint} role="status">
            {copied}
          </p>
        </div>
      ) : (
        <form
          id={`new-key-form-${kind.queryKey[0]}`}
          className={s.form}
          noValidate
          onSubmit={(e) => {
            e.preventDefault();
            setTouched(true);
            if (!nameError) create.mutate();
          }}
        >
          <Field label="Name" hint={kind.nameHint} error={touched ? nameError : undefined}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
          {kind.options && (
            <>
              <Field label="Expires">
                {(p) => (
                  <Select {...p} value={days} onChange={(e) => setDays(e.target.value)}>
                    <option value="">Never</option>
                    <option value="30">In 30 days</option>
                    <option value="90">In 90 days</option>
                    <option value="365">In a year</option>
                  </Select>
                )}
              </Field>
              <Checkbox
                label="Read-only: the key can only read, never change anything"
                checked={readOnly}
                onChange={setReadOnly}
              />
            </>
          )}
          <ErrorText error={create.error} />
        </form>
      )}
      <div className={ui.dialogFooter}>
        {created ? (
          <Button variant="primary" onClick={close}>
            I saved it
          </Button>
        ) : (
          <>
            <Button disabled={create.isPending} onClick={close}>
              Cancel
            </Button>
            <Button
              type="submit"
              form={`new-key-form-${kind.queryKey[0]}`}
              variant="primary"
              busy={create.isPending}
            >
              {kind.createLabel}
            </Button>
          </>
        )}
      </div>
      {discard.question}
    </Dialog>
  );
}

function KeysCard({ kind }: { kind: KeyKind }) {
  const qc = useQueryClient();
  const [creating, setCreating] = useState(false);
  const titleId = `${kind.queryKey[0]}-title`;
  const keysQ = useQuery({
    queryKey: kind.queryKey,
    queryFn: ({ signal }) => kind.list(signal),
  });
  return (
    <Card aria-labelledby={titleId}>
      <div className={ui.cardHeader}>
        <div>
          <h2 id={titleId} className={ui.cardTitle}>
            {kind.plural}
          </h2>
          <p className={ui.hint}>{kind.cardHint}</p>
          {kind.options && (
            <p className={ui.hint}>
              <a href="api/v1/reference" target="_blank" rel="noopener">
                API reference
              </a>{" "}
              (every route, readable) and the{" "}
              <a href="api/v1/openapi.json" target="_blank" rel="noopener">
                OpenAPI document
              </a>
              .
            </p>
          )}
        </div>
        <Button onClick={() => setCreating(true)}>
          <span aria-hidden="true">+</span> {kind.createLabel}
        </Button>
      </div>
      {keysQ.isPending && <Loading />}
      {keysQ.isError && (
        <ErrorState
          title={`Could not load the ${kind.plural}`}
          stale={!!keysQ.data}
          error={keysQ.error}
          onRetry={() => void keysQ.refetch()}
        />
      )}
      {keysQ.data?.length === 0 && <EmptyState title={kind.empty} />}
      {keysQ.data && keysQ.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label={kind.plural}>
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Created</th>
                <th scope="col" className={s.nowrap}>
                  Last used
                </th>
                {kind.options && <th scope="col">Expires</th>}
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {keysQ.data.map((k) => (
                <tr key={k.id}>
                  <td>
                    {k.name}
                    {k.scope === "read" && kind.options && " (read-only)"}
                  </td>
                  {/* A date and its time on one line: the name column wraps instead. */}
                  <td className={s.nowrap}>{formatDateTime(k.created_at)}</td>
                  <td>
                    <RelTime at={k.last_used_at} />
                  </td>
                  {kind.options && (
                    <td className={s.nowrap}>
                      {k.expires_at
                        ? k.expired
                          ? "Expired"
                          : formatDateTime(k.expires_at)
                        : "Never"}
                    </td>
                  )}
                  <td>
                    <Confirm
                      trigger={
                        <Button size="sm" variant="danger">
                          Revoke
                        </Button>
                      }
                      title={`Revoke “${k.name}”?`}
                      description={kind.revokeNote}
                      confirmLabel="Revoke key"
                      onConfirm={async () => {
                        try {
                          await revoke(kind.remove(k.id));
                        } finally {
                          void qc.invalidateQueries({ queryKey: AUDIT });
                          await qc.invalidateQueries({ queryKey: kind.queryKey });
                        }
                      }}
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {creating && <NewKeyDialog kind={kind} onClose={() => setCreating(false)} />}
    </Card>
  );
}

function Detail({ value }: { value: Schemas["AuditEntry"]["detail"] }) {
  const entries = Object.entries(value ?? {});
  if (entries.length === 0) return <span className={ui.muted}>{NO_VALUE}</span>;
  return (
    <span className={s.detail}>
      {entries.map(([k, v]) => (
        <span key={k}>
          <span className={ui.muted} title={k}>
            {auditField(k)}:
          </span>{" "}
          {typeof v === "string" ? v : JSON.stringify(v)}
        </span>
      ))}
    </span>
  );
}

function AuditCard() {
  const audit = useInfiniteQuery({
    queryKey: AUDIT,
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/audit", {
          params: { query: { limit: AUDIT_PAGE, ...(pageParam ? { before: pageParam } : {}) } },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) =>
      last.length === AUDIT_PAGE ? last[last.length - 1]?.id : undefined,
  });
  const rows = audit.data?.pages.flat() ?? [];
  return (
    <Card aria-labelledby="audit-title">
      <h2 id="audit-title" className={ui.cardTitle}>
        Audit log
      </h2>
      <p className={ui.hint}>Sign-ins, changes and revocations, newest first.</p>
      {audit.isPending && <Loading />}
      {/* A failed Load more shows beside its button, not up here, and keeps what loaded. */}
      {audit.isError && !audit.isFetchNextPageError && (
        <ErrorState
          title="Could not load the audit log"
          stale={!!audit.data}
          error={audit.error}
          onRetry={() => void audit.refetch()}
        />
      )}
      {audit.data && rows.length === 0 && <EmptyState title="Nothing recorded yet" />}
      {rows.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Audit log">
            <thead>
              <tr>
                <th scope="col">When</th>
                <th scope="col">Actor</th>
                <th scope="col">Action</th>
                <th scope="col">Target</th>
                <th scope="col">Detail</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.id}>
                  <td className={s.nowrap}>{formatDateTime(r.at)}</td>
                  <td>{r.actor}</td>
                  <td title={r.action}>{auditAction(r.action)}</td>
                  <td title={r.target ?? undefined}>
                    {r.target ? auditTarget(r.target) : NO_VALUE}
                  </td>
                  <td>
                    <Detail value={r.detail} />
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
      <LoadMore query={audit} />
    </Card>
  );
}

function PasswordSection({ kind, name }: { kind: string | undefined; name: string }) {
  if (kind === "user") return <PasswordCard username={name} />;
  return (
    <Card aria-labelledby="pw-title">
      <h2 id="pw-title" className={ui.cardTitle}>
        Password
      </h2>
      <p className={ui.hint}>
        Signed in through {kind === "proxy" ? "the reverse proxy" : "an API key"}; there is no
        password to change here.
      </p>
    </Card>
  );
}

/** A viewer's own sign-in (SPEC §8.1.2): the cards of Account they may use. */
export function AccountCards({ name }: { name: string }) {
  return (
    <>
      <PasswordCard username={name} />
      <TwoFactorCard />
      <PasskeysCard />
    </>
  );
}

/** How each card is drawn; what it is called and where it sits is in app/settingsGroups.ts. */
const RENDER: Record<string, (kind: string | undefined, name: string) => ReactNode> = {
  password: (kind, name) => <PasswordSection kind={kind} name={name} />,
  "two-factor": () => <TwoFactorCard />,
  passkeys: () => <PasskeysCard />,
  sessions: () => <SessionsCard />,
  usenet: () => <UsenetCard />,
  proxies: () => <ProxiesCard />,
  "download-clients": () => <DownloadClientsCard />,
  notifications: () => <NotificationsCard />,
  "media-servers": () => <MediaServersCard />,
  users: () => <UsersCard />,
  "api-keys": () => <KeysCard kind={API_KEYS} />,
  "ai-keys": () => <KeysCard kind={AI_KEYS} />,
  backup: () => <BackupCard />,
  storage: () => <StorageCard />,
  parts: () => <PartsCard />,
  retention: () => <RetentionCard />,
  snapshots: () => <SnapshotScheduleCard />,
  updates: () => <UpdatesCard />,
  status: () => <StatusCard />,
  install: () => <InstallCard />,
  audit: () => <AuditCard />,
};

/** The cards of a group, in order, without those this kind of sign-in has no use for. */
const sectionsOf = (group: SettingsGroup["id"], kind: string | undefined) =>
  SETTINGS_SECTIONS.filter((x) => x.group === group && (!x.localOnly || kind === "user"));

/**
 * Goes to the section in the address. It sits inside the cards' Suspense boundary, so it runs once
 * they are in place: a card still loading would push the section down after the jump.
 */
function JumpToSection({ group }: { group: SettingsGroup["id"] }) {
  // key: a section link clicked again has the same hash, and scrolled away it must still jump.
  const { hash, key } = useLocation();

  // After the page is there: a section link may have come from another group.
  useEffect(() => {
    if (!hash) return;
    const el = document.getElementById(hash.slice(1));
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    el?.scrollIntoView?.({ behavior: still ? "auto" : "smooth", block: "start" });
    el?.focus({ preventScroll: true });
  }, [hash, key, group]);

  return null;
}

/** A box that finds a setting by what it is called or does, on every Settings page. */
function Finder({
  local,
  query,
  setQuery,
}: {
  local: boolean;
  query: string;
  setQuery: (q: string) => void;
}) {
  const hits = findSettings(query, { local });
  const typed = query.trim() !== "";
  return (
    <div className={s.finder} role="search" aria-label="Find a setting">
      <label className="visually-hidden" htmlFor="settings-find">
        Find a setting
      </label>
      <input
        id="settings-find"
        className={ui.input}
        type="search"
        autoComplete="off"
        placeholder="Find a setting: 2fa, backup, proxy, API key…"
        maxLength={100}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {typed && (
        <Card className={s.found}>
          {hits.length === 0 ? (
            <p className={ui.hint} role="status">
              Nothing is called that. Try another word, or browse the pages on the left.
            </p>
          ) : (
            <>
              <p className={ui.hint} role="status">
                {plural(hits.length, "setting", "settings")} found.
              </p>
              <ul className={s.hits} aria-label="Matching settings">
                {hits.map((h) => (
                  <HitRow key={h.to} hit={h} onGo={() => setQuery("")} />
                ))}
              </ul>
            </>
          )}
        </Card>
      )}
    </div>
  );
}

function HitRow({ hit, onGo }: { hit: SettingsHit; onGo: () => void }) {
  return (
    <li>
      <Link to={hit.to} onClick={onGo}>
        {hit.title}
      </Link>
      <span className={s.hitWhere}>{hit.where}</span>
      <span className={s.hitText}>{hit.description}</span>
    </li>
  );
}

function SettingsGroupPage({ group }: { group: SettingsGroup }) {
  const me = useMe();
  const { hash } = useLocation();
  const kind = me.data?.kind;
  const [query, setQuery] = useState("");
  // On a phone the groups are one row that scrolls sideways: bring the open one into it.
  const nav = useRef<HTMLElement>(null);
  useEffect(() => {
    const row = nav.current;
    const at = row?.querySelector<HTMLElement>("[aria-current=page]");
    if (!row || !at || row.scrollWidth <= row.clientWidth) return;
    const left = at.offsetLeft - row.offsetLeft;
    if (left < row.scrollLeft || left + at.offsetWidth > row.scrollLeft + row.clientWidth)
      row.scrollLeft = left - (row.clientWidth - at.offsetWidth) / 2;
  }, [group.id]);

  return (
    <>
      <PageHeader
        title={group.title}
        description={group.description}
        crumbs={[{ label: "Settings", to: "/settings" }]}
      />
      <div className={s.frame}>
        <Finder local={kind === "user"} query={query} setQuery={setQuery} />
        <div className={s.layout}>
          <nav
            aria-label="Settings sections"
            className={s.nav}
            ref={(el) => {
              nav.current = el;
              return trackScrollCue(el);
            }}
          >
            {SETTINGS_GROUPS.map((g) => (
              <div key={g.id} className={s.navGroup}>
                <Link
                  to={`/settings/${g.id}`}
                  className={s.navTitle}
                  aria-current={g.id === group.id ? "page" : undefined}
                >
                  {g.title}
                </Link>
                <ul className={s.navSections}>
                  {sectionsOf(g.id, kind).map((section) => (
                    <li key={section.id}>
                      <Link
                        to={`/settings/${g.id}#settings-${section.id}`}
                        aria-current={
                          g.id === group.id && hash === `#settings-${section.id}`
                            ? "location"
                            : undefined
                        }
                      >
                        {section.title}
                      </Link>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </nav>
          <div className={s.grid}>
            <Suspense fallback={<Loading />}>
              {sectionsOf(group.id, kind).map(({ id }) => (
                <div key={id} id={`settings-${id}`} className={s.anchor} tabIndex={-1}>
                  {RENDER[id]?.(kind, me.data?.name ?? "")}
                </div>
              ))}
              <JumpToSection group={group.id} />
            </Suspense>
          </div>
        </div>
      </div>
    </>
  );
}

/** The first page of Settings: every group with what is in it, and the settings of other pages. */
function SettingsOverview() {
  const me = useMe();
  const kind = me.data?.kind;
  const [query, setQuery] = useState("");
  return (
    <>
      <PageHeader
        title="Settings"
        description="Everything that can be set, in one place. Search by name, or pick a group."
      />
      <div className={s.frame}>
        <Finder local={kind === "user"} query={query} setQuery={setQuery} />
        <div className={s.overview}>
          {SETTINGS_GROUPS.map((g) => (
            <Card key={g.id} aria-labelledby={`ov-${g.id}`}>
              <h2 id={`ov-${g.id}`} className={ui.cardTitle}>
                <Link to={`/settings/${g.id}`}>{g.title}</Link>
              </h2>
              <p className={ui.hint}>{g.description}</p>
              <ul className={s.hits}>
                {sectionsOf(g.id, kind).map((x) => (
                  <li key={x.id}>
                    <Link to={`/settings/${g.id}#settings-${x.id}`}>{x.title}</Link>
                    <span className={s.hitText}>{x.description}</span>
                  </li>
                ))}
              </ul>
            </Card>
          ))}
          <Card aria-labelledby="ov-elsewhere">
            <h2 id="ov-elsewhere" className={ui.cardTitle}>
              On their own pages
            </h2>
            <p className={ui.hint}>
              These are set where they are used, not here: the settings of your instances, indexers
              and rules.
            </p>
            <ul className={s.hits}>
              {SETTINGS_ELSEWHERE.map((e) => (
                <li key={e.to}>
                  <Link to={e.to}>{e.title}</Link>
                  <span className={s.hitText}>{e.description}</span>
                </li>
              ))}
            </ul>
          </Card>
        </div>
      </div>
    </>
  );
}

/** Every Settings page has its own address; `/settings` is the overview of them. */
export function SettingsPage() {
  const { group: wanted } = useParams();
  if (wanted === undefined) return <SettingsOverview />;
  // The Database page's cards moved in with the backups.
  if (wanted === "database") return <Navigate to="/settings/data" replace />;
  const group = SETTINGS_GROUPS.find((g) => g.id === wanted);
  if (!group) return <Navigate to="/settings" replace />;
  return <SettingsGroupPage group={group} />;
}
