import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Link, MemoryRouter, Route, Routes, useLocation } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";
import { PageBoundary } from "./App";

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

  it("declares JSON on the bodiless logout, which the CSRF guard requires", async () => {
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
    expect(logout?.body).toBeUndefined();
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

describe("skip link", () => {
  it("moves focus to the page instead of loading the root address", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    const skip = screen.getByRole("link", { name: "Skip to content" });
    // jsdom does not follow links, so a click the app left alone stays not "default prevented".
    const followed = fireEvent.click(skip);
    expect(followed).toBe(false);
    expect(document.activeElement?.id).toBe("main");
  });
});

describe("page errors", () => {
  function Broken(): never {
    throw new Error("boom");
  }

  function Pages() {
    const location = useLocation();
    return (
      <>
        <Link to="/ok">Other page</Link>
        <PageBoundary resetKey={location.key}>
          <Routes>
            <Route path="/broken" element={<Broken />} />
            <Route path="/ok" element={<p>Still works</p>} />
          </Routes>
        </PageBoundary>
      </>
    );
  }

  it("keeps the app usable after a page throws, and recovers on navigation", async () => {
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <MemoryRouter initialEntries={["/broken"]}>
        <Pages />
      </MemoryRouter>,
    );
    expect(screen.getByText("Something went wrong on this page")).toBeTruthy();
    // Not the "new version" message: nothing was updated.
    expect(screen.queryByText(/may have been updated/)).toBeNull();
    fireEvent.click(screen.getByRole("link", { name: "Other page" }));
    expect(await screen.findByText("Still works")).toBeTruthy();
    quiet.mockRestore();
  });
});

describe("breadcrumbs", () => {
  const shell = () =>
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });

  it.each([
    ["/indexers/sync", "/indexers", "Indexers", "Index sync"],
    ["/indexers/import", "/indexers", "Indexers", "Prowlarr import"],
    ["/indexers/cache", "/indexers", "Indexers", "Cache and health"],
    ["/indexers/stats", "/indexers", "Indexers", "Indexer statistics"],
    ["/titles", "/indexers", "Indexers", "Language titles"],
    ["/discovery", "/upcoming", "Upcoming anime", "Discovery"],
    ["/targets/new", "/targets", "Targets", "New target"],
    // Unknown ids keep the trail, so there is always a way back up.
    ["/targets/99", "/targets", "Targets", "Target not found"],
    ["/instances/9", "/instances", "Instances", "Instance not found"],
  ])("puts %s below %s", async (path, parentPath, parent, current) => {
    shell();
    renderApp(path);
    const trail = await screen.findByRole("navigation", { name: "Breadcrumb" });
    const up = within(trail).getByRole("link", { name: parent });
    expect(up.getAttribute("href")).toBe(parentPath);
    expect(trail.querySelector('[aria-current="page"]')?.textContent).toBe(current);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(current);
    fireEvent.click(up);
    expect(await screen.findByRole("heading", { level: 1, name: parent })).toBeTruthy();
  });

  it("gives top-level pages no trail", async () => {
    shell();
    renderApp("/targets");
    expect(await screen.findByRole("heading", { level: 1, name: "Targets" })).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
  });
});
