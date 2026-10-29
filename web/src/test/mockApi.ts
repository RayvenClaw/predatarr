/**
 * A small handler map standing in for the server: keys are "METHOD /path" below /api/v1,
 * with `{param}` segments. Every request is recorded for assertions.
 */
import { vi } from "vitest";

export interface Reply {
  status: number;
  body?: unknown;
}

export interface Call {
  method: string;
  path: string;
  url: URL;
  headers: Headers;
  body: unknown;
}

/** A handler may answer later (a promise), to test what shows while a request is in flight. */
type Handler = Reply | ((call: Call, params: Record<string, string>) => Reply | Promise<Reply>);

export const apiError = (
  code: string,
  message = "Something went wrong.",
  request_id = "req-1",
) => ({
  error: { code, message, request_id },
});

function compile(key: string) {
  const [method, pattern] = key.split(" ") as [string, string];
  const names: string[] = [];
  const re = new RegExp(
    "^" +
      pattern.replace(/\{(\w+)\}/g, (_, n: string) => {
        names.push(n);
        return "([^/]+)";
      }) +
      "$",
  );
  return { method, re, names };
}

export function mockApi(routes: Record<string, Handler>) {
  const compiled = Object.entries(routes).map(([k, h]) => ({ ...compile(k), handler: h }));
  const calls: Call[] = [];

  const fetch = vi.fn(async (input: Request | string, init?: RequestInit) => {
    const req = input instanceof Request ? input : new Request(input, init);
    const url = new URL(req.url);
    const text = req.method === "GET" || req.method === "HEAD" ? "" : await req.text();
    const call: Call = {
      method: req.method,
      path: url.pathname.replace(/^.*\/api\/v1/, ""),
      url,
      headers: req.headers,
      body: text ? (JSON.parse(text) as unknown) : undefined,
    };
    calls.push(call);

    let reply: Reply = {
      status: 404,
      body: { error: { code: "not_found", message: "Not found.", request_id: "x" } },
    };
    for (const r of compiled) {
      const m = r.method === call.method ? r.re.exec(call.path) : null;
      if (!m) continue;
      const params = Object.fromEntries(r.names.map((n, i) => [n, m[i + 1] ?? ""]));
      reply = typeof r.handler === "function" ? await r.handler(call, params) : r.handler;
      break;
    }
    return new Response(reply.body === undefined ? null : JSON.stringify(reply.body), {
      status: reply.status,
      headers: { "Content-Type": "application/json" },
    });
  });
  vi.stubGlobal("fetch", fetch);

  return {
    calls,
    fetch,
    /** Calls matching a method and path (exact). */
    find: (method: string, path: string) =>
      calls.filter((c) => c.method === method && c.path === path),
  };
}
