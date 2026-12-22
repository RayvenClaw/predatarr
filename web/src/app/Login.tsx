import { useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent, type ReactNode } from "react";
import { api, ApiError, unwrap } from "../api/client";
import { Alert, Button, ErrorText, Field, ui, useDocumentTitle } from "../components/ui";
import { passkeyBlocker } from "../lib/passkeySupport";
import { ME_KEY, PW_INPUT_MAX, type Me } from "./auth";
import { Logo } from "../components/Logo";
import s from "./Login.module.css";

function Frame({ title, children }: { title: string; children: ReactNode }) {
  useDocumentTitle(title);
  return (
    <main className={s.page}>
      <div className={s.box}>
        <div className={s.brand}>
          <Logo size="lg" />
          <p className={s.tagline}>Language-aware hunting for Radarr and Sonarr</p>
        </div>
        {children}
      </div>
    </main>
  );
}

export function Setup() {
  return (
    <Frame title="Create the admin user">
      <h1 className={s.title}>Create the admin user</h1>
      <p className={ui.muted}>
        No user exists yet. Create one on the server, then reload this page:
      </p>
      <code className={ui.codeBlock}>docker compose exec predatarr /predatarr user add admin</code>
      <p className={ui.muted}>
        Or set <code>PREDATARR_ADMIN_PASSWORD</code> (or <code>PREDATARR_ADMIN_PASSWORD_FILE</code>)
        and restart predatarr.
      </p>
      <Button onClick={() => window.location.reload()}>Reload</Button>
    </Frame>
  );
}

export function Unreachable({ onRetry }: { onRetry: () => void }) {
  return (
    <Frame title="Cannot reach predatarr">
      <h1 className={s.title}>Cannot reach predatarr</h1>
      <p role="alert" className={ui.muted}>
        The server could not be reached.
      </p>
      <Button onClick={onRetry}>Retry</Button>
    </Frame>
  );
}

/** The second step: the password was right, and the account wants a code. */
function CodeStep({
  challenge,
  onSignedIn,
  onRestart,
}: {
  challenge: string;
  onSignedIn: (me: Me) => void;
  onRestart: (error: unknown) => void;
}) {
  const [code, setCode] = useState("");
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);

  function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    unwrap(api.POST("/api/v1/auth/login/2fa", { body: { challenge, code } }), { authCall: true })
      .then(onSignedIn, (err: unknown) => {
        if (err instanceof ApiError && err.code === "two_factor_expired") onRestart(err);
        setError(err);
        setCode("");
      })
      .finally(() => setBusy(false));
  }

  return (
    <Frame title="Sign in">
      <h1 className={s.title}>Enter your code</h1>
      <form className={s.form} onSubmit={submit} aria-label="Enter your code">
        <Field label="Code" hint="From your authenticator app, or a recovery code.">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              name="code"
              autoComplete="one-time-code"
              autoFocus
              required
              maxLength={32}
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          )}
        </Field>
        <ErrorText error={error} />
        <Button type="submit" variant="primary" busy={busy}>
          Sign in
        </Button>
        <Button onClick={() => onRestart(null)}>Back</Button>
      </form>
    </Frame>
  );
}

export function Login() {
  const qc = useQueryClient();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const [challenge, setChallenge] = useState<string | null>(null);
  const [passkeyBusy, setPasskeyBusy] = useState(false);
  // Offered only where it can work: not on a page opened by IP address, nor without WebAuthn.
  const [passkeys] = useState(() => passkeyBlocker() === null);

  /** The device picks the passkey and the user behind it: no name is typed. */
  function withPasskey() {
    setPasskeyBusy(true);
    setError(null);
    // The code that talks to the device is loaded with the challenge, not with the page.
    Promise.all([
      import("../lib/passkey"),
      unwrap(api.POST("/api/v1/auth/passkeys/login/options"), { authCall: true }),
    ])
      .then(([passkey, options]) => passkey.getPasskey(options))
      .then((body) => unwrap(api.POST("/api/v1/auth/passkeys/login", { body }), { authCall: true }))
      .then(
        (me) => qc.setQueryData(ME_KEY, me),
        (err: unknown) => setError(err),
      )
      .finally(() => setPasskeyBusy(false));
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    unwrap(api.POST("/api/v1/auth/login", { body: { username, password } }), { authCall: true })
      .then(
        (answer) => {
          setPassword("");
          if ("challenge" in answer) setChallenge(answer.challenge);
          else qc.setQueryData(ME_KEY, answer);
        },
        (err: unknown) => {
          setError(err);
          setPassword("");
        },
      )
      .finally(() => setBusy(false));
  }

  if (challenge) {
    return (
      <CodeStep
        challenge={challenge}
        onSignedIn={(me) => qc.setQueryData(ME_KEY, me)}
        onRestart={(why) => {
          setChallenge(null);
          setError(why);
        }}
      />
    );
  }

  return (
    <Frame title="Sign in">
      <h1 className={s.title}>Sign in</h1>
      {/* The session cookie is Secure, so over plain http (not localhost) the browser drops it
          and every sign-in ends back here. Strict check: jsdom leaves the property undefined. */}
      {window.isSecureContext === false && (
        <Alert tone="warn" icon="⚠" role="alert">
          This address is not https, so the browser will not keep the sign-in. Open predatarr over
          https (its built-in TLS or your reverse proxy).
        </Alert>
      )}
      <form className={s.form} onSubmit={submit} aria-label="Sign in">
        <Field label="Username">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              name="username"
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              required
              maxLength={64}
              value={username}
              onChange={(e) => setUsername(e.target.value)}
            />
          )}
        </Field>
        <Field label="Password">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              name="password"
              type="password"
              autoComplete="current-password"
              required
              maxLength={PW_INPUT_MAX}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          )}
        </Field>
        <ErrorText error={error} />
        <Button type="submit" variant="primary" busy={busy} disabled={passkeyBusy}>
          Sign in
        </Button>
        {passkeys && (
          <Button onClick={withPasskey} busy={passkeyBusy} disabled={busy}>
            Sign in with a passkey
          </Button>
        )}
      </form>
    </Frame>
  );
}
