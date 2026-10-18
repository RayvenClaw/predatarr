/** Thin fetch wrapper for /api/v1. Paths are relative so <base href> applies. */

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export interface Me {
  kind: "user" | "api_key" | "proxy";
  name: string;
}

export async function api<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  const res = await fetch(`api/v1/${path}`, {
    method,
    credentials: "same-origin",
    // The server requires JSON on every state-changing request (CSRF guard).
    headers: method === "GET" ? undefined : { "Content-Type": "application/json" },
    body: method === "GET" ? undefined : JSON.stringify(body ?? {}),
  });
  if (!res.ok) {
    const err = (await res.json().catch(() => null)) as {
      error?: { code?: string; message?: string };
    } | null;
    throw new ApiError(
      res.status,
      err?.error?.code ?? "unknown",
      err?.error?.message ?? "Something went wrong.",
    );
  }
  return res.status === 204 ? (undefined as T) : ((await res.json()) as T);
}
