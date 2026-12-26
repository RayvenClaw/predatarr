import { timeoutManager } from "@tanstack/react-query";
import { answerDiscard } from "../../test/discard";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { App, makeQueryClient } from "../../app/App";
import { ui } from "../../components/ui";
import { formatDateTime } from "../../lib/format";
import { guarding } from "../../lib/hooks";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderApp, renderPage } from "../../test/render";
import { SettingsPage } from "./SettingsPage";

// Vitest blanks CSS imports and the project has no Node types, so read stylesheets from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};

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

const CONFIG = {
  format: "predatarr-config",
  version: 1,
  exported_at: 1,
  targets: [],
  instances: [],
};

/** Downloads the page starts: what each object URL held, and the links clicked to save them. */
function captureDownloads() {
  const blobs = new Map<string, Blob>();
  const create = vi.spyOn(URL, "createObjectURL").mockImplementation((b) => {
    const url = `blob:test/${blobs.size + 1}`;
    blobs.set(url, b as Blob);
    return url;
  });
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const saved: { href: string; name: string; blob: Blob | undefined }[] = [];
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    const href = this.getAttribute("href") ?? "";
    saved.push({ href, name: this.download, blob: blobs.get(href) });
  });
  onTestFinished(() => {
    create.mockRestore();
    revoke.mockRestore();
    click.mockRestore();
  });
  return { saved, revoke };
}

const RETENTION = {
  request_log_days: 30,
  arr_request_days: 7,
  indexer_stats_days: 365,
  filter_stats_days: 365,
  history_days: 730,
  outcome_days: 730,
  hunt_days: null,
  queue_action_days: null,
  audit_days: null,
  log_days: 14,
};

const SNAPSHOT = {
  name: "predatarr-20261029-031700Z.db",
  bytes: 150_000_000,
  created_at: 1_793_243_820,
};

const SCHEDULE = {
  settings: {
    enabled: true,
    cron: "17 3 * * *",
    time_zone: "",
    utc_offset: 0,
    keep_count: 7,
    keep_days: null,
  },
  dir: "/data/backups",
  next_run_at: 4_000_000_000,
  running: false,
  last_run_at: 1_793_243_820,
  last_ok_at: 1_793_243_830,
  last_error: null,
  last_bytes: 150_000_000,
  snapshots: [SNAPSHOT],
};

