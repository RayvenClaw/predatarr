import { useEffect, useState, type FormEvent } from "react";
import { api, ApiError, type Me } from "./api";

type View =
  | { kind: "loading" }
  | { kind: "setup" }
  | { kind: "signed-out"; error?: string }
  | { kind: "signed-in"; me: Me }
  | { kind: "failed" };

function viewForError(e: unknown): View {
  if (e instanceof ApiError && e.code === "setup_required") return { kind: "setup" };
  if (e instanceof ApiError && e.status === 401) return { kind: "signed-out" };
  return { kind: "failed" };
}

export function App() {
  const [view, setView] = useState<View>({ kind: "loading" });

  useEffect(() => {
    api<Me>("auth/me").then(
      (me) => setView({ kind: "signed-in", me }),
      (e: unknown) => setView(viewForError(e)),
    );
  }, []);

  async function logout() {
    await api("auth/logout", "POST").catch(() => undefined);
    setView({ kind: "signed-out" });
  }

  return (
    <main>
      <h1>predatarr</h1>
      {view.kind === "loading" && <p>Loading…</p>}
      {view.kind === "failed" && <p role="alert">The server could not be reached.</p>}
      {view.kind === "setup" && <Setup />}
      {view.kind === "signed-out" && (
        <Login error={view.error} onSignedIn={(me) => setView({ kind: "signed-in", me })} />
      )}
      {view.kind === "signed-in" && (
        <section>
          <p>
            Signed in as <strong>{view.me.name}</strong>.
          </p>
          {view.me.kind === "user" && (
            <button type="button" onClick={() => void logout()}>
              Sign out
            </button>
          )}
        </section>
      )}
    </main>
  );
}

function Setup() {
  return (
    <section>
      <h2>Create the admin user</h2>
      <p>No user exists yet. Create one on the server, then reload this page:</p>
      <pre>
        <code>docker compose exec predatarr /predatarr user add admin</code>
      </pre>
      <p>
        Or set <code>PREDATARR_ADMIN_PASSWORD_FILE</code> and restart.
      </p>
    </section>
  );
}

function Login({ error, onSignedIn }: { error?: string; onSignedIn: (me: Me) => void }) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [message, setMessage] = useState(error);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      onSignedIn(await api<Me>("auth/login", "POST", { username, password }));
    } catch (err) {
      setMessage(err instanceof ApiError ? err.message : "Sign-in failed.");
      setPassword("");
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={(e) => void submit(e)} aria-label="Sign in">
      <label>
        Username
        <input
          name="username"
          autoComplete="username"
          required
          maxLength={64}
          value={username}
          onChange={(e) => setUsername(e.target.value)}
        />
      </label>
      <label>
        Password
        <input
          name="password"
          type="password"
          autoComplete="current-password"
          required
          maxLength={256}
          value={password}
          onChange={(e) => setPassword(e.target.value)}
        />
      </label>
      {message && <p role="alert">{message}</p>}
      <button type="submit" disabled={busy}>
        Sign in
      </button>
    </form>
  );
}
