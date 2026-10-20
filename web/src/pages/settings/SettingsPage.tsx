import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type FormEvent } from "react";
import { api, ApiError, unwrap, type Schemas } from "../../api/client";
import { useMe } from "../../app/auth";
import {
  Alert,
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
  PageHeader,
  ui,
} from "../../components/ui";
import { formatDateTime, formatRelative } from "../../lib/format";
import s from "./Settings.module.css";

/** The audit log below records what this page does, so its actions refresh it. */
const AUDIT = ["audit"];

const PW_MIN = 12;
const PW_MAX = 256;
const KEY_NAME_MAX = 64;
const AUDIT_PAGE = 50;

function PasswordCard() {
  const qc = useQueryClient();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [touched, setTouched] = useState(false);
  const [done, setDone] = useState("");
  const nextError =
    next.length < PW_MIN || next.length > PW_MAX
      ? `Use ${PW_MIN}–${PW_MAX} characters.`
      : undefined;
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
    onError: () => setCurrent(""),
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
        <Field label="Current password" error={touched && !current ? "Enter it." : undefined}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="current-password"
              maxLength={PW_MAX}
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
              maxLength={PW_MAX}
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
              maxLength={PW_MAX}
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

function SessionsCard() {
  const qc = useQueryClient();
  const sessions = useQuery({
    queryKey: ["sessions"],
    queryFn: () => unwrap(api.GET("/api/v1/sessions")),
  });
  // This browser first, then the most recently seen.
  const rows = [...(sessions.data ?? [])].sort(
    (a, b) => Number(b.current) - Number(a.current) || b.last_seen_at - a.last_seen_at,
  );
  const others = rows.filter((x) => !x.current);
  const revokeOthers = async () => {
    for (const x of others) {
      try {
        await unwrap(api.DELETE("/api/v1/sessions/{id}", { params: { path: { id: x.id } } }));
      } catch (e) {
        // Already gone (expired or revoked elsewhere) is what we wanted.
        if (!(e instanceof ApiError && e.status === 404)) throw e;
      }
    }
    void qc.invalidateQueries({ queryKey: AUDIT });
    await qc.invalidateQueries({ queryKey: ["sessions"] });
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
        {others.length > 0 && (
          <Confirm
            trigger={<Button variant="danger">Revoke all others ({others.length})</Button>}
            title={`Revoke ${others.length} other ${others.length === 1 ? "session" : "sessions"}?`}
            description="Every browser except this one is signed out at once. API keys are not affected."
            confirmLabel="Revoke all others"
            onConfirm={revokeOthers}
          />
        )}
      </div>
      {sessions.isPending && <Loading />}
      {sessions.isError && (
        <ErrorState error={sessions.error} onRetry={() => void sessions.refetch()} />
      )}
      {sessions.data && (
        <div className={ui.tableWrap}>
          <table className={ui.table} aria-label="Sessions">
            <thead>
              <tr>
                <th scope="col">User</th>
                <th scope="col">Signed in</th>
                <th scope="col">Last seen</th>
                <th scope="col">Expires</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((x) => (
                <tr key={x.id}>
                  <td>
                    {x.username}{" "}
                    {x.current && (
                      <Chip tone="info" icon="●">
                        This session
                      </Chip>
                    )}
                  </td>
                  <td>{formatDateTime(x.created_at)}</td>
                  <td>{formatRelative(x.last_seen_at)}</td>
                  <td>{formatDateTime(x.expires_at)}</td>
                  <td>
                    {x.current ? (
                      <span className={ui.hint}>Sign out to end it</span>
                    ) : (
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
                          await unwrap(
                            api.DELETE("/api/v1/sessions/{id}", { params: { path: { id: x.id } } }),
                          );
                          void qc.invalidateQueries({ queryKey: AUDIT });
                          await qc.invalidateQueries({ queryKey: ["sessions"] });
                        }}
                      />
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Card>
  );
}

function NewKeyDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
}) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [touched, setTouched] = useState(false);
  const [copied, setCopied] = useState("");
  const keyRef = useRef<HTMLInputElement>(null);
  const trimmed = name.trim();
  const nameError =
    !trimmed || trimmed.length > KEY_NAME_MAX ? `Use 1–${KEY_NAME_MAX} characters.` : undefined;

  const create = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/api-keys", { body: { name: trimmed } })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["api-keys"] });
      void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  const created = create.data;

  async function copy() {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(created.key);
      setCopied("Copied to the clipboard.");
    } catch {
      keyRef.current?.select();
      setCopied("Copy failed; the key is selected, press Ctrl+C.");
    }
  }

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={created ? "Your new API key" : "Create an API key"}
      description={
        created ? undefined : "API keys let scripts call predatarr's API with the X-Api-Key header."
      }
      footer={
        created ? (
          <Button variant="primary" onClick={() => onOpenChange(false)}>
            I saved it
          </Button>
        ) : (
          <>
            <Button onClick={() => onOpenChange(false)}>Cancel</Button>
            <Button type="submit" form="new-key-form" variant="primary" busy={create.isPending}>
              Create key
            </Button>
          </>
        )
      }
    >
      {created ? (
        <div className={s.form}>
          <Alert tone="warn" icon="⚠" role="alert">
            <strong>Copy this key now. It is shown only once.</strong>
            <span>
              predatarr stores only its hash; a lost key cannot be recovered, only revoked.
            </span>
          </Alert>
          <Field label={`Key "${created.name}"`}>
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
          id="new-key-form"
          className={s.form}
          noValidate
          onSubmit={(e) => {
            e.preventDefault();
            setTouched(true);
            if (!nameError) create.mutate();
          }}
        >
          <Field
            label="Name"
            hint="Where the key is used, e.g. “backup script”."
            error={touched ? nameError : undefined}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                maxLength={KEY_NAME_MAX}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
          <ErrorText error={create.error} />
        </form>
      )}
    </Modal>
  );
}

