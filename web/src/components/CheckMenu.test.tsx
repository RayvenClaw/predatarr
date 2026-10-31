import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CheckMenu } from "./CheckMenu";

const LABELS = { a: "Alpha", b: "Beta" };

describe("CheckMenu", () => {
  it("shows counts and keeps the options' order, whichever was ticked first", async () => {
    const onChange = vi.fn();
    render(
      <CheckMenu
        label="Status"
        options={["a", "b"]}
        labels={LABELS}
        value={["b"]}
        counts={{ a: 1200 }}
        onChange={onChange}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Status/ }));
    const alpha = await screen.findByRole("menuitemcheckbox", { name: /Alpha/ });
    expect(alpha.textContent).toContain("1,200");
    fireEvent.click(alpha);
    expect(onChange).toHaveBeenCalledWith(["a", "b"]);
  });
});
