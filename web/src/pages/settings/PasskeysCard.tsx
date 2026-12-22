/**
 * Passkeys of the signed-in user (SPEC §8.1): the list, adding one (the password and, with
 * two-factor sign-in on, a code), renaming and removing.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { PW_INPUT_MAX } from "../../app/auth";
import {
  Alert,
  Button,
  Card,
  Chip,
  Confirm,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  Table,
  cx,
  ui,
} from "../../components/ui";
import { formatDateTime, NO_VALUE } from "../../lib/format";
import { createPasskey, passkeyBlocker } from "../../lib/passkey";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

type Passkey = Schemas["PasskeyOut"];

export const PASSKEYS = ["passkeys"] as const;
const NAME_MAX = 64;
/** The server takes a recovery code however it is spaced, up to this length. */
const CODE_MAX = 32;

/** A name to start from: what kind of device this is, from words the browser gives. */
export function suggestedName(ua: string = navigator.userAgent): string {
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua)) return "iPad";
  if (/Android/.test(ua)) return "Android phone";
  if (/Windows/.test(ua)) return "Windows PC";
  if (/Macintosh|Mac OS X/.test(ua)) return "Mac";
  if (/CrOS/.test(ua)) return "Chromebook";
  if (/Linux|X11/.test(ua)) return "Linux PC";
  return "This device";
}

function AddDialog({
  needsCode,
  onClose,
  onAdded,
}: {
  needsCode: boolean;
  onClose: () => void;
  onAdded: () => void;
}) {
  const [name, setName] = useState(suggestedName);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const add = useMutation({
    mutationFn: async () => {
      const options = await unwrap(
        api.POST("/api/v1/auth/passkeys/register/options", {
          body: { password, ...(needsCode ? { code } : {}) },
        }),
      );
      const made = await createPasskey(options);
      return unwrap(
        api.POST("/api/v1/auth/passkeys/register", { body: { name: name.trim(), ...made } }),
      );
    },
    gcTime: 1_000,
    onSuccess: onAdded,
    // The password and a code are good once: after a failure they are typed again.
    onError: () => {
      setPassword("");
      setCode("");
    },
  });
  const formId = "passkey-add";
  const nameError = name.trim() === "" ? "Give it a name." : undefined;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (!nameError) add.mutate();
  }

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Add a passkey"
      description="Your device asks for your fingerprint, face or PIN next. After that it signs you in without the password."
      dirty={password !== "" || code !== ""}
      busy={add.isPending}
      footer={
        <>
          <Button disabled={add.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={add.isPending}>
            Continue
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field
          label="Name"
          hint="To tell your passkeys apart in the list."
          error={add.isIdle ? undefined : nameError}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              maxLength={NAME_MAX}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Field label="Password">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="current-password"
              required
              maxLength={PW_INPUT_MAX}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          )}
        </Field>
        {needsCode && (
          <Field label="Code" hint="From your authenticator app, or a recovery code.">
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="one-time-code"
                required
                maxLength={CODE_MAX}
                value={code}
                onChange={(e) => setCode(e.target.value)}
              />
            )}
          </Field>
        )}
        <ErrorText error={add.error} />
      </form>
    </Modal>
  );
}

function RenameDialog({ passkey, onClose }: { passkey: Passkey; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(passkey.name);
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PATCH("/api/v1/auth/passkeys/{id}", {
          params: { path: { id: passkey.id } },
          body: { name: name.trim() },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: PASSKEYS });
      void qc.invalidateQueries({ queryKey: AUDIT });
      onClose();
    },
  });
  const formId = `passkey-rename-${passkey.id}`;
  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={`Rename “${passkey.name}”`}
      dirty={name !== passkey.name}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form
        id={formId}
        className={s.form}
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim() !== "") save.mutate();
        }}
      >
        <Field label="Name">
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              required
              maxLength={NAME_MAX}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

