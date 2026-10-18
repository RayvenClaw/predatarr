import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api, ApiError, NO_BODY, unwrap, type Schemas } from "../api/client";

export type Me = Schemas["Me"];

export const ME_KEY = ["me"] as const;

/** The signed-in principal, `null` when signed out; throws for setup_required and outages. */
export async function fetchMe(): Promise<Me | null> {
  try {
    return await unwrap(api.GET("/api/v1/auth/me"), { authCall: true });
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return null;
    throw e;
  }
}

export function useMe() {
  return useQuery({ queryKey: ME_KEY, queryFn: fetchMe, retry: false, staleTime: Infinity });
}

/** Forget every cached server answer and show the login screen. */
export function signedOut(qc: QueryClient) {
  qc.removeQueries({ predicate: (q) => q.queryKey[0] !== ME_KEY[0] });
  qc.setQueryData(ME_KEY, null);
}

export function useLogout() {
  const qc = useQueryClient();
  return async () => {
    await unwrap(api.POST("/api/v1/auth/logout", NO_BODY), { authCall: true }).catch(
      () => undefined,
    );
    signedOut(qc);
  };
}
