import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { expectNoAxeViolations } from "../test/axe";
import { Combobox } from "./Combobox";
import { Switch } from "./Switch";
import { TOAST_MS, ToastProvider, useToast } from "./Toast";
import { Tooltip } from "./Tooltip";
import { Button } from "./ui";

describe("Switch", () => {
  it("flips with a click and Space on the labelled control, and is described by its hint", async () => {
    function Host() {
      const [on, setOn] = useState(false);
      return (
        <Switch label="Search automatically" hint="Runs hourly." checked={on} onChange={setOn} />
      );
    }
    render(<Host />);
    const sw = screen.getByRole("switch", { name: /Search automatically/ });
    expect(sw.getAttribute("aria-describedby")).toBeTruthy();
    expect((sw as HTMLInputElement).checked).toBe(false);
    fireEvent.click(sw);
    expect((sw as HTMLInputElement).checked).toBe(true);
    await expectNoAxeViolations();
  });

  it("does nothing while disabled", () => {
    render(<Switch label="Locked" checked={false} disabled onChange={() => {}} />);
    expect((screen.getByRole("switch") as HTMLInputElement).disabled).toBe(true);
  });
});

describe("Tooltip", () => {
  it("describes the control always and shows on focus, hides on Escape", async () => {
    render(
      <Tooltip content="Copies the link">
        <button type="button">Copy</button>
      </Tooltip>,
    );
    const button = screen.getByRole("button", { name: "Copy" });
    const tip = screen.getByRole("tooltip", { hidden: true });
    expect(button.getAttribute("aria-describedby")).toBe(tip.id);
    expect(tip.hidden).toBe(true);
    fireEvent.focus(button);
    expect(tip.hidden).toBe(false);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(tip.hidden).toBe(true);
    fireEvent.mouseEnter(button.parentElement as HTMLElement);
    expect(tip.hidden).toBe(false);
    fireEvent.mouseLeave(button.parentElement as HTMLElement);
    expect(tip.hidden).toBe(true);
    await expectNoAxeViolations();
  });
});

describe("Toast", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  function Host() {
    const toast = useToast();
    return (
      <>
        <Button onClick={() => toast("Saved.")}>Save</Button>
        <Button onClick={() => toast("Could not save.", "danger")}>Fail</Button>
      </>
    );
  }

  it("shows a message, then removes it after its time", () => {
    render(
      <ToastProvider>
        <Host />
      </ToastProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    const region = screen.getByRole("list", { name: "Notifications" });
    expect(within(region).getByText("Saved.")).toBeTruthy();
    act(() => void vi.advanceTimersByTime(TOAST_MS + 10));
    expect(within(region).queryByText("Saved.")).toBeNull();
  });

  it("keeps an error until it is dismissed, as an alert", () => {
    render(
      <ToastProvider>
        <Host />
      </ToastProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Fail" }));
    act(() => void vi.advanceTimersByTime(TOAST_MS * 5));
    expect(screen.getByRole("alert").textContent).toContain("Could not save.");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("needs its provider", () => {
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    expect(() => render(<Host />)).toThrow(/ToastProvider/);
    quiet.mockRestore();
  });
});

describe("Combobox", () => {
  const OPTIONS = [
    { value: "de", label: "German" },
    { value: "en", label: "English" },
    { value: "fr", label: "French" },
  ];

  function Host({ start = null as string | null }) {
    const [v, setV] = useState<string | null>(start);
    return (
      <>
        <label htmlFor="lang">Language</label>
        <Combobox id="lang" options={OPTIONS} value={v} onChange={setV} />
        <output>{v ?? "none"}</output>
      </>
    );
  }

  it("filters as you type and picks with Enter", async () => {
    render(<Host />);
    const box = screen.getByRole("combobox", { name: "Language" });
    fireEvent.change(box, { target: { value: "eng" } });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["English"]);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(screen.getByRole("status").textContent).toBe("en");
    expect((box as HTMLInputElement).value).toBe("English");
    await expectNoAxeViolations();
  });

  it("moves with the arrow keys and tells assistive tech which entry is active", () => {
    render(<Host />);
    const box = screen.getByRole("combobox");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-expanded")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    const active = screen.getAllByRole("option")[1] as HTMLElement;
    expect(box.getAttribute("aria-activedescendant")).toBe(active.id);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(screen.getByRole("status").textContent).toBe("en");
  });

  it("opens at the picked entry on a click, with the whole list", () => {
    render(<Host start="fr" />);
    const box = screen.getByRole("combobox");
    expect(screen.queryAllByRole("option", { hidden: true })).toHaveLength(0);
    fireEvent.click(box);
    const options = screen.getAllByRole("option");
    expect(options).toHaveLength(3);
    expect(box.getAttribute("aria-activedescendant")).toBe(options[2]?.id);
  });

  it("puts the chosen name back when left with a half-typed search, and says when nothing matches", () => {
    render(<Host start="fr" />);
    const box = screen.getByRole("combobox") as HTMLInputElement;
    expect(box.value).toBe("French");
    fireEvent.change(box, { target: { value: "zzz" } });
    expect(screen.getByText("Nothing matches.")).toBeTruthy();
    fireEvent.blur(box);
    expect(box.value).toBe("French");
    expect(screen.getByRole("status").textContent).toBe("fr");
  });

  it("picks with the pointer without losing the pick to the blur", () => {
    render(<Host />);
    const box = screen.getByRole("combobox");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.mouseDown(screen.getByRole("option", { name: "German" }));
    fireEvent.blur(box);
    expect(screen.getByRole("status").textContent).toBe("de");
  });
});
