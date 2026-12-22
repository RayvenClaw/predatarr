import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MutationObserver, onlineManager, QueryObserver } from "@tanstack/react-query";
import { lazy, Suspense } from "react";
import { Link, MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { PHONE } from "../lib/hooks";
import { saveTheme } from "../lib/theme";
import { apiError, mockApi } from "../test/mockApi";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { renderApp } from "../test/render";
import { App, AppBoundary, appPath, makeQueryClient, PageBoundary } from "./App";
import { PW_INPUT_MAX } from "./auth";
import shellStyles from "./Shell.module.css";

const ME = { kind: "user", name: "admin" };

/** A phone-sized screen, where the shell shows its bottom bar instead of the sidebar. */
function phoneScreen() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE,
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
}

describe("auth gating", () => {
  it("shows setup instructions while no user exists (503 setup_required)", async () => {
    mockApi({ "GET /auth/me": { status: 503, body: apiError("setup_required") } });
    renderApp();
    expect(await screen.findByText("Create the admin user")).toBeTruthy();
    expect(screen.getByText(/predatarr user add admin/)).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
  });

  it("retries a proxy's 502 at page load before saying the server is unreachable", async () => {
    let calls = 0;
    mockApi({
      // A reverse proxy's error page: no JSON envelope.
      "GET /auth/me": () => (++calls === 1 ? { status: 502 } : { status: 200, body: ME }),
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeTruthy();
    expect(screen.queryByText("Cannot reach predatarr")).toBeNull();
  });

  it("retries only what a retry can fix", () => {
    const retry = makeQueryClient().getDefaultOptions().queries?.retry as (
      count: number,
      e: unknown,
    ) => boolean;
    expect(retry(0, new ApiError(0, "network", "x"))).toBe(true);
    expect(retry(1, new ApiError(504, "unknown", "x"))).toBe(true);
    expect(retry(2, new ApiError(502, "unknown", "x"))).toBe(false);
    // predatarr's own answers carry a code: an unreachable *arr, no admin user yet, a bad request.
    expect(retry(0, new ApiError(502, "instance_unreachable", "x"))).toBe(false);
    expect(retry(0, new ApiError(503, "setup_required", "x"))).toBe(false);
    expect(retry(0, new ApiError(404, "not_found", "x"))).toBe(false);
    expect(retry(0, new Error("boom"))).toBe(false);
  });

  it("fetches a query that failed again when the tab is shown, not every one", () => {
    const focus = makeQueryClient().getDefaultOptions().queries?.refetchOnWindowFocus as (q: {
      state: { isInvalidated: boolean; status: string };
    }) => boolean;
    expect(focus({ state: { isInvalidated: false, status: "error" } })).toBe(true);
    expect(focus({ state: { isInvalidated: true, status: "success" } })).toBe(true);
    expect(focus({ state: { isInvalidated: false, status: "success" } })).toBe(false);
  });

  it("forgets a finished mutation a second after nobody watches it, not while one does", async () => {
    vi.useFakeTimers();
    try {
      const qc = makeQueryClient();
      const observer = new MutationObserver(qc, {
        mutationFn: (doc: string) => Promise.resolve(doc),
      });
      const unsubscribe = observer.subscribe(() => {});
      await observer.mutate("a parsed backup");
      await vi.advanceTimersByTimeAsync(5_000);
      expect(observer.getCurrentResult().variables).toBe("a parsed backup");
      expect(qc.getMutationCache().getAll()).toHaveLength(1);
      unsubscribe();
      await vi.advanceTimersByTimeAsync(999);
      expect(qc.getMutationCache().getAll()).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(qc.getMutationCache().getAll()).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the login form on 401", async () => {
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    renderApp();
    expect(await screen.findByLabelText("Username")).toBeTruthy();
    expect(screen.getByLabelText("Password")).toBeTruthy();
  });

  it("takes as long a password as Settings can set", async () => {
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    renderApp();
    await screen.findByLabelText("Username");
    expect(screen.getByLabelText<HTMLInputElement>("Password").maxLength).toBe(PW_INPUT_MAX);
    expect(PW_INPUT_MAX).toBe(512);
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

  it("asks for a code when the account has a second factor", async () => {
    const api = mockApi({
      "GET /auth/me": { status: 401, body: apiError("unauthorized") },
      "POST /auth/login": { status: 202, body: { challenge: "ticket", expires_in: 300 } },
      "POST /auth/login/2fa": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "long password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));

    fireEvent.change(await screen.findByLabelText("Code"), { target: { value: "123456" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeTruthy();
    expect(api.find("POST", "/auth/login/2fa")[0]?.body).toEqual({
      challenge: "ticket",
      code: "123456",
    });
  });

  it("goes back to the password when the code step ran out", async () => {
    mockApi({
      "GET /auth/me": { status: 401, body: apiError("unauthorized") },
      "POST /auth/login": { status: 202, body: { challenge: "ticket", expires_in: 300 } },
      "POST /auth/login/2fa": {
        status: 401,
        body: apiError("two_factor_expired", "This sign-in ran out. Start again."),
      },
    });
    renderApp();
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "long password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    fireEvent.change(await screen.findByLabelText("Code"), { target: { value: "123456" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect((await screen.findByRole("alert")).textContent).toContain("ran out");
    expect(screen.getByLabelText<HTMLInputElement>("Password").value).toBe("");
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

  it.each([
    ["the server fails", { status: 503, body: apiError("unavailable") }],
    ["the request never arrives", null],
  ])("keeps the session and says so when sign-out fails because %s", async (_, reply) => {
    const api = mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "POST /auth/logout": reply ?? { status: 204 },
    });
    if (!reply) {
      const inner = api.fetch.getMockImplementation();
      api.fetch.mockImplementation((input, init) =>
        input instanceof Request && input.method === "POST"
          ? Promise.reject(new TypeError("Failed to fetch"))
          : (inner as NonNullable<typeof inner>)(input, init),
      );
    }
    renderApp();
    const [signOut] = await screen.findAllByRole("button", { name: "Sign out" });
    fireEvent.click(signOut as HTMLElement);
    expect((await screen.findByRole("alert")).textContent).toBe(
      "Could not sign out. Check the connection and try again.",
    );
    expect(screen.getAllByRole("button", { name: "Sign out" })).toBeTruthy();
    expect(screen.queryByLabelText("Username")).toBeNull();
  });

  it("shows the login form when sign-out finds the session already gone", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "POST /auth/logout": { status: 401, body: apiError("unauthorized") },
    });
    renderApp();
    const [signOut] = await screen.findAllByRole("button", { name: "Sign out" });
    fireEvent.click(signOut as HTMLElement);
    expect(await screen.findByLabelText("Username")).toBeTruthy();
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

describe("sign-in over plain http", () => {
  afterEach(() => {
    delete (window as { isSecureContext?: boolean }).isSecureContext;
  });

  const secure = (value: boolean) =>
    Object.defineProperty(window, "isSecureContext", { value, configurable: true });

  it("explains that the browser will not keep the sign-in", async () => {
    secure(false);
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    renderApp();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This address is not https");
    expect(screen.getByLabelText("Username")).toBeTruthy();
  });

  it("says nothing over https", async () => {
    secure(true);
    mockApi({ "GET /auth/me": { status: 401, body: apiError("unauthorized") } });
    renderApp();
    expect(await screen.findByLabelText("Username")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("shell", () => {
  it("sorts the pages into a few tasks and opens only the one you are in", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp("/findings");
    const nav = (await screen.findAllByRole("navigation", { name: "Main" }))[0] as HTMLElement;
    const upgrades = await within(nav).findByRole("list", { name: "Upgrades" });
    expect(within(upgrades).getByRole("link", { name: "Findings" })).toBeTruthy();
    expect(within(upgrades).getByRole("link", { name: "Targets" })).toBeTruthy();
    // The other tasks are folded: their pages are not in the way.
    expect(within(nav).queryByRole("link", { name: "Upcoming" })).toBeNull();
    expect(
      within(nav).getByRole("button", { name: "Discover" }).getAttribute("aria-expanded"),
    ).toBe("false");
    expect(within(nav).getByRole("link", { name: "Downloads" })).toBeTruthy();
    fireEvent.click(within(nav).getByRole("button", { name: "Discover" }));
    const discover = within(nav).getByRole("list", { name: "Discover" });
    expect(within(discover).getByRole("link", { name: "Upcoming" })).toBeTruthy();
    expect(within(discover).getByRole("link", { name: "Discovery" })).toBeTruthy();
    // A task you folded by hand stays folded while you read on.
    fireEvent.click(within(nav).getByRole("button", { name: "Upgrades" }));
    expect(within(nav).queryByRole("link", { name: "Targets" })).toBeNull();
  });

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
      "GET /queue/pending": { status: 200, body: { proposed: 2, no_progress: 0 } },
      "GET /discovery/status": { status: 200, body: { counts: { added: 4 } } },
    });
    renderApp();
    const nav = (await screen.findAllByRole("navigation", { name: "Main" }))[0] as HTMLElement;
    // A folded task adds up what waits in its pages; opened, each page carries its own count.
    expect(await within(nav).findByRole("button", { name: "Upgrades, 6 waiting" })).toBeTruthy();
    fireEvent.click(within(nav).getByRole("button", { name: "Upgrades, 6 waiting" }));
    expect(
      await within(nav).findByRole("link", { name: "Findings, 6 need attention" }),
    ).toBeTruthy();
    expect(
      await within(nav).findByRole("link", { name: "Downloads, 2 waiting for your decision" }),
    ).toBeTruthy();
    // Nothing to review: no badge.
    expect(within(nav).getByRole("button", { name: "Discover" })).toBeTruthy();
    await waitFor(() => expect(document.title).toBe("Dashboard · predatarr"));
  });

  it("polls the nav counts only while the live stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /queue/pending": { status: 200, body: { proposed: 0, no_progress: 0 } },
      "GET /discovery/status": { status: 200, body: { counts: {}, running: false } },
    });
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    const es = MockEventSource.latest();
    act(() => es.open());
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    const polled = () =>
      ["/stats", "/queue/pending", "/discovery/status"].map((p) => api.find("GET", p).length);
    const live = polled();
    // 90 s of a healthy stream (pinged every 30 s): nothing polls.
    for (let i = 0; i < 3; i++) {
      act(() => es.emit("ping", {}));
      await act(() => vi.advanceTimersByTimeAsync(30_000));
    }
    expect(polled()).toEqual(live);
    act(() => es.fail());
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    polled().forEach((n, i) => expect(n).toBeGreaterThan(live[i] ?? 0));
  });
});

describe("theme menus", () => {
  afterEach(() => {
    // The choice lives in the module for the page's lifetime: hand the next test the default.
    saveTheme("system");
    localStorage.clear();
  });

  it("show the choice made in either one", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    phoneScreen();
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    fireEvent.click(screen.getByRole("button", { name: "Open menu" }));
    const drawer = await screen.findByRole("dialog");
    fireEvent.click(within(drawer).getByRole("button", { name: "Theme: System" }), { detail: 1 });
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Dark" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
    // The sidebar's menu, hidden on a phone, says so too.
    expect(
      screen.getAllByRole("button", { name: /^Theme:/ }).map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Theme: Dark", "Theme: Dark"]);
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

describe("page changes", () => {
  afterEach(() => vi.restoreAllMocks());

  const shell = () =>
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { total: 0, status: {}, kind: {}, instance: {} } },
      "GET /languages": { status: 200, body: [] },
    });

  it("starts a new page at the top and moves focus to it", async () => {
    shell();
    const scroll = vi.spyOn(window, "scrollTo");
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    expect(scroll).not.toHaveBeenCalled();
    const nav = screen.getAllByRole("navigation", { name: "Main" })[0] as HTMLElement;
    const link = within(nav).getByRole("link", { name: "Dashboard" });
    link.focus();
    fireEvent.click(link);
    await screen.findByRole("heading", { level: 1, name: "Dashboard" });
    expect(scroll).toHaveBeenCalledWith(0, 0);
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
  });

  it("gives a phone a bottom bar: the pages used most, then the menu with the rest", async () => {
    const stats = { instance_id: 1, statuses: { violation: 3, missing: 1 }, kinds: {}, blocked: 0 };
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [stats] },
      "GET /targets": { status: 200, body: [] },
      "GET /queue/pending": { status: 200, body: { proposed: 2, no_progress: 0 } },
      "GET /discovery/status": { status: 200, body: { counts: {} } },
    });
    phoneScreen();
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    const bar = screen.getByRole("navigation", { name: "Quick links" });
    // What waits is said after the page's name, as in the menu.
    await within(bar).findByRole("link", { name: "Findings, 4 need attention" });
    await within(bar).findByRole("link", { name: "Downloads, 2 waiting for your decision" });
    expect(within(bar).getAllByRole("link")).toHaveLength(4);
    expect(within(bar).getByRole("link", { name: "Dashboard" }).getAttribute("href")).toBe("/");
    expect(within(bar).getByRole("link", { name: "Library" })).toBeTruthy();
    // Both counts show in the bar itself: the menu button marks only what the bar does not.
    const menu = within(bar).getByRole("button", { name: "Open menu" });
    expect(menu.getAttribute("aria-expanded")).toBe("false");
    // The top bar keeps the brand and Go to; the menu button is in reach of a thumb only.
    const top = screen.getByRole("button", { name: "Go to" }).closest("header") as HTMLElement;
    expect(within(top).getAllByRole("button")).toHaveLength(1);
    fireEvent.click(menu);
    const drawer = await screen.findByRole("dialog");
    fireEvent.click(within(drawer).getByRole("button", { name: "Indexing" }));
    expect(within(drawer).getByRole("link", { name: "Manual search" })).toBeTruthy();
  });

  it("tells on the phone's menu button what waits on a page the bar does not hold", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /discovery/status": { status: 200, body: { counts: { proposed: 3 } } },
    });
    phoneScreen();
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    const bar = screen.getByRole("navigation", { name: "Quick links" });
    await within(bar).findByRole("button", { name: "Open menu, something waits for you" });
  });

  it("shows a wide screen no bottom bar: the sidebar has every page", async () => {
    shell();
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    expect(screen.queryByRole("navigation", { name: "Quick links" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Open menu/ })).toBeNull();
  });

  it("moves focus to the page after the menu drawer closes", async () => {
    shell();
    phoneScreen();
    renderApp("/targets");
    await screen.findByRole("heading", { level: 1, name: "Targets" });
    const menu = screen.getByRole("button", { name: "Open menu" });
    menu.focus();
    fireEvent.click(menu);
    const drawer = await screen.findByRole("dialog");
    fireEvent.click(within(drawer).getByRole("link", { name: "Dashboard" }));
    await screen.findByRole("heading", { level: 1, name: "Dashboard" });
    expect(screen.queryByRole("dialog")).toBeNull();
    // The drawer hands focus back to "Open menu" first; the page takes it after that.
    await new Promise((r) => setTimeout(r, 10));
    expect(document.activeElement?.id).toBe("main");
  });

  it("leaves scroll and focus alone when only the query changes", async () => {
    const api = shell();
    const scroll = vi.spyOn(window, "scrollTo");
    renderApp("/findings");
    const search = await screen.findByLabelText("Search titles");
    search.focus();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const box = await screen.findByRole("combobox", { name: "Go to" });
    fireEvent.change(box, { target: { value: "matrix" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() =>
      expect(api.find("GET", "/items").some((c) => c.url.searchParams.get("q") === "matrix")).toBe(
        true,
      ),
    );
    await new Promise((r) => setTimeout(r, 10));
    expect(scroll).not.toHaveBeenCalled();
    expect(document.activeElement?.id).not.toBe("main");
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

  it.each([
    ["code", new TypeError("Failed to fetch dynamically imported module: /assets/X-1.js")],
    ["styles", new Error("Unable to preload CSS for ./assets/X-1.css")],
  ])("offers a reload when a route's %s are gone after an upgrade", async (_, error) => {
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    const Gone = lazy(() => Promise.reject(error));
    render(
      <MemoryRouter>
        <PageBoundary resetKey="1">
          <Suspense fallback={null}>
            <Gone />
          </Suspense>
        </PageBoundary>
      </MemoryRouter>,
    );
    expect(await screen.findByText("This page failed to load")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
    quiet.mockRestore();
  });
});

describe("app errors", () => {
  it("offers a reload when something outside the pages throws, instead of a blank window", () => {
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    function BrokenShell(): never {
      throw new TypeError("Cannot read properties of undefined (reading 'violation')");
    }
    render(
      <AppBoundary>
        <BrokenShell />
      </AppBoundary>,
    );
    expect(screen.getByText("predatarr hit an error")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
    quiet.mockRestore();
  });
});

describe("page code ahead of time", () => {
  it("knows which links lead into the app", () => {
    const here = window.location.origin;
    expect(appPath(`${here}/findings?status=violation`)).toBe("/findings");
    expect(appPath("indexers/stats")).toBe("/indexers/stats");
    expect(appPath("https://sonarr.example/series/1")).toBeNull();
  });
});

describe("main navigation", () => {
  const shell = () =>
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });

  it.each([
    ["/library", "Library"],
    ["/nzb-library", "NZB library"],
    ["/indexers", "Indexers"],
    // No item of its own: it belongs to the indexer list it is reached from.
    ["/indexers/import", "Indexers"],
    ["/indexers/requests", "Indexers"],
    ["/indexers/search", "Manual search"],
    ["/indexers/sync", "Index sync"],
    ["/indexers/cache", "Cache and health"],
    ["/indexers/stats", "Indexer statistics"],
    ["/smart-indexing", "Smart indexing flow"],
    ["/smart-indexing/stats", "Answer statistics"],
    ["/indexers/filter", "Release filter"],
    ["/titles", "Language titles"],
  ])("marks one item current on %s: %s", async (path, label) => {
    shell();
    renderApp(path);
    await screen.findByRole("heading", { level: 1 });
    const nav = screen.getAllByRole("navigation", { name: "Main" })[0] as HTMLElement;
    const current = [...nav.querySelectorAll('[aria-current="page"]')];
    expect(current.map((a) => a.textContent)).toEqual([label]);
    const lit = [...nav.querySelectorAll("a")].filter((a) =>
      a.classList.contains(shellStyles.active as string),
    );
    expect(lit).toEqual(current);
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
    ["/indexers/requests", "/indexers", "Indexers", "Request log"],
    ["/indexers/search", "/indexers", "Indexers", "Manual search"],
    ["/indexers/cache", "/smart-indexing", "Smart indexing flow", "Cache and health"],
    ["/indexers/stats", "/indexers", "Indexers", "Indexer statistics"],
    ["/titles", "/smart-indexing", "Smart indexing flow", "Language titles"],
    ["/indexers/filter", "/smart-indexing", "Smart indexing flow", "Release filter"],
    ["/smart-indexing/stats", "/smart-indexing", "Smart indexing flow", "Answer statistics"],
    ["/discovery", "/upcoming", "Upcoming", "Discovery"],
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

describe("coming back to an infinite list", () => {
  const list = (pages: number) => ({ pages: Array(pages).fill([]), pageParams: [] });
  const mounts = async (pages: number, marked: boolean) => {
    const qc = makeQueryClient();
    qc.setQueryData(["items"], list(pages), { updatedAt: 1 });
    if (marked) await qc.invalidateQueries({ queryKey: ["items"], refetchType: "none" });
    const queryFn = vi.fn(() => Promise.resolve(list(pages)));
    const off = new QueryObserver(qc, { queryKey: ["items"], queryFn }).subscribe(() => {});
    off();
    return queryFn.mock.calls.length;
  };

  it("leaves one scrolled deep alone, unless a live event marked it stale", async () => {
    expect(await mounts(6, false)).toBe(0);
    expect(await mounts(6, true)).toBe(1);
    expect(await mounts(2, false)).toBe(1);
  });
});

describe("offline", () => {
  it("fails a request at once instead of pausing it until the network returns", async () => {
    const qc = makeQueryClient();
    onlineManager.setOnline(false);
    try {
      await expect(
        qc.fetchQuery({ queryKey: ["x"], queryFn: () => Promise.reject(new Error("no route")) }),
      ).rejects.toThrow("no route");
    } finally {
      onlineManager.setOnline(true);
    }
  });
});

describe("a failed refresh of the session", () => {
  it("keeps the app", async () => {
    let calls = 0;
    mockApi({
      "GET /auth/me": () =>
        ++calls === 1 ? { status: 200, body: ME } : { status: 400, body: apiError("invalid") },
    });
    const qc = makeQueryClient();
    render(
      <MemoryRouter>
        <App queryClient={qc} />
      </MemoryRouter>,
    );
    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeTruthy();
    await act(() => qc.invalidateQueries({ queryKey: ["me"] }));
    expect(screen.queryByText("Cannot reach predatarr")).toBeNull();
    expect(screen.getByRole("heading", { name: "Dashboard" })).toBeTruthy();
  });
});
