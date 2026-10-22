import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { App, makeQueryClient } from "../../app/App";
import { formatDateTime } from "../../lib/format";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { renderApp, renderPage } from "../../test/render";
import { SettingsPage } from "./SettingsPage";

const ME = { kind: "user", name: "admin" };

/** What a browser fires on Escape (jsdom has no modal dialogs). */
const pressEscape = (dialog: HTMLElement) =>
  fireEvent(dialog, new Event("cancel", { cancelable: true }));

/** A press on the backdrop lands on the <dialog> itself, outside its box. */
const pressBackdrop = (dialog: HTMLElement) => {
  fireEvent.pointerDown(dialog, { clientX: 5, clientY: 5 });
  fireEvent.click(dialog, { clientX: 5, clientY: 5 });
};

/** renderApp, keeping hold of the query client to look into its caches. */
function renderWithClient(path: string) {
  const qc = makeQueryClient();
  qc.setDefaultOptions({ queries: { retry: false, staleTime: 0, gcTime: Infinity } });
  render(
    <MemoryRouter initialEntries={[path]}>
      <App queryClient={qc} />
    </MemoryRouter>,
  );
  return qc;
}

function server(extra = {}) {
  return mockApi({
    "GET /auth/me": { status: 200, body: ME },
    "GET /sessions": {
      status: 200,
      body: [
        { id: 1, username: "admin", created_at: 1, last_seen_at: 2, expires_at: 3, current: true },
        { id: 2, username: "admin", created_at: 1, last_seen_at: 2, expires_at: 3, current: false },
      ],
    },
    "GET /api-keys": { status: 200, body: [] },
    "GET /audit": (c) => ({
      status: 200,
      body: c.url.searchParams.get("before")
        ? [{ id: 1, at: 1, actor: "admin", action: "login", detail: {} }]
        : Array.from({ length: 50 }, (_, i) => ({
            id: 100 - i,
            at: 1_700_000_000,
            actor: "admin",
            action: "target_created",
            target: "target:1",
            detail: { name: "x" },
          })),
    }),
    ...extra,
  });
}

