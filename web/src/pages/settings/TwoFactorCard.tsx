import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, ApiError, unwrap, type Schemas } from "../../api/client";
import {
  Alert,
  Button,
  Card,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  cx,
  ui,
} from "../../components/ui";
import { formatDateTime } from "../../lib/format";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

const STATUS = ["two-factor"] as const;
/** Answers that mean the card is out of date: another tab or an admin changed it meanwhile. */
const STATE_CHANGED = new Set(["two_factor_on", "two_factor_off", "two_factor_no_setup"]);

/** Refetches the state after such an answer, so the card stops offering the wrong button. */
function useRefetchOnStale() {
  const qc = useQueryClient();
  return (e: unknown) => {
    if (e instanceof ApiError && STATE_CHANGED.has(e.code)) {
      void qc.invalidateQueries({ queryKey: STATUS });
      void qc.invalidateQueries({ queryKey: ["users"] });
    }
  };
}
/** Fewer than this left is worth a warning. */
const FEW_CODES = 3;
/** The server takes a recovery code however it is spaced, up to this length. */
const CODE_MAX = 32;

/** Dark modules on white whatever the theme: scanners want it so, with the quiet zone around. */
function QrCode({ rows }: { rows: string[] }) {
  const size = rows.length + 8;
  const path = rows
    .flatMap((row, y) =>
      [...row].flatMap((cell, x) => (cell === "1" ? [`M${x + 4} ${y + 4}h1v1h-1z`] : [])),
    )
    .join("");
  return (
    <svg
      className={s.qr}
      viewBox={`0 0 ${size} ${size}`}
      role="img"
      aria-label="QR code for an authenticator app"
      shapeRendering="crispEdges"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
  );
}

/** Asked before codes that were not copied go, as a new API key asks. */
const CODES_DISCARD = "Close? These codes are not shown again, and predatarr cannot recover them.";

/** Shown once, right after they are made: nothing can show them again. */
function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const [copied, setCopied] = useState("");
  /** They reached the clipboard, so closing the dialog no longer loses them. */
  const [saved, setSaved] = useState(false);
  const copy = () =>
    navigator.clipboard.writeText(codes.join("\n")).then(
      () => {
        setSaved(true);
        setCopied("Copied to the clipboard.");
      },
      () => setCopied("Copy failed; select the codes by hand."),
    );
  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onDone();
      }}
      title="Save your recovery codes"
      description="Each one signs you in once if you lose your authenticator app."
      dismissable={false}
      dirty={!saved}
      discardQuestion={CODES_DISCARD}
      discardLabel="Close"
      footer={
        <>
          <Button onClick={() => void copy()}>Copy</Button>
          <Button variant="primary" onClick={onDone}>
            I saved them
          </Button>
        </>
      }
    >
      <div className={s.form}>
        <Alert tone="warn" icon="⚠" role="alert">
          <strong>These codes are shown only once.</strong>
          <span>Keep them away from the device your authenticator app is on.</span>
        </Alert>
        <ul className={s.recovery} aria-label="Recovery codes">
          {codes.map((code) => (
            <li key={code} className={s.mono}>
              {code}
            </li>
          ))}
        </ul>
        <p className={ui.hint} role="status">
          {copied}
        </p>
      </div>
    </Modal>
  );
}

function SetupDialog({
  onClose,
  onEnabled,
}: {
  onClose: () => void;
  onEnabled: (codes: string[]) => void;
}) {
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const refetchOnStale = useRefetchOnStale();
  const begin = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/auth/2fa/setup", { body: { password } })),
    gcTime: 1_000,
    onError: refetchOnStale,
    onSettled: () => setPassword(""),
  });
  const enable = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/auth/2fa/enable", { body: { code } })),
    gcTime: 1_000,
    onSuccess: (done) => onEnabled(done.recovery_codes),
    onError: (e) => {
      setCode("");
      refetchOnStale(e);
    },
  });
  const setup = begin.data;
  const formId = "two-factor-setup";

  function submit(e: FormEvent) {
    e.preventDefault();
    if (setup) enable.mutate();
    else begin.mutate();
  }

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Turn on two-factor sign-in"
      description={
        setup
          ? "Scan the code with an authenticator app, then type the six digits it shows."
          : "Confirm your password first."
      }
      dirty={Boolean(setup) || password !== ""}
      busy={begin.isPending || enable.isPending}
      footer={
        <>
          <Button disabled={begin.isPending || enable.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            form={formId}
            variant="primary"
            busy={begin.isPending || enable.isPending}
          >
            {setup ? "Turn on" : "Continue"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit}>
        {setup ? (
          <>
            <QrCode rows={setup.qr} />
            <Field label="Or type this key into the app">
              {(p) => (
                <input
                  {...p}
                  className={`${ui.input} ${s.mono}`}
                  readOnly
                  value={setup.secret}
                  onFocus={(e) => e.target.select()}
                />
              )}
            </Field>
            <Field label="Code from the app">
              {(p) => (
                <input
                  {...p}
                  // The password's field went with the first step, and focus with it.
                  autoFocus
                  className={ui.input}
                  autoComplete="one-time-code"
                  inputMode="numeric"
                  required
                  maxLength={6}
                  value={code}
                  onChange={(e) => setCode(e.target.value)}
                />
              )}
            </Field>
          </>
        ) : (
          <Field label="Password">
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="password"
                autoComplete="current-password"
                required
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            )}
          </Field>
        )}
        <ErrorText error={begin.error ?? enable.error} />
      </form>
    </Modal>
  );
}

