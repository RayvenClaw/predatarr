/**
 * What a session leaves in the browser that names a manual search or a release. The server keeps
 * those out of its logs (docs/specs/nzb-library.md), so they must not stay here past the session.
 */

/** The manual search being worked on: its query and filter text, for this tab only. */
export const MANUAL_SEARCH_KEY = "predatarr.manual-search.v2";
/** The NZB library's filter, for this tab only. */
export const NZB_FILTER_KEY = "predatarr.nzb-library.filter";
/** Where the library grid was left, for this tab only. */
export const LIBRARY_SCROLL_KEY = "predatarr.library.scroll";
/** Which search row each stream of this tab came from (ids and numbers only), for "Try another copy". */
export const STREAM_ORIGIN_KEY = "predatarr.watch.origin.v1";
/** Playback positions as older versions kept them, under release names. */
const OLD_RESUME_KEY = "predatarr.watch.resume";

/** A stand-in for a text, to tell it from another later without keeping it (FNV-1a). */
export function fingerprint(text: string) {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193);
  }
  return (hash >>> 0).toString(16);
}

export function forgetSessionTraces() {
  try {
    sessionStorage.removeItem(MANUAL_SEARCH_KEY);
    sessionStorage.removeItem(NZB_FILTER_KEY);
    sessionStorage.removeItem(LIBRARY_SCROLL_KEY);
    sessionStorage.removeItem(STREAM_ORIGIN_KEY);
    localStorage.removeItem(OLD_RESUME_KEY);
  } catch {
    // Storage blocked: there is nothing to forget.
  }
}