describe("settings page", () => {
  it("validates the new password and posts the change", async () => {
    const api = server({ "POST /auth/password": { status: 204 } });
    renderApp("/settings");
    fireEvent.change(await screen.findByLabelText("Current password"), {
      target: { value: "old password 1" },
    });
    fireEvent.change(screen.getByLabelText("New password"), { target: { value: "short" } });
    fireEvent.change(screen.getByLabelText("Confirm new password"), {
      target: { value: "other" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    expect(screen.getByText("Use 12–256 characters.")).toBeTruthy();
    expect(screen.getByText("The passwords do not match.")).toBeTruthy();
    expect(api.find("POST", "/auth/password")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("New password"), {
      target: { value: "a much longer password" },
    });
    fireEvent.change(screen.getByLabelText("Confirm new password"), {
      target: { value: "a much longer password" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    expect(await screen.findByText(/Password changed/)).toBeTruthy();
    expect(api.find("POST", "/auth/password")[0]?.body).toEqual({
      current_password: "old password 1",
      new_password: "a much longer password",
    });
  });

  it("counts a new password's characters as the server does", async () => {
    const api = server({ "POST /auth/password": { status: 204 } });
    renderApp("/settings");
    fireEvent.change(await screen.findByLabelText("Current password"), {
      target: { value: "old password 1" },
    });
    // Eleven characters, twelve UTF-16 units.
    for (const label of ["New password", "Confirm new password"]) {
      fireEvent.change(screen.getByLabelText(label), { target: { value: "abcdefghij😀" } });
    }
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    expect(screen.getByText("Use 12–256 characters.")).toBeTruthy();
    expect(api.find("POST", "/auth/password")).toHaveLength(0);
    // 256 characters is the limit, even when they take 512 units.
    const longest = "😀".repeat(256);
    expect(
      screen.getByLabelText<HTMLInputElement>("New password").maxLength,
    ).toBeGreaterThanOrEqual(longest.length);
    for (const label of ["New password", "Confirm new password"]) {
      fireEvent.change(screen.getByLabelText(label), { target: { value: longest } });
    }
    fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    await waitFor(() => expect(api.find("POST", "/auth/password")).toHaveLength(1));
  });

  it("names the account for password managers", async () => {
    server();
    renderApp("/settings");
    const form = (await screen.findByLabelText("Current password")).closest("form");
    const user = form?.querySelector<HTMLInputElement>('input[autocomplete="username"]');
    expect(user?.value).toBe("admin");
  });

  it("clears the current password only when it was wrong", async () => {
    let reply = { status: 400, body: apiError("invalid", "Password must be 12–256 characters.") };
    server({ "POST /auth/password": () => reply });
    renderApp("/settings");
    const current = await screen.findByLabelText<HTMLInputElement>("Current password");
    const fill = () => {
      fireEvent.change(current, { target: { value: "old password 1" } });
      for (const label of ["New password", "Confirm new password"]) {
        fireEvent.change(screen.getByLabelText(label), {
          target: { value: "a much longer password" },
        });
      }
      fireEvent.click(screen.getByRole("button", { name: "Change password" }));
    };
    fill();
    expect(await screen.findByText("Password must be 12–256 characters.")).toBeTruthy();
    expect(current.value).toBe("old password 1");

    reply = {
      status: 403,
      body: apiError("invalid_credentials", "The current password is wrong."),
    };
    fill();
    expect(await screen.findByText("The current password is wrong.")).toBeTruthy();
    expect(current.value).toBe("");
  });

  it("shows a new API key once with a warning", async () => {
    const api = server({
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    renderApp("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "+ Create key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    // It opens on its one field rather than on its close button.
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Name"));
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    expect(await screen.findByDisplayValue("pdt_3_secret")).toBeTruthy();
    expect(screen.getByText("Copy this key now. It is shown only once.")).toBeTruthy();
    expect(api.find("POST", "/api-keys")[0]?.body).toEqual({ name: "backup" });
  });

  it("keeps a new API key on screen until it is acknowledged", async () => {
    server({
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    renderApp("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "+ Create key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    const key = await screen.findByDisplayValue("pdt_3_secret");
    // Focus leaves the vanished Create key button for the key itself.
    expect(document.activeElement).toBe(key);
    pressBackdrop(dialog);
    expect(confirm).not.toHaveBeenCalled();
    pressEscape(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(screen.getByDisplayValue("pdt_3_secret")).toBe(key);
    fireEvent.click(within(dialog).getByRole("button", { name: "I saved it" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("forgets a new API key once its dialog is closed", async () => {
    server({
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    const qc = renderWithClient("/settings");
    const held = () =>
      qc
        .getMutationCache()
        .getAll()
        .some((m) => JSON.stringify(m.state.data ?? null).includes("pdt_3_secret"));
    fireEvent.click(await screen.findByRole("button", { name: "+ Create key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    expect(await screen.findByDisplayValue("pdt_3_secret")).toBeTruthy();
    expect(held()).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "I saved it" }));
    await waitFor(() => expect(held()).toBe(false));
  });

  it("closes a copied key's dialog without asking", async () => {
    server({
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    onTestFinished(() => void Reflect.deleteProperty(navigator, "clipboard"));
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    renderApp("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "+ Create key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Copy" }));
    expect(await within(dialog).findByText("Copied to the clipboard.")).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith("pdt_3_secret");
    // Still not on a stray click beside it.
    pressBackdrop(dialog);
    expect(screen.getByRole("dialog")).toBe(dialog);
    pressEscape(dialog);
    expect(confirm).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("holds the dialog while a key is being created", async () => {
    server();
    const answer = globalThis.fetch;
    let answerPost = () => {};
    vi.stubGlobal("fetch", (r: Request) =>
      r.method === "POST"
        ? new Promise<Response>((resolve) => {
            answerPost = () => resolve(new Response(null, { status: 500 }));
          })
        : answer(r),
    );
    // A creation left running would keep its mutation, and TanStack's checks on it, alive.
    onTestFinished(() => answerPost());
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    renderApp("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "+ Create key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("button", { name: "Create key" }).getAttribute("aria-busy"),
      ).toBe("true"),
    );
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(
      true,
    );
    pressBackdrop(dialog);
    pressEscape(dialog);
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("dialog")).toBe(dialog);
  });

  it("revokes every other session after a confirmation, keeping this one", async () => {
    const api = server({
      "GET /sessions": {
        status: 200,
        body: [
          {
            id: 2,
            username: "admin",
            created_at: 1,
            last_seen_at: 9,
            expires_at: 3,
            current: false,
          },
          {
            id: 1,
            username: "admin",
            created_at: 1,
            last_seen_at: 2,
            expires_at: 3,
            current: true,
          },
          {
            id: 3,
            username: "admin",
            created_at: 1,
            last_seen_at: 5,
            expires_at: 3,
            current: false,
          },
        ],
      },
      "DELETE /sessions/{id}": (_c: Call, p: Record<string, string>) =>
        p.id === "3" ? { status: 404, body: apiError("not_found") } : { status: 204 },
    });
    renderApp("/settings");
    const table = (await screen.findByText("This session")).closest("table") as HTMLElement;
    // This browser first.
    expect(within(table).getAllByRole("row")[1]?.textContent).toContain("This session");
    await waitFor(() => expect(api.find("GET", "/audit").length).toBeGreaterThan(0));
    const auditLoads = api.find("GET", "/audit").length;
    fireEvent.click(screen.getByRole("button", { name: "Revoke all others (2)" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Revoke 2 other sessions?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Revoke all others" }));
    // A session that is already gone (404) does not stop the rest.
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("DELETE", "/sessions/2")).toHaveLength(1);
    expect(api.find("DELETE", "/sessions/3")).toHaveLength(1);
    expect(api.find("DELETE", "/sessions/1")).toHaveLength(0);
    // The audit log on the same page shows the revocations without a reload.
    await waitFor(() => expect(api.find("GET", "/audit").length).toBeGreaterThan(auditLoads));
  });

  it("clears a session or key that is already gone when revoking it", async () => {
    const api = server({
      "GET /api-keys": {
        status: 200,
        body: [{ id: 7, name: "old", created_at: 1, last_used_at: null }],
      },
      "DELETE /sessions/{id}": { status: 404, body: apiError("not_found", "Not found.") },
      "DELETE /api-keys/{id}": { status: 404, body: apiError("not_found", "Not found.") },
    });
    renderApp("/settings");
    await screen.findByText("This session");
    await screen.findByRole("table", { name: "API keys" });
    const sessionLoads = api.find("GET", "/sessions").length;
    const keyLoads = api.find("GET", "/api-keys").length;
    const [session, key] = screen.getAllByRole("button", { name: "Revoke" });
    fireEvent.click(session as HTMLElement);
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Revoke session",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("GET", "/sessions").length).toBeGreaterThan(sessionLoads);

    fireEvent.click(key as HTMLElement);
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Revoke key" }),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("GET", "/api-keys").length).toBeGreaterThan(keyLoads);
  });

  it("reloads the sessions when revoking all others fails part-way", async () => {
    const other = (id: number, last_seen_at: number) => ({
      id,
      username: "admin",
      created_at: 1,
      last_seen_at,
      expires_at: 3,
      current: false,
    });
    const api = server({
      "GET /sessions": {
        status: 200,
        body: [{ ...other(1, 2), current: true }, other(2, 9), other(3, 8), other(4, 7)],
      },
      "DELETE /sessions/{id}": (_c: Call, p: Record<string, string>) =>
        p.id === "3"
          ? { status: 500, body: apiError("internal", "Something went wrong.", "req-9") }
          : { status: 204 },
    });
    renderApp("/settings");
    await screen.findByText("This session");
    const loads = api.find("GET", "/sessions").length;
    fireEvent.click(screen.getByRole("button", { name: "Revoke all others (3)" }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Revoke all others" }));
    expect(await within(dialog).findByText("Request ID: req-9")).toBeTruthy();
    // Session 2 is gone on the server, so the list must not keep showing it.
    expect(api.find("DELETE", "/sessions/2")).toHaveLength(1);
    expect(api.find("GET", "/sessions").length).toBeGreaterThan(loads);
  });

  it("marks the current session and pages the audit log with before=", async () => {
    const api = server();
    renderApp("/settings");
    expect(await screen.findByText("This session")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Revoke" })).toHaveLength(1);
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(api.find("GET", "/audit")).toHaveLength(2));
    expect(api.find("GET", "/audit")[1]?.url.searchParams.get("before")).toBe("51");
  });

  it("shows a failed Load more of the audit log next to the button and keeps the list", async () => {
    let fail = true;
    const api = server({
      "GET /audit": (c: Call) =>
        c.url.searchParams.get("before")
          ? fail
            ? { status: 500, body: apiError("internal", "Something went wrong.", "req-7") }
            : { status: 200, body: [{ id: 1, at: 1, actor: "admin", action: "login", detail: {} }] }
          : {
              status: 200,
              body: Array.from({ length: 50 }, (_, i) => ({
                id: 100 - i,
                at: 1_700_000_000,
                actor: "admin",
                action: "target_created",
                detail: {},
              })),
            },
    });
    renderApp("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    const card = screen.getByRole("region", { name: "Audit log" });
    expect(await within(card).findByText("Request ID: req-7")).toBeTruthy();
    expect(within(card).queryByText("Could not load this")).toBeNull();
    expect(within(card).getAllByText("target_created")).toHaveLength(50);
    // The error sits after the button, where the eye already is.
    const button = within(card).getByRole("button", { name: "Load more" });
    const alert = within(card).getByRole("alert");
    expect(button.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    fail = false;
    fireEvent.click(button);
    expect(await within(card).findByText("login")).toBeTruthy();
    expect(within(card).queryByRole("alert")).toBeNull();
    expect(api.find("GET", "/audit")).toHaveLength(3);
  });

  it("gives the exact time behind a session's last visit and a key's last use", async () => {
    server({
      "GET /api-keys": {
        status: 200,
        body: [
          { id: 1, name: "used", created_at: 1, last_used_at: 1_700_000_000 },
          { id: 2, name: "unused", created_at: 1, last_used_at: null },
        ],
      },
    });
    renderApp("/settings");
    const sessions = (await screen.findByText("This session")).closest("table") as HTMLElement;
    const seen = within(sessions).getAllByRole("row")[1]?.querySelector("time");
    expect(seen?.getAttribute("title")).toBe(formatDateTime(2));
    const keys = await screen.findByRole("table", { name: "API keys" });
    const [, used, unused] = within(keys).getAllByRole("row");
    expect(used?.querySelector("time")?.getAttribute("dateTime")).toBe(
      new Date(1_700_000_000_000).toISOString(),
    );
    expect(unused?.querySelector("time")).toBeNull();
    expect(unused?.textContent).toContain("never");
  });

  it("cancels its requests when the page goes away", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderPage(<SettingsPage />);
    const paths = ["/sessions", "/api-keys", "/audit"];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual([false, false, false]);
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual([true, true, true]);
  });
});
