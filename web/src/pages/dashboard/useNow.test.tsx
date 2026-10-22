import { act, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useNow } from "./useNow";

const setHidden = (hidden: boolean) =>
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });

// Back to jsdom's own.
afterEach(() => void Reflect.deleteProperty(document, "hidden"));

describe("useNow", () => {
  it("renews the time on its clock while shown, and at once when shown again", () => {
    vi.useFakeTimers();
    let seen = 0;
    function Clock() {
      seen = useNow(30_000);
      return null;
    }
    render(<Clock />);
    const start = seen;
    act(() => void vi.advanceTimersByTime(30_000));
    expect(seen).toBe(start + 30_000);

    // A hidden tab is not re-rendered for a clock nobody sees.
    setHidden(true);
    act(() => void vi.advanceTimersByTime(90_000));
    expect(seen).toBe(start + 30_000);

    setHidden(false);
    act(() => void document.dispatchEvent(new Event("visibilitychange")));
    expect(seen).toBe(start + 120_000);
  });
});
