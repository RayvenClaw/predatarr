import { afterEach, describe, expect, it, vi } from "vitest";
import { apiError } from "../test/mockApi";
import { api, unwrap } from "./client";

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

  it("rejects unknown paths, missing parameters and wrong bodies when type-checked", () => {
    // Never called: `npm run typecheck` fails if any of these compiles.
    const misuse = () => [
      // @ts-expect-error: no such path
      api.GET("/api/v1/nope"),
      // @ts-expect-error: the path parameter is required
      api.DELETE("/api/v1/api-keys/{id}"),
      // @ts-expect-error: not a field of the request body
      api.POST("/api/v1/api-keys", { body: { nam: "ci" } }),
      // @ts-expect-error: a GET has no body
      api.GET("/api/v1/targets", { body: {} }),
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
});
