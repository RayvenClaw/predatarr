import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Language } from "../api/queries";
import { LanguagePicker } from "./LanguagePicker";
import { Modal } from "./ui";

// As many as the server's table, sorted by name like Lang::all(): Zulu comes last.
const LANGUAGES: Language[] = [
  ...Array.from({ length: 179 }, (_, i) => ({ code: `x${i}`, name: `Filler ${i}` })),
  { code: "eng", name: "English" },
  { code: "jpn", name: "Japanese" },
  { code: "zul", name: "Zulu" },
].sort((a, b) => a.name.localeCompare(b.name));

function Picker({ onChange }: { onChange?: (codes: string[]) => void }) {
  const [value, setValue] = useState<string[]>([]);
  return (
    <LanguagePicker
      label="Audio"
      languages={LANGUAGES}
      value={value}
      onChange={(codes) => {
        setValue(codes);
        onChange?.(codes);
      }}
    />
  );
}

const combobox = () => screen.getByRole("combobox", { name: "Audio" }) as HTMLInputElement;
const activeOption = (input: HTMLElement) =>
  document.getElementById(input.getAttribute("aria-activedescendant") ?? "");

afterEach(() => {
  vi.restoreAllMocks();
});

describe("language picker", () => {
  it("lists every language: End reaches the last one", () => {
    render(<Picker />);
    const input = combobox();
    fireEvent.focus(input);
    const list = screen.getByRole("listbox", { name: "Audio" });
    expect(within(list).getAllByRole("option")).toHaveLength(182);
    fireEvent.keyDown(input, { key: "End" });
    expect(activeOption(input)?.textContent).toContain("Zulu");
  });

  it("scrolls only the list to the active option", () => {
    // jsdom has no layout: give each option a 32px row and the list a 256px box.
    vi.spyOn(HTMLElement.prototype, "offsetTop", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return 32 * Number(/-opt-(\d+)$/.exec(this.id)?.[1] ?? 0);
    });
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(32);
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView");
    render(<Picker />);
    const input = combobox();
    fireEvent.focus(input);
    const list = screen.getByRole("listbox");
    Object.defineProperty(list, "clientHeight", { configurable: true, value: 256 });
    fireEvent.keyDown(input, { key: "End" });
    expect(list.scrollTop).toBe(182 * 32 - 256);
    fireEvent.keyDown(input, { key: "Home" });
    expect(list.scrollTop).toBe(0);
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it("keeps the list out of the tab order and focus in the input on a press", () => {
    render(<Picker />);
    fireEvent.focus(combobox());
    const list = screen.getByRole("listbox");
    expect(list.getAttribute("tabindex")).toBe("-1");
    // Default-prevented, so a press anywhere on it (its scrollbar too) moves no focus.
    expect(fireEvent.mouseDown(list)).toBe(false);
  });

  it("drops text that was not picked when focus leaves", () => {
    const onChange = vi.fn();
    render(<Picker onChange={onChange} />);
    const input = combobox();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "Japan" } });
    fireEvent.blur(input);
    expect(input.value).toBe("");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("keeps the text while only the window is away", () => {
    render(
      <>
        <Picker />
        <button type="button">Next</button>
      </>,
    );
    const input = combobox();
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "Japan" } });
    // Switching apps blurs the input but leaves it the page's focused element.
    fireEvent.blur(input);
    expect(document.activeElement).toBe(input);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(input.value).toBe("Japan");
    // Focus moving on within the page drops it.
    act(() => screen.getByRole("button", { name: "Next" }).focus());
    expect(input.value).toBe("");
  });

  it("takes Escape one step at a time, so a dialog around it stays open", () => {
    const onOpenChange = vi.fn();
    render(
      <Modal open onOpenChange={onOpenChange} title="More filters">
        <Picker />
      </Modal>,
    );
    const input = combobox();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "Japan" } });
    // false: default-prevented, which keeps the browser from cancelling the dialog.
    expect(fireEvent.keyDown(input, { key: "Escape" })).toBe(false);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(input.value).toBe("Japan");
    expect(fireEvent.keyDown(input, { key: "Escape" })).toBe(false);
    expect(input.value).toBe("");
    expect(onOpenChange).not.toHaveBeenCalled();
    // Nothing left to undo: this one is the dialog's.
    fireEvent.keyDown(input, { key: "Escape" });
    expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("opens with nothing active when tabbed to or pressed, so Enter adds no language", () => {
    const onChange = vi.fn();
    render(
      <form>
        <Picker onChange={onChange} />
      </form>,
    );
    const input = combobox();
    const expectNoneActive = () => {
      expect(input.getAttribute("aria-expanded")).toBe("true");
      expect(input.getAttribute("aria-activedescendant")).toBeNull();
      const list = screen.getByRole("listbox", { name: "Audio" });
      expect(within(list).queryAllByRole("option", { selected: true })).toHaveLength(0);
      // Default-prevented still, as the list is open: the Enter neither picks nor submits.
      expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(false);
      expect(onChange).not.toHaveBeenCalled();
      expect(screen.queryByRole("list", { name: "Selected for Audio" })).toBeNull();
    };
    fireEvent.focus(input);
    expectNoneActive();
    fireEvent.blur(input);

    // Tabbed to again after the arrow keys had moved in the list and focus left, it opens with
    // nothing active again.
    fireEvent.focus(input);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(activeOption(input)).not.toBeNull();
    fireEvent.blur(input);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    fireEvent.focus(input);
    expectNoneActive();
    fireEvent.blur(input);

    // A press on the focused input, after Escape closed a list the arrow keys had moved in,
    // opens it with nothing active again.
    fireEvent.focus(input);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(activeOption(input)).not.toBeNull();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(input.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(input);
    expectNoneActive();
  });

  it("makes an option active once the user types or moves with the keys", () => {
    const onChange = vi.fn();
    render(<Picker onChange={onChange} />);
    const input = combobox();
    fireEvent.focus(input);
    // ArrowDown from none goes to the first option, ArrowUp from none to the last.
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(activeOption(input)?.textContent).toContain("English");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onChange).toHaveBeenLastCalledWith(["eng"]);
    // After the pick nothing is active again: a second Enter adds nothing.
    expect(input.getAttribute("aria-activedescendant")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onChange).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(activeOption(input)?.textContent).toContain("Zulu");

    // Typing makes the first match active; clearing the text again leaves none.
    fireEvent.change(input, { target: { value: "jap" } });
    expect(activeOption(input)?.textContent).toContain("Japanese");
    fireEvent.change(input, { target: { value: "" } });
    expect(input.getAttribute("aria-activedescendant")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("never submits a form with Enter while the list is open", () => {
    render(
      <form>
        <Picker />
      </form>,
    );
    const input = combobox();
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "zzz" } });
    expect(screen.getByText("No matching language")).toBeTruthy();
    expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(false);
  });
});

