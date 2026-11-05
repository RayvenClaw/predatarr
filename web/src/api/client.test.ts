import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { apiError } from "../test/mockApi";
import { api, ApiError, unwrap } from "./client";

afterEach(() => vi.unstubAllGlobals());

function stubFetch(reply = () => new Response(null, { status: 204 })) {
  const seen: Request[] = [];
  vi.stubGlobal("fetch", (r: Request) => {
    seen.push(r);
    return Promise.resolve(reply());
  });
  return seen;
}

describe("api client", () => {
  it("declares JSON on a DELETE without a body, which the CSRF guard requires", async () => {
    const seen = stubFetch();
    await api.DELETE("/api/v1/targets/{id}", { params: { path: { id: 3 } } });
    expect(seen[0]?.method).toBe("DELETE");
    expect(seen[0]?.headers.get("Content-Type")).toBe("application/json");
  });

  it("leaves GET requests alone", async () => {
    const seen = stubFetch();
    await api.GET("/api/v1/targets");
    expect(seen[0]?.headers.has("Content-Type")).toBe(false);
  });

  it("fills in path parameters and the query, leaving out unset values", async () => {
    const seen = stubFetch();
    await api.GET("/api/v1/items", {
      params: { query: { q: "a&b c", limit: 50, cursor: undefined, blocked: false } },
    });
    const url = new URL(seen[0]?.url ?? "");
    expect(url.pathname).toMatch(/\/api\/v1\/items$/);
    expect([...url.searchParams]).toEqual([
      ["q", "a&b c"],
      ["limit", "50"],
      ["blocked", "false"],
    ]);
    await api.DELETE("/api/v1/api-keys/{id}", { params: { path: { id: 7 } } });
    expect(new URL(seen[1]?.url ?? "").pathname).toMatch(/\/api\/v1\/api-keys\/7$/);
  });

  it("sends the body as JSON and returns the parsed answer", async () => {
    const seen = stubFetch(() => Response.json({ id: 1 }, { status: 201 }));
    const result = await api.POST("/api/v1/api-keys", { body: { name: "ci" } });
    expect(await seen[0]?.text()).toBe('{"name":"ci"}');
    expect(seen[0]?.headers.get("Content-Type")).toBe("application/json");
    expect(result.data).toEqual({ id: 1 });
  });

  it("sends an optional body when one is given, and none otherwise", async () => {
    const seen = stubFetch(() => Response.json({ proxy_key: "k", rotated_at: 1 }));
    const path = { path: { id: 4 } };
    await api.POST("/api/v1/instances/{id}/proxy-key/rotate", {
      params: path,
      body: { create_only: true },
    });
    await api.POST("/api/v1/instances/{id}/proxy-key/rotate", { params: path });
    expect(await seen[0]?.text()).toBe('{"create_only":true}');
    expect(await seen[1]?.text()).toBe("");
    expect(seen[1]?.headers.get("Content-Type")).toBe("application/json");
  });

  it("rejects unknown paths, missing parameters and wrong bodies when type-checked", () => {
    // Never called: `pnpm run typecheck` fails if any of these compiles.
    const misuse = () => [
      // @ts-expect-error: no such path
      api.GET("/api/v1/nope"),
      // @ts-expect-error: the path parameter is required
      api.DELETE("/api/v1/api-keys/{id}"),
      // @ts-expect-error: not a field of the request body
      api.POST("/api/v1/api-keys", { body: { nam: "ci" } }),
      // @ts-expect-error: a GET has no body
      api.GET("/api/v1/targets", { body: {} }),
      // @ts-expect-error: this POST takes no body
      api.POST("/api/v1/auth/logout", { body: {} }),
      api.POST("/api/v1/instances/{id}/proxy-key/rotate", {
        params: { path: { id: 1 } },
        // @ts-expect-error: not a field of the optional request body
        body: { create: true },
      }),
    ];
    expect(misuse).toBeTypeOf("function");
  });

  it("turns an error answer into an ApiError with the server's message", async () => {
    stubFetch(() =>
      Response.json(apiError("invalid", "Name is required.", "req-9"), { status: 400 }),
    );
    await expect(
      unwrap(api.POST("/api/v1/api-keys", { body: { name: "" } })),
    ).rejects.toMatchObject({
      status: 400,
      code: "invalid",
      message: "Name is required.",
      requestId: "req-9",
    });
  });

  it("lets a request outlive the page when asked, with the same headers", async () => {
    const seen = stubFetch();
    await api.PUT("/api/v1/positions/{key}", {
      params: { path: { key: "k" } },
      body: { seconds: 60 },
      keepalive: true,
    });
    await api.GET("/api/v1/targets");
    expect(seen.map((r) => r.keepalive)).toEqual([true, false]);
    expect(seen[0]?.headers.get("Content-Type")).toBe("application/json");
    expect(seen[0]?.credentials).toBe("same-origin");
  });

  it("passes the abort signal to fetch, and keeps an abort apart from an outage", async () => {
    const seen = stubFetch();
    const ac = new AbortController();
    await api.GET("/api/v1/targets", { signal: ac.signal });
    expect(seen[0]?.signal.aborted).toBe(false);
    ac.abort();
    expect(seen[0]?.signal.aborted).toBe(true);

    vi.stubGlobal("fetch", () => Promise.reject(new DOMException("aborted", "AbortError")));
    const aborted = await unwrap(api.GET("/api/v1/targets")).catch((e: unknown) => e);
    expect(aborted).not.toBeInstanceOf(ApiError);
    expect(aborted).toMatchObject({ name: "AbortError" });
    vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
    await expect(unwrap(api.GET("/api/v1/targets"))).rejects.toMatchObject({
      status: 0,
      code: "network",
    });
  });

  it("aborts the request when TanStack cancels the query", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const qc = new QueryClient();
    void qc
      .fetchQuery({
        queryKey: ["targets"],
        queryFn: ({ signal }) => unwrap(api.GET("/api/v1/targets", { signal })),
      })
      .catch(() => undefined);
    await vi.waitFor(() => expect(seen).toHaveLength(1));
    await qc.cancelQueries({ queryKey: ["targets"] });
    expect(seen[0]?.signal.aborted).toBe(true);
  });
});
