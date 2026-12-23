import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { useMe } from "../../app/auth";
import { TwoFactorCard } from "./TwoFactorCard";
import { UsersCard } from "./UsersCard";

function MeName() {
  const me = useMe();
  return <p>Signed in as {me.data?.name ?? "nobody"}</p>;
}

const USERS = [
  {
    id: 1,
    username: "admin",
    role: "admin",
    created_at: 1,
    last_login_at: 1_700_000_000,
    two_factor: true,
    sessions: 2,
    current: true,
  },
  {
    id: 2,
    username: "bob",
    role: "viewer",
    created_at: 1,
    last_login_at: null,
    two_factor: false,
    sessions: 0,
    current: false,
  },
];

/** The table row at `i` (0 is the header). */
function rowAt(table: HTMLElement, i: number): HTMLElement {
  const row = within(table).getAllByRole("row")[i];
  if (!row) throw new Error(`no row ${i}`);
  return row;
}

/** Picks one of a user's actions from the row's Manage menu. */
function pick(row: HTMLElement, item: string) {
  fireEvent.click(within(row).getByRole("button", { name: /^Manage / }));
  fireEvent.click(within(row).getByRole("menuitem", { name: item }));
}

describe("Users card", () => {
  it("lists users, and offers no delete for yourself", async () => {
    mockApi({ "GET /users": { status: 200, body: USERS } });
    renderPage(<UsersCard />);
    const table = await screen.findByRole("table", { name: "Users" });
    const rows = [1, 2].map((i) => rowAt(table, i));
    for (const row of rows) fireEvent.click(within(row).getByRole("button", { name: /^Manage / }));
    expect(within(rows[0] as HTMLElement).queryByRole("menuitem", { name: "Delete…" })).toBeNull();
    expect(
      within(rows[0] as HTMLElement).getByRole("menuitem", { name: "Turn off two-factor…" }),
    ).toBeTruthy();
    expect(within(rows[1] as HTMLElement).getByRole("menuitem", { name: "Delete…" })).toBeTruthy();
    expect(
      within(rows[1] as HTMLElement).queryByRole("menuitem", { name: "Turn off two-factor…" }),
    ).toBeNull();
  });

  it("says what a new password signs out: yours keeps this session", async () => {
    mockApi({ "GET /users": { status: 200, body: USERS } });
    renderPage(<UsersCard />);
    const table = await screen.findByRole("table", { name: "Users" });
    const hint = async (row: number, want: string) => {
      pick(rowAt(table, row), "Reset password…");
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).getByText(want)).toBeTruthy();
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    };
    await hint(1, "Your other sessions are signed out; this one stays.");
    await hint(2, "The user is signed out everywhere.");
  });

  it("adds a user after checking the name and password", async () => {
    const api = mockApi({
      "GET /users": { status: 200, body: USERS },
      "POST /users": { status: 201, body: USERS[1] },
    });
    renderPage(<UsersCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add user/ }));
    const dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Username"), { target: { value: "bad name" } });
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "short" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/Use 1–256 characters/)).toBeTruthy();
    expect(api.find("POST", "/users")).toHaveLength(0);
    fireEvent.change(within(dialog).getByLabelText("Username"), {
      target: { value: "carol+tv@home.example" },
    });
    fireEvent.change(within(dialog).getByLabelText("Password"), {
      target: { value: "a long enough password" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/users")).toHaveLength(1));
    expect(api.find("POST", "/users")[0]?.body).toEqual({
      username: "carol+tv@home.example",
      password: "a long enough password",
      role: "viewer",
    });
  });

  it("takes a name of 256 characters and keeps what is typed until it is discarded", async () => {
    mockApi({ "GET /users": { status: 200, body: USERS } });
    renderPage(<UsersCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add user/ }));
    const dialog = screen.getByRole("dialog");
    const name = within(dialog).getByLabelText<HTMLInputElement>("Username");
    expect(name.maxLength).toBe(256);
    fireEvent.change(name, { target: { value: "carol" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    const ask = await screen.findByRole("alertdialog");
    expect(screen.getByLabelText<HTMLInputElement>("Username").value).toBe("carol");
    fireEvent.click(within(ask).getByRole("button", { name: /discard/i }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("changes a role after asking, never your own", async () => {
    const api = mockApi({
      "GET /users": { status: 200, body: USERS },
      "PATCH /users/2": { status: 204 },
    });
    renderPage(<UsersCard />);
    const table = await screen.findByRole("table", { name: "Users" });
    expect(within(rowAt(table, 2)).getByText("Viewer")).toBeTruthy();
    pick(rowAt(table, 2), "Make an admin…");
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Make an admin" }));
    await waitFor(() => expect(api.find("PATCH", "/users/2")[0]?.body).toEqual({ role: "admin" }));
    fireEvent.click(within(rowAt(table, 1)).getByRole("button", { name: /^Manage / }));
    expect(screen.queryByRole("menuitem", { name: "Make a viewer…" })).toBeNull();
  });

  it("renames, resets a password and deletes", async () => {
    const api = mockApi({
      "GET /users": { status: 200, body: USERS },
      "PATCH /users/2": { status: 204 },
      "DELETE /users/2": { status: 204 },
    });
    renderPage(<UsersCard />);
    const table = await screen.findByRole("table", { name: "Users" });
    const bob = rowAt(table, 2);
    pick(bob, "Rename…");
    let dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Username"), { target: { value: "robert" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/users/2")).toHaveLength(1));
    expect(api.find("PATCH", "/users/2")[0]?.body).toEqual({ username: "robert" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    pick(bob, "Reset password…");
    dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Password"), {
      target: { value: "another long password" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/users/2")).toHaveLength(2));
    expect(api.find("PATCH", "/users/2")[1]?.body).toEqual({ password: "another long password" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    pick(bob, "Delete…");
    fireEvent.click(await screen.findByRole("button", { name: "Delete user" }));
    await waitFor(() => expect(api.find("DELETE", "/users/2")).toHaveLength(1));
  });

  it("refreshes who you are and your two-factor card after changing your own row", async () => {
    let name = "admin";
    const api = mockApi({
      "GET /users": () => ({ status: 200, body: [{ ...USERS[0], username: name }, USERS[1]] }),
      "GET /auth/me": () => ({ status: 200, body: { kind: "user", name } }),
      "GET /auth/2fa": {
        status: 200,
        body: { enabled: true, enabled_at: 1, recovery_codes_left: 9 },
      },
      "PATCH /users/1": () => {
        name = "root";
        return { status: 204 };
      },
      "DELETE /users/1/two-factor": { status: 204 },
    });
    renderPage(
      <>
        <MeName />
        <UsersCard />
        <TwoFactorCard />
      </>,
    );
    expect(await screen.findByText("Signed in as admin")).toBeTruthy();
    const table = await screen.findByRole("table", { name: "Users" });
    pick(rowAt(table, 1), "Rename…");
    const dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Username"), { target: { value: "root" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Signed in as root")).toBeTruthy();

    await waitFor(() => expect(api.find("GET", "/auth/2fa")).toHaveLength(1));
    pick(rowAt(table, 1), "Turn off two-factor…");
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Turn off" }),
    );
    await waitFor(() => expect(api.find("DELETE", "/users/1/two-factor")).toHaveLength(1));
    await waitFor(() => expect(api.find("GET", "/auth/2fa")).toHaveLength(2));
  });
});
