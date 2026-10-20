import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";

const ME = { kind: "user", name: "admin" };

describe("auth gating", () => {
  it("shows setup instructions while no user exists (503 setup_required)", async () => {
    mockApi({ "GET /auth/me": { status: 503, body: apiError("setup_required") } });
    renderApp();
    expect(await screen.findByText("Create the admin user")).toBeTruthy();
    expect(screen.getByText(/predatarr user add admin/)).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
  });

  it("shows the login form on 401", async () => {
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    renderApp();
    expect(await screen.findByLabelText("Username")).toBeTruthy();
    expect(screen.getByLabelText("Password")).toBeTruthy();
  });

  it("signs in with a JSON POST below <base href>", async () => {
    const api = mockApi({
      "GET /auth/me": { status: 401, body: apiError("unauthorized") },
      "POST /auth/login": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "long password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));

    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeTruthy();
    const [login] = api.find("POST", "/auth/login");
    expect(login?.url.href).toBe(`${document.baseURI.replace(/\/$/, "")}/api/v1/auth/login`);
    expect(login?.headers.get("content-type")).toBe("application/json");
    expect(login?.body).toEqual({ username: "admin", password: "long password" });
  });

  it("shows the server's message and request id, and clears the password", async () => {
    mockApi({
      "GET /auth/me": { status: 401, body: apiError("unauthorized") },
      "POST /auth/login": {
        status: 401,
        body: apiError("invalid_credentials", "Invalid username or password.", "req-42"),
      },
    });
    renderApp();
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    const password = screen.getByLabelText<HTMLInputElement>("Password");
    fireEvent.change(password, { target: { value: "wrong password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Invalid username or password.");
    expect(alert.textContent).toContain("req-42");
    expect(password.value).toBe("");
  });

  it("returns to the login screen when a later request answers 401", async () => {
    let expired = false;
    mockApi({
      "GET /auth/me": () => (expired ? { status: 401 } : { status: 200, body: ME }),
      "GET /instances": () => {
        expired = true;
        return { status: 401, body: apiError("unauthorized") };
      },
      "GET /stats": { status: 401, body: apiError("unauthorized") },
    });
    renderApp();
    expect(await screen.findByLabelText("Username")).toBeTruthy();
  });

  it("sends {} with JSON content type on logout", async () => {
    const api = mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "POST /auth/logout": { status: 204 },
    });
    renderApp();
    const buttons = await screen.findAllByRole("button", { name: "Sign out" });
    fireEvent.click(buttons[0] as HTMLElement);
    expect(await screen.findByLabelText("Username")).toBeTruthy();
    await waitFor(() => expect(api.find("POST", "/auth/logout")).toHaveLength(1));
    const [logout] = api.find("POST", "/auth/logout");
    expect(logout?.headers.get("content-type")).toBe("application/json");
    expect(logout?.body).toEqual({});
  });

  it("links to Instances from the empty dashboard", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    const link = await screen.findByRole("link", { name: "Add an instance" });
    expect(link.getAttribute("href")).toBe("/instances?add=1");
  });
});

describe("shell", () => {
  it("badges the nav with what waits for the user, and names the tab after the page", async () => {
    const statuses = (violation: number, missing: number) => ({
      instance_id: 1,
      statuses: { violation, missing, ok: 40 },
      kinds: {},
      blocked: 0,
    });
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [statuses(3, 1), { ...statuses(2, 0), instance_id: 2 }] },
      "GET /queue/actions": { status: 200, body: [{ id: 1 }, { id: 2 }] },
      "GET /discovery/status": { status: 200, body: { counts: { proposed: 0, added: 4 } } },
    });
    renderApp();
    const nav = (await screen.findAllByRole("navigation", { name: "Main" }))[0] as HTMLElement;
    expect(
      await within(nav).findByRole("link", { name: "Findings, 6 need attention" }),
    ).toBeTruthy();
    expect(
      await within(nav).findByRole("link", { name: "Downloads, 2 waiting for your decision" }),
    ).toBeTruthy();
    // Nothing to review: no badge.
    expect(within(nav).getByRole("link", { name: "Upcoming" })).toBeTruthy();
    await waitFor(() => expect(document.title).toBe("Dashboard · predatarr"));
  });
});
