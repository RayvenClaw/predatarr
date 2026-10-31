import { describe, expect, it } from "vitest";
import { nextRead } from "./SnapshotScheduleCard";

describe("when the snapshot schedule is read again", () => {
  const now = 1_000_000_000_000;
  const at = (ms: number) => ({ running: false, next_run_at: (now + ms) / 1000 });

  it("follows a running snapshot and nothing when none is scheduled", () => {
    expect(nextRead({ running: true }, now)).toBe(2000);
    expect(nextRead({ running: false, next_run_at: null }, now)).toBe(false);
    expect(nextRead(undefined, now)).toBe(false);
  });

  it("looks when one is due, and keeps looking until it came", () => {
    expect(nextRead(at(600_000), now)).toBe(600_000);
    expect(nextRead(at(-60_000), now)).toBe(30_000);
  });

  it("stays within what a timer can hold", () => {
    expect(nextRead(at(86_400_000 * 60), now)).toBe(3_600_000);
  });
});
