/**
 * Typed client for /api/v1, generated from the committed OpenAPI document.
 *
 * - The base URL comes from <base href>, which the server rewrites to PREDATARR_BASE_PATH.
 * - The server's CSRF guard wants `Content-Type: application/json` on every mutation, bodiless
 *   ones included. Browsers add `Origin` themselves.
 * - Every non-2xx answer becomes an `ApiError` carrying the server's generic message and
 *   request id; a 401 outside the auth endpoints tells the app to show the login screen.
 */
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

type Method = "get" | "post" | "put" | "patch" | "delete";

/** The paths that answer `M`. */
type PathsFor<M extends Method> = {
  [P in keyof paths]: paths[P][M] extends undefined ? never : P;
}[keyof paths];

type Op<M extends Method, P extends PathsFor<M>> = NonNullable<paths[P][M]>;

type RequiredKeys<T> = { [K in keyof T]-?: object extends Pick<T, K> ? never : K }[keyof T];

/**
 * `params` (path and query) and the JSON `body`, each required when the operation needs it (a
 * body may also be optional, or not taken at all), an optional `signal` that cancels the
 * request (pass TanStack's to every queryFn), and `keepalive` for one that must outlive the page.
 */
type Init<O> = (O extends { parameters: infer X }
  ? RequiredKeys<Pick<X, keyof X & ("path" | "query")>> extends never
    ? { params?: Pick<X, keyof X & ("path" | "query")> }
    : { params: Pick<X, keyof X & ("path" | "query")> }
  : unknown) &
  // No body is `requestBody?: never`; an optional one, `requestBody?: { … }`.
  (O extends { requestBody?: never }
    ? { body?: never }
    : O extends { requestBody: { content: { "application/json": infer B } } }
      ? { body: B }
      : O extends { requestBody?: { content: { "application/json": infer B } } }
        ? { body?: B }
        : { body?: never }) & { signal?: AbortSignal; keepalive?: boolean };

type Args<O> = RequiredKeys<Init<O>> extends never ? [init?: Init<O>] : [init: Init<O>];

/** The JSON of the success answers; `undefined` for one without a body (204). */
type Data<O> = O extends { responses: infer R }
  ? {
      [S in keyof R & (200 | 201 | 202 | 204)]: R[S] extends {
        content: { "application/json": infer D };
      }
        ? D
        : undefined;
    }[keyof R & (200 | 201 | 202 | 204)]
  : never;

export interface Result<T> {
  data?: T;
  /** The parsed error body, when the answer was not a success. */
  error?: unknown;
  response: Response;
}

async function request(
  method: Method,
  path: string,
  {
    params,
    body,
    signal,
    keepalive = false,
  }: {
    params?: { path?: object; query?: object };
    body?: unknown;
    signal?: AbortSignal;
    keepalive?: boolean;
  } = {},
): Promise<Result<unknown>> {
  const pathParams: Record<string, unknown> = { ...params?.path };
  const url = new URL(
    baseUrl() +
      path.replace(/\{(\w+)\}/g, (_, name: string) => encodeURIComponent(String(pathParams[name]))),
  );
  for (const [name, value] of Object.entries(params?.query ?? {})) {
    if (value !== undefined && value !== null) url.searchParams.set(name, String(value));
  }
  const headers = new Headers();
  if (method !== "get") headers.set("Content-Type", "application/json");
  // Resolve fetch per call so tests can stub it after this module loads.
  const response = await globalThis.fetch(
    new Request(url, {
      method: method.toUpperCase(),
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      credentials: "same-origin",
      signal,
      keepalive,
    }),
  );
  const text = response.status === 204 ? "" : await response.text();
  if (response.ok) return { data: text ? (JSON.parse(text) as unknown) : undefined, response };
  try {
    return { error: JSON.parse(text) as unknown, response };
  } catch {
    return { error: undefined, response };
  }
}

const method =
  <M extends Method>(m: M) =>
  <P extends PathsFor<M>>(path: P, ...[init]: Args<Op<M, P>>) =>
    request(m, path, init as Parameters<typeof request>[2]) as Promise<Result<Data<Op<M, P>>>>;

export const api = {
  GET: method("get"),
  POST: method("post"),
  PUT: method("put"),
  PATCH: method("patch"),
  DELETE: method("delete"),
};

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

/**
 * Worth retrying: no answer at all, or a reverse proxy's 502–504 while predatarr restarts. A proxy's
 * error page has no JSON envelope (code "unknown"); predatarr's own 502s (an unreachable *arr) and
 * its 503 setup_required carry a code and will not fix themselves.
 */
export function isTransient(e: unknown): boolean {
  return (
    e instanceof ApiError &&
    (e.status === 0 || (e.status >= 502 && e.status <= 504 && e.code === "unknown"))
  );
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
 * Await an `api` call and return its data, or throw an `ApiError`.
 * `authCall` marks login/me, whose 401 is an answer rather than a lost session.
 */
export async function unwrap<T>(
  call: Promise<Result<T>>,
  { authCall = false }: { authCall?: boolean } = {},
): Promise<T> {
  let result: Result<T>;
  try {
    result = await call;
  } catch (e) {
    // A cancelled request (a superseded or unmounted query) is not an outage: keep its AbortError.
    if ((e as { name?: unknown } | null)?.name === "AbortError") throw e;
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
/** A failure in the browser whose text is written for the person reading it. */
export class ShownError extends Error {}

export function errorMessage(e: unknown): string {
  if (e instanceof ApiError || e instanceof ShownError) return e.message;
  return "Something went wrong.";
}
