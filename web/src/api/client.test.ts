import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "./client";

afterEach(() => vi.unstubAllGlobals());

function stubFetch() {
  const seen: Request[] = [];
  vi.stubGlobal("fetch", (r: Request) => {
    seen.push(r);
    return Promise.resolve(new Response(null, { status: 204 }));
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
});
