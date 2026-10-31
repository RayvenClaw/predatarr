import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { mockApi } from "../test/mockApi";
import { MANUAL_SEARCH_KEY } from "../lib/traces";
import { fetchMe, ME_KEY, signedOut } from "./auth";

describe("a session that ended while the tab was away", () => {
  it("forgets what it left in the browser when the page loads signed out", async () => {
    sessionStorage.setItem(MANUAL_SEARCH_KEY, "{}");
    mockApi({ "GET /auth/me": { status: 401, body: { error: "unauthorized" } } });
    expect(await fetchMe()).toBeNull();
    expect(sessionStorage.getItem(MANUAL_SEARCH_KEY)).toBeNull();
  });
});

describe("signing out", () => {
  it("forgets cached answers and finished mutations, a new key's secret included", async () => {
    const qc = new QueryClient();
    qc.setQueryData(ME_KEY, { kind: "user", name: "admin" });
    qc.setQueryData(["targets"], []);
    await qc
      .getMutationCache()
      .build(qc, { mutationFn: () => Promise.resolve({ key: "pdt_3_secret" }) })
      .execute(undefined);
    expect(qc.getMutationCache().getAll()).toHaveLength(1);

    signedOut(qc);
    expect(qc.getMutationCache().getAll()).toEqual([]);
    expect(qc.getQueryData(["targets"])).toBeUndefined();
    expect(qc.getQueryData(ME_KEY)).toBeNull();
  });
});
