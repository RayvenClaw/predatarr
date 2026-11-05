/**
 * Files the API serves for saving. Fetched first rather than opened as a link, so an error answer
 * (an expired session, a refused filter) is shown as an error instead of being saved as the file.
 */
import { ApiError, baseUrl, unwrap } from "../api/client";

/** How long a download's object URL outlives its click: some browsers read it only afterwards. */
const REVOKE_AFTER_MS = 30_000;

/** A file the server sent, with the name it suggests. Not through `api`, which parses JSON. */
export async function fetchFile(
  path: string,
): Promise<{ blob: Blob; name?: string; type: string }> {
  return unwrap(
    (async () => {
      const response = await globalThis.fetch(
        new Request(`${baseUrl()}/${path}`, { credentials: "same-origin" }),
      );
      if (!response.ok) {
        return { error: (await response.json().catch(() => undefined)) as unknown, response };
      }
      const name = /filename="([^"]+)"/.exec(
        response.headers.get("content-disposition") ?? "",
      )?.[1];
      const type = response.headers.get("content-type") ?? "";
      return { data: { blob: await response.blob(), name, type }, response };
    })(),
  );
}

/** An answer that is not what was asked for (a reverse proxy's sign-in page, say). */
export function notTheFile(what: string): ApiError {
  return new ApiError(
    502,
    "not_a_file",
    `The answer was not ${what}. If a reverse proxy signs you in, reload the page and retry.`,
  );
}

/** Hands a fetched file to the browser's save. */
export function saveFile(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.hidden = true;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), REVOKE_AFTER_MS);
}
