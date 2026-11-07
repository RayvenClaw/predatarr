import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { keys } from "../../api/queries";
import { SEND_TARGETS } from "./sendTargets";

describe("send targets", () => {
  it("go stale with every instance change", async () => {
    // An instance's allow_release_push, enabled flag or deletion changes the *arr list, and
    // every such mutation invalidates the instances key.
    const qc = new QueryClient();
    qc.setQueryData(SEND_TARGETS, { clients: [], arrs: [] });
    await qc.invalidateQueries({ queryKey: keys.instances });
    expect(qc.getQueryState(SEND_TARGETS)?.isInvalidated).toBe(true);
  });
});
