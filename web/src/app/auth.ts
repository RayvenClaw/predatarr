import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, ApiError, isTransient, unwrap, type Schemas } from "../api/client";
import { forgetSessionTraces } from "../lib/traces";

export type Me = Schemas["Me"];

export const ME_KEY = ["me"] as const;

export const PW_MAX = 256;
/**
 * maxLength counts UTF-16 units, the server counts characters: a character takes at most two
 * units, so this never cuts a valid password short. Sign-in and Settings share it.
 */
export const PW_INPUT_MAX = PW_MAX * 2;

/** The signed-in principal, `null` when signed out; throws for setup_required and outages. */
export async function fetchMe(signal?: AbortSignal): Promise<Me | null> {
  try {
    return await unwrap(api.GET("/api/v1/auth/me", { signal }), { authCall: true });
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) {
      // A session that ended while this tab slept gets no sign-out here: only this answer tells.
      forgetSessionTraces();
      return null;
    }
    throw e;
  }
}

export function useMe() {
  return useQuery({
    queryKey: ME_KEY,
    queryFn: ({ signal }) => fetchMe(signal),
    // A blip at page load should not land on "Cannot reach predatarr".
    retry: (count, e) => count < 2 && isTransient(e),
    staleTime: Infinity,
  });
}

/**
 * Forget every cached server answer and show the login screen. Mutations go too: a new API key's
 * secret or a typed *arr key would otherwise stay in memory for their gcTime.
 */
export function signedOut(qc: QueryClient) {
  qc.removeQueries({ predicate: (q) => q.queryKey[0] !== ME_KEY[0] });
  qc.getMutationCache().clear();
  qc.setQueryData(ME_KEY, null);
  forgetSessionTraces();
}

/**
 * End the session, then show the login screen. Only the server can clear the HttpOnly cookie, so
 * a failed request throws and keeps the app: the session may still be valid. A 401 means it is
 * already gone.
 */
export function useLogout() {
  const qc = useQueryClient();
  return async () => {
    try {
      await unwrap(api.POST("/api/v1/auth/logout"), { authCall: true });
    } catch (e) {
      if (!(e instanceof ApiError && e.status === 401)) throw e;
    }
    signedOut(qc);
  };
}