function Row({ p, onRename }: { p: Passkey; onRename: () => void }) {
  const qc = useQueryClient();
  // Made under another name of this server: the browser offers it only there.
  const elsewhere = p.rp_id !== window.location.hostname;
  return (
    <tr>
      <th scope="row">
        <div className={ui.actions}>
          {p.name}
          {p.backed_up && <Chip tone="outline">Synced</Chip>}
          {elsewhere && <span className={ui.hint}>Works at {p.rp_id}</span>}
        </div>
      </th>
      <td>{formatDateTime(p.created_at)}</td>
      <td>{p.last_used_at ? formatDateTime(p.last_used_at) : NO_VALUE}</td>
      <td>
        <div className={cx(ui.actions, s.rowEnd)}>
          <Button size="sm" onClick={onRename} aria-label={`Rename ${p.name}`}>
            Rename
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="danger" aria-label={`Remove ${p.name}`}>
                Remove
              </Button>
            }
            title={`Remove “${p.name}”?`}
            description="It stops signing you in here. The passkey on the device itself is not deleted: remove it there too if you no longer want it offered."
            confirmLabel="Remove passkey"
            onConfirm={async () => {
              try {
                await unwrap(
                  api.DELETE("/api/v1/auth/passkeys/{id}", { params: { path: { id: p.id } } }),
                );
              } finally {
                void qc.invalidateQueries({ queryKey: AUDIT });
                void qc.invalidateQueries({ queryKey: ["users"] });
                await qc.invalidateQueries({ queryKey: PASSKEYS });
              }
            }}
          />
        </div>
      </td>
    </tr>
  );
}

export function PasskeysCard() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: PASSKEYS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/auth/passkeys", { signal })),
  });
  // Adding takes a code when two-factor sign-in is on; the card beside this one keeps the state.
  const twoFactor = useQuery({
    queryKey: ["two-factor"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/auth/2fa", { signal })),
  });
  const [adding, setAdding] = useState(false);
  const [renaming, setRenaming] = useState<Passkey | null>(null);
  const blocker = passkeyBlocker();
  const rows = list.data ?? [];

  return (
    <Card aria-labelledby="passkeys-title">
      <h2 id="passkeys-title" className={ui.cardTitle}>
        Passkeys
      </h2>
      <p className={ui.hint}>
        Sign in with your device's fingerprint, face or PIN instead of the password. The password
        keeps working, so a lost device locks nobody out.
      </p>
      {list.isPending && <Loading />}
      {list.isError && <ErrorState error={list.error} onRetry={() => void list.refetch()} />}
      {rows.length > 0 && (
        <div className={ui.tableWrap}>
          <Table>
            <caption className="visually-hidden">Your passkeys</caption>
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Added</th>
                <th scope="col">Last used</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((p) => (
                <Row key={p.id} p={p} onRename={() => setRenaming(p)} />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {list.data &&
        (blocker ? (
          <div className={s.below}>
            <Alert tone="info" icon="i">
              {blocker}
            </Alert>
          </div>
        ) : (
          <div className={cx(ui.actions, s.below)}>
            <Button onClick={() => setAdding(true)} disabled={twoFactor.isPending}>
              Add a passkey
            </Button>
          </div>
        ))}
      {adding && (
        <AddDialog
          needsCode={twoFactor.data?.enabled ?? false}
          onClose={() => setAdding(false)}
          onAdded={() => {
            setAdding(false);
            void qc.invalidateQueries({ queryKey: PASSKEYS });
            void qc.invalidateQueries({ queryKey: AUDIT });
            void qc.invalidateQueries({ queryKey: ["users"] });
            // A recovery code may have been spent on it.
            void qc.invalidateQueries({ queryKey: ["two-factor"] });
          }}
        />
      )}
      {renaming && <RenameDialog passkey={renaming} onClose={() => setRenaming(null)} />}
    </Card>
  );
}