function ApiKeysCard() {
  const qc = useQueryClient();
  const [creating, setCreating] = useState(false);
  const keysQ = useQuery({
    queryKey: ["api-keys"],
    queryFn: () => unwrap(api.GET("/api/v1/api-keys")),
  });
  return (
    <Card aria-labelledby="keys-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="keys-title" className={ui.cardTitle}>
            API keys
          </h2>
          <p className={ui.hint}>For scripts and integrations. Every key has full access.</p>
        </div>
        <Button onClick={() => setCreating(true)}>+ Create key</Button>
      </div>
      {keysQ.isPending && <Loading />}
      {keysQ.isError && <ErrorState error={keysQ.error} onRetry={() => void keysQ.refetch()} />}
      {keysQ.data?.length === 0 && <EmptyState title="No API keys" />}
      {keysQ.data && keysQ.data.length > 0 && (
        <div className={ui.tableWrap}>
          <table className={ui.table} aria-label="API keys">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Created</th>
                <th scope="col">Last used</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {keysQ.data.map((k) => (
                <tr key={k.id}>
                  <td>{k.name}</td>
                  <td>{formatDateTime(k.created_at)}</td>
                  <td>{formatRelative(k.last_used_at)}</td>
                  <td>
                    <Confirm
                      trigger={
                        <Button size="sm" variant="danger">
                          Revoke
                        </Button>
                      }
                      title={`Revoke "${k.name}"?`}
                      description="Requests with this key fail from now on. This cannot be undone."
                      confirmLabel="Revoke key"
                      onConfirm={async () => {
                        await unwrap(
                          api.DELETE("/api/v1/api-keys/{id}", { params: { path: { id: k.id } } }),
                        );
                        void qc.invalidateQueries({ queryKey: AUDIT });
                        await qc.invalidateQueries({ queryKey: ["api-keys"] });
                      }}
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {creating && <NewKeyDialog open={creating} onOpenChange={setCreating} />}
    </Card>
  );
}

function Detail({ value }: { value: Schemas["AuditEntry"]["detail"] }) {
  const entries = Object.entries(value ?? {});
  if (entries.length === 0) return <span className={ui.muted}>—</span>;
  return (
    <span className={s.detail}>
      {entries.map(([k, v]) => (
        <span key={k}>
          <span className={ui.muted}>{k}:</span> {typeof v === "string" ? v : JSON.stringify(v)}
        </span>
      ))}
    </span>
  );
}

function AuditCard() {
  const audit = useInfiniteQuery({
    queryKey: AUDIT,
    queryFn: ({ pageParam }) =>
      unwrap(
        api.GET("/api/v1/audit", {
          params: { query: { limit: AUDIT_PAGE, ...(pageParam ? { before: pageParam } : {}) } },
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
      {audit.isError && <ErrorState error={audit.error} onRetry={() => void audit.refetch()} />}
      {audit.data && rows.length === 0 && <EmptyState title="Nothing recorded yet" />}
      {rows.length > 0 && (
        <div className={ui.tableWrap}>
          <table className={ui.table} aria-label="Audit log">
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
                  <td>
                    <code>{r.action}</code>
                  </td>
                  <td>{r.target ?? "—"}</td>
                  <td>
                    <Detail value={r.detail} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {audit.hasNextPage && (
        <div className={s.more}>
          <Button busy={audit.isFetchingNextPage} onClick={() => void audit.fetchNextPage()}>
            Load more
          </Button>
        </div>
      )}
    </Card>
  );
}

export function SettingsPage() {
  const me = useMe();
  const isUser = me.data?.kind === "user";
  return (
    <>
      <PageHeader title="Settings" description="Your account, sessions, API keys and audit log." />
      <div className={s.grid}>
        {isUser ? (
          <PasswordCard />
        ) : (
          <Card>
            <h2 className={ui.cardTitle}>Password</h2>
            <p className={ui.muted}>
              Signed in through {me.data?.kind === "proxy" ? "the reverse proxy" : "an API key"};
              there is no password to change here.
            </p>
          </Card>
        )}
        <SessionsCard />
        <ApiKeysCard />
        <AuditCard />
      </div>
    </>
  );
}
