/**
 * Typed client for /api/v1, generated from the committed OpenAPI document.
 *
 * - The base URL comes from <base href>, which the server rewrites to PREDATARR_BASE_PATH.
 * - The server's CSRF guard wants `Content-Type: application/json` on every mutation, so
 *   bodiless POSTs send `{}` (see `NO_BODY`). Browsers add `Origin` themselves.
 * - Every non-2xx answer becomes an `ApiError` carrying the server's generic message and
 *   request id; a 401 outside the auth endpoints tells the app to show the login screen.
 */
import createClient from "openapi-fetch";
import type { components, paths } from "./schema";

export type Schemas = components["schemas"];

/** `document.baseURI` without its trailing slash, e.g. `https://host/predatarr`. */
export function baseUrl(): string {
  return document.baseURI.replace(/\/+$/, "");
}

/** The path part of <base href>, used as the router basename. */
export function basePath(): string {
  const path = new URL(document.baseURI).pathname.replace(/\/+$/, "");
  return path === "" ? "/" : path;
}

export const api = createClient<paths>({
  baseUrl: baseUrl(),
  credentials: "same-origin",
  // Resolve fetch per call so tests can stub it after this module loads.
  fetch: (request: Request) => globalThis.fetch(request),
});

// Bodiless mutations (every DELETE, some POSTs) carry no Content-Type of their own, and the
// server's CSRF guard refuses them. Declare JSON on all of them.
api.use({
  onRequest({ request }) {
    if (["POST", "PUT", "PATCH", "DELETE"].includes(request.method)) {
      if (!request.headers.has("Content-Type"))
        request.headers.set("Content-Type", "application/json");
    }
    return request;
  },
});

/**
 * Spread into the options of a bodiless POST: `{}` is serialized as the body, which also makes
 * openapi-fetch send `Content-Type: application/json`.
 */
export const NO_BODY = { body: {} } as unknown as Record<never, never>;

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId: string | undefined;

  constructor(status: number, code: string, message: string, requestId?: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.requestId = requestId;
  }
}

const unauthorized = new EventTarget();

/** Subscribe to "the session is gone"; returns the unsubscribe function. */
export function onUnauthorized(listener: () => void): () => void {
  unauthorized.addEventListener("unauthorized", listener);
  return () => unauthorized.removeEventListener("unauthorized", listener);
}

function isErrorBody(v: unknown): v is { error: Partial<Schemas["ErrorDetail"]> } {
  return typeof v === "object" && v !== null && "error" in v && typeof v.error === "object";
}

/**
 * Await an openapi-fetch call and return its data, or throw an `ApiError`.
 * `authCall` marks login/me, whose 401 is an answer rather than a lost session.
 */
export async function unwrap<T>(
  call: Promise<{ data?: T; error?: unknown; response: Response }>,
  { authCall = false }: { authCall?: boolean } = {},
): Promise<T> {
  let result: { data?: T; error?: unknown; response: Response };
  try {
    result = await call;
  } catch {
    throw new ApiError(0, "network", "Could not reach the server. Check the connection and retry.");
  }
  const { response } = result;
  if (response.ok) return result.data as T;

  const detail = isErrorBody(result.error) ? result.error.error : {};
  const err = new ApiError(
    response.status,
    typeof detail.code === "string" ? detail.code : "unknown",
    typeof detail.message === "string" && detail.message !== ""
      ? detail.message
      : "Something went wrong.",
    typeof detail.request_id === "string" ? detail.request_id : undefined,
  );
  if (response.status === 401 && !authCall) {
    unauthorized.dispatchEvent(new Event("unauthorized"));
  }
  throw err;
}

/** The message to show for any thrown value. */
export function errorMessage(e: unknown): string {
  if (e instanceof ApiError) return e.message;
  return "Something went wrong.";
}
