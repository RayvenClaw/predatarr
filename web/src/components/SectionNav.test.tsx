import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SectionNav } from "./SectionNav";

describe("SectionNav", () => {
  it("jumps to a section and moves focus there", () => {
    render(
      <>
        <SectionNav label="Sections" sections={[{ id: "audit", title: "Audit log" }]} />
        <div id="audit" tabIndex={-1} />
      </>,
    );
    const target = document.getElementById("audit") as HTMLElement;
    target.scrollIntoView = vi.fn();
    fireEvent.click(screen.getByRole("button", { name: "Audit log" }));
    expect(target.scrollIntoView).toHaveBeenCalled();
    expect(document.activeElement).toBe(target);
  });

  it("shows a feature's state only where a section has one", () => {
    render(
      <SectionNav
        label="Sections"
        sections={[
          { id: "a", title: "Hunting", on: true },
          { id: "b", title: "Sessions" },
        ]}
      />,
    );
    screen.getByRole("button", { name: "Hunting On" });
    screen.getByRole("button", { name: "Sessions" });
  });
});
