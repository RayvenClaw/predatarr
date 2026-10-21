import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { CheckMenu } from "./CheckMenu";
import { Menu, MenuItem, MenuLabel } from "./Menu";

function Fruit() {
  const [fruit, setFruit] = useState("apple");
  return (
    <>
      <p>Outside</p>
      <Menu button={{ children: `Fruit: ${fruit}` }}>
        <MenuLabel>Fruit</MenuLabel>
        {["apple", "banana", "cherry"].map((f) => (
          <MenuItem key={f} type="radio" checked={f === fruit} onSelect={() => setFruit(f)}>
            {f}
          </MenuItem>
        ))}
      </Menu>
    </>
  );
}

function Colours() {
  const [value, setValue] = useState<string[]>([]);
  return (
    <CheckMenu
      label="Colour"
      options={["red", "green"]}
      labels={{ red: "Red", green: "Green" }}
      value={value}
      onChange={setValue}
    />
  );
}

const focused = () => document.activeElement?.textContent;

describe("menu", () => {
  it("opens from its button, labelled by it, and closes on a press elsewhere", () => {
    render(<Fruit />);
    const button = screen.getByRole("button", { name: "Fruit: apple" });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(button, { detail: 1 });
    expect(button.getAttribute("aria-expanded")).toBe("true");
    const menu = screen.getByRole("menu", { name: "Fruit: apple" });
    expect(document.activeElement).toBe(menu);
    expect(screen.getByRole("menuitemradio", { name: "apple" }).getAttribute("aria-checked")).toBe(
      "true",
    );
    fireEvent.pointerDown(screen.getByText("Outside"));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("works from the keyboard: arrows, Home, End, first letters, Enter and Escape", () => {
    render(<Fruit />);
    const button = screen.getByRole("button", { name: "Fruit: apple" });
    fireEvent.keyDown(button, { key: "ArrowDown" });
    const menu = screen.getByRole("menu");
    expect(focused()).toBe("✓apple");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(focused()).toBe("banana");
    fireEvent.keyDown(menu, { key: "End" });
    expect(focused()).toBe("cherry");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(focused()).toBe("cherry");
    fireEvent.keyDown(menu, { key: "Home" });
    expect(focused()).toBe("✓apple");
    fireEvent.keyDown(menu, { key: "b" });
    expect(focused()).toBe("banana");
    fireEvent.keyDown(menu, { key: "Enter" });
    expect(screen.queryByRole("menu")).toBeNull();
    const renamed = screen.getByRole("button", { name: "Fruit: banana" });
    expect(document.activeElement).toBe(renamed);

    fireEvent.keyDown(renamed, { key: "ArrowUp" });
    expect(focused()).toBe("cherry");
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(renamed);
  });

  it("finds the checked item by its first letter too", () => {
    render(<Fruit />);
    fireEvent.keyDown(screen.getByRole("button", { name: "Fruit: apple" }), { key: "ArrowDown" });
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(focused()).toBe("banana");
    fireEvent.keyDown(menu, { key: "a" });
    expect(document.activeElement).toBe(screen.getByRole("menuitemradio", { name: "apple" }));
  });

  it("keeps a checkbox menu open while picking, and Clear closes it", () => {
    render(<Colours />);
    fireEvent.click(screen.getByRole("button", { name: "Colour" }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "Green" }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "Red" }));
    expect(
      screen.getAllByRole("menuitemcheckbox").map((i) => i.getAttribute("aria-checked")),
    ).toEqual(["true", "true"]);
    expect(screen.getByRole("button", { name: "Colour, 2 selected" })).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitem", { name: "Clear" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("button", { name: "Colour" })).toBeTruthy();
  });
});
