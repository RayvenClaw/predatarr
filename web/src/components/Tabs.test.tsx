import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { Tabs } from "./Tabs";

function Sections() {
  const [tab, setTab] = useState<"a" | "b" | "c">("a");
  return (
    <Tabs
      label="Sections"
      value={tab}
      onChange={setTab}
      tabs={[
        { value: "a", label: "Alpha", panel: <p>Alpha panel</p> },
        { value: "b", label: "Beta", panel: <input aria-label="Draft" />, keepMounted: true },
        { value: "c", label: "Gamma", panel: <p>Gamma panel</p> },
      ]}
    />
  );
}

const selected = () =>
  screen.getAllByRole("tab").find((t) => t.getAttribute("aria-selected") === "true")?.textContent;

describe("tabs", () => {
  it("gives each panel its own focus-ring class beside the page's", () => {
    render(
      <Tabs
        label="Sections"
        value="a"
        onChange={() => {}}
        panelClassName="page-panel"
        tabs={[{ value: "a", label: "Alpha", panel: <p>Alpha panel</p> }]}
      />,
    );
    const panel = screen.getByRole("tabpanel", { name: "Alpha" });
    expect(panel.tabIndex).toBe(0);
    expect(panel.className).toMatch(/tabPanel/);
    expect(panel.classList.contains("page-panel")).toBe(true);
  });

  it("shows the selected tab's panel, labelled by its tab", () => {
    render(<Sections />);
    expect(selected()).toBe("Alpha");
    expect(screen.getByRole("tabpanel", { name: "Alpha" }).textContent).toBe("Alpha panel");
    expect(screen.queryByText("Gamma panel")).toBeNull();
  });

  it("moves with the arrow keys, Home and End, and keeps one tab stop", () => {
    render(<Sections />);
    const list = screen.getByRole("tablist", { name: "Sections" });
    fireEvent.keyDown(list, { key: "ArrowLeft" });
    expect(selected()).toBe("Gamma");
    expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Gamma" }));
    expect(screen.getAllByRole("tab").map((t) => t.tabIndex)).toEqual([-1, -1, 0]);
    fireEvent.keyDown(list, { key: "ArrowRight" });
    expect(selected()).toBe("Alpha");
    fireEvent.keyDown(list, { key: "End" });
    expect(selected()).toBe("Gamma");
    fireEvent.keyDown(list, { key: "Home" });
    expect(selected()).toBe("Alpha");
    expect(screen.getByText("Alpha panel")).toBeTruthy();
  });

  it("keeps a kept-mounted panel's state while another tab shows", () => {
    render(<Sections />);
    fireEvent.click(screen.getByRole("tab", { name: "Beta" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Draft" }), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("tab", { name: "Alpha" }));
    expect(screen.queryByRole("textbox", { name: "Draft" })).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "Beta" }));
    expect(screen.getByRole<HTMLInputElement>("textbox", { name: "Draft" }).value).toBe("x");
  });

  it("mounts a kept-mounted panel on its first visit, and points tabs only at panels there", () => {
    const { container } = render(<Sections />);
    const draft = () => container.querySelector('input[aria-label="Draft"]');
    const dangling = () =>
      screen.getAllByRole("tab").filter((t) => {
        const panel = t.getAttribute("aria-controls");
        return panel !== null && !document.getElementById(panel);
      });
    const controls = (name: string) =>
      screen.getByRole("tab", { name }).getAttribute("aria-controls");

    expect(draft()).toBeNull();
    expect(controls("Beta")).toBeNull();
    expect(dangling()).toEqual([]);

    fireEvent.click(screen.getByRole("tab", { name: "Beta" }));
    fireEvent.click(screen.getByRole("tab", { name: "Gamma" }));
    expect(draft()).not.toBeNull();
    expect(controls("Beta")).not.toBeNull();
    expect(controls("Alpha")).toBeNull();
    expect(dangling()).toEqual([]);
  });
});
