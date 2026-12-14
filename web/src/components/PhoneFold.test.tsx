import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { PhoneFold } from "./PhoneFold";

const original = window.matchMedia;
afterEach(() => {
  window.matchMedia = original;
});

function screenWidth(phone: boolean) {
  window.matchMedia = ((query: string) => ({
    matches: phone && query.includes("max-width"),
    media: query,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
}

describe("PhoneFold", () => {
  it("shows the filters as they are on a wide screen", () => {
    screenWidth(false);
    render(
      <PhoneFold active={2}>
        <select aria-label="Type" />
      </PhoneFold>,
    );
    expect(screen.getByRole("combobox", { name: "Type" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Filters/ })).toBeNull();
  });

  it("folds them on a phone, says how many are set, and opens on a tap", () => {
    screenWidth(true);
    render(
      <PhoneFold active={2}>
        <select aria-label="Type" />
      </PhoneFold>,
    );
    expect(screen.queryByRole("combobox", { name: "Type" })).toBeNull();
    const button = screen.getByRole("button", { name: "Filters (2 set)" });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("combobox", { name: "Type" })).toBeTruthy();
    fireEvent.click(button);
    expect(screen.queryByRole("combobox", { name: "Type" })).toBeNull();
  });

  it("names the button plainly when nothing is set", () => {
    screenWidth(true);
    render(
      <PhoneFold active={0}>
        <span />
      </PhoneFold>,
    );
    expect(screen.getByRole("button", { name: "Filters" })).toBeTruthy();
  });
});