type Change = "disable" | "regenerate";

/** Turning it off and new recovery codes take the password and a code, not just a session. */
function ChangeDialog({
  change,
  onClose,
  onDone,
}: {
  change: Change;
  onClose: () => void;
  onDone: (codes: string[] | null) => void;
}) {
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const off = change === "disable";
  const refetchOnStale = useRefetchOnStale();
  const body = { password, code };
  const run = useMutation({
    mutationFn: async () =>
      off
        ? unwrap(api.POST("/api/v1/auth/2fa/disable", { body })).then(() => null)
        : unwrap(api.POST("/api/v1/auth/2fa/recovery-codes", { body })).then(
            (done) => done.recovery_codes,
          ),
    gcTime: 1_000,
    onSuccess: onDone,
    onError: (e) => {
      setCode("");
      refetchOnStale(e);
    },
  });
  const formId = "two-factor-change";

  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={off ? "Turn off two-factor sign-in" : "New recovery codes"}
      description={
        off
          ? "From now on your password alone signs you in."
          : "The codes you have now stop working."
      }
      dirty={password !== "" || code !== ""}
      busy={run.isPending}
      footer={
        <>
          <Button disabled={run.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            form={formId}
            variant={off ? "danger" : "primary"}
            busy={run.isPending}
          >
            {off ? "Turn off" : "Make new codes"}
          </Button>
        </>
      }
    >
      <form
        id={formId}
        className={s.form}
        onSubmit={(e) => {
          e.preventDefault();
          run.mutate();
        }}
      >
        <Field label="Password">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="current-password"
              required
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          )}
        </Field>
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
        <ErrorText error={run.error} />
      </form>
    </Modal>
  );
}

function Status({
  status,
  onChange,
}: {
  status: Schemas["TwoFactorStatus"];
  onChange: (change: Change) => void;
}) {
  const left = status.recovery_codes_left;
  return (
    <>
      <p className={ui.hint}>
        On since {status.enabled_at ? formatDateTime(status.enabled_at) : "now"}.{" "}
        {left === 1 ? "1 recovery code" : `${left} recovery codes`} left.
      </p>
      {left < FEW_CODES && (
        <Alert tone="warn" icon="⚠">
          Few recovery codes are left. Make new ones before you run out.
        </Alert>
      )}
      <div className={cx(ui.actions, s.below)}>
        <Button onClick={() => onChange("regenerate")}>New recovery codes</Button>
        <Button variant="danger" onClick={() => onChange("disable")}>
          Turn off
        </Button>
      </div>
    </>
  );
}

export function TwoFactorCard() {
  const qc = useQueryClient();
  const status = useQuery({
    queryKey: STATUS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/auth/2fa", { signal })),
  });
  const [setting, setSetting] = useState(false);
  const [change, setChange] = useState<Change | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);

  const refresh = () => {
    void qc.invalidateQueries({ queryKey: STATUS });
    void qc.invalidateQueries({ queryKey: ["sessions"] });
    void qc.invalidateQueries({ queryKey: AUDIT });
    // The Users table says who has it on.
    void qc.invalidateQueries({ queryKey: ["users"] });
  };

  return (
    <Card aria-labelledby="two-factor-title">
      <h2 id="two-factor-title" className={ui.cardTitle}>
        Two-factor sign-in
      </h2>
      {status.isPending && <Loading />}
      {status.isError && <ErrorState error={status.error} onRetry={() => void status.refetch()} />}
      {status.data &&
        (status.data.enabled ? (
          <Status status={status.data} onChange={setChange} />
        ) : (
          <>
            <p className={ui.hint}>
              Asks for a code from an authenticator app after your password, so a stolen password
              alone does not sign anyone in.
            </p>
            <div className={cx(ui.actions, s.below)}>
              <Button onClick={() => setSetting(true)}>Turn on</Button>
            </div>
          </>
        ))}
      {setting && (
        <SetupDialog
          onClose={() => setSetting(false)}
          onEnabled={(fresh) => {
            setSetting(false);
            setCodes(fresh);
            refresh();
          }}
        />
      )}
      {change && (
        <ChangeDialog
          change={change}
          onClose={() => setChange(null)}
          onDone={(fresh) => {
            setChange(null);
            setCodes(fresh);
            refresh();
          }}
        />
      )}
      {codes && <RecoveryCodes codes={codes} onDone={() => setCodes(null)} />}
    </Card>
  );
}
