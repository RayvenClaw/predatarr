/**
 * What a session leaves in the browser that names a manual search or a release. The server keeps
 * those out of its logs (docs/specs/nzb-library.md), so they must not stay here past the session.
 */

/** The manual search being worked on: its query and filter text, for this tab only. */
export const MANUAL_SEARCH_KEY = "predatarr.manual-search.v2";
/** The NZB library's filter, for this tab only. */
export const NZB_FILTER_KEY = "predatarr.nzb-library.filter";
/** Playback positions as older versions kept them, under release names. */
const OLD_RESUME_KEY = "predatarr.watch.resume";

export function forgetSessionTraces() {
  try {
    sessionStorage.removeItem(MANUAL_SEARCH_KEY);
    sessionStorage.removeItem(NZB_FILTER_KEY);
    localStorage.removeItem(OLD_RESUME_KEY);
  } catch {
    // Storage blocked: there is nothing to forget.
  }
}
