import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderApp } from "../../test/render";

const ME = { kind: "user", name: "admin" };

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
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "backup" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    expect(await screen.findByDisplayValue("pdt_3_secret")).toBeTruthy();
    expect(screen.getByText("Copy this key now. It is shown only once.")).toBeTruthy();
    expect(api.find("POST", "/api-keys")[0]?.body).toEqual({ name: "backup" });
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
});
