import { describe, expect, it } from "vitest";
import { accountEndDay, accountEndError, accountEndText } from "./AccountEnd";

const at = (date: string) => Date.parse(`${date}T12:00:00Z`) / 1000;

describe("an account's end date", () => {
  it("is a real day from 2000 to 2199", () => {
    expect(accountEndDay("2027-03-01")).toBe(Date.UTC(2027, 2, 1) / 1000);
    for (const bad of ["2027-02-30", "1999-12-31", "2200-01-01", "27-03-01", "soon", ""]) {
      expect(accountEndDay(bad)).toBeNull();
    }
    expect(accountEndError("")).toBeUndefined();
    expect(accountEndError("2027-03-01")).toBeUndefined();
    expect(accountEndError("2027-02-30")).toMatch(/2000 to 2199/);
  });

  it("is worded by how near it is", () => {
    const text = (now: string) => accountEndText("2027-03-15", at(now));
    expect(text("2027-02-01")?.tone).toBe("plain");
    expect(text("2027-02-01")?.text).toMatch(/^Account paid until /);
    expect(text("2027-02-28")?.tone).toBe("plain");
    expect(text("2027-03-01")).toMatchObject({ tone: "warn" });
    expect(text("2027-03-01")?.text).toMatch(/^Account ends in 14 days \(/);
    expect(text("2027-03-14")?.text).toMatch(/^Account ends in 1 day \(/);
    expect(text("2027-03-15")).toEqual({ text: "Account ends today", tone: "warn" });
    expect(text("2027-03-16")?.tone).toBe("danger");
    expect(text("2027-03-16")?.text).toMatch(/^Account ended on /);
    expect(accountEndText(null, at("2027-03-16"))).toBeNull();
    expect(accountEndText("nonsense", at("2027-03-16"))).toBeNull();
  });
});