describe("language picker as a popover", () => {
  // jsdom has no popover API; stand in for the browser's. Its stylesheet hides every popover
  // (nothing is ever :popover-open there), hence { hidden: true } below. Nor does it hit-test:
  // the control is what lies at any point unless a test says otherwise.
  beforeEach(() => {
    HTMLElement.prototype.showPopover = vi.fn();
    HTMLElement.prototype.hidePopover = vi.fn();
    document.elementFromPoint = vi.fn(() => screen.queryByRole("combobox"));
  });
  afterEach(() => {
    // Unmount first: that hides the list through the stub.
    cleanup();
    Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
    Reflect.deleteProperty(HTMLElement.prototype, "hidePopover");
    Reflect.deleteProperty(document, "elementFromPoint");
  });

  const rect = (top: number, height: number) =>
    ({ left: 40, top, right: 340, bottom: top + height, width: 300, height }) as DOMRect;

  it("hangs fixed below the control and follows it on scroll and as chips wrap", () => {
    render(<Picker />);
    const input = combobox();
    const box = vi.spyOn(input.parentElement as HTMLElement, "getBoundingClientRect");
    box.mockReturnValue(rect(100, 36));
    fireEvent.focus(input);
    const list = screen.getByRole("listbox", { hidden: true });
    expect(list.getAttribute("popover")).toBe("manual");
    expect(list.showPopover).toHaveBeenCalledTimes(1);
    expect([list.style.top, list.style.bottom, list.style.left, list.style.width]).toEqual([
      "140px",
      "",
      "40px",
      "300px",
    ]);
    expect(list.style.getPropertyValue("--room")).toBe(`${window.innerHeight - 136 - 12}px`);

    box.mockReturnValue(rect(60, 36));
    fireEvent.scroll(document.body);
    expect(list.style.top).toBe("100px");

    // The pick adds a chip and the control grows a line; the list stays open below it.
    box.mockReturnValue(rect(60, 72));
    fireEvent.click(within(list).getByRole("option", { hidden: true, name: /English/ }));
    expect(list.style.top).toBe("136px");

    fireEvent.blur(input);
    expect(list.hidePopover).toHaveBeenCalledTimes(1);
  });

  it("closes once the edge it hangs from is scrolled out of sight", () => {
    render(<Picker />);
    const input = combobox();
    const box = vi.spyOn(input.parentElement as HTMLElement, "getBoundingClientRect");
    box.mockReturnValue(rect(100, 36));
    fireEvent.focus(input);
    const list = screen.getByRole("listbox", { hidden: true });
    const probe = vi.mocked(document.elementFromPoint);

    // Scrolled a little: the control's lower edge is still what lies there, so it follows.
    box.mockReturnValue(rect(60, 36));
    fireEvent.scroll(document.body);
    expect(probe).toHaveBeenLastCalledWith(190, 94);
    expect(input.getAttribute("aria-expanded")).toBe("true");
    expect(list.style.top).toBe("100px");

    // Out of a dialog's scroll box the point hits the dialog (or nothing, off screen).
    box.mockReturnValue(rect(-60, 36));
    probe.mockReturnValue(document.body);
    fireEvent.scroll(document.body);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(list.hidePopover).toHaveBeenCalledTimes(1);
    expect(screen.queryAllByRole("option", { hidden: true })).toHaveLength(0);
  });

  it("brings a field out of sight back before its list opens again", () => {
    render(<Picker />);
    const input = combobox();
    const control = input.parentElement as HTMLElement;
    const box = vi.spyOn(control, "getBoundingClientRect");
    box.mockReturnValue(rect(100, 36));
    const scrollIntoView = vi.spyOn(control, "scrollIntoView");
    fireEvent.focus(input);
    // Pressed or tabbed to, the field is in sight: nothing scrolls.
    expect(scrollIntoView).not.toHaveBeenCalled();
    const list = screen.getByRole("listbox", { hidden: true });
    const probe = vi.mocked(document.elementFromPoint);

    // A wheel moves the field below a dialog's edge, and its list closes.
    box.mockReturnValue(rect(900, 36));
    probe.mockReturnValue(document.body);
    fireEvent.scroll(document.body);
    expect(input.getAttribute("aria-expanded")).toBe("false");

    // ArrowDown scrolls it to the middle of the screen first; the list hangs from it there.
    scrollIntoView.mockImplementation(() => {
      box.mockReturnValue(rect(300, 36));
      probe.mockReturnValue(input);
    });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "center" });
    expect(input.getAttribute("aria-expanded")).toBe("true");
    expect([list.style.top, list.style.bottom]).toEqual(["340px", ""]);
  });

  it("opens the list again on Enter instead of submitting text that was not picked", () => {
    render(
      <form>
        <Picker />
      </form>,
    );
    const input = combobox();
    vi.spyOn(input.parentElement as HTMLElement, "getBoundingClientRect").mockReturnValue(
      rect(100, 36),
    );
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "Japan" } });
    // A scroll takes the field out of sight: the list closes, the text and the focus stay.
    vi.mocked(document.elementFromPoint).mockReturnValueOnce(document.body);
    fireEvent.scroll(document.body);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(input.value).toBe("Japan");
    // false: default-prevented, so the form is not saved without the language.
    expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(false);
    expect(input.getAttribute("aria-expanded")).toBe("true");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByRole("list", { name: "Selected for Audio" }).textContent).toContain(
      "Japanese",
    );
    // Nothing typed: Enter on the closed list is the form's again.
    fireEvent.keyDown(input, { key: "Escape" });
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(true);
  });

  it("hangs above the control when there is more room there", () => {
    render(<Picker />);
    const input = combobox();
    vi.spyOn(input.parentElement as HTMLElement, "getBoundingClientRect").mockReturnValue(
      rect(window.innerHeight - 60, 36),
    );
    const list = screen.getByRole("listbox", { hidden: true });
    Object.defineProperty(list, "offsetHeight", { configurable: true, value: 256 });
    fireEvent.focus(input);
    expect(list.style.top).toBe("");
    expect(list.style.bottom).toBe("64px");
    expect(list.style.getPropertyValue("--room")).toBe(`${window.innerHeight - 60 - 12}px`);
  });

  it("moves above the control when a phone's keyboard takes the room below", () => {
    const screenBox = Object.assign(new EventTarget(), {
      offsetTop: 0,
      height: window.innerHeight,
    });
    Object.defineProperty(window, "visualViewport", { configurable: true, value: screenBox });
    try {
      render(<Picker />);
      const input = combobox();
      vi.spyOn(input.parentElement as HTMLElement, "getBoundingClientRect").mockReturnValue(
        rect(300, 36),
      );
      const list = screen.getByRole("listbox", { hidden: true });
      Object.defineProperty(list, "offsetHeight", { configurable: true, value: 256 });
      fireEvent.focus(input);
      expect(list.style.top).toBe("340px");

      // The keyboard leaves 400px of the screen, 64 of them below the control.
      screenBox.height = 400;
      screenBox.dispatchEvent(new Event("resize"));
      expect(list.style.top).toBe("");
      expect(list.style.bottom).toBe(`${window.innerHeight - 300 + 4}px`);
      expect(list.style.getPropertyValue("--room")).toBe(`${300 - 12}px`);

      // Panned down by 100px, less of the room above the control is on screen.
      screenBox.offsetTop = 100;
      screenBox.dispatchEvent(new Event("scroll"));
      expect(list.style.getPropertyValue("--room")).toBe(`${300 - 100 - 12}px`);
      // Hanging above, it looks for the control at its upper edge.
      expect(document.elementFromPoint).toHaveBeenLastCalledWith(190, 302);
      expect(input.getAttribute("aria-expanded")).toBe("true");
    } finally {
      cleanup();
      Reflect.deleteProperty(window, "visualViewport");
    }
  });
});
