import { describe, expect, it } from "vitest";
import { auditAction, auditField, auditTarget } from "./audit";

describe("the audit log's words", () => {
  it("reads codes out and corrects the ones that would read badly", () => {
    expect(auditAction("queue_action_dismissed")).toBe("Queue action dismissed");
    expect(auditAction("api_key_revoked")).toBe("API key revoked");
    expect(auditAction("nzb_library.folder_delete")).toBe("NZB library: folder delete");
    expect(auditAction("title.add")).toBe("Title: add");
  });

  it("keeps the id a target names, and a target of no known shape as it is", () => {
    expect(auditTarget("usenet_provider:3")).toBe("Usenet provider 3");
    expect(auditTarget("api_key:7")).toBe("API key 7");
    expect(auditTarget("hook:a:b")).toBe("Hook a:b");
    expect(auditTarget("plain")).toBe("plain");
  });

  it("reads a detail's key out", () => {
    expect(auditField("revoked_sessions")).toBe("revoked sessions");
  });
});