function server(extra = {}) {
  return mockApi({
    "GET /auth/me": { status: 200, body: ME },
    "GET /auth/2fa": {
      status: 200,
      body: { enabled: false, enabled_at: null, recovery_codes_left: 0 },
    },
    "GET /sessions": {
      status: 200,
      body: [
        { id: 1, username: "admin", created_at: 1, last_seen_at: 2, expires_at: 3, current: true },
        { id: 2, username: "admin", created_at: 1, last_seen_at: 2, expires_at: 3, current: false },
      ],
    },
    "GET /api-keys": { status: 200, body: [] },
    "GET /ai-keys": { status: 200, body: [] },
    "GET /retention": { status: 200, body: RETENTION },
    "GET /system/storage": {
      status: 200,
      body: {
        disk: null,
        database_bytes: 0,
        reusable_bytes: 0,
        total_bytes: 0,
        when_disk_full: "",
        parts: [],
      },
    },
    "GET /backup/schedule": { status: 200, body: SCHEDULE },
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
  it("names the password card when there is no password to change", async () => {
    server({ "GET /auth/me": { status: 200, body: { kind: "proxy", name: "admin" } } });
    renderApp("/settings/account");
    const card = await screen.findByRole("region", { name: "Password" });
    expect(within(card).getByText(/through the reverse proxy/)).toBeTruthy();
    expect(within(card).queryByLabelText("Current password")).toBeNull();
  });

  it("titles a failed card by what it could not load", async () => {
    server({
      "GET /api-keys": { status: 500, body: apiError("internal", "Something went wrong.") },
    });
    renderApp("/settings/access");
    const card = await screen.findByRole("region", { name: "API keys" });
    expect(await within(card).findByText("Could not load the API keys")).toBeTruthy();
  });

  it("validates the new password and posts the change", async () => {
    const api = server({ "POST /auth/password": { status: 204 } });
    renderApp("/settings/account");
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
    renderApp("/settings/account");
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
    renderApp("/settings/account");
    const form = (await screen.findByLabelText("Current password")).closest("form");
    const user = form?.querySelector<HTMLInputElement>('input[autocomplete="username"]');
    expect(user?.value).toBe("admin");
  });

  it("clears the current password only when it was wrong", async () => {
    let reply = { status: 400, body: apiError("invalid", "Password must be 12–256 characters.") };
    server({ "POST /auth/password": () => reply });
    renderApp("/settings/account");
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
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    // It opens on its one field rather than on its close button.
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Name"));
    // No stray characters in the form (a ")" once rendered below its fields).
    const form = dialog.querySelector("form");
    expect([...(form?.childNodes ?? [])].filter((n) => n.nodeType === Node.TEXT_NODE)).toEqual([]);
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    expect(await screen.findByDisplayValue("pdt_3_secret")).toBeTruthy();
    expect(screen.getByText("Copy this key now. It is shown only once.")).toBeTruthy();
    expect(api.find("POST", "/api-keys")[0]?.body).toEqual({ name: "backup" });
  });

  it("counts a key name in characters, as the server does", async () => {
    const api = server({
      "POST /api-keys": {
        status: 201,
        body: { id: 5, name: "tv", created_at: 1, key: "pdt_5_secret" },
      },
    });
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    const name = within(dialog).getByLabelText("Name");
    // 65 letters are too many; 40 emoji (80 UTF-16 units) are 40 characters, which fits.
    fireEvent.change(name, { target: { value: "a".repeat(65) } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    expect(await within(dialog).findByText("Use 1–64 characters.")).toBeTruthy();
    expect(name.getAttribute("maxlength")).toBeNull();
    const emoji = "📺".repeat(40);
    fireEvent.change(name, { target: { value: emoji } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    expect(await screen.findByDisplayValue("pdt_5_secret")).toBeTruthy();
    expect(api.find("POST", "/api-keys")[0]?.body).toEqual({ name: emoji });
  });

  it("links the API reference and the OpenAPI document from the API keys", async () => {
    server();
    renderApp("/settings/access");
    const ref = await screen.findByRole("link", { name: "API reference" });
    expect(ref.getAttribute("href")).toBe("api/v1/reference");
    expect(screen.getByRole("link", { name: "OpenAPI document" }).getAttribute("href")).toBe(
      "api/v1/openapi.json",
    );
  });

  it("creates an API key that expires and only reads", async () => {
    const api = server({
      "POST /api-keys": {
        status: 201,
        body: {
          id: 4,
          name: "ci",
          created_at: 1,
          expires_at: 2,
          scope: "read",
          key: "pdt_4_secret",
        },
      },
    });
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "ci" } });
    fireEvent.change(within(dialog).getByLabelText("Expires"), { target: { value: "90" } });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /Read-only/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    expect(await screen.findByDisplayValue("pdt_4_secret")).toBeTruthy();
    expect(api.find("POST", "/api-keys")[0]?.body).toEqual({
      name: "ci",
      expires_in_days: 90,
      scope: "read",
    });
  });
  it("asks before a jump to another page drops a key not copied yet", async () => {
    server({
      "GET /api-keys": { status: 200, body: [] },
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    await screen.findByDisplayValue("pdt_3_secret");
    expect(guarding()).toBe(true);

    fireEvent.click(within(dialog).getByRole("button", { name: "I saved it" }));
    await waitFor(() => expect(screen.queryByDisplayValue("pdt_3_secret")).toBeNull());
    expect(guarding()).toBe(false);
  });

  it("creates an AI key apart from the API keys and shows it once", async () => {
    const api = server({
      "GET /ai-keys": {
        status: 200,
        body: [
          {
            id: 5,
            name: "Claude Code",
            created_at: 1,
            last_used_at: null,
            expires_at: null,
            expired: false,
            scope: "read",
          },
        ],
      },
      "POST /ai-keys": {
        status: 201,
        body: { id: 6, name: "debugger", created_at: 1, key: "pdai_6_secret" },
      },
      "DELETE /ai-keys/{id}": { status: 204 },
    });
    renderApp("/settings/access");
    const table = await screen.findByRole("table", { name: "AI keys" });
    expect(within(table).getByText("Claude Code")).toBeTruthy();
    // The API keys card stays empty and keeps its own button.
    expect(screen.getByText("No API keys")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create AI key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an AI key" });
    expect(within(dialog).getByText(/Authorization: Bearer/)).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "debugger" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create AI key" }));
    expect(await screen.findByDisplayValue("pdai_6_secret")).toBeTruthy();
    expect(api.find("POST", "/ai-keys")[0]?.body).toEqual({ name: "debugger" });
    expect(api.find("POST", "/api-keys")).toHaveLength(0);
  });

  it("revokes an AI key", async () => {
    const api = server({
      "GET /ai-keys": {
        status: 200,
        body: [
          {
            id: 5,
            name: "Claude Code",
            created_at: 1,
            last_used_at: null,
            expires_at: null,
            expired: false,
            scope: "read",
          },
        ],
      },
      "DELETE /ai-keys/{id}": { status: 204 },
    });
    renderApp("/settings/access");
    const table = await screen.findByRole("table", { name: "AI keys" });
    fireEvent.click(within(table).getByRole("button", { name: "Revoke" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Revoke “Claude Code”?" });
    expect(within(dialog).getByText(/The agent loses access/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Revoke key" }));
    await waitFor(() => expect(api.find("DELETE", "/ai-keys/5")).toHaveLength(1));
  });

  it("keeps a new API key on screen until it is acknowledged", async () => {
    server({
      "POST /api-keys": {
        status: 201,
        body: { id: 3, name: "backup", created_at: 1, key: "pdt_3_secret" },
      },
    });
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    const key = await screen.findByDisplayValue("pdt_3_secret");
    // Focus leaves the vanished Create API key button for the key itself.
    expect(document.activeElement).toBe(key);
    pressBackdrop(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    pressEscape(dialog);
    answerDiscard("Keep editing");
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(answerDiscard("Keep editing")).toContain("not shown again");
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
    const qc = renderWithClient("/settings/access");
    const held = () =>
      qc
        .getMutationCache()
        .getAll()
        .some((m) => JSON.stringify(m.state.data ?? null).includes("pdt_3_secret"));
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    expect(await screen.findByDisplayValue("pdt_3_secret")).toBeTruthy();
    expect(held()).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "I saved it" }));
    // A second after the dialog lets go of it.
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
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Copy" }));
    expect(await within(dialog).findByText("Copied to the clipboard.")).toBeTruthy();
    expect(writeText).toHaveBeenCalledWith("pdt_3_secret");
    // Still not on a stray click beside it.
    pressBackdrop(dialog);
    expect(screen.getByRole("dialog")).toBe(dialog);
    pressEscape(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();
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
    // Closing now would lose the key unseen, so there is nothing to confirm, and no yes closes it.
    renderApp("/settings/access");
    fireEvent.click(await screen.findByRole("button", { name: "Create API key" }));
    const dialog = await screen.findByRole("dialog", { name: "Create an API key" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create API key" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("button", { name: "Create API key" }).getAttribute("aria-busy"),
      ).toBe("true"),
    );
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(
      true,
    );
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Close" }).disabled).toBe(
      true,
    );
    pressBackdrop(dialog);
    pressEscape(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("dialog")).toBe(dialog);

    // Chrome closes it regardless on a second Escape. The creation runs on with nobody watching,
    // and TanStack must not re-check it on every tick until it ends.
    const timers = vi.spyOn(timeoutManager, "setTimeout");
    onTestFinished(() => timers.mockRestore());
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(timers.mock.calls.filter(([, ms]) => ms < 1_000).length).toBeLessThan(3);
  });

  it("signs everyone else out after a confirmation, keeping this one", async () => {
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
            username: "bob",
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
    renderApp("/settings/account");
    const table = (await screen.findByText("This session")).closest("table") as HTMLElement;
    // This browser first.
    expect(within(table).getAllByRole("row")[1]?.textContent).toContain("This session");
    fireEvent.click(screen.getByRole("button", { name: "Sign out everyone else (2)" }));
    const dialog = await screen.findByRole("alertdialog", {
      name: "Sign out 2 other sessions, of every user?",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Sign out everyone else" }));
    // A session that is already gone (404) does not stop the rest.
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("DELETE", "/sessions/2")).toHaveLength(1);
    expect(api.find("DELETE", "/sessions/3")).toHaveLength(1);
    expect(api.find("DELETE", "/sessions/1")).toHaveLength(0);
  });

  it("clears a session or key that is already gone when revoking it", async () => {
    const api = server({
      "GET /api-keys": {
        status: 200,
        body: [
          {
            id: 7,
            name: "old",
            created_at: 1,
            last_used_at: null,
            expires_at: null,
            expired: false,
            scope: "full",
          },
        ],
      },
      "DELETE /sessions/{id}": { status: 404, body: apiError("not_found", "Not found.") },
      "DELETE /api-keys/{id}": { status: 404, body: apiError("not_found", "Not found.") },
    });
    const account = renderApp("/settings/account");
    await screen.findByText("This session");
    const sessionLoads = api.find("GET", "/sessions").length;
    fireEvent.click(screen.getByRole("button", { name: "Revoke" }));
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Revoke session",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("GET", "/sessions").length).toBeGreaterThan(sessionLoads);
    account.unmount();

    renderApp("/settings/access");
    await screen.findByRole("table", { name: "API keys" });
    const keyLoads = api.find("GET", "/api-keys").length;
    fireEvent.click(screen.getByRole("button", { name: "Revoke" }));
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Revoke key" }),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("GET", "/api-keys").length).toBeGreaterThan(keyLoads);
  });

  it("signs out your own other sessions in one request and says how many", async () => {
    const mine = (id: number, current = false) => ({
      id,
      username: "admin",
      created_at: 1,
      last_seen_at: id,
      expires_at: 3,
      current,
    });
    const api = server({
      "GET /sessions": { status: 200, body: [mine(1, true), mine(2), mine(3)] },
      "POST /sessions/revoke-others": { status: 200, body: { revoked: 2 } },
    });
    renderApp("/settings/account");
    await screen.findByText("This session");
    // With only your own sessions there, the action for everyone would do the same.
    expect(screen.queryByRole("button", { name: /Sign out everyone else/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign out my other sessions (2)" }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Sign out my other sessions" }));
    expect(await screen.findByText("Signed out 2 sessions.")).toBeTruthy();
    expect(api.find("POST", "/sessions/revoke-others")).toHaveLength(1);
    expect(api.find("DELETE", "/sessions/2")).toHaveLength(0);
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
        body: [
          { ...other(1, 2), current: true },
          other(2, 9),
          { ...other(3, 8), username: "bob" },
          other(4, 7),
        ],
      },
      "DELETE /sessions/{id}": (_c: Call, p: Record<string, string>) =>
        p.id === "3"
          ? { status: 500, body: apiError("internal", "Something went wrong.", "req-9") }
          : { status: 204 },
    });
    renderApp("/settings/account");
    await screen.findByText("This session");
    const loads = api.find("GET", "/retention").length;
    fireEvent.click(screen.getByRole("button", { name: "Sign out everyone else (3)" }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Sign out everyone else" }));
    expect(await within(dialog).findByText("Request ID: req-9")).toBeTruthy();
    // Session 2 is gone on the server, so the list must not keep showing it.
    expect(api.find("DELETE", "/sessions/2")).toHaveLength(1);
    expect(api.find("GET", "/sessions").length).toBeGreaterThan(loads);
  });

  it("shows how long each kind of record is kept and saves a change", async () => {
    const api = server({
      "PUT /retention": (c: Call) => ({
        status: 200,
        body: { settings: c.body, removed: 1234 },
      }),
    });
    renderPage(<SettingsPage />, { path: "/settings/data", route: "/settings/:group" });
    const form = await screen.findByRole("form", { name: "Data retention" });
    const hunts = within(form).getByLabelText("Hunts (days)") as HTMLInputElement;
    expect(hunts.value).toBe("");
    expect(hunts.placeholder).toBe("Forever");
    expect(
      (within(form).getByLabelText("Indexer request log (days)") as HTMLInputElement).value,
    ).toBe("30");

    // Out of range: nothing is sent, and the field says why.
    fireEvent.change(hunts, { target: { value: "5" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save retention" }));
    expect(
      await within(form).findByText(
        "A whole number from 30 to 3,650. Or leave it empty to keep them forever.",
      ),
    ).toBeTruthy();
    expect(api.find("PUT", "/retention")).toHaveLength(0);

    fireEvent.change(hunts, { target: { value: "90" } });
    fireEvent.change(within(form).getByLabelText("Audit log (days)"), { target: { value: "365" } });
    fireEvent.change(within(form).getByLabelText("Indexer statistics (days)"), {
      target: { value: "" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save retention" }));
    expect(await within(form).findByText("Saved · deleted 1,234 old records")).toBeTruthy();
    expect(api.find("PUT", "/retention")[0]?.body).toEqual({
      ...RETENTION,
      hunt_days: 90,
      audit_days: 365,
      indexer_stats_days: null,
    });
  });

  it("shows the snapshot schedule, refuses what the server would and saves a change", async () => {
    const api = server({
      "PUT /backup/schedule": (c: Call) => ({
        status: 200,
        body: { ...SCHEDULE, settings: c.body },
      }),
    });
    renderPage(<SettingsPage />, { path: "/settings/data", route: "/settings/:group" });
    const form = await screen.findByRole("form", { name: "Snapshot schedule" });
    const cron = within(form).getByLabelText("When (cron)") as HTMLInputElement;
    expect(cron.value).toBe("17 3 * * *");
    expect((within(form).getByLabelText("Fixed UTC offset") as HTMLInputElement).value).toBe(
      "UTC+00:00",
    );
    const count = within(form).getByLabelText("Keep at most (snapshots)") as HTMLInputElement;
    expect(count.value).toBe("7");

    // Keeping everything forever is refused before anything is sent.
    fireEvent.change(count, { target: { value: "" } });
    fireEvent.change(within(form).getByLabelText("Fixed UTC offset"), { target: { value: "+25" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save schedule" }));
    expect(
      await within(form).findByText("Keep a number of snapshots, an age, or both."),
    ).toBeTruthy();
    expect(within(form).getByText("Enter an offset like +02:00.")).toBeTruthy();
    expect(api.find("PUT", "/backup/schedule")).toHaveLength(0);

    fireEvent.click(within(form).getByRole("button", { name: "Sundays at 04:30" }));
    expect(cron.value).toBe("30 4 * * 0");
    expect(
      within(form).getByRole("button", { name: "Sundays at 04:30" }).getAttribute("aria-pressed"),
    ).toBe("true");
    // A time zone takes the place of the offset, the wrong one typed above included.
    fireEvent.change(within(form).getByLabelText("Time zone"), { target: { value: "berlin" } });
    fireEvent.mouseDown(within(form).getByRole("option", { name: "Europe/Berlin" }));
    expect(within(form).queryByLabelText("Fixed UTC offset")).toBeNull();
    fireEvent.change(within(form).getByLabelText("Delete after (days)"), {
      target: { value: "60" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save schedule" }));
    expect(await within(form).findByText("Saved")).toBeTruthy();
    expect(api.find("PUT", "/backup/schedule")[0]?.body).toEqual({
      enabled: true,
      cron: "30 4 * * 0",
      time_zone: "Europe/Berlin",
      utc_offset: 0,
      keep_count: null,
      keep_days: 60,
    });
  });

  it("lists the stored snapshots, takes one now and deletes one", async () => {
    const api = server({
      "POST /backup/snapshots": { status: 202, body: { ...SCHEDULE, running: true } },
      "DELETE /backup/snapshots/predatarr-20261029-031700Z.db": { status: 204 },
    });
    renderPage(<SettingsPage />, { path: "/settings/data", route: "/settings/:group" });
    const card = await screen.findByRole("region", { name: "Scheduled snapshots" });
    const table = await within(card).findByRole("table", { name: "Snapshots" });
    expect(within(table).getByText(SNAPSHOT.name)).toBeTruthy();
    expect(within(table).getByText(formatDateTime(SNAPSHOT.created_at))).toBeTruthy();
    // A plain link, so the browser streams the file to disk.
    const link = within(table).getByRole("link", { name: `Download ${SNAPSHOT.name}` });
    expect(link.getAttribute("href")).toMatch(
      /\/api\/v1\/backup\/snapshots\/predatarr-20261029-031700Z\.db$/,
    );
    expect(link.getAttribute("download")).toBe(SNAPSHOT.name);
    expect(within(card).getByText("/data/backups")).toBeTruthy();

    fireEvent.click(within(card).getByRole("button", { name: "Take a snapshot now" }));
    expect(await within(card).findByText("Writing a snapshot…")).toBeTruthy();
    expect(api.find("POST", "/backup/snapshots")).toHaveLength(1);

    fireEvent.click(within(table).getByRole("button", { name: `Delete ${SNAPSHOT.name}` }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete this snapshot?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete snapshot" }));
    await waitFor(() =>
      expect(api.find("DELETE", "/backup/snapshots/predatarr-20261029-031700Z.db")).toHaveLength(1),
    );
  });

  it("says why the last snapshot failed and when none is scheduled", async () => {
    server({
      "GET /backup/schedule": {
        status: 200,
        body: {
          ...SCHEDULE,
          settings: { ...SCHEDULE.settings, enabled: false },
          next_run_at: null,
          last_error: "disk_full",
          snapshots: [],
        },
      },
    });
    renderPage(<SettingsPage />, { path: "/settings/data", route: "/settings/:group" });
    const card = await screen.findByRole("region", { name: "Scheduled snapshots" });
    expect(
      await within(card).findByText("The last snapshot failed: the disk is full."),
    ).toBeTruthy();
    expect(within(card).getByText("Off")).toBeTruthy();
    expect(within(card).getByText("No snapshot has been written yet.")).toBeTruthy();
  });

  it("marks the current session", async () => {
    server();
    renderApp("/settings/account");
    expect(await screen.findByText("This session")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Revoke" })).toHaveLength(1);
  });

  it("shows what is running: version, time up and database size", async () => {
    server({
      "GET /system/status": {
        status: 200,
        body: STATUS,
      },
    });
    renderApp("/settings/system");
    const card = await screen.findByRole("region", { name: "Status" });
    expect(await within(card).findByText("1.2.3")).toBeTruthy();
    expect(within(card).getByText("0123456789ab")).toBeTruthy();
    expect(within(card).getByText("1 day 2 h")).toBeTruthy();
    const license = within(card).getByRole("link", { name: /GPL-3\.0/ });
    expect(license.getAttribute("href")).toBe("licenses.txt");
    expect(within(card).getByText("3.0 MB")).toBeTruthy();
  });

  it("shows the log level and changes it", async () => {
    let filter = "info";
    const api = server({
      "GET /system/status": { status: 200, body: STATUS },
      "GET /logs/level": () => ({
        status: 200,
        body: { filter, default: "info", changed: filter !== "info" },
      }),
      "PUT /logs/level": (c: Call) => {
        filter = (c.body as { filter: string | null }).filter ?? "info";
        return { status: 200, body: { filter, default: "info", changed: filter !== "info" } };
      },
    });
    renderApp("/settings/system");
    const card = await screen.findByRole("region", { name: "Status" });
    const select = (await within(card).findByRole("combobox", {
      name: "Log level",
    })) as HTMLSelectElement;
    expect(select.value).toBe("info");
    await waitFor(() => expect(api.find("GET", "/audit").length).toBeGreaterThan(0));
    const audits = api.find("GET", "/audit").length;
    fireEvent.change(select, { target: { value: "debug" } });
    await waitFor(() => expect(api.find("PUT", "/logs/level")).toHaveLength(1));
    expect(api.find("PUT", "/logs/level")[0]?.body).toEqual({ filter: "debug" });
    // The change is audited: the audit log below shows it.
    await waitFor(() => expect(api.find("GET", "/audit").length).toBeGreaterThan(audits));
    fireEvent.click(await within(card).findByRole("button", { name: "Back to info" }));
    await waitFor(() => expect(api.find("PUT", "/logs/level")).toHaveLength(2));
    expect(api.find("PUT", "/logs/level")[1]?.body).toEqual({ filter: null });
  });

  it("says when the log level could not be read, and reads it again", async () => {
    let fail = true;
    server({
      "GET /system/status": { status: 200, body: STATUS },
      "GET /logs/level": () =>
        fail
          ? { status: 500, body: apiError("internal", "Something went wrong.") }
          : { status: 200, body: { filter: "info", default: "info", changed: false } },
    });
    renderApp("/settings/system");
    const card = await screen.findByRole("region", { name: "Status" });
    const alert = await within(card).findByRole("alert");
    expect(alert.textContent).toContain("Could not read the log level");
    fail = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await within(card).findByRole("combobox", { name: "Log level" })).toBeTruthy();
  });

  it("lists the background jobs and the disk, and runs a job now", async () => {
    const api = server({
      "GET /system/status": { status: 200, body: STATUS },
      "POST /system/jobs/retention/run": { status: 202 },
    });
    renderApp("/settings/system");
    const card = await screen.findByRole("region", { name: "Status" });
    expect(await within(card).findByText("Library sync · Radarr")).toBeTruthy();
    expect(within(card).getByText(/40.0 GB of 100.0 GB/)).toBeTruthy();
    expect(within(card).getByText("Failed (failed)")).toBeTruthy();
    expect(within(card).getByText("No damage found", { exact: false })).toBeTruthy();
    // How the run before this one ended, with a crash's own message.
    expect(
      within(card).getByText(/^Crashed, .*: index out of bounds \(src\/hunt\/cycle\.rs:10:5\)$/),
    ).toBeTruthy();
    const jobs = within(card).getByRole("table", { name: "Background jobs" });
    for (const th of within(jobs).getAllByRole("columnheader"))
      expect(th.getAttribute("scope")).toBe("col");
    // A job that cannot be started by hand has no button.
    expect(within(card).queryByRole("button", { name: /Hunt cycle/ })).toBeNull();
    fireEvent.click(within(card).getByRole("button", { name: "Run now: Retention" }));
    await waitFor(() => expect(api.find("POST", "/system/jobs/retention/run")).toHaveLength(1));
    fireEvent.click(within(card).getByRole("button", { name: "Check now" }));
    await waitFor(() => expect(api.find("POST", "/system/integrity")).toHaveLength(1));
  });

  it("pages the audit log with before=", async () => {
    const api = server();
    renderApp("/settings/system");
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
    renderApp("/settings/system");
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    const card = screen.getByRole("region", { name: "Audit log" });
    expect(await within(card).findByText("Request ID: req-7")).toBeTruthy();
    expect(within(card).queryByText("Could not load the audit log")).toBeNull();
    expect(within(card).getAllByText("Target created")).toHaveLength(50);
    // The error sits after the button, where the eye already is.
    const button = within(card).getByRole("button", { name: "Load more" });
    const alert = within(card).getByRole("alert");
    expect(button.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    fail = false;
    fireEvent.click(button);
    expect(await within(card).findByText("Login")).toBeTruthy();
    expect(within(card).queryByRole("alert")).toBeNull();
    expect(api.find("GET", "/audit")).toHaveLength(3);
  });

  it("downloads the configuration and a database snapshot as files", async () => {
    // Timeouts only: reading a Blob waits on setImmediate, which the default fakes as well.
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
    const api = server({ "GET /backup/config": { status: 200, body: CONFIG } });
    const answer = globalThis.fetch;
    vi.stubGlobal("fetch", (r: Request) =>
      new URL(r.url).pathname.endsWith("/api/v1/backup/database")
        ? Promise.resolve(new Response("SQLite format 3\0pages", { status: 200 }))
        : answer(r),
    );
    const { saved, revoke } = captureDownloads();
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    fireEvent.click(within(card).getByRole("button", { name: "Download configuration" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]?.name).toMatch(/^predatarr-config-\d{4}-\d{2}-\d{2}\.json$/);
    expect(JSON.parse((await saved[0]?.blob?.text()) ?? "")).toEqual(CONFIG);
    expect(api.find("GET", "/backup/config")).toHaveLength(1);

    fireEvent.click(within(card).getByRole("button", { name: "Download database snapshot" }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]?.name).toMatch(/^predatarr-\d{4}-\d{2}-\d{2}\.db$/);
    expect(await saved[1]?.blob?.text()).toBe("SQLite format 3\0pages");
    // The links never stay in the card, and their URLs are freed afterwards.
    expect(card.querySelector("a[download]")).toBeNull();
    expect(revoke).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(revoke.mock.calls.map(([u]) => u)).toEqual(saved.map((f) => f.href));
  });

  it("saves nothing when a download fails or is not a backup", async () => {
    server({
      "GET /backup/config": { status: 200, body: "<html>Sign in</html>" },
      "GET /backup/database": {
        status: 500,
        body: apiError("internal", "Something went wrong.", "req-5"),
      },
    });
    const { saved } = captureDownloads();
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    fireEvent.click(within(card).getByRole("button", { name: "Download configuration" }));
    expect(await within(card).findByText(/not a predatarr backup/)).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Download database snapshot" }));
    expect(await within(card).findByText("Request ID: req-5")).toBeTruthy();
    expect(saved).toHaveLength(0);
  });

  it("previews a configuration restore, then applies it after a confirmation", async () => {
    const report = {
      dry_run: true,
      targets_created: ["HD"],
      targets_updated: ["4K"],
      instances_restored: ["sonarr"],
      instances_skipped: ["radarr"],
      discovery_settings_restored: true,
      bazarr_not_connected: [],
      discovery_rules_ignored: 0,
      indexers_restored: [],
      indexers_skipped: [],
      links_skipped: 0,
      indexer_sync_left_off: [],
      title_aliases_restored: 0,
      // A dry run counts the aliases of instances not set up here; an apply adds titles not found.
      title_aliases_skipped: 1,
      instances_created: [],
      indexers_created: [],
      usenet_providers_restored: [],
      usenet_providers_created: [],
      notify_channels_restored: [],
      notify_channels_skipped: [],
      settings_restored: [],
      secrets_needed: [],
    };
    const api = server({
      "POST /backup/config": (c: Call) => ({
        status: 200,
        body:
          c.url.searchParams.get("dry_run") === "true"
            ? report
            : { ...report, dry_run: false, title_aliases_restored: 1, title_aliases_skipped: 2 },
      }),
    });
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    const alias = (instance: string, alias: string) => ({
      instance,
      instance_kind: "sonarr",
      media_kind: "series",
      item_title: "Show",
      alias,
      blocked: false,
    });
    const doc = {
      ...CONFIG,
      title_aliases: [alias("sonarr", "A"), alias("sonarr", "B"), alias("radarr", "C")],
    };
    const file = new File([JSON.stringify(doc)], "predatarr-config.json", {
      type: "application/json",
    });
    fireEvent.change(within(card).getByLabelText("Configuration backup"), {
      target: { files: [file] },
    });
    const plan = await within(card).findByRole("region", {
      name: "What applying “predatarr-config.json” writes",
    });
    const terms = (region: HTMLElement) =>
      Object.fromEntries(
        [...region.querySelectorAll("dt")].map((dt) => [
          dt.textContent,
          dt.nextSibling?.textContent,
        ]),
      );
    expect(terms(plan)).toMatchObject({
      "New targets (1)": "HD",
      "Replaced targets (1)": "4K",
      "Discovery settings": "replaced by the saved ones",
      "Title aliases and blocks": "2, if their titles are in the library",
      "Instances not set up here (1)": "radarr; add them with their API key, then restore again",
      "Title aliases and blocks for instances not set up here":
        "1; add them with their API key, then restore again",
    });
    // A dry run lists what applying writes, not how that differs from what is here.
    expect(within(card).getByRole("status").textContent).toMatch(
      /Nothing has changed yet\. .*including what is already the same here/,
    );
    expect(api.find("POST", "/backup/config")).toHaveLength(1);
    expect(api.find("POST", "/backup/config")[0]?.url.searchParams.get("dry_run")).toBe("true");
    expect(api.find("POST", "/backup/config")[0]?.body).toEqual(doc);

    fireEvent.click(within(plan).getByRole("button", { name: "Apply this backup" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Apply this backup?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply backup" }));
    const done = await within(card).findByRole("region", {
      name: "Restored “predatarr-config.json”",
    });
    expect(terms(done)).toMatchObject({
      "Title aliases and blocks put back": "1",
      "Title aliases and blocks not put back (instance not set up here, or title not in the library)":
        "2; add or sync the instance, then restore again",
    });
    // Focus follows the result, not the vanished Apply button to the top of the page, and stays
    // there once the closed confirmation has handed focus on.
    await waitFor(() => expect(done.contains(document.activeElement)).toBe(true));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(done.contains(document.activeElement)).toBe(true);
    const applied = api.find("POST", "/backup/config")[1];
    expect(applied?.url.searchParams.has("dry_run")).toBe(false);
    expect(applied?.body).toEqual(doc);
    expect(within(card).queryByRole("button", { name: "Apply this backup" })).toBeNull();
  });

  it("refuses a restore file that is too large, not JSON or not a backup, sending nothing", async () => {
    const api = server();
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    const input = within(card).getByLabelText("Configuration backup");
    const pick = (parts: BlobPart[], name = "x.json") =>
      fireEvent.change(input, { target: { files: [new File(parts, name)] } });

    pick([new Uint8Array(4 * 1024 * 1024 + 1)]);
    expect(await within(card).findByText(/over 4\.0 MB/)).toBeTruthy();
    pick(["not json"]);
    expect(await within(card).findByText(/not JSON/)).toBeTruthy();
    pick([JSON.stringify({ ...CONFIG, format: "other" })]);
    expect(await within(card).findByText(/not a predatarr configuration backup/)).toBeTruthy();
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(api.find("POST", "/backup/config")).toHaveLength(0);
  });

  it("empties the file picker after each pick, so a fixed file can be picked again", async () => {
    server({
      "POST /backup/config": {
        status: 400,
        body: apiError("invalid", "The backup holds too many targets or instances.", "req-4"),
      },
    });
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    const input = within(card).getByLabelText<HTMLInputElement>("Configuration backup");
    // A browser fires no change for the file its picker already holds; only emptying it helps.
    const emptied = vi.spyOn(input, "value", "set");
    const pick = (parts: BlobPart[]) =>
      fireEvent.change(input, { target: { files: [new File(parts, "x.json")] } });
    pick(["not json"]);
    expect(await within(card).findByText(/not JSON/)).toBeTruthy();
    expect(emptied).toHaveBeenLastCalledWith("");
    emptied.mockClear();
    pick([JSON.stringify(CONFIG)]);
    expect(await within(card).findByText("Request ID: req-4")).toBeTruthy();
    expect(emptied).toHaveBeenLastCalledWith("");
  });

  it("asks for the keys of what is missing here and sends only those typed", async () => {
    const report = {
      dry_run: true,
      targets_created: [],
      targets_updated: [],
      instances_restored: [],
      instances_skipped: ["Radarr"],
      discovery_settings_restored: false,
      bazarr_not_connected: [],
      discovery_rules_ignored: 0,
      indexers_restored: [],
      indexers_skipped: ["NZBs"],
      links_skipped: 0,
      indexer_sync_left_off: [],
      title_aliases_restored: 0,
      title_aliases_skipped: 0,
      instances_created: [],
      indexers_created: [],
      usenet_providers_restored: [],
      usenet_providers_created: [],
      notify_channels_restored: [],
      notify_channels_skipped: ["Phone"],
      settings_restored: ["retention"],
      secrets_needed: [
        { kind: "instance", name: "Radarr" },
        { kind: "indexer", name: "NZBs" },
      ],
    };
    const api = server({
      "POST /backup/config": (c: Call) => ({
        status: 200,
        body:
          c.url.searchParams.get("dry_run") === "true"
            ? report
            : { ...report, dry_run: false, instances_created: ["Radarr"], secrets_needed: [] },
      }),
    });
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    fireEvent.change(within(card).getByLabelText("Configuration backup"), {
      target: { files: [new File([JSON.stringify(CONFIG)], "cfg.json")] },
    });
    const plan = await within(card).findByRole("region", {
      name: "What applying “cfg.json” writes",
    });
    expect(within(plan).queryByText(/Instances not set up here/)).toBeNull();
    expect(within(plan).getByText(/add them in Settings → Connections/)).toBeTruthy();
    fireEvent.change(within(plan).getByLabelText("API key of instance “Radarr”"), {
      target: { value: "arr-key" },
    });
    fireEvent.click(within(plan).getByRole("button", { name: "Apply this backup" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Apply this backup?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply backup" }));
    await within(card).findByRole("region", { name: "Restored “cfg.json”" });
    const applied = api.find("POST", "/backup/config")[1];
    expect(applied?.body).toEqual({
      ...CONFIG,
      secrets: { instance_keys: { Radarr: "arr-key" }, indexer_keys: {}, usenet_passwords: {} },
    });
    expect(api.find("POST", "/backup/config")[0]?.body).not.toHaveProperty("secrets");
  });

  it("names the picked file itself, as the emptied native control cannot", async () => {
    server({
      "POST /backup/config": {
        status: 200,
        body: {
          dry_run: true,
          targets_created: ["HD"],
          targets_updated: [],
          instances_restored: [],
          instances_skipped: [],
          discovery_settings_restored: false,
          bazarr_not_connected: [],
          discovery_rules_ignored: 0,
          indexers_restored: [],
          indexers_skipped: [],
          links_skipped: 0,
          indexer_sync_left_off: [],
          title_aliases_restored: 0,
          title_aliases_skipped: 0,
          instances_created: [],
          indexers_created: [],
          usenet_providers_restored: [],
          usenet_providers_created: [],
          notify_channels_restored: [],
          notify_channels_skipped: [],
          settings_restored: [],
          secrets_needed: [],
        },
      },
    });
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    const input = within(card).getByLabelText<HTMLInputElement>("Configuration backup");
    // Hidden from sight only: it still takes focus and the keyboard, through its button label.
    expect(input.classList.contains("visually-hidden")).toBe(true);
    expect(input.hidden).toBe(false);
    input.focus();
    expect(document.activeElement).toBe(input);
    const choose = within(card).getByText("Choose file…");
    expect(choose.tagName).toBe("LABEL");
    expect(choose.getAttribute("for")).toBe(input.id);
    expect(choose.classList.contains(ui.button as string)).toBe(true);
    expect(within(card).queryByText("cfg.json")).toBeNull();

    fireEvent.change(input, {
      target: { files: [new File([JSON.stringify(CONFIG)], "cfg.json")] },
    });
    await within(card).findByRole("button", { name: "Apply this backup" });
    const name = within(card).getByText("cfg.json");
    expect(name.parentElement).toBe(input.parentElement);
    expect(input.getAttribute("aria-describedby")?.split(" ")).toContain(name.id);
  });

  // jsdom draws nothing, and a CSS module hands out a class name for any key.
  it("rings the file button while its hidden control has keyboard focus", () => {
    // Relative to web/, where vitest runs.
    const css = fs.readFileSync("src/pages/settings/Settings.module.css", "utf8");
    expect(css).toMatch(
      /\.fileInput:focus-visible \+ \.fileButton \{[^}]*outline: 2px solid var\(--accent\);/,
    );
  });

  it("shows why the server rejects a restore and offers nothing to apply", async () => {
    server({
      "POST /backup/config": {
        status: 400,
        body: apiError("invalid", "The backup holds too many targets or instances.", "req-4"),
      },
    });
    renderApp("/settings/data");
    const card = await screen.findByRole("region", { name: "Backup" });
    fireEvent.change(within(card).getByLabelText("Configuration backup"), {
      target: { files: [new File([JSON.stringify(CONFIG)], "big.json")] },
    });
    expect(await within(card).findByText("Request ID: req-4")).toBeTruthy();
    expect(within(card).getByText("The backup holds too many targets or instances.")).toBeTruthy();
    expect(within(card).queryByRole("button", { name: "Apply this backup" })).toBeNull();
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
    const view = renderApp("/settings/account");
    const sessions = (await screen.findByText("This session")).closest("table") as HTMLElement;
    const seen = within(sessions).getAllByRole("row")[1]?.querySelector("time");
    expect(seen?.getAttribute("title")).toBe(formatDateTime(2));
    view.unmount();
    renderApp("/settings/access");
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
    const view = renderPage(<SettingsPage />, {
      path: "/settings/account",
      route: "/settings/:group",
    });
    const paths = ["/sessions"];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual([false]);
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual([true]);
  });
});

describe("settings navigation", () => {
  it("groups the sections and shows one group at a time", async () => {
    server();
    renderApp("/settings/access");
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    for (const name of ["Account", "Connections", "Users and keys", "Data and backups", "System"]) {
      expect(within(nav).getByRole("link", { name })).toBeTruthy();
    }
    expect(
      within(nav).getByRole("link", { name: "Users and keys" }).getAttribute("aria-current"),
    ).toBe("page");
    expect(await screen.findByRole("region", { name: "API keys" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Password" })).toBeNull();

    fireEvent.click(within(nav).getByRole("link", { name: "Account" }));
    expect(await screen.findByRole("region", { name: "Password" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "API keys" })).toBeNull();
    expect(await screen.findByRole("region", { name: "Two-factor sign-in" })).toBeTruthy();
  });

  it("opens the overview at /settings, with every group and the settings of other pages", async () => {
    server();
    renderPage(<SettingsPage />, { path: "/settings", route: "/settings/:group?" });
    expect(await screen.findByRole("heading", { level: 1, name: "Settings" })).toBeTruthy();
    for (const name of ["Account", "Connections", "Users and keys", "Data and backups", "System"]) {
      expect(screen.getByRole("region", { name })).toBeTruthy();
    }
    const elsewhere = screen.getByRole("region", { name: "On their own pages" });
    expect(within(elsewhere).getByRole("link", { name: "Targets" }).getAttribute("href")).toBe(
      "/targets",
    );
    expect(screen.getByRole("link", { name: "Scheduled snapshots" }).getAttribute("href")).toBe(
      "/settings/data#settings-snapshots",
    );
  });

  it("sends an unknown group to the overview and the retired database page to data", async () => {
    server();
    renderPage(<SettingsPage />, { path: "/settings/nonsense", route: "/settings/:group?" });
    expect(await screen.findByRole("region", { name: "Connections" })).toBeTruthy();
    expect(currentLocation()).toBe("/settings");
  });

  it("sends the old database address to the data page", async () => {
    server();
    renderPage(<SettingsPage />, { path: "/settings/database", route: "/settings/:group?" });
    expect(await screen.findByRole("region", { name: "Storage" })).toBeTruthy();
    expect(currentLocation()).toBe("/settings/data");
  });

  it("marks the section it jumped to, and jumps again when clicked again", async () => {
    server();
    const jump = vi.fn();
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = jump;
    onTestFinished(() => {
      Element.prototype.scrollIntoView = original;
    });
    renderApp("/settings/data");
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const link = within(nav).getByRole("link", { name: "Data retention" });
    expect(link.getAttribute("aria-current")).toBeNull();

    fireEvent.click(link);
    await waitFor(() => expect(link.getAttribute("aria-current")).toBe("location"));
    await waitFor(() => expect(jump).toHaveBeenCalledTimes(1));
    expect(document.activeElement?.id).toBe("settings-retention");

    fireEvent.click(link);
    await waitFor(() => expect(jump).toHaveBeenCalledTimes(2));

    // A section of another group is not marked, and opening it leaves the old mark behind.
    fireEvent.click(within(nav).getByRole("link", { name: "Audit log" }));
    await waitFor(() => expect(document.activeElement?.id).toBe("settings-audit"));
    expect(within(nav).getByRole("link", { name: "Audit log" }).getAttribute("aria-current")).toBe(
      "location",
    );
    expect(link.getAttribute("aria-current")).toBeNull();
  });

  it("jumps to a section only once the cards loaded on demand are in place", async () => {
    server({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": {
        status: 200,
        body: { convert_video: false, grab_check: true, cast_http: false, proxy_id: null },
      },
      "GET /usenet/providers": { status: 200, body: [] },
    });
    // The card above it decides where the section lands, so it has to be there at the jump.
    const above: (string | undefined)[] = [];
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function jump() {
      above.push(document.querySelector("#settings-usenet [aria-labelledby]")?.tagName);
    };
    onTestFinished(() => {
      Element.prototype.scrollIntoView = original;
    });
    // By address, not by link: a link's navigation is a transition and waits for the cards anyway.
    // No other test here opens this page, so its code is still to load.
    renderApp("/settings/connections#settings-proxies");
    await waitFor(() => expect(document.activeElement?.id).toBe("settings-proxies"));
    expect(above).toHaveLength(1);
    expect(above[0]).toBeTruthy();
  });

  // jsdom lays nothing out: on a low window a stuck nav must scroll, or its last links stay cut off.
  it("lets the side nav scroll by itself", () => {
    const css = fs.readFileSync("src/pages/settings/Settings.module.css", "utf8");
    expect(css).toMatch(/\.nav \{[^}]*position: sticky;[^}]*max-height: [^}]*overflow-y: auto;/);
  });

  it("offers no second factor to who has no password here", async () => {
    server({ "GET /auth/me": { status: 200, body: { kind: "proxy", name: "admin" } } });
    renderApp("/settings/account");
    await screen.findByRole("region", { name: "Password" });
    expect(screen.queryByRole("link", { name: "Two-factor sign-in" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Two-factor sign-in" })).toBeNull();
  });
});

const STATUS = {
  version: "1.2.3",
  commit: "0123456789ab",
  uptime_seconds: 93_600,
  db_size_bytes: 3 * 1024 * 1024,
  schema_version: 91,
  disk: { total_bytes: 100 * 1024 ** 3, free_bytes: 40 * 1024 ** 3, low: false },
  integrity: { ran_at: 1_700_000_000, ok: true, took_ms: 5, messages: [] },
  integrity_running: false,
  migration_snapshots: [],
  problems: 0,
  runs: [
    {
      started_at: 1_700_000_500,
      version: "1.2.3",
      commit: "0123456789ab",
      last_seen_at: 1_700_000_560,
      ended_at: null,
      ending: null,
      detail: null,
    },
    {
      started_at: 1_699_990_000,
      version: "1.2.2",
      commit: null,
      last_seen_at: 1_700_000_400,
      ended_at: 1_700_000_401,
      ending: "panic",
      detail: "index out of bounds (src/hunt/cycle.rs:10:5)",
    },
  ],
  jobs: [
    {
      id: "sync:1",
      title: "Library sync",
      subject: "Radarr",
      last_run_at: 1_700_000_000,
      last_ok: false,
      last_error: "failed",
      next_run_at: 1_800_000_000,
      running: false,
      can_run: true,
    },
    {
      id: "hunt:1",
      title: "Hunt cycle",
      subject: "Radarr",
      last_run_at: null,
      last_ok: null,
      last_error: null,
      next_run_at: null,
      running: false,
      can_run: false,
    },
    {
      id: "retention",
      title: "Retention",
      subject: null,
      last_run_at: 1_700_000_000,
      last_ok: true,
      last_error: null,
      next_run_at: null,
      running: false,
      can_run: true,
    },
  ],
};
