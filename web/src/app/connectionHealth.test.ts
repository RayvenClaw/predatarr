import { describe, expect, it } from "vitest";
import { instance } from "../test/fixtures";
import { connectionSummary, instanceTone } from "./connectionHealth";

const synced = { at: 1_700_000_000, ok: true, error: null, report: null };
const ok = () => instance({ last_sync: synced });

describe("instanceTone", () => {
  it("is ok after a good sync with no health problems", () => {
    expect(instanceTone(ok())).toBe("ok");
  });

  it("is danger after a failed sync, or when the *arr reports an error", () => {
    expect(instanceTone(instance({ last_sync: { ...synced, ok: false, error: "x" } }))).toBe(
      "danger",
    );
    expect(
      instanceTone(
        instance({
          last_sync: synced,
          health: { errors: 1, warnings: 0, gate: false, gate_reason: null, first: null },
        }),
      ),
    ).toBe("danger");
  });

  it("is warn for warnings or a paused instance", () => {
    expect(
      instanceTone(
        instance({
          last_sync: synced,
          health: { errors: 0, warnings: 2, gate: false, gate_reason: null, first: null },
        }),
      ),
    ).toBe("warn");
    expect(instanceTone(instance({ last_sync: synced, paused_reason: "auth" }))).toBe("warn");
  });

  it("is neutral before the first sync and when switched off", () => {
    expect(instanceTone(instance({ last_sync: { at: null, ok: null } }))).toBe("neutral");
    expect(instanceTone(instance({ enabled: false, last_sync: synced }))).toBe("neutral");
  });
});

describe("connectionSummary", () => {
  it("shows nothing without an enabled instance", () => {
    expect(connectionSummary([])).toBeNull();
    expect(connectionSummary([instance({ enabled: false })])).toBeNull();
  });

  it("words the all-good case by how many there are", () => {
    expect(connectionSummary([ok()])).toEqual({ tone: "ok", text: "Connected" });
    expect(connectionSummary([ok(), ok()])).toEqual({ tone: "ok", text: "All 2 connected" });
  });

  it("lets the worst instance decide the tone", () => {
    const bad = instance({ last_sync: { ...synced, ok: false, error: "x" } });
    expect(connectionSummary([ok(), bad])).toEqual({
      tone: "danger",
      text: "1 of 2 need attention",
    });
  });

  it("does not count a switched-off instance", () => {
    const off = instance({ enabled: false });
    expect(connectionSummary([ok(), off])).toEqual({ tone: "ok", text: "Connected" });
  });
});
