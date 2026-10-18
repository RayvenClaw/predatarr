import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";

type Reply = { status: number; body?: unknown };

function mockFetch(...replies: Reply[]) {
  const fn = vi.fn((url: string, init?: RequestInit) => {
    void url;
    void init;
    const reply = replies.shift() ?? { status: 500 };
    return Promise.resolve(
      new Response(reply.body === undefined ? null : JSON.stringify(reply.body), {
        status: reply.status,
        headers: { "Content-Type": "application/json" },
      }),
    );
  });
  vi.stubGlobal("fetch", fn);
  return fn;
}

const error = (code: string, message = "x") => ({ error: { code, message, request_id: "r" } });

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("App", () => {
  it("shows setup instructions until a user exists", async () => {
    mockFetch({ status: 503, body: error("setup_required") });
    render(<App />);
    expect(await screen.findByText("Create the admin user")).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
  });

  it("signs in with a JSON POST to a relative URL", async () => {
    const fetch = mockFetch(
      { status: 401, body: error("unauthorized") },
      { status: 200, body: { kind: "user", name: "admin" } },
    );
    render(<App />);
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "long password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByText("admin")).toBeTruthy();

    const [url, init] = fetch.mock.calls[1] ?? [];
    expect(url).toBe("api/v1/auth/login");
    expect(init?.method).toBe("POST");
    expect(init?.headers).toEqual({ "Content-Type": "application/json" });
    expect(JSON.parse(String(init?.body))).toEqual({
      username: "admin",
      password: "long password",
    });
  });

  it("shows the server's generic message and clears the password on failure", async () => {
    mockFetch(
      { status: 401, body: error("unauthorized") },
      { status: 401, body: error("invalid_credentials", "Invalid username or password.") },
    );
    render(<App />);
    fireEvent.change(await screen.findByLabelText("Username"), { target: { value: "admin" } });
    const password = screen.getByLabelText<HTMLInputElement>("Password");
    fireEvent.change(password, { target: { value: "wrong password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Invalid username or password.");
    expect(password.value).toBe("");
  });
});
