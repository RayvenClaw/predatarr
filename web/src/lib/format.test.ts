import { describe, expect, it } from "vitest";
import { formatDate, formatDateTime, isForever } from "./format";

// The server's `ignored_until` for "ignore forever", 4611686018427387903 (i64::MAX / 2), as
// JSON.parse reads it.
const FOREVER = 4.611686018427388e18;

describe("date formatting", () => {
  it("formats a normal second and shows a dash for none", () => {
    expect(formatDateTime(1_700_000_000)).toMatch(/2023/);
    expect(formatDate(1_700_000_000)).toMatch(/2023/);
    expect(formatDateTime(null)).toBe("—");
    expect(formatDate(undefined)).toBe("—");
  });

  it("shows a dash instead of throwing for a second no Date can hold", () => {
    expect(() => formatDateTime(FOREVER)).not.toThrow();
    expect(formatDateTime(FOREVER)).toBe("—");
    expect(formatDate(FOREVER)).toBe("—");
  });

  it("tells the forever sentinel from a real date", () => {
    expect(isForever(FOREVER)).toBe(true);
    expect(isForever(4_102_444_800)).toBe(false); // 2100-01-01
  });
});
