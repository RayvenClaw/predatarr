import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { expectNoAxeViolations } from "../test/axe";
import { Stepper } from "./Stepper";

const STEPS = [
  { key: "a", label: "Connect", state: "done" as const, time: "120 ms" },
  { key: "b", label: "Read the file", state: "now" as const, detail: "Segment 3 of 9" },
  { key: "c", label: "Start playing", state: "next" as const },
  { key: "d", label: "Convert audio", state: "failed" as const, detail: "No decoder" },
];

describe("Stepper", () => {
  it("names each step's state in words and marks the one in progress", async () => {
    render(<Stepper label="Getting ready" steps={STEPS} />);
    const items = within(screen.getByRole("list", { name: "Getting ready" })).getAllByRole(
      "listitem",
    );
    expect(items.map((li) => li.getAttribute("data-state"))).toEqual([
      "done",
      "now",
      "next",
      "failed",
    ]);
    expect(items[0]?.textContent).toContain("Done: Connect");
    expect(items[1]?.getAttribute("aria-current")).toBe("step");
    expect(items[0]?.getAttribute("aria-current")).toBeNull();
    expect(items[3]?.textContent).toContain("Failed: Convert audio");
    expect(screen.getByText("Segment 3 of 9")).toBeTruthy();
    expect(screen.getByText("120 ms")).toBeTruthy();
    await expectNoAxeViolations();
  });
});
