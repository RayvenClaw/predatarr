import { useQueryClient } from "@tanstack/react-query";
import { ME_KEY, type Me } from "./auth";

/**
 * Whether the person signed in may only watch (SPEC §8.1.2). Read once, not subscribed: a changed
 * role ends the session, so it never changes under a page. The server decides; this only leaves out
 * buttons it would refuse.
 */
export function useIsViewer(): boolean {
  return useQueryClient().getQueryData<Me | null>(ME_KEY)?.role === "viewer";
}
