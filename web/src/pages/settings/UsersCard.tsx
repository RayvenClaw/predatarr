import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { ME_KEY } from "../../app/auth";
import {
  Button,
  Card,
  Chip,
  Confirm,
  Dialog,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  RelTime,
  Select,
  Table,
  ui,
} from "../../components/ui";
import { Menu, MenuItem, MenuSeparator } from "../../components/Menu";
import { plural } from "../../lib/format";
import s from "./Settings.module.css";

type User = Schemas["UserInfo"];
type Role = Schemas["Role"];
const ROLE_LABEL: Record<Role, string> = { admin: "Admin", viewer: "Viewer" };
const USERS = ["users"];
const PW_MIN = 12;
const PW_MAX = 256;

/** What the one dialog does: add a person, or change one. */
type Mode = { kind: "add" } | { kind: "rename"; user: User } | { kind: "password"; user: User };

function UserDialog({ mode, onClose }: { mode: Mode; onClose: () => void }) {
  const qc = useQueryClient();
  const id = useId();
  const [name, setName] = useState(mode.kind === "rename" ? mode.user.username : "");
  const [password, setPassword] = useState("");
  const [role, setRole] = useState<Role>("viewer");
  const [touched, setTouched] = useState(false);
  const wantsName = mode.kind !== "password";
  const wantsPassword = mode.kind !== "rename";
  const nameError =
    wantsName && !/^[A-Za-z0-9._@+-]{1,256}$/.test(name)
      ? "Use 1–256 characters: letters, digits, . _ - @ +"
      : undefined;
  const length = [...password].length;
  const passwordError =
    wantsPassword && (length < PW_MIN || length > PW_MAX)
      ? `Use ${PW_MIN}–${PW_MAX} characters.`
      : undefined;
  const save = useMutation({
    mutationFn: () => {
      if (mode.kind === "add")
        return unwrap(api.POST("/api/v1/users", { body: { username: name, password, role } }));
      const path = { params: { path: { id: mode.user.id } } };
      return unwrap(
        api.PATCH("/api/v1/users/{id}", {
          ...path,
          body: mode.kind === "rename" ? { username: name } : { password },
        }),
      );
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: USERS });
      void qc.invalidateQueries({ queryKey: ["sessions"] });
      void qc.invalidateQueries({ queryKey: ["audit"] });
      // Your own new name is what the password form and the header use.
      if (mode.kind === "rename" && mode.user.current)
        void qc.invalidateQueries({ queryKey: ME_KEY });
      onClose();
    },
  });
  const title =
    mode.kind === "add"
      ? "Add a user"
      : mode.kind === "rename"
        ? `Rename ${mode.user.username}`
        : `New password for ${mode.user.username}`;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTouched(true);
    if (!nameError && !passwordError) save.mutate();
  };
  return (
    <Dialog onClose={onClose} className={ui.dialog} aria-labelledby={`${id}-title`}>
      <div className={ui.dialogHeader}>
        <h2 id={`${id}-title`}>{title}</h2>
      </div>
      <form id={`${id}-form`} className={s.form} noValidate onSubmit={submit}>
        {wantsName && (
          <Field label="Username" error={touched ? nameError : undefined}>
            {(p) => (
              <input
                {...p}
                data-autofocus
                className={ui.input}
                autoCapitalize="none"
                spellCheck={false}
                maxLength={64}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
        )}
        {wantsPassword && (
          <Field
            label="Password"
            hint={
              mode.kind !== "password"
                ? undefined
                : mode.user.current
                  ? "Your other sessions are signed out; this one stays."
                  : "The user is signed out everywhere."
            }
            error={touched ? passwordError : undefined}
          >
            {(p) => (
              <input
                {...p}
                data-autofocus={!wantsName}
                type="password"
                autoComplete="new-password"
                className={ui.input}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            )}
          </Field>
        )}
        {mode.kind === "add" && (
          <Field
            label="Role"
            hint={
              role === "viewer"
                ? "Watches the NZB library and looks after their own sign-in. Nothing else."
                : "Can see and change everything."
            }
          >
            {(p) => (
              <Select
                {...p}
                value={role}
                onChange={(e) => setRole(e.target.value === "admin" ? "admin" : "viewer")}
              >
                <option value="viewer">Viewer: only watches</option>
                <option value="admin">Admin: everything</option>
              </Select>
            )}
          </Field>
        )}
        <ErrorText error={save.error} />
      </form>
      <div className={ui.dialogFooter}>
        <Button disabled={save.isPending} onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" form={`${id}-form`} variant="primary" busy={save.isPending}>
          Save
        </Button>
      </div>
    </Dialog>
  );
}

/** Who can sign in: add, rename, reset a password, turn off two-factor, delete. */
export function UsersCard() {
  const qc = useQueryClient();
  const [mode, setMode] = useState<Mode | null>(null);
  /** The confirmation a menu item asked for. */
  const [ask, setAsk] = useState<{
    kind: "two-factor" | "passkeys" | "role" | "delete";
    user: User;
  } | null>(null);
  const q = useQuery({
    queryKey: USERS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/users", { signal })),
  });
  const done = async () => {
    void qc.invalidateQueries({ queryKey: ["audit"] });
    void qc.invalidateQueries({ queryKey: ["sessions"] });
    await qc.invalidateQueries({ queryKey: USERS });
  };
  return (
    <Card aria-labelledby="users-title">
      <div className={ui.cardHeader}>
        <div>
          <h2 id="users-title" className={ui.cardTitle}>
            Users
          </h2>
          <p className={ui.hint}>
            Admins can change everything; viewers only watch the NZB library. You cannot delete
            yourself or the last admin.
          </p>
        </div>
        <Button onClick={() => setMode({ kind: "add" })}>
          <span aria-hidden="true">+</span> Add user
        </Button>
      </div>
      {q.isPending && <Loading />}
      {q.isError && (
        <ErrorState
          title="Could not load the users"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {q.data?.length === 0 && <EmptyState title="No users" />}
      {q.data && q.data.length > 0 && (
        <div className={ui.tableWrap}>
          <Table aria-label="Users">
            <thead>
              <tr>
                <th scope="col">User</th>
                <th scope="col">Role</th>
                <th scope="col" className={s.nowrap}>
                  Last sign-in
                </th>
                <th scope="col" className={s.nowrap}>
                  Two-factor
                </th>
                <th scope="col">Sessions</th>
                <th scope="col">
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((u) => (
                <tr key={u.id}>
                  <td>
                    {u.username}{" "}
                    {u.current && (
                      <Chip tone="info" icon="●">
                        You
                      </Chip>
                    )}
                  </td>
                  <td>{ROLE_LABEL[u.role]}</td>
                  <td>
                    <RelTime at={u.last_login_at} />
                  </td>
                  <td>
                    {u.two_factor ? "On" : "Off"}
                    {u.passkeys > 0 && ` · ${plural(u.passkeys, "passkey")}`}
                  </td>
                  <td>{u.sessions}</td>
                  <td>
                    {/* One menu: up to four buttons wrapped to two uneven lines in every row. */}
                    <Menu
                      align="end"
                      button={{
                        size: "sm",
                        "aria-label": `Manage ${u.username}`,
                        children: "Manage",
                      }}
                    >
                      <MenuItem onSelect={() => setMode({ kind: "rename", user: u })}>
                        Rename…
                      </MenuItem>
                      <MenuItem onSelect={() => setMode({ kind: "password", user: u })}>
                        Reset password…
                      </MenuItem>
                      {u.two_factor && (
                        <MenuItem onSelect={() => setAsk({ kind: "two-factor", user: u })}>
                          Turn off two-factor…
                        </MenuItem>
                      )}
                      {u.passkeys > 0 && (
                        <MenuItem onSelect={() => setAsk({ kind: "passkeys", user: u })}>
                          Remove passkeys…
                        </MenuItem>
                      )}
                      {!u.current && (
                        <>
                          <MenuItem onSelect={() => setAsk({ kind: "role", user: u })}>
                            {u.role === "admin" ? "Make a viewer…" : "Make an admin…"}
                          </MenuItem>
                          <MenuSeparator />
                          <MenuItem onSelect={() => setAsk({ kind: "delete", user: u })}>
                            Delete…
                          </MenuItem>
                        </>
                      )}
                    </Menu>
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {mode && <UserDialog mode={mode} onClose={() => setMode(null)} />}
      <Confirm
        shown={ask?.kind === "two-factor"}
        onHide={() => setAsk(null)}
        title={`Turn off two-factor for ${ask?.user.username ?? ""}?`}
        description="Use this when they lost their codes. They can turn it on again."
        confirmLabel="Turn off"
        onConfirm={async () => {
          const u = ask?.user;
          if (!u) return;
          await unwrap(
            api.DELETE("/api/v1/users/{id}/two-factor", { params: { path: { id: u.id } } }),
          );
          if (u.current) void qc.invalidateQueries({ queryKey: ["two-factor"] });
          await done();
        }}
      />
      <Confirm
        shown={ask?.kind === "passkeys"}
        onHide={() => setAsk(null)}
        title={`Remove the passkeys of ${ask?.user.username ?? ""}?`}
        description="Use this when a device was lost or stolen. The password still signs them in, and they can add passkeys again."
        confirmLabel="Remove passkeys"
        onConfirm={async () => {
          const u = ask?.user;
          if (!u) return;
          await unwrap(
            api.DELETE("/api/v1/users/{id}/passkeys", { params: { path: { id: u.id } } }),
          );
          if (u.current) void qc.invalidateQueries({ queryKey: ["passkeys"] });
          await done();
        }}
      />
      <Confirm
        shown={ask?.kind === "role"}
        onHide={() => setAsk(null)}
        title={
          ask?.user.role === "admin"
            ? `Make ${ask.user.username} a viewer?`
            : `Make ${ask?.user.username ?? ""} an admin?`
        }
        description={
          ask?.user.role === "admin"
            ? "They can then only watch the NZB library. They are signed out everywhere."
            : "They can then see and change everything, users and keys included. They are signed out everywhere."
        }
        confirmLabel={ask?.user.role === "admin" ? "Make a viewer" : "Make an admin"}
        onConfirm={async () => {
          const u = ask?.user;
          if (!u) return;
          await unwrap(
            api.PATCH("/api/v1/users/{id}", {
              params: { path: { id: u.id } },
              body: { role: u.role === "admin" ? "viewer" : "admin" },
            }),
          );
          await done();
        }}
      />
      <Confirm
        shown={ask?.kind === "delete"}
        onHide={() => setAsk(null)}
        title={`Delete ${ask?.user.username ?? ""}?`}
        description="Their sessions end at once. This cannot be undone."
        confirmLabel="Delete user"
        onConfirm={async () => {
          const u = ask?.user;
          if (!u) return;
          await unwrap(api.DELETE("/api/v1/users/{id}", { params: { path: { id: u.id } } }));
          await done();
        }}
      />
    </Card>
  );
}
