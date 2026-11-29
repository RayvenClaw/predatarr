import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { expectNoAxeViolations } from "./axe";

describe("expectNoAxeViolations", () => {
  it("passes a labelled field", async () => {
    render(
      <label>
        Name <input />
      </label>,
    );
    await expectNoAxeViolations();
  });

  it("names the rule and the element of an unlabelled field", async () => {
    render(<input />);
    await expect(expectNoAxeViolations()).rejects.toThrow(/label/);
  });
});
