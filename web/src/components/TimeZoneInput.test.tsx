import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { TimeZoneInput } from "./TimeZoneInput";

afterEach(() => vi.restoreAllMocks());

function inBrowserZone(timeZone: string) {
  const options = Intl.DateTimeFormat().resolvedOptions();
  vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions").mockReturnValue({
    ...options,
    timeZone,
  });
}

it("fills in this browser's zone", () => {
  inBrowserZone("Europe/Berlin");
  const pick = vi.fn();
  const { rerender } = render(<TimeZoneInput id="z" value="" onChange={pick} />);
  fireEvent.click(screen.getByRole("button", { name: "Use this browser's time zone" }));
  expect(pick).toHaveBeenCalledWith("Europe/Berlin");
  rerender(<TimeZoneInput id="z" value="Europe/Berlin" onChange={pick} />);
  expect((screen.getByRole("combobox") as HTMLInputElement).value).toBe("Europe/Berlin");
});

it("shows a saved zone the browser does not list, and no button for a nameless one", () => {
  inBrowserZone("+01:00");
  render(<TimeZoneInput id="z" value="Pacific/Not_Listed" onChange={() => {}} />);
  expect((screen.getByRole("combobox") as HTMLInputElement).value).toBe("Pacific/Not Listed");
  expect(screen.queryByRole("button")).toBeNull();
});
